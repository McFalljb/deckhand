package main

// Settings › Subagents: its state, selection, commands and clicks. The page itself (the shared
// master-detail, ui_settings_md.odin) is drawn in ui_settings_subagents_view.odin.
//   - Reuses atlas_page.res[.Subagents] and .Skills and atlas_op_start(.Subprof_*): no copy of the
//     profiles here.
//   - The list: Deckhand profiles, native agent files and (the Archived filter) archived profiles.
//   - The detail: the selected profile read-only (a summary, its file, what each harness gets), its
//     file opened behind the page with Open in editor (settings_open_file: an editor save is what
//     changes it); the header's Model and Thinking pickers patch those two front-matter keys
//     (Subagent_Profile_Set); Clone… copies it, Delete… archives a custom profile
//     (subagent_profile_archive), Restore brings it back, Delete permanently… purges it.

import "base:runtime"
import "core:fmt"
import "core:hash"
import "core:path/filepath"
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
	Summary,
	Raw,
	Preview,
}

SP_SUB_VIEW_LABELS := [Sp_Sub_View_Mode]string{
	.Summary = "Summary",
	.Raw     = "Profile file",
	.Preview = "Harness preview",
}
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

Sp_Sub_State :: struct {
	search_field:             Text_Field,
	filter:                   Sp_Sub_Filter,
	view_mode:                Sp_Sub_View_Mode,
	preview_harness:          int, // 0..4 into ATLAS_HARNESS_KEYS
	sel_is_native:            bool,
	sel_is_archived:          bool,
	sel_key:                  string, // heap; profile key (archived too) or native path
	pending_key:              string, // heap; a profile just made (+ New subagent, Clone): picked once the list has it (sp_sub_ensure_selection)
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

sp_sub_select_profile_idx :: proc(idx: int) {sp_sub_select(.Profile, idx)}

sp_sub_select_native_idx :: proc(idx: int) {sp_sub_select(.Native, idx)}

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

// Selects a row.
sp_sub_select :: proc(kind: Sp_Sub_Item_Kind, idx: int) {
	if idx < 0 || idx >= sp_sub_item_count(kind) do return
	key := sp_sub_item_key({kind, idx})
	if sp_sub_sel_kind() == kind && sp_sub.sel_key == key do return
	sp_clear_active_field()
	if kind != .Archived && sp_sub.filter == .Archived do sp_sub.filter = .All // a search hit: in the list again
	sp_sub.sel_is_native, sp_sub.sel_is_archived = kind == .Native, kind == .Archived
	sp_sections_set_str(&sp_sub.sel_key, key)
	sp_sub.clone_open = false
}

// A row the user picked (a click, ↑/↓, a search result): + New subagent and Adopt all… close first
// (else the detail keeps showing them).
sp_sub_pick :: proc(kind: Sp_Sub_Item_Kind, idx: int) {
	sp_sections_set_str(&sp_sub.pending_key, "") // the user's pick wins over one still coming
	if sp_sub.new_open && !atlas_op_in_flight(.Subprof_Create) do sp_sub.new_open = false
	if sp_sub.adopt_all_open && !atlas_op_in_flight(.Subprof_Adopt_All) do sp_sub.adopt_all_open = false
	sp_sub_select(kind, idx)
	sp_md_selected()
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

// A profile's command runs: a Model or Thinking pick, Reset, Delete.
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

sp_sub_ensure_selection :: proc() -> (prof_idx: int, nat_idx: int) {
	profs := atlas_page.subagent_profiles.profiles
	nats := atlas_page.subagent_profiles.custom_files
	if sp_sub.pending_key != "" {
		for p, i in profs do if atlas_subprof_key(p, context.temp_allocator) == sp_sub.pending_key {
			sp_sections_set_str(&sp_sub.pending_key, "")
			sp_sub.filter = .All // in the list, whatever it was filtered to
			tf_set(&sp_sub.search_field, "")
			sp_sub_select(.Profile, i)
			return i, -1
		}
	}
	if sp_sub.sel_is_archived {
		if sp_sub_archived_idx() >= 0 do return -1, -1 // sp_sub_archived_idx
		sp_sub.sel_is_archived = false // restored or deleted: its active twin when there is one
		if sp_sub.filter == .Archived && len(atlas_page.subagent_profiles.archived) > 0 {
			sp_sub_select(.Archived, 0)
			return -1, -1
		}
	}
	if sp_sub.sel_is_native {
		for cf, i in nats do if cf.path == sp_sub.sel_key do return -1, i
		sp_sub.sel_is_native = false
	}
	for p, i in profs do if atlas_subprof_key(p, context.temp_allocator) == sp_sub.sel_key do return i, -1
	// gone (deleted, archived): the list's first row, within its filter
	if items := sp_sub_visible_items(); len(items) > 0 {
		it := items[0]
		sp_sub_select(it.kind, it.idx)
		#partial switch it.kind {
		case .Profile: return it.idx, -1
		case .Native:  return -1, it.idx
		}
	}
	return -1, -1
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
	return false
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
	#partial switch h.kind {
	case .Sub_Search_Box:
		sp_focus_field(&sp_sub.search_field, clay.ID("sp_sub_search_text"), clay.ID("sp_sub_search_box"))
	case .Sub_Filter:
		sp_sub.filter = Sp_Sub_Filter(clamp(h.idx, 0, len(Sp_Sub_Filter) - 1))
		// the detail follows the list
		items := sp_sub_visible_items()
		if len(items) > 0 && sp_sub_visible_pos(items) < 0 do sp_sub_select(items[0].kind, items[0].idx)
	case .Sub_Select_Profile, .Sub_Select_Native, .Sub_Select_Archived:
		kind: Sp_Sub_Item_Kind = h.kind == .Sub_Select_Profile ? .Profile : (h.kind == .Sub_Select_Native ? .Native : .Archived)
		sp_sub_pick(kind, h.idx)
	case .Sub_View_Mode:
		sp_clear_active_field()
		sp_sub.view_mode = Sp_Sub_View_Mode(clamp(h.idx, 0, len(Sp_Sub_View_Mode) - 1))
	case .Sub_Preview_Harness:
		sp_sub.preview_harness = clamp(h.idx, 0, ATLAS_HARNESS_COUNT - 1)
	case .Sub_Open_Editor:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) {
			p := atlas_page.subagent_profiles.profiles[h.idx]
			atlas_subprof_edit_role(p.role, p.path, fmt.tprintf("%s.md", p.role), p.exists)
		}
	case .Sub_Model_Pick:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) do sp_sub_open_model_picker(atlas_page.subagent_profiles.profiles[h.idx], anchor_of(clay.ID("sp_sub_model_btn"), app.pointer))
	case .Sub_Thinking_Pick:
		if h.idx >= 0 && h.idx < len(atlas_page.subagent_profiles.profiles) do sp_sub_open_thinking_picker(atlas_page.subagent_profiles.profiles[h.idx], anchor_of(clay.ID("sp_sub_think_btn"), app.pointer))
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
			settings_open_file(cf.path)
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

// ---- the header's quick controls: model and thinking ----

// Patches one front-matter key of the selected profile (its file's hash as of the list, so a
// newer hand edit is not overwritten): model ("" / "inherit": the parent's) or thinking. Not on a
// file with an error (the rewrite would drop what the parser can't read: an invalid mode, and a
// read-only reviewer turned writer): "Fix … first", with Open in editor; the core refuses it too.
sp_sub_patch_selected :: proc(model: Maybe(string), thinking: Maybe(string)) -> bool {
	profs := atlas_page.subagent_profiles.profiles
	for p in profs {
		pk := atlas_subprof_key(p, context.temp_allocator)
		if sp_sub.sel_is_native || sp_sub.sel_is_archived || pk != sp_sub.sel_key do continue
		if atlas_subprof_mutating(pk) {
			toast_show("This profile is still being saved", err = true)
			return false
		}
		if p.exists do for iss in sp_sub_lint(p.text) do if iss.severity == "error" {
			sp_sub_fix_first(fmt.tprintf("Fix %s first: %s", sp_sub_file_name(p), iss.message), p.path)
			return false
		}
		cmd := core.Subagent_Profile_Set{
			role          = p.role,
			scope         = p.scope_kind,
			project_cwd   = p.project_path,
			expected_hash = p.exists ? p.hash : core.SUBAGENT_PROFILE_HASH_ABSENT,
			model         = model,
			thinking      = thinking,
		}
		m, has_m := model.?
		return atlas_op_start(.Subprof_Patch, cmd, key = pk, arg1 = p.slug != "" ? p.slug : p.role, arg2 = m, bval = has_m)
	}
	return false
}

// "Saved subagent x", and a model pi's list doesn't have (a custom one typed in Model ▾) warned
// about as the file's lint would (core.subagent_model_warning): saved all the same.
sp_sub_patch_done :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	_ = kind; _ = r; _ = uval
	if arg1 == "" do return false
	if bval do for p in atlas_page.subagent_profiles.profiles do if atlas_subprof_key(p, context.temp_allocator) == key {
		fm, _, _ := core.subagent_parse_md(p.text != "" ? p.text : p.default_text)
		fm.model = arg2
		if w := core.subagent_model_warning(fm); w != "" {
			toast_show(fmt.tprintf("Saved subagent %s. Warning: %s", arg1, w))
			return true
		}
		break
	}
	toast_show(fmt.tprintf("Saved subagent %s", arg1))
	return true
}

// A refused patch: "Fix x.md first: …" (sp_sub_patch_selected, or the core's), the file a click away.
sp_sub_patch_fail :: proc(kind: Atlas_Op_Kind, r: core.Result, key, arg1, arg2: string, uval: u64, bval: bool) -> bool {
	_ = kind; _ = arg1; _ = arg2; _ = uval; _ = bval
	if r.ok || !strings.has_prefix(r.error, "Fix ") do return false
	for p in atlas_page.subagent_profiles.profiles do if atlas_subprof_key(p, context.temp_allocator) == key {
		sp_sub_fix_first(r.error, p.path)
		return true
	}
	return false
}

@(private = "file")
sp_sub_fix_path: string // heap; the file sp_sub_fix_first's Open in editor opens

@(private = "file")
sp_sub_fix_first :: proc(text, path: string) {
	sp_sections_set_str(&sp_sub_fix_path, path)
	toast_show_action(text, "Open in editor", proc(_: u64) {settings_open_file(sp_sub_fix_path)}, 0)
	toast.err = true
}

// A profile's file name ("reviewer.md").
sp_sub_file_name :: proc(p: core.Atlas_Wire_Subagent_Profile) -> string {
	if p.path != "" do return filepath.base(p.path)
	return fmt.tprintf("%s.md", p.slug != "" ? p.slug : p.role)
}

// The file a profile's key names ("reviewer.md"; "" none): a refusal's toast (atlas_op_apply).
sp_sub_file_for_key :: proc(key: string) -> string {
	for p in atlas_page.subagent_profiles.profiles do if atlas_subprof_key(p, context.temp_allocator) == key do return sp_sub_file_name(p)
	for p in atlas_page.subagent_profiles.archived do if atlas_subprof_key(p, context.temp_allocator) == key do return sp_sub_file_name(p)
	return ""
}

// A profile file's problems (core.subagent_lint_raw_frontmatter), kept per text until pi's model
// list changes (core.pi_models_gen): each row's badge is read at every layout, and the model's
// check walks pi's whole list.
@(private = "file")
sp_sub_lint_cache: struct {
	gen:   u64,
	keyed: map[u64][]core.Subagent_Fm_Lint_Issue, // heap: the text's FNV-1a -> its issues
}

sp_sub_lint :: proc(text: string) -> []core.Subagent_Fm_Lint_Issue {
	c := &sp_sub_lint_cache
	heap := runtime.heap_allocator()
	if g := core.pi_models_gen(); g != c.gen || len(c.keyed) >= 256 {
		sp_sub_lint_cache_clear()
		c.gen = g
	}
	h := hash.fnv64a(transmute([]u8)text)
	if got, ok := c.keyed[h]; ok do return got
	issues := core.subagent_lint_raw_frontmatter(text, context.temp_allocator)
	kept := make([]core.Subagent_Fm_Lint_Issue, len(issues), heap)
	for iss, i in issues {
		kept[i] = {code = strings.clone(iss.code, heap), severity = strings.clone(iss.severity, heap), message = strings.clone(iss.message, heap), pi_effect = strings.clone(iss.pi_effect, heap)}
	}
	if c.keyed == nil do c.keyed = make(map[u64][]core.Subagent_Fm_Lint_Issue, heap)
	c.keyed[h] = kept
	return kept
}

sp_sub_lint_cache_clear :: proc() {
	heap := runtime.heap_allocator()
	for _, issues in sp_sub_lint_cache.keyed {
		for iss in issues {
			delete(iss.code, heap)
			delete(iss.severity, heap)
			delete(iss.message, heap)
			delete(iss.pi_effect, heap)
		}
		delete(issues, heap)
	}
	clear(&sp_sub_lint_cache.keyed)
}

@(private = "file")
sp_sub_open_model_picker :: proc(p: core.Atlas_Wire_Subagent_Profile, anchor: [4]f32) {
	core.pi_models_refresh()
	cur := p.model
	is_inh := cur == "" || cur == "inherit"
	top := [1]Picker_Option{{id = "", label = "Inherit (the parent's model)", checked = is_inh}}
	opts := picker_build_pi_model_options(top = top[:], cur_model = is_inh ? "" : cur, cur_in_top = is_inh)
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		sp_sub_patch_selected(val, nil)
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
sp_sub_open_thinking_picker :: proc(p: core.Atlas_Wire_Subagent_Profile, anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, 8, context.temp_allocator)
	append(&opts, Picker_Option{id = "", label = "Default", checked = p.thinking == ""})
	for lvl in ([7]string{"off", "minimal", "low", "medium", "high", "xhigh", "max"}) {
		append(&opts, Picker_Option{id = lvl, label = lvl, checked = p.thinking == lvl})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		sp_sub_patch_selected(nil, val)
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
