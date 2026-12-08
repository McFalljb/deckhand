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

@(private = "file")
atlas_subprof_find_custom_by_path :: proc(src_path: string) -> int {
	if src_path == "" do return -1
	for cf, i in atlas_page.subagent_profiles.custom_files {
		if cf.path == src_path do return i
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

atlas_open_subprof_model_picker :: proc(role, scope, project_cwd, current: string, anchor: [4]f32) {
	core.pi_models_refresh()
	is_inherit := current == "" || current == "inherit"
	top := [1]Picker_Option{{id = "", label = "Inherit (parent default)", checked = is_inherit}}
	opts := picker_build_pi_model_options(top = top[:], cur_model = is_inherit ? "" : current, cur_in_top = is_inherit)
	on_pick :: proc(val: string, _: bool, _: [2]f32, ud: rawptr) {
		ctx := (^Atlas_Subprof_Picker_Ctx)(ud)
		atlas_subprof_patch_from_menu(core.Subagent_Profile_Set{
			role        = ctx.role,
			scope       = ctx.scope,
			project_cwd = ctx.project_cwd,
			model       = val,
		})
	}
	picker_open_with({
		mode         = .Single,
		kind         = .Subprof_Model,
		cb           = {user_data = atlas_subprof_picker_ctx_new(role, scope, project_cwd, ""), on_pick = on_pick, on_close = atlas_subprof_picker_ctx_free},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts)
}

atlas_open_subprof_thinking_picker :: proc(role, scope, project_cwd, current: string, anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, 8, context.temp_allocator)
	append(&opts, Picker_Option{id = "", label = "Default", checked = current == ""})
	for lvl in ([7]string{"off", "minimal", "low", "medium", "high", "xhigh", "max"}) {
		append(&opts, Picker_Option{id = lvl, label = lvl, checked = current == lvl})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, ud: rawptr) {
		ctx := (^Atlas_Subprof_Picker_Ctx)(ud)
		atlas_subprof_patch_from_menu(core.Subagent_Profile_Set{
			role        = ctx.role,
			scope       = ctx.scope,
			project_cwd = ctx.project_cwd,
			thinking    = val,
		})
	}
	picker_open_with({
		mode        = .Single,
		kind        = .Subprof_Thinking,
		cb          = {user_data = atlas_subprof_picker_ctx_new(role, scope, project_cwd, ""), on_pick = on_pick, on_close = atlas_subprof_picker_ctx_free},
		anchor      = anchor,
		searchable  = false,
		placeholder = "Filter thinking levels…",
		min_w       = 200,
		max_w       = 280,
	}, opts[:])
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

@(private = "file")
atlas_subprof_harness_label :: proc(h: string) -> string {
	switch h {
	case "pi":      return "pi"
	case "claude":  return "Claude"
	case "agy":     return "Agy"
	case "copilot": return "Copilot"
	case "codex":   return "Codex"
	}
	return h
}

atlas_subprof_has_str :: proc(list: []string, val: string) -> bool {
	for s in list do if s == val do return true
	return false
}

atlas_subagent_profiles_card :: proc(inner_w: f32, q, focused_proj: string) {
	th := theme()
	sp := &atlas_page.subagent_profiles
	slot := &atlas_page.res[.Subagents]
	card_w := max(px(80), inner_w - px(2 * SP_2))
	new_d, new_open := atlas_page.drawer.(Atlas_Drawer_Subprof_New)

	if clay.UI(clay.ID("atlas_subprof_card"))(atlas_card_cfg(SP_2, SP_2)) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			clay.Text("Subagent Profiles", txt(th.text, WEIGHT_BOLD))
			ui_badge("5 Harnesses", th.accent)
			if slot.loaded && atlas_load_show_header(slot.load) do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			spacer()
			atlas_pill_btn(clay.ID("atlas_subprof_new_btn"), new_open ? "Close" : "+ New Subagent", {what = .Subprof_New_Toggle}, active = new_open)
		}
		clay.Text("Single-file Markdown subagent profiles with YAML frontmatter under instructions/agents/ and <project>/.deckhand/agents/.", {textColor = cc(th.text_muted), fontId = FONT_UI_SMALL, wrapMode = .Words})

		atlas_res_err(.Subagents, "subagent profiles", card_w)
		if !slot.loaded {
			if slot.load.async.active do clay.Text("Loading…", txt(th.text_muted, FONT_UI_SMALL))
			return
		}

		// Inline "+ New Subagent" creation drawer
		if new_open {
			if clay.UI(clay.ID("atlas_subprof_new_drawer"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.55))) {
				clay.Text("Create Subagent Profile", txt(th.text, WEIGHT_BOLD))
				if len(sp.templates) > 0 {
					clay.Text("Template:", txt(th.text_muted, FONT_UI_SMALL))
					for row_start := 0; row_start < len(sp.templates); row_start += 4 {
						row_end := min(len(sp.templates), row_start + 4)
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for ti in row_start ..< row_end {
								atlas_pill_btn(clay.ID("atlas_subprof_new_tpl", u32(ti)), sp.templates[ti].title, {what = .Subprof_New_Template, idx = ti}, active = new_d.tpl_idx == ti)
							}
						}
					}
					if new_d.tpl_idx >= 0 && new_d.tpl_idx < len(sp.templates) {
						atlas_wrap_text(sp.templates[new_d.tpl_idx].description, max(px(80), card_w - px(2 * SP_2)), th.text_secondary, 2)
					}
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					clay.Text("Scope:", txt(th.text_muted, FONT_UI_SMALL))
					atlas_pill_btn(clay.ID("atlas_subprof_new_sc", 0), "Global", {what = .Subprof_New_Scope, idx = 0}, active = !new_d.scope_project)
					if focused_proj != "" {
						atlas_pill_btn(clay.ID("atlas_subprof_new_sc", 1), clip(fmt.tprintf("Project: %s", filepath.base(focused_proj)), max(px(80), card_w * 0.4), FONT_UI_SMALL), {what = .Subprof_New_Scope, idx = 1}, active = new_d.scope_project)
					}
				}
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					box_id := clay.ID("atlas_subprof_slug_box")
					ui_hit_reg(box_id, Hit_Atlas{what = .Subprof_New_Box})
					ui_text_input({
						box_id      = box_id,
						text_id     = clay.ID("atlas_subprof_slug_text"),
						field       = &atlas_page.drawer_field,
						placeholder = "slug (e.g. security-auditor)…",
						focused     = atlas_input_is(.Subprof_New_Slug),
						height      = ROW_H,
						radius      = RADIUS_SM,
						weight      = FONT_UI_SMALL,
					})
					creating := atlas_op_in_flight(.Subprof_Create)
					atlas_pill_btn(clay.ID("atlas_subprof_new_cancel"), "Cancel", {what = .Subprof_New_Cancel})
					atlas_pill_btn(clay.ID("atlas_subprof_new_ok"), creating ? "Creating…" : "Create", {what = .Subprof_New_Confirm}, active = !creating)
				}
				if new_d.err != "" {
					ui_err_line(new_d.err, max(px(80), card_w - px(2 * SP_2)), max_lines = 2)
				}
			}
		}

		// Deckhand-managed profiles
		sub_card_w := max(px(80), card_w - px(2 * SP_2))
		reset_d, reset_open := atlas_page.drawer.(Atlas_Drawer_Subprof_Reset)
		clone_d, clone_open := atlas_page.drawer.(Atlas_Drawer_Subprof_Clone)
		meta_d, meta_open := atlas_page.drawer.(Atlas_Drawer_Subprof_Meta)
		for p, si in sp.profiles {
			if !atlas_subprof_matches_scope(p) do continue
			if !atlas_search_matches(q, p.role, p.slug, p.title, p.description, p.path, p.model, p.project_path) do continue
			pk := atlas_subprof_key(p, context.temp_allocator)
			mutating := atlas_subprof_mutating(pk)
			prev_open := atlas_page.subprof_preview_open && atlas_page.subprof_preview_idx == si
			reset_confirm_here := reset_open && (reset_d.role_key == pk || reset_d.role_key == p.role)
			clone_open_here := clone_open && clone_d.key == pk
			meta_open_here := meta_open && meta_d.key == pk
			has_shadow := len(p.shadowed_by) > 0

			if clay.UI(clay.ID("atlas_subprof_item", u32(si)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_field, border_col = has_shadow ? with_alpha(th.waiting, 0.7) : th.border)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip(p.title != "" ? p.title : p.role, max(px(60), sub_card_w - px(320)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
					if p.scope_kind == "project" && p.project_path != "" {
						ui_badge(clip(fmt.tprintf("Project: %s", filepath.base(p.project_path)), px(120), FONT_UI_SMALL), th.accent)
					} else if !p.is_builtin {
						ui_badge("Custom", th.accent)
					}
					if p.is_builtin {
						ui_badge(p.customized ? "Customized" : "Default", p.customized ? th.accent : th.text_muted)
					}
					spacer()
					clay.TextDynamic(fmt.tprintf("%d lines · %s · ~%s tok", p.lines, atlas_fmt_bytes(i64(p.bytes)), atlas_fmt_tokens(p.estimated_tokens)), txt_single(th.text_muted, FONT_UI_SMALL))
				}

				{
					mode_lbl := p.read_only ? "Read-only" : "Writer"
					mod_lbl := fmt.tprintf("Model: %s ▾", clip(p.model != "" ? p.model : "Inherit", max(px(60), sub_card_w * 0.25), FONT_UI_SMALL))
					th_lbl := fmt.tprintf("Think: %s ▾", p.thinking != "" ? p.thinking : "default")
					xp_lbl := p.cross_provider ? "Cross-provider: On" : "Cross-provider: Off"
					r2ws := [4]f32{atlas_pill_w(mode_lbl), atlas_pill_w(mod_lbl), atlas_pill_w(th_lbl), atlas_pill_w(xp_lbl)}
					for r in ui_flow_rows(r2ws[:], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: atlas_pill_btn(clay.ID("atlas_subprof_mode", u32(si)), mode_lbl, {what = .Subprof_Mode_Toggle, idx = si}, active = !p.read_only)
								case 1: atlas_pill_btn(clay.ID("atlas_subprof_model", u32(si)), mod_lbl, {what = .Subprof_Model_Menu, idx = si}, active = p.model != "")
								case 2: atlas_pill_btn(clay.ID("atlas_subprof_think", u32(si)), th_lbl, {what = .Subprof_Thinking_Menu, idx = si}, active = p.thinking != "")
								case 3: atlas_pill_btn(clay.ID("atlas_subprof_xprov", u32(si)), xp_lbl, {what = .Subprof_Cross_Provider_Toggle, idx = si}, active = p.cross_provider)
								}
							}
						}
					}
				}

				{
					all_h := len(p.harnesses) == 0
					sh_lbls := [6]string{"All", "pi", "Claude", "Agy", "Copilot", "Codex"}
					sh_keys := [6]string{"", "pi", "claude", "agy", "copilot", "codex"}
					r3ws := [7]f32{
						text_w("Harnesses:", FONT_UI_SMALL),
						atlas_pill_w(sh_lbls[0]), atlas_pill_w(sh_lbls[1]), atlas_pill_w(sh_lbls[2]),
						atlas_pill_w(sh_lbls[3]), atlas_pill_w(sh_lbls[4]), atlas_pill_w(sh_lbls[5]),
					}
					for r in ui_flow_rows(r3ws[:], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								if idx == 0 {
									clay.Text("Harnesses:", txt_single(th.text_muted, FONT_UI_SMALL))
								} else {
									hi := idx - 1
									act := hi == 0 ? all_h : (!all_h && atlas_subprof_has_str(p.harnesses, sh_keys[hi]))
									atlas_pill_btn(clay.ID("atlas_subprof_har", u32(si * ATLAS_SUBPROF_HARNESS_STRIDE + hi)), sh_lbls[hi], {what = .Subprof_Harness_Toggle, idx = si, uval = u64(hi)}, active = act)
								}
							}
						}
					}
				}

				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
					sk_s := len(p.skills) > 0 ? strings.join(p.skills, ", ", context.temp_allocator) : "none"
					mcp_s := len(p.mcp_servers) > 0 ? strings.join(p.mcp_servers, ", ", context.temp_allocator) : "all"
					meta_line := fmt.tprintf("Skills: %s · MCP: %s", sk_s, mcp_s)
					sk_btn_lbl := len(p.skills) > 0 ? fmt.tprintf("Skills (%d) ▾", len(p.skills)) : "Skills ▾"
					mcp_btn_lbl := meta_open_here ? "Close" : "MCP"
					btns_w := atlas_pill_w(sk_btn_lbl) + atlas_pill_w(mcp_btn_lbl) + px(2 * SP_1)
					clay.TextDynamic(clip(meta_line, max(px(64), sub_card_w - btns_w), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
					spacer()
					atlas_pill_btn(clay.ID("atlas_subprof_skills_pick", u32(si)), sk_btn_lbl, {what = .Subprof_Skills_Picker, idx = si}, active = len(p.skills) > 0)
					atlas_pill_btn(clay.ID("atlas_subprof_meta_tog", u32(si)), mcp_btn_lbl, {what = .Subprof_Meta_Toggle, idx = si}, active = meta_open_here)
				}

				if meta_open_here {
					if clay.UI(clay.ID("atlas_subprof_meta_drawer"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_1)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
						backgroundColor = cc(th.bg_elevated),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							clay.Text("MCP servers:", txt_single(th.text_muted, FONT_UI_SMALL))
							box_id := clay.ID("atlas_subprof_meta_box")
							ui_hit_reg(box_id, Hit_Atlas{what = .Subprof_Meta_Box})
							ui_text_input({
								box_id      = box_id,
								text_id     = clay.ID("atlas_subprof_meta_text"),
								field       = &atlas_page.drawer_field,
								placeholder = "comma-separated (e.g. blender)",
								focused     = atlas_input_is(.Subprof_Meta_Input),
								height      = ROW_H,
								radius      = RADIUS_SM,
								weight      = FONT_UI_SMALL,
							})
							atlas_pill_btn(clay.ID("atlas_subprof_meta_cancel"), "Cancel", {what = .Subprof_Meta_Cancel})
							atlas_pill_btn(clay.ID("atlas_subprof_meta_save"), "Save MCP", {what = .Subprof_Meta_Save}, active = true)
						}
					}
				}

				for sh in p.shadowed_by {
					msg := sh.pi_native_wins ? fmt.tprintf("Shadowed in pi by %s — adopt & archive native copy", core.path_tilde(sh.source_path)) : fmt.tprintf("Collides with native %s agent: %s", atlas_subprof_harness_label(sh.harness), core.path_tilde(sh.source_path))
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}},
						backgroundColor = cc(with_alpha(th.waiting, 0.14)),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						atlas_wrap_text(msg, max(px(60), sub_card_w - px(2 * SP_2)), th.waiting, 2)
					}
				}

				if mutating {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
						atlas_updating_label()
					}
				} else {
					edit_lbl := fmt.tprintf("Edit %s.md", clip(p.slug, px(120), FONT_UI_SMALL))
					prev_lbl := prev_open ? "Hide" : "Preview"
					has_reset := !p.is_builtin || p.exists || p.customized
					reset_lbl := p.is_builtin ? "Reset" : "Delete"
					r5ws := [4]f32{atlas_pill_w(edit_lbl), atlas_pill_w("Clone"), atlas_pill_w(prev_lbl), atlas_pill_w(reset_lbl)}
					n_r5 := has_reset ? 4 : 3
					for r in ui_flow_rows(r5ws[:n_r5], sub_card_w, px(SP_1)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							for idx in r[0] ..< r[1] {
								switch idx {
								case 0: atlas_pill_btn(clay.ID("atlas_subprof_edit", u32(si)), edit_lbl, {what = .Subprof_Edit, idx = si})
								case 1: atlas_pill_btn(clay.ID("atlas_subprof_clone", u32(si)), "Clone", {what = .Subprof_Clone_Toggle, idx = si}, active = clone_open_here)
								case 2: atlas_pill_btn(clay.ID("atlas_subprof_prev", u32(si)), prev_lbl, {what = .Subprof_Preview_Toggle, idx = si}, active = prev_open)
								case 3: atlas_pill_btn(clay.ID("atlas_subprof_reset", u32(si)), reset_lbl, {what = .Subprof_Reset, idx = si}, active = reset_confirm_here)
								}
							}
						}
					}
				}

				if clone_open_here {
					if clay.UI(clay.ID("atlas_subprof_clone_bar"))({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}},
					}) {
						box_id := clay.ID("atlas_subprof_clone_box")
						ui_hit_reg(box_id, Hit_Atlas{what = .Subprof_Clone_Box})
						ui_text_input({
							box_id      = box_id,
							text_id     = clay.ID("atlas_subprof_clone_text"),
							field       = &atlas_page.drawer_field,
							placeholder = "new slug…",
							focused     = atlas_input_is(.Subprof_Clone_Slug),
							height      = ROW_H,
							radius      = RADIUS_SM,
							bg          = th.bg_elevated,
							weight      = FONT_UI_SMALL,
						})
						cloning := atlas_op_in_flight(.Subprof_Clone)
						atlas_pill_btn(clay.ID("atlas_subprof_clone_no"), "Cancel", {what = .Subprof_Clone_Cancel})
						atlas_pill_btn(clay.ID("atlas_subprof_clone_ok"), cloning ? "Cloning…" : "Confirm Clone", {what = .Subprof_Clone_Confirm}, active = !cloning)
					}
				}

				if reset_confirm_here {
					if clay.UI(clay.ID("atlas_subprof_reset_confirm"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.waiting, 0.12), border_col = with_alpha(th.waiting, 0.7))) {
						body_msg := p.is_builtin ? fmt.tprintf("Delete %s.md and revert to the built-in default? A snapshot is saved in History & Safety → Change Log for undo.", p.role) : fmt.tprintf("Delete custom subagent %s.md? A snapshot is saved in History & Safety → Change Log for undo.", p.slug)
						atlas_wrap_text(body_msg, max(px(60), sub_card_w - px(2 * SP_2)), th.text, 3)
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							spacer()
							atlas_pill_btn(clay.ID("atlas_subprof_reset_no"), "Cancel", {what = .Subprof_Reset_Cancel})
							ok_lbl := p.is_builtin ? (mutating ? "Resetting…" : "Confirm Reset") : (mutating ? "Deleting…" : "Confirm Delete")
							atlas_pill_btn(clay.ID("atlas_subprof_reset_ok"), ok_lbl, {what = .Subprof_Reset_Confirm}, active = !mutating, warn = !mutating)
						}
					}
				}

				if prev_open {
					atlas_wrap_text("Applies: Next turn in pi · Next start/restart in Claude Code, Agy, Copilot & Codex", sub_card_w, th.text_muted, 2)
					preview_cut := core.cut_utf8(p.text, 1200)
					if len(p.text) > len(preview_cut) {
						preview_cut = fmt.tprintf("%s\n… (%s total)", preview_cut, atlas_fmt_bytes(i64(len(p.text))))
					}
					if clay.UI()({
						layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_2))},
						backgroundColor = cc(th.bg_elevated),
						cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
					}) {
						atlas_wrap_text(preview_cut, max(px(60), sub_card_w - px(2 * SP_2)), th.text_secondary, 14, FONT_MONO)
					}
				}
			}
		}

		// Discovered Native Agents
		visible_native := 0
		global_adoptable := 0
		global_skipped := 0
		project_native := 0
		for cf in sp.custom_files {
			if cf.scope_kind == "global" {
				if !cf.already_in_deckhand do global_adoptable += 1
				else do global_skipped += 1
			} else if cf.scope_kind == "project" {
				project_native += 1
			}
			if !atlas_subprof_custom_matches_scope(cf) do continue
			if !atlas_search_matches(q, cf.harness, cf.name, cf.path, cf.account, cf.project_path) do continue
			visible_native += 1
		}
		if visible_native > 0 {
			adopt_all_d, adopt_all_open := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt_All)
			adopt_d, adopt_open := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {top = pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom}}) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.Text("Discovered Native Agents", txt(th.text_secondary, WEIGHT_BOLD))
					ui_badge(fmt.tprintf("%d", visible_native), th.text_muted)
					spacer()
					if global_adoptable > 0 {
						adopting_all := atlas_op_in_flight(.Subprof_Adopt_All)
						atlas_pill_btn(clay.ID("atlas_subprof_adopt_all"), adopting_all ? "Adopting…" : "Adopt All…", {what = .Subprof_Adopt_All_Start}, active = adopt_all_open && !adopting_all)
					}
				}
				if adopt_all_open {
					if clay.UI(clay.ID("atlas_subprof_adopt_all_card"))(atlas_card_cfg(SP_2, SP_1, bg = with_alpha(th.accent, 0.08), border_col = with_alpha(th.accent, 0.65))) {
						a_title := global_adoptable == 1 ? "Adopt 1 Global Native Agent into Deckhand" : fmt.tprintf("Adopt %d Global Native Agents into Deckhand", global_adoptable)
						clay.TextDynamic(clip(a_title, sub_card_w, WEIGHT_BOLD), txt_single(th.text, WEIGHT_BOLD))
						note_s := "Read-only sources are copied safely without archiving. Archived copies are reversible in History."
						if project_native > 0 && global_skipped > 0 {
							note_s = fmt.tprintf("%d global already in Deckhand (skipped) · %d project-scoped left untouched (adopt individually into each project). Read-only sources are copied without archiving.", global_skipped, project_native)
						} else if project_native > 0 {
							note_s = fmt.tprintf("%d project-scoped native agent(s) left untouched — adopt those individually into their own project. Read-only sources are copied without archiving.", project_native)
						} else if global_skipped > 0 {
							note_s = fmt.tprintf("%d global native agent(s) already in Deckhand (skipped). Read-only sources are copied without archiving.", global_skipped)
						}
						atlas_wrap_text(note_s, max(px(80), sub_card_w - px(2 * SP_2)), th.text_secondary, 3)
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							arch_lbl := adopt_all_d.archive ? "☑ Archive native copies" : "☐ Archive native copies"
							atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_arch"), arch_lbl, {what = .Subprof_Adopt_All_Toggle_Archive}, active = adopt_all_d.archive)
							spacer()
							adopting_all := atlas_op_in_flight(.Subprof_Adopt_All)
							atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_no"), "Cancel", {what = .Subprof_Adopt_All_Cancel})
							if global_adoptable > 0 {
								atlas_pill_btn(clay.ID("atlas_subprof_adopt_all_ok"), adopting_all ? "Adopting…" : "Confirm Adopt All", {what = .Subprof_Adopt_All_Confirm}, active = !adopting_all)
							}
						}
					}
				}
				for cf, ci in sp.custom_files {
					if !atlas_subprof_custom_matches_scope(cf) do continue
					if !atlas_search_matches(q, cf.harness, cf.name, cf.path, cf.account, cf.project_path) do continue
					mutating := atlas_row_mutating(.Subprof_Adopt, cf.path)
					adopt_open_here := adopt_open && adopt_d.source_path == cf.path
					has_coll := len(cf.shadows) > 0
					if clay.UI(clay.ID("atlas_subprof_native_item", u32(ci)))(atlas_card_cfg(SP_2, SP_1, bg = th.bg_field, border_col = has_coll ? with_alpha(th.waiting, 0.7) : th.border)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							ui_badge(atlas_subprof_harness_label(cf.harness), th.text_muted)
							if cf.scope_kind == "project" && cf.project_path != "" {
								ui_badge(clip(filepath.base(cf.project_path), px(90), FONT_UI_SMALL), th.text_muted)
							} else {
								ui_badge("Global", th.text_muted)
							}
							if cf.format == "toml" do ui_badge("TOML", th.text_muted)
							clay.TextDynamic(clip(cf.name, max(px(50), sub_card_w - px(360)), WEIGHT_BOLD), txt(th.text, WEIGHT_BOLD))
							if has_coll do ui_badge("Collision", th.waiting)
							spacer()
							clay.TextDynamic(fmt.tprintf("%d lines · %s · ~%s tok", cf.lines, atlas_fmt_bytes(i64(cf.bytes)), atlas_fmt_tokens(cf.estimated_tokens)), txt_single(th.text_muted, FONT_UI_SMALL))
						}
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
							clay.TextDynamic(clip(core.path_tilde(cf.path), max(px(80), sub_card_w - px(160)), FONT_MONO), txt(th.text_muted, FONT_MONO))
							spacer()
							if mutating {
								atlas_updating_label()
							} else {
								atlas_pill_btn(clay.ID("atlas_subprof_custom_adopt", u32(ci)), "Adopt…", {what = .Subprof_Custom_Adopt_Toggle, idx = ci}, active = adopt_open_here)
								atlas_pill_btn(clay.ID("atlas_subprof_custom_open", u32(ci)), "Open", {what = .Subprof_Custom_Open, idx = ci})
							}
						}
						if adopt_open_here {
							if clay.UI(clay.ID("atlas_subprof_adopt_drawer"))({
								layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = clay.PaddingAll(pu(SP_1)), childGap = pu(SP_1), layoutDirection = .TopToBottom},
								backgroundColor = cc(with_alpha(th.accent, 0.08)),
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
							}) {
								dest_hint := (cf.scope_kind == "project" && cf.project_path != "") ? fmt.tprintf("Target: %s/.deckhand/agents/", filepath.base(cf.project_path)) : "Target: global instructions/agents/"
								clay.TextDynamic(clip(dest_hint, max(px(80), sub_card_w - px(2 * SP_2)), FONT_UI_SMALL), txt(th.text_secondary, FONT_UI_SMALL))
								if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
									if cf.can_archive {
										albl := adopt_d.archive ? "☑ Archive native copy" : "☐ Archive native copy"
										atlas_pill_btn(clay.ID("atlas_subprof_adopt_arch"), albl, {what = .Subprof_Custom_Adopt_Archive}, active = adopt_d.archive)
									} else {
										clay.Text("Read-only source (copy-only)", txt(th.text_muted, FONT_UI_SMALL))
									}
									spacer()
									atlas_pill_btn(clay.ID("atlas_subprof_adopt_no"), "Cancel", {what = .Subprof_Custom_Adopt_Cancel})
									atlas_pill_btn(clay.ID("atlas_subprof_adopt_ok"), "Confirm Adopt", {what = .Subprof_Custom_Adopt_Confirm}, active = true)
								}
							}
						}
					}
				}
			}
		}
	}
}

atlas_subagents_click :: proc(h: Hit_Atlas) -> bool {
	heap := runtime.heap_allocator()
	#partial switch h.what {
	case .Subprof_New_Toggle:
		if _, open := atlas_page.drawer.(Atlas_Drawer_Subprof_New); open {
			atlas_drawer_clear()
		} else {
			atlas_drawer_set(Atlas_Drawer_Subprof_New{})
			tf_set(&atlas_page.drawer_field, "")
			atlas_focus_set(.Subprof_New_Slug)
		}
	case .Subprof_New_Template:
		if d, ok := &atlas_page.drawer.(Atlas_Drawer_Subprof_New); ok && h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.templates) {
			d.tpl_idx = h.idx
			atlas_load_str_set(&d.err, "")
			tpl := atlas_page.subagent_profiles.templates[h.idx]
			if strings.trim_space(tf_text(&atlas_page.drawer_field)) == "" && tpl.id != "blank" && tpl.id != "worker" {
				tf_set(&atlas_page.drawer_field, tpl.id)
			}
		}
	case .Subprof_New_Scope:
		if d, ok := &atlas_page.drawer.(Atlas_Drawer_Subprof_New); ok {
			d.scope_project = (h.idx == 1)
			atlas_load_str_set(&d.err, "")
		}
	case .Subprof_New_Box:
		atlas_focus_set(.Subprof_New_Slug)
	case .Subprof_New_Confirm:
		atlas_subprof_new_submit()
	case .Subprof_New_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_New)
	case .Subprof_Mode_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_subprof_mutating(pk) do break
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role        = p.role,
				scope       = p.scope_kind,
				project_cwd = p.project_path,
				mode        = p.read_only ? "writer" : "read-only",
			}, key = pk)
		}
	case .Subprof_Model_Menu:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_open_subprof_model_picker(p.role, p.scope_kind, p.project_path, p.model, anchor_of(clay.ID("atlas_subprof_model", u32(h.idx)), app.pointer))
		}
	case .Subprof_Thinking_Menu:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_open_subprof_thinking_picker(p.role, p.scope_kind, p.project_path, p.thinking, anchor_of(clay.ID("atlas_subprof_think", u32(h.idx)), app.pointer))
		}
	case .Subprof_Cross_Provider_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_subprof_mutating(pk) do break
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role           = p.role,
				scope          = p.scope_kind,
				project_cwd    = p.project_path,
				cross_provider = !p.cross_provider,
			}, key = pk)
		}
	case .Subprof_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_subprof_mutating(pk) do break
			next_h := make([dynamic]string, 0, 5, context.temp_allocator)
			if h.uval != 0 {
				h_keys := [5]string{"pi", "claude", "agy", "copilot", "codex"}
				if int(h.uval - 1) >= 0 && int(h.uval - 1) < len(h_keys) {
					target_h := h_keys[h.uval - 1]
					if len(p.harnesses) == 0 {
						append(&next_h, target_h)
					} else {
						had := false
						for eh in p.harnesses {
							if eh == target_h do had = true
							else do append(&next_h, eh)
						}
						if !had do append(&next_h, target_h)
						if len(next_h) >= 5 do clear(&next_h)
					}
				}
			}
			_ = atlas_op_start(.Subprof_Patch, core.Subagent_Profile_Set{
				role        = p.role,
				scope       = p.scope_kind,
				project_cwd = p.project_path,
				harnesses   = next_h[:],
			}, key = pk)
		}
	case .Subprof_Skills_Picker:
		atlas_subprof_open_skills_picker(h.idx, anchor_of(clay.ID("atlas_subprof_skills_pick", u32(h.idx)), app.pointer))
	case .Subprof_Meta_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Meta); ok && d.key == pk {
				atlas_drawer_clear()
			} else {
				atlas_drawer_set(Atlas_Drawer_Subprof_Meta{key = strings.clone(pk, heap)})
				tf_set(&atlas_page.drawer_field, strings.join(p.mcp_servers, ", ", context.temp_allocator))
			}
		}
	case .Subprof_Meta_Box:
		atlas_focus_set(.Subprof_Meta_Input)
	case .Subprof_Meta_Save:
		atlas_subprof_meta_save()
	case .Subprof_Meta_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Meta)
	case .Subprof_Edit:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_subprof_edit_role(p.role, p.path, fmt.tprintf("%s.md", p.slug), p.exists)
		}
	case .Subprof_Clone_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Clone); ok && d.key == pk {
				atlas_drawer_clear()
			} else {
				atlas_drawer_set(Atlas_Drawer_Subprof_Clone{key = strings.clone(pk, heap)})
				tf_set(&atlas_page.drawer_field, fmt.tprintf("%s-copy", p.slug))
				atlas_focus_set(.Subprof_Clone_Slug)
			}
		}
	case .Subprof_Clone_Box:
		atlas_focus_set(.Subprof_Clone_Slug)
	case .Subprof_Clone_Confirm:
		atlas_subprof_clone_submit()
	case .Subprof_Clone_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Clone)
	case .Subprof_Preview_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			if atlas_page.subprof_preview_open && atlas_page.subprof_preview_idx == h.idx {
				atlas_page.subprof_preview_open = false
			} else {
				atlas_page.subprof_preview_open = true
				atlas_page.subprof_preview_idx = h.idx
			}
		}
	case .Subprof_Reset:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			pk := atlas_subprof_key(p, context.temp_allocator)
			if atlas_subprof_mutating(pk) do break
			if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Reset); ok && (d.role_key == pk || d.role_key == p.role) {
				atlas_drawer_clear()
			} else {
				atlas_drawer_set(Atlas_Drawer_Subprof_Reset{role_key = strings.clone(pk, heap)})
			}
		}
	case .Subprof_Reset_Confirm:
		if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Reset); ok && d.role_key != "" {
			rkey := strings.clone(d.role_key, context.temp_allocator)
			for p in atlas_page.subagent_profiles.profiles {
				pk := atlas_subprof_key(p, context.temp_allocator)
				if pk != rkey && p.role != rkey do continue
				if atlas_subprof_mutating(pk) do break
				if p.is_builtin {
					_ = atlas_op_start(.Subprof_Reset, core.Subagent_Profile_Set{role = p.role, reset = true, expected_hash = p.hash}, key = pk)
				} else {
					_ = atlas_op_start(.Subprof_Delete, core.Subagent_Profile_Delete{role = p.role, scope = p.scope_kind, project_cwd = p.project_path, expected_hash = p.hash}, key = pk)
				}
				break
			}
		}
	case .Subprof_Reset_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Reset)
	case .Subprof_Custom_Open:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			ext := cf.format == "toml" ? "toml" : "md"
			atlas_open_file_path(cf.path, fmt.tprintf("%s.%s", cf.name, ext))
		}
	case .Subprof_Custom_Adopt_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.custom_files) {
			cf := atlas_page.subagent_profiles.custom_files[h.idx]
			if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt); ok && d.source_path == cf.path {
				atlas_drawer_clear()
			} else {
				atlas_drawer_set(Atlas_Drawer_Subprof_Adopt{source_path = strings.clone(cf.path, heap), archive = cf.can_archive})
			}
		}
	case .Subprof_Custom_Adopt_Archive:
		if d, ok := &atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt); ok do d.archive = !d.archive
	case .Subprof_Custom_Adopt_Confirm:
		if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt); ok {
			ci := atlas_subprof_find_custom_by_path(d.source_path)
			if ci < 0 {
				atlas_drawer_clear()
				break
			}
			cf := atlas_page.subagent_profiles.custom_files[ci]
			if atlas_row_mutating(.Subprof_Adopt, cf.path) do break
			target_scope := (cf.scope_kind == "project" && cf.project_path != "") ? "project" : "global"
			target_proj := target_scope == "project" ? cf.project_path : ""
			_ = atlas_op_start(.Subprof_Adopt, core.Subagent_Adopt{
				source_path    = cf.path,
				archive_native = cf.can_archive && d.archive,
				scope          = target_scope,
				project_cwd    = target_proj,
			}, key = cf.path)
		}
	case .Subprof_Custom_Adopt_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Adopt)
	case .Subprof_Adopt_All_Start:
		if atlas_op_in_flight(.Subprof_Adopt_All) do break
		if _, open := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt_All); open {
			atlas_drawer_clear()
		} else {
			atlas_drawer_set(Atlas_Drawer_Subprof_Adopt_All{archive = true})
		}
	case .Subprof_Adopt_All_Toggle_Archive:
		if d, ok := &atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt_All); ok do d.archive = !d.archive
	case .Subprof_Adopt_All_Confirm:
		if d, ok := atlas_page.drawer.(Atlas_Drawer_Subprof_Adopt_All); ok && !atlas_op_in_flight(.Subprof_Adopt_All) {
			_ = atlas_op_start(.Subprof_Adopt_All, core.Subagents_Adopt_All{
				scope          = "global",
				archive_native = d.archive,
			})
		}
	case .Subprof_Adopt_All_Cancel:
		atlas_drawer_clear_if(Atlas_Drawer_Subprof_Adopt_All)
	case:
		return false
	}
	return true
}
