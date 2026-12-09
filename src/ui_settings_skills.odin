package main

// Settings › Skills: the skills Deckhand manages (its own, Atlas learned ones, archived ones) and
// the native ones each harness loads by itself, on the master-detail layout (ui_settings_md.odin;
// the layout itself: ui_settings_skills_md.odin). This file holds the state and the commands:
//   - + New skill (skill_write add), the description and body edited in place (skill_write
//     update, with the version they were loaded from), Lock, Pin, Atlas patches, Activate, the
//     harness, project (sp_project_picker_open) and model scopes, Lint and Verify;
//   - Delete… on a Deckhand skill archives it (skill_write archive); a native one's is
//     skill_remove kind=native, which keeps a backup. Archived lists both: archived skills
//     (Restore: skill_write unarchive; Delete permanently: skill_purge) and removed skills'
//     backups from adoption_list (Restore: adoption_restore, never forced; Delete permanently:
//     adoption_purge);
//   - ↑/↓, ⌘F and Esc through the layout's keys (sp_skill_step, sp_skill_escape).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core"
import clay "../build/clay-odin"

Sp_Skill_Filter :: enum u8 {
	All,
	Deckhand,
	Native,
	Atlas_Learned,
	Shadowed,
	Stale,
	Archived,
}

SP_SKILL_FILTER_LABELS := [Sp_Skill_Filter]string{
	.All           = "All",
	.Deckhand      = "Deckhand",
	.Native        = "Native",
	.Atlas_Learned = "Atlas learned",
	.Shadowed      = "Shadowed",
	.Stale         = "Stale",
	.Archived      = "Archived",
}

Sp_Skill_View_Mode :: enum u8 {
	Form,
	Raw,
}

Sp_Wire_Skill_Lint :: struct {
	ok:     bool     `json:"ok"`,
	issues: []string `json:"issues"`,
}

Sp_Wire_Skill_Verify :: struct {
	ok:               bool       `json:"ok"`,
	name:             string     `json:"name"`,
	status:           string     `json:"status"`,
	lint_ok:          bool       `json:"lint_ok"`,
	commands_found:   []string   `json:"commands_found"`,
	commands_missing: []string   `json:"commands_missing"`,
	checks_digest:    string     `json:"checks_digest"`,
	verified:         bool       `json:"verified"`,
	summary:          string     `json:"summary"`,
	lint_issues:      []string   `json:"lint_issues"`,
}

Sp_Skill_State :: struct {
	search_field:      Text_Field,
	filter:            Sp_Skill_Filter,
	view_mode:         Sp_Skill_View_Mode,
	sel_is_native:     bool,
	sel_is_removed:    bool, // a removed skill's backup (Archived)
	sel_key:           string, // heap; skill name, native source_path or backup (adoption) id
	sel_pos:           int, // the selection's place in the list at the last layout: gone, the row there is next
	pending:           Sp_Skill_Row, // a pick waiting on "Discard your changes?"
	pending_name:      string, // heap; a skill just created: picked (sp_skill_pick) once the list has it
	// the selected Deckhand skill's description and body, as edited (Save: skill_write update)
	edit_name:         string, // heap; whose ("" = none)
	edit_ver:          int, // the version they were loaded from: Save's expected_version
	edit_seen:         int, // the newest version looked at (a newer one: reload unless edited)
	edit_desc:         string, // heap; as loaded
	edit_body:         string, // heap; as loaded (SKILL.md without its frontmatter)
	desc_field:        Text_Field,
	body_field:        Text_Field,
	body_editing:      bool, // the body shows as a field (else in a scroll box)
	// Per-selected skill scope_models field
	models_for_skill:  string, // heap
	models_field:      Text_Field,
	// + New Skill drawer
	new_open:          bool,
	new_name_field:    Text_Field,
	new_desc_field:    Text_Field,
	new_body_field:    Text_Field,
	body_caret_shown:  string, // temp (current layout): a body field's text as drawn, with its caret
	body_caret_at:     int,
	body_seen:         [4]int, // the focused body field, its caret, length and marked text at the last layout
	body_follow:       u8, // layouts left to keep its caret in view (it moved)
	body_used_y:       f32, // the detail's scroll offset the last layout drew the body field at
	// the SKILL.md the detail shows (Raw, a native skill's), read once (sp_skill_file)
	file_path:         string, // heap
	file_text:         string, // heap
	file_ok:           bool,
	new_models_field:  Text_Field,
	new_projects_csv:  string, // heap
	new_harnesses:     [ATLAS_HARNESS_COUNT]bool,
	new_err:           string, // heap
	new_op:            Client_Async,
	// Lock / scope_models update async
	write_op:          Client_Async,
	write_label:       string, // heap
	// Verify / Lint async & latest result
	verify_op:         Client_Async,
	verify_for_skill:  string, // heap
	verify_is_lint:    bool,
	verify_ok:         bool,
	verify_summary:    string, // heap
	verify_digest:     string, // heap
	verify_issues:     [dynamic]string, // heap items
	verify_has_result: bool,
}

sp_skill: Sp_Skill_State

// A row of the list: a Deckhand skill (atlas_page.skills), a removed skill's backup
// (atlas_page.adoptions) or a native skill (atlas_page.native_skills).
Sp_Skill_Row_Kind :: enum u8 {
	Deckhand,
	Removed,
	Native,
}

Sp_Skill_Row :: struct {
	kind: Sp_Skill_Row_Kind,
	idx:  int,
}

SP_NEW_SKILL_STARTER_BODY :: "1. Run `git status` and verify the workspace is clean.\n2. Run `./build.sh test` and check exit 0.\n\n## Error Recovery\n- Test failure: inspect the first failing assertion and re-run."

sp_skill_select_deckhand_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.skills) do return
	sk := atlas_page.skills[idx]
	sp_skill_select_key(sk.name, false, false)
	sp_skill_sync_models_field(sk)
	sp_skill_draft_sync(sk)
	if sp_skill.verify_for_skill != sk.name do sp_skill_clear_verify()
	// shown in the list: a search jump to an archived skill shows Archived
	q := strings.trim_space(tf_text(&sp_skill.search_field))
	if !sp_skill_matches_filter(sk, sp_skill.filter, q) {
		sp_skill.filter = sk.status == "archived" ? .Archived : .All
		if !sp_skill_matches_filter(sk, sp_skill.filter, q) do tf_set(&sp_skill.search_field, "")
	}
}

sp_skill_select_native_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.native_skills) do return
	ns := atlas_page.native_skills[idx]
	sp_skill_select_key(ns.source_path, true, false)
	if sp_skill.filter != .All && sp_skill.filter != .Native do sp_skill.filter = .All
	q := strings.trim_space(tf_text(&sp_skill.search_field))
	if q != "" && !atlas_search_matches(q, ns.name, ns.description, ns.harness, ns.source_path) do tf_set(&sp_skill.search_field, "")
}

sp_skill_select_removed_idx :: proc(idx: int) {
	if idx < 0 || idx >= len(atlas_page.adoptions) do return
	sp_skill_select_key(atlas_page.adoptions[idx].id, false, true)
	sp_skill.filter = .Archived
}

@(private = "file")
sp_skill_select_key :: proc(key: string, native, removed: bool) {
	if key == sp_skill.sel_key && native == sp_skill.sel_is_native && removed == sp_skill.sel_is_removed do return
	if spage.active_field != &sp_skill.search_field do sp_clear_active_field() // typing in the filter moves the selection: keep typing
	sp_skill.sel_is_native, sp_skill.sel_is_removed = native, removed
	sp_sections_set_str(&sp_skill.sel_key, key)
	sp_skill.body_editing = false
	sp_skill_file_forget()
	// a native skill's Adopt panel belongs to the one it was opened on
	if _, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Single_Confirm) {
		if atlas_page.skill_adopt_op == .Single_Preview do atlas_skill_adopt_op_clear(abandon = true)
		atlas_drawer_clear()
	}
}

sp_skill_select :: proc(r: Sp_Skill_Row) {
	switch r.kind {
	case .Deckhand: sp_skill_select_deckhand_idx(r.idx)
	case .Removed:  sp_skill_select_removed_idx(r.idx)
	case .Native:   sp_skill_select_native_idx(r.idx)
	}
}

// A row the user picked (a click, ↑/↓, a search result, a skill just created): any + New skill or
// Adopt all form showing in the detail closes first; then unsaved edits ask, in the detail (a
// narrow window shows it).
sp_skill_pick :: proc(r: Sp_Skill_Row) {
	if sp_skill.new_open && !sp_skill.new_op.active do sp_skill.new_open = false
	if _, ok := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All); ok && !(atlas_page.skill_adopt_async.active && atlas_page.skill_adopt_op == .Bulk_Confirm) {
		if atlas_page.skill_adopt_op == .Bulk_Preview do atlas_skill_adopt_op_clear(abandon = true)
		atlas_drawer_clear()
	}
	cur, found := sp_skill_selected_row()
	if !(found && cur == r) && sp_skill_dirty() {
		sp_skill.pending = r
		sp_md_confirm_open("discard", carry = true) // a drawer closed above: the detail's item changes
		sp_md_show_detail()
		return
	}
	sp_skill_select(r)
	sp_md_selected()
}

// A removed skill's backup, as Archived lists it: not restored yet.
sp_skill_is_removed :: proc(ad: core.Atlas_Wire_Adoption) -> bool {
	return (ad.kind == "skill_removed" || ad.kind == "native_skill_removed") && !ad.restored
}

sp_skill_removed_name :: proc(ad: core.Atlas_Wire_Adoption) -> string {
	b := filepath.base(ad.source_path)
	return b == "" || b == "." || b == "/" ? ad.id : b
}

// The list as it shows, in order (temp): Deckhand skills, then (Archived) removed skills' backups,
// newest first, then (All, Native) native skills.
sp_skill_rows :: proc() -> []Sp_Skill_Row {
	q := strings.trim_space(tf_text(&sp_skill.search_field))
	out := make([dynamic]Sp_Skill_Row, 0, len(atlas_page.skills) + len(atlas_page.native_skills), context.temp_allocator)
	if sp_skill.filter != .Native {
		for sk, i in atlas_page.skills do if sp_skill_matches_filter(sk, sp_skill.filter, q) && atlas_skill_matches_scope(sk) do append(&out, Sp_Skill_Row{.Deckhand, i})
	}
	if sp_skill.filter == .Archived {
		start := len(out)
		for ad, i in atlas_page.adoptions {
			if !sp_skill_is_removed(ad) do continue
			if q != "" && !atlas_search_matches(q, sp_skill_removed_name(ad), ad.source_path, ad.harness) do continue
			append(&out, Sp_Skill_Row{.Removed, i})
		}
		slice.stable_sort_by(out[start:], proc(a, b: Sp_Skill_Row) -> bool {return atlas_page.adoptions[a.idx].ts > atlas_page.adoptions[b.idx].ts})
	}
	if sp_skill.filter == .All || sp_skill.filter == .Native {
		for ns, i in atlas_page.native_skills {
			if !atlas_native_skill_matches_scope(ns) do continue
			if q != "" && !atlas_search_matches(q, ns.name, ns.description, ns.harness, ns.source_path) do continue
			append(&out, Sp_Skill_Row{.Native, i})
		}
	}
	return out[:]
}

// The selection as a row (false: none, or gone).
sp_skill_selected_row :: proc() -> (Sp_Skill_Row, bool) {
	if sp_skill.sel_key == "" do return {}, false
	if sp_skill.sel_is_removed {
		for ad, i in atlas_page.adoptions do if ad.id == sp_skill.sel_key && sp_skill_is_removed(ad) do return {.Removed, i}, true
	} else if sp_skill.sel_is_native {
		for ns, i in atlas_page.native_skills do if ns.source_path == sp_skill.sel_key do return {.Native, i}, true
	} else {
		for sk, i in atlas_page.skills do if sk.name == sp_skill.sel_key do return {.Deckhand, i}, true
	}
	return {}, false
}

// Every layout: the selection stays while the list shows it (or its edits are unsaved); else
// (filtered out, deleted) the row at its place is selected. False: nothing to show.
sp_skill_ensure_selection :: proc(rows: []Sp_Skill_Row) -> (Sp_Skill_Row, bool) {
	if sp_skill.pending_name != "" && !sp_md_confirm_any() {
		for sk, i in atlas_page.skills do if sk.name == sp_skill.pending_name {
			sp_sections_set_str(&sp_skill.pending_name, "")
			sp_skill_pick({.Deckhand, i}) // edits to another skill ask first
			break
		}
	}
	cur, found := sp_skill_selected_row()
	if found {
		shown := false
		for r, i in rows do if r == cur {
			sp_skill.sel_pos, shown = i, true
			break
		}
		if shown || (cur.kind == .Deckhand && sp_skill_dirty()) {
			if cur.kind == .Deckhand {
				sk := atlas_page.skills[cur.idx]
				if sp_skill.models_for_skill != sk.name do sp_skill_sync_models_field(sk)
				sp_skill_draft_sync(sk)
			}
			return cur, true
		}
	}
	if len(rows) == 0 do return {}, false
	r := rows[clamp(sp_skill.sel_pos, 0, len(rows) - 1)]
	sp_skill_select(r)
	return r, true
}

// ---- the description and body, edited in place ----

sp_skill_dirty :: proc() -> bool {
	if sp_skill.edit_name == "" do return false
	return strings.trim_space(tf_text(&sp_skill.desc_field)) != sp_skill.edit_desc || strings.trim_space(tf_text(&sp_skill.body_field)) != sp_skill.edit_body
}

// A skill's body: its SKILL.md without the frontmatter (temp; false: unreadable).
@(private = "file")
sp_skill_file_body :: proc(sk: core.Atlas_Wire_Deckhand_Skill) -> (string, bool) {
	raw := sp_skill_read_raw_file(sk.path, context.temp_allocator)
	if raw == "" do return "", false
	_, body, ok, _ := core.skill_parse_frontmatter(raw)
	return strings.trim_space(body), ok
}

@(private = "file")
sp_skill_draft_load :: proc(sk: core.Atlas_Wire_Deckhand_Skill, body: string) {
	sp_sections_set_str(&sp_skill.edit_name, sk.name)
	sp_skill.edit_ver, sp_skill.edit_seen = sk.version, sk.version
	sp_sections_set_str(&sp_skill.edit_desc, strings.trim_space(sk.description))
	sp_sections_set_str(&sp_skill.edit_body, body)
	tf_set(&sp_skill.desc_field, sp_skill.edit_desc)
	sp_skill.body_field.multiline = true
	tf_set(&sp_skill.body_field, body)
}

// The draft follows its skill: another skill loads afresh, and so does a newer version of this
// one while nothing is edited. Edits stay: on the newer version when its description and body are
// still the ones they started from (a Lock or a scope changed), else on the version they were
// loaded from, where Save meets the core's version check.
sp_skill_draft_sync :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	if sk.status == "archived" && sk.name == sp_skill.edit_name && sp_skill_dirty() {
		// archived: its edits can't be saved any more, and would keep asking "Discard?"
		body, _ := sp_skill_file_body(sk)
		sp_skill_draft_load(sk, body)
		sp_skill.body_editing = false
		return
	}
	if sk.name == sp_skill.edit_name && (sk.version == sp_skill.edit_seen || sp_skill.write_op.active) do return
	body, _ := sp_skill_file_body(sk)
	if sk.name == sp_skill.edit_name && sp_skill_dirty() {
		sp_skill.edit_seen = sk.version
		desc := strings.trim_space(sk.description)
		if desc == sp_skill.edit_desc && body == sp_skill.edit_body {
			sp_skill.edit_ver = sk.version
			return
		}
		if strings.trim_space(tf_text(&sp_skill.desc_field)) != desc || strings.trim_space(tf_text(&sp_skill.body_field)) != body do return
	}
	sp_skill_draft_load(sk, body)
}

sp_skill_revert :: proc() {
	sp_clear_active_field()
	for sk in atlas_page.skills do if sk.name == sp_skill.edit_name {
		body, _ := sp_skill_file_body(sk)
		sp_skill_draft_load(sk, body)
		return
	}
	sp_sections_set_str(&sp_skill.edit_name, "")
}

sp_skill_save :: proc(dh_idx: int) {
	if dh_idx < 0 || dh_idx >= len(atlas_page.skills) || sp_skill.write_op.active do return
	sk := atlas_page.skills[dh_idx]
	if sk.name != sp_skill.edit_name || sk.status == "archived" || !sp_skill_dirty() do return
	desc := strings.trim_space(tf_text(&sp_skill.desc_field))
	body := strings.trim_space(tf_text(&sp_skill.body_field))
	if desc == "" || body == "" {
		toast_show("A skill needs a description and a body", err = true)
		return
	}
	cmd := core.Skill_Write{op = "update", name = sk.name, expected_version = sp_skill.edit_ver}
	if desc != sp_skill.edit_desc do cmd.description = desc
	if body != sp_skill.edit_body do cmd.body = body
	sp_clear_active_field()
	sp_skill_write_start(cmd, fmt.tprintf("Saved skill %s", sk.name))
}

// ---- keys ----

// ↑/↓ in the list.
sp_skill_step :: proc(d: int) {
	rows := sp_skill_rows()
	if len(rows) == 0 do return
	cur, _ := sp_skill_selected_row()
	pos := -1
	for r, i in rows do if r == cur {
		pos = i
		break
	}
	next := pos < 0 ? 0 : clamp(pos + d, 0, len(rows) - 1)
	if next != pos do sp_skill_pick(rows[next])
}

// Esc, after the confirmation: + New skill closes, then the body's field.
sp_skill_escape :: proc() -> bool {
	if sp_skill.new_open {
		if !sp_skill.new_op.active {
			sp_skill.new_open = false
			sp_clear_active_field()
		}
		return true
	}
	if sp_skill.body_editing {
		sp_skill.body_editing = false
		return true
	}
	return false
}

@(private = "file")
sp_skill_sync_models_field :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	sp_sections_set_str(&sp_skill.models_for_skill, sk.name)
	tf_set(&sp_skill.models_field, atlas_join_csv(sk.scope_models))
}

@(private = "file")
sp_skill_clear_verify :: proc() {
	heap := runtime.heap_allocator()
	sp_skill.verify_has_result = false
	sp_skill.verify_ok = false
	sp_sections_set_str(&sp_skill.verify_for_skill, "")
	sp_sections_set_str(&sp_skill.verify_summary, "")
	sp_sections_set_str(&sp_skill.verify_digest, "")
	for s in sp_skill.verify_issues do delete(s, heap)
	clear(&sp_skill.verify_issues)
}

// ---- Async ops for + New Skill, Lock/Unlock, scope_models, Verify/Lint ----

sp_skill_new_open :: proc() {
	sp_skill.new_open = true
	sp_skill.new_body_field.multiline = true
	tf_set(&sp_skill.new_name_field, "")
	tf_set(&sp_skill.new_desc_field, "")
	tf_set(&sp_skill.new_body_field, SP_NEW_SKILL_STARTER_BODY)
	tf_end(&sp_skill.new_body_field, false)
	tf_set(&sp_skill.new_models_field, "")
	sp_sections_set_str(&sp_skill.new_projects_csv, "")
	sp_skill.new_harnesses = {}
	sp_sections_set_str(&sp_skill.new_err, "")
	sp_focus_field(&sp_skill.new_name_field, clay.ID("sp_sk_new_name_text"), clay.ID("sp_sk_new_name_box"))
	app.redraw = true
}

sp_skill_new_submit :: proc() {
	if sp_skill.new_op.active do return
	name := strings.to_lower(strings.trim_space(tf_text(&sp_skill.new_name_field)), context.temp_allocator)
	desc := strings.trim_space(tf_text(&sp_skill.new_desc_field))
	body := strings.trim_space(tf_text(&sp_skill.new_body_field))
	models := strings.trim_space(tf_text(&sp_skill.new_models_field))
	if name == "" {
		sp_sections_set_str(&sp_skill.new_err, "A name is required (for example deploy-check).")
		app.redraw = true
		return
	}
	if desc == "" {
		sp_sections_set_str(&sp_skill.new_err, "A description is required.")
		app.redraw = true
		return
	}
	if body == "" do body = SP_NEW_SKILL_STARTER_BODY
	hp := make([dynamic]string, 0, ATLAS_HARNESS_COUNT, context.temp_allocator)
	for hk, hi in ATLAS_HARNESS_KEYS do if sp_skill.new_harnesses[hi] do append(&hp, hk)
	sh := strings.join(hp[:], ",", context.temp_allocator)
	sp_sections_set_str(&sp_skill.new_err, "")
	cmd := core.Skill_Write{
		op              = "add",
		name            = name,
		description     = desc,
		body            = body,
		scope_projects  = sp_skill.new_projects_csv,
		scope_harnesses = sh,
		scope_models    = models,
	}
	r, ready, err := client_async_start(&sp_skill.new_op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_skill.new_err, err)
		app.redraw = true
		return
	}
	if ready do sp_skill_new_apply(r, name)
	app.redraw = true
}

@(private = "file")
sp_skill_new_apply :: proc(r: core.Result, name: string) {
	if !r.ok {
		sp_sections_set_str(&sp_skill.new_err, r.error != "" ? r.error : "Could not create the skill")
		app.redraw = true
		return
	}
	if r.pending {
		sp_sections_set_str(&sp_skill.new_err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	sp_skill.new_open = false
	sp_sections_set_str(&sp_skill.new_err, "")
	if name != "" do sp_sections_set_str(&sp_skill.pending_name, name) // picked once listed (sp_skill_ensure_selection)
	sp_clear_active_field()
	toast_show(fmt.tprintf("Created skill %s", name))
	atlas_res_invalidate({.Skills}, refresh = true)
	app.redraw = true
}

@(private = "file")
sp_skill_write_start :: proc(cmd: core.Command, ok_msg: string) {
	if sp_skill.write_op.active do return
	sp_sections_set_str(&sp_skill.write_label, ok_msg)
	r, ready, err := client_async_start(&sp_skill.write_op, cmd)
	if err != "" {
		sp_sections_set_str(&sp_skill.write_label, "")
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_write_apply(r, ok_msg)
	app.redraw = true
}

@(private = "file")
sp_skill_write_apply :: proc(r: core.Result, ok_msg: string) {
	sp_sections_set_str(&sp_skill.write_label, "")
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Skill update failed", err = true)
		return
	}
	if r.pending {
		toast_show("Skill update did not finish", err = true)
		return
	}
	toast_show(ok_msg != "" ? ok_msg : "Skill updated")
	atlas_res_invalidate({.Skills}, refresh = true)
	app.redraw = true
}

when core.TEST_HOOKS {
	sp_skill_file_reads: int // tests: SKILL.md reads (sp_skill_read_raw_file)
}

sp_skill_read_raw_file :: proc(path: string, allocator := context.temp_allocator) -> string {
	when core.TEST_HOOKS do sp_skill_file_reads += 1
	if path == "" || !os.exists(path) do return ""
	data, err := os.read_entire_file(path, allocator)
	if err != nil do return ""
	return string(data)
}

// The SKILL.md the detail shows (Raw, a native skill's): read once for its path, not at every
// layout; again after sp_skill_file_forget (the list reloaded after a write or a refresh, another
// skill selected, Raw picked). "" when unreadable.
sp_skill_file :: proc(path: string) -> string {
	if !sp_skill.file_ok || path != sp_skill.file_path {
		sp_sections_set_str(&sp_skill.file_path, path)
		sp_sections_set_str(&sp_skill.file_text, sp_skill_read_raw_file(path))
		sp_skill.file_ok = true
	}
	return sp_skill.file_text
}

sp_skill_file_forget :: proc() {sp_skill.file_ok = false}

sp_skill_run_lint :: proc(sk: core.Atlas_Wire_Deckhand_Skill) {
	if sp_skill.verify_op.active do return
	raw := sp_skill_read_raw_file(sk.path, context.temp_allocator)
	if raw == "" {
		toast_show("Could not read SKILL.md for linting", err = true)
		return
	}
	sp_skill_clear_verify()
	sp_sections_set_str(&sp_skill.verify_for_skill, sk.name)
	sp_skill.verify_is_lint = true
	r, ready, err := client_async_start(&sp_skill.verify_op, core.Skill_Lint{content = raw})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_verify_apply(r, true)
	app.redraw = true
}

sp_skill_run_verify :: proc(sk: core.Atlas_Wire_Deckhand_Skill, run_checks: bool) {
	if sp_skill.verify_op.active do return
	proj := atlas_focused_project_root(context.temp_allocator)
	if run_checks && proj == "" {
		toast_show("Focus a local git project before running skill verification checks", err = true)
		return
	}
	digest := run_checks ? strings.clone(sp_skill.verify_digest, context.temp_allocator) : ""
	sp_sections_set_str(&sp_skill.verify_for_skill, sk.name)
	sp_skill.verify_is_lint = false
	r, ready, err := client_async_start(&sp_skill.verify_op, core.Skill_Verify{
		name           = sk.name,
		project_root   = proj,
		run_checks     = run_checks,
		confirm_digest = digest,
	})
	if err != "" {
		toast_show(err, err = true)
		return
	}
	if ready do sp_skill_verify_apply(r, false)
	app.redraw = true
}

sp_skill_verify_apply :: proc(r: core.Result, is_lint: bool) {
	heap := runtime.heap_allocator()
	if !r.ok {
		toast_show(r.error != "" ? r.error : "Skill verification failed", err = true)
		return
	}
	for s in sp_skill.verify_issues do delete(s, heap)
	clear(&sp_skill.verify_issues)
	if is_lint {
		wire: Sp_Wire_Skill_Lint
		if ok, _ := core.atlas_wire_decode(r.data, &wire, context.temp_allocator); ok {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = wire.ok
			sp_sections_set_str(&sp_skill.verify_summary, wire.ok ? "Lint passed (0 issues)" : fmt.tprintf("Lint found %d issue(s)", len(wire.issues)))
			for iss in wire.issues do append(&sp_skill.verify_issues, strings.clone(iss, heap))
		} else {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = false
			sp_sections_set_str(&sp_skill.verify_summary, "Could not parse skill lint response")
			toast_show("Could not parse skill lint response", err = true)
		}
	} else {
		wire: Sp_Wire_Skill_Verify
		if ok, _ := core.atlas_wire_decode(r.data, &wire, context.temp_allocator); ok {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = wire.verified
			sp_sections_set_str(&sp_skill.verify_summary, wire.summary != "" ? wire.summary : (wire.verified ? "Verified" : "Verification failed"))
			sp_sections_set_str(&sp_skill.verify_digest, wire.checks_digest)
			for iss in wire.lint_issues do append(&sp_skill.verify_issues, strings.clone(iss, heap))
			for cm in wire.commands_missing do append(&sp_skill.verify_issues, strings.clone(fmt.tprintf("Missing command: %s", cm), heap))
		} else {
			sp_skill.verify_has_result = true
			sp_skill.verify_ok = false
			sp_sections_set_str(&sp_skill.verify_summary, "Could not parse skill verification response")
			toast_show("Could not parse skill verification response", err = true)
		}
	}
	app.redraw = true
}

sp_skill_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	if status, r := client_async_poll(&sp_skill.new_op, timeout); status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:      sp_skill_new_apply(r, strings.to_lower(strings.trim_space(tf_text(&sp_skill.new_name_field)), context.temp_allocator))
		case .Lost:      sp_sections_set_str(&sp_skill.new_err, LOST_NOTE)
		case .Timed_Out: sp_sections_set_str(&sp_skill.new_err, "Timed out creating skill")
		}
	}
	if status, r := client_async_poll(&sp_skill.write_op, timeout); status != .Idle && status != .Pending {
		changed = true
		lbl := strings.clone(sp_skill.write_label, context.temp_allocator)
		#partial switch status {
		case .Done:      sp_skill_write_apply(r, lbl)
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out updating skill", err = true)
		}
	}
	if status, r := client_async_poll(&sp_skill.verify_op, timeout); status != .Idle && status != .Pending {
		changed = true
		is_lint := sp_skill.verify_is_lint
		#partial switch status {
		case .Done:      sp_skill_verify_apply(r, is_lint)
		case .Lost:      toast_show(LOST_NOTE, err = true)
		case .Timed_Out: toast_show("Timed out verifying skill", err = true)
		}
	}
	return changed
}

sp_skill_async_clear :: proc(abandon := false) {
	client_async_drop(&sp_skill.new_op, abandon = abandon)
	client_async_drop(&sp_skill.write_op, abandon = abandon)
	client_async_drop(&sp_skill.verify_op, abandon = abandon)
}

sp_skill_matches_filter :: proc(sk: core.Atlas_Wire_Deckhand_Skill, filter: Sp_Skill_Filter, q: string) -> bool {
	switch filter {
	case .All, .Deckhand:
		if sk.status == "archived" do return false
	case .Atlas_Learned:
		if sk.status == "archived" || sk.created_by != "agent" do return false
	case .Shadowed:
		if sk.status == "archived" || len(sk.shadowed_by) == 0 do return false
	case .Stale:
		if sk.status != "stale" do return false
	case .Archived:
		if sk.status != "archived" do return false
	case .Native:
		return false
	}
	return q == "" || atlas_search_matches(q, sk.name, sk.description, sk.evidence, sk.status)
}

// ---- the project pickers ----

@(private = "file")
sp_skill_open_new_projects_picker :: proc(anchor: [4]f32) {
	sel := make([dynamic]string, 0, 4, context.temp_allocator)
	for part in strings.split(sp_skill.new_projects_csv, ",", context.temp_allocator) do if t := strings.trim_space(part); t != "" do append(&sel, t)
	on_apply :: proc(ids: []string, _: rawptr) {
		sp_sections_set_str(&sp_skill.new_projects_csv, strings.join(ids, ",", context.temp_allocator))
		app.redraw = true
	}
	sp_project_picker_open(anchor, sel[:], on_apply)
}

// "Projects: All projects ▾", "Projects: deckhand, web ▾", "Projects: 4 projects ▾".
sp_skill_projects_label :: proc(projects: []string) -> string {
	switch len(projects) {
	case 0: return "Projects: All projects ▾"
	case 1: return fmt.tprintf("Projects: %s ▾", sp_project_name(projects[0]))
	case 2: return fmt.tprintf("Projects: %s, %s ▾", sp_project_name(projects[0]), sp_project_name(projects[1]))
	}
	return fmt.tprintf("Projects: %d projects ▾", len(projects))
}

// ---- Skills Enter & Click handlers ----

sp_skill_body_caret_rect :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> ([4]f32, bool) {
	if spage.section != .Skills || sp_skill.body_caret_shown == "" do return {}, false
	if spage.active_field != &sp_skill.new_body_field && spage.active_field != &sp_skill.body_field do return {}, false
	return multiline_caret_rect(cmds, sp_skill.body_caret_shown, sp_skill.body_caret_at)
}

sp_skill_enter :: proc() -> bool {
	if sp_skill.new_open && (spage.active_field == &sp_skill.new_name_field ||
	   spage.active_field == &sp_skill.new_desc_field ||
	   spage.active_field == &sp_skill.new_models_field) {
		sp_skill_new_submit()
		return true
	}
	if spage.active_field == &sp_skill.models_field || spage.active_field == &sp_skill.desc_field {
		if cur, ok := sp_skill_selected_row(); ok && cur.kind == .Deckhand {
			if spage.active_field == &sp_skill.models_field do sp_skill_save_models(cur.idx)
			else do sp_skill_save(cur.idx)
		}
		return true
	}
	return false
}

@(private = "file")
sp_skill_save_models :: proc(dh_idx: int) {
	if dh_idx < 0 || dh_idx >= len(atlas_page.skills) do return
	sk := atlas_page.skills[dh_idx]
	raw := strings.trim_space(tf_text(&sp_skill.models_field))
	sm := raw != "" ? raw : "*"
	sp_skill_write_start(core.Skill_Write{
		op               = "update",
		name             = sk.name,
		expected_version = sk.version,
		scope_models     = sm,
	}, fmt.tprintf("Updated models scope for %s", sk.name))
}

sp_skill_click :: proc(h: Hit_Spage_Ex) -> bool {
	#partial switch h.kind {
	case .Skill_Search_Box:
		sp_focus_field(&sp_skill.search_field, clay.ID("sp_sk_search_text"), clay.ID("sp_sk_search_box"))
	case .Skill_Filter:
		sp_clear_active_field()
		sp_skill.filter = Sp_Skill_Filter(clamp(h.idx, 0, len(Sp_Skill_Filter) - 1))
	case .Skill_Select_Deckhand:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_pick({.Deckhand, h.idx})
	case .Skill_Select_Native:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) do sp_skill_pick({.Native, h.idx})
	case .Skill_Select_Removed:
		if h.idx >= 0 && h.idx < len(atlas_page.adoptions) do sp_skill_pick({.Removed, h.idx})
	case .Skill_View_Mode:
		sp_clear_active_field()
		sp_skill.view_mode = Sp_Skill_View_Mode(clamp(h.idx, 0, 1))
		sp_skill_file_forget()
	case .Skill_New_Toggle:
		if sp_skill.new_open {
			sp_skill.new_open = false
			sp_clear_active_field()
		} else {
			sp_skill_new_open()
			sp_md_selected() // a narrow window: the form shows
		}
	case .Skill_New_Name_Box:
		sp_focus_field(&sp_skill.new_name_field, clay.ID("sp_sk_new_name_text"), clay.ID("sp_sk_new_name_box"))
	case .Skill_New_Desc_Box:
		sp_focus_field(&sp_skill.new_desc_field, clay.ID("sp_sk_new_desc_text"), clay.ID("sp_sk_new_desc_box"))
	case .Skill_New_Body_Box:
		sp_focus_field(&sp_skill.new_body_field, clay.ID("sp_sk_new_body_text"), clay.ID("sp_sk_new_body_box"))
	case .Skill_New_Models_Box:
		sp_focus_field(&sp_skill.new_models_field, clay.ID("sp_sk_new_mod_text"), clay.ID("sp_sk_new_mod_box"))
	case .Skill_New_Harness_Toggle:
		if h.idx >= 0 && h.idx < ATLAS_HARNESS_COUNT do sp_skill.new_harnesses[h.idx] = !sp_skill.new_harnesses[h.idx]
	case .Skill_New_Projects_Pick:
		sp_skill_open_new_projects_picker(anchor_of(clay.ID("sp_sk_nproj"), app.pointer))
	case .Skill_New_Save:
		sp_skill_new_submit()
	case .Skill_New_Cancel:
		if !sp_skill.new_op.active {
			sp_skill.new_open = false
			sp_clear_active_field()
		}
	case .Skill_Lock_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			sp_skill_write_start(core.Skill_Write{
				op               = "update",
				name             = sk.name,
				expected_version = sk.version,
				locked           = !sk.locked,
				unlock           = sk.locked,
			}, sk.locked ? fmt.tprintf("Unlocked skill %s", sk.name) : fmt.tprintf("Locked skill %s", sk.name))
		}
	case .Skill_Pin_Click:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			if !sk.pinned && sk.status != "archived" {
				sp_skill_write_start(core.Skill_Graduate{
					name             = sk.name,
					expected_version = sk.version,
					pinned           = true,
				}, fmt.tprintf("Pinned skill %s", sk.name))
			}
		}
	case .Skill_Allow_Patches_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			next := !sk.allow_atlas_patches
			sp_skill_write_start(core.Skill_Set_Scope{
				name                = sk.name,
				allow_atlas_patches = next,
				expected_version    = sk.version,
			}, next ? fmt.tprintf("Enabled Atlas patches for %s", sk.name) : fmt.tprintf("Disabled Atlas patches for %s", sk.name))
		}
	case .Skill_Harness_Toggle:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			next_h := ""
			if h.idx2 >= 0 && h.idx2 < ATLAS_HARNESS_COUNT {
				hk := ATLAS_HARNESS_KEYS[h.idx2]
				cur := make([dynamic]string, 0, ATLAS_HARNESS_COUNT, context.temp_allocator)
				had := false
				for x in sk.scope_harnesses {
					if x == hk do had = true
					else do append(&cur, x)
				}
				if !had do append(&cur, hk)
				next_h = strings.join(cur[:], ",", context.temp_allocator)
			}
			sp_skill_write_start(core.Skill_Set_Scope{
				name             = sk.name,
				harnesses        = next_h,
				expected_version = sk.version,
			}, fmt.tprintf("Updated harnesses for %s", sk.name))
		}
	case .Skill_Projects_Pick:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			atlas_skill_picker_open_for_skill(atlas_page.skills[h.idx], anchor_of(clay.ID("sp_sk_proj_btn"), app.pointer))
		}
	case .Skill_Models_Box:
		sp_focus_field(&sp_skill.models_field, clay.ID("sp_sk_mod_text"), clay.ID("sp_sk_mod_box"))
	case .Skill_Models_Save:
		sp_skill_save_models(h.idx)
	case .Skill_Lint_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_lint(atlas_page.skills[h.idx])
	case .Skill_Verify_Run:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_verify(atlas_page.skills[h.idx], run_checks = false)
	case .Skill_Verify_Exec:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) do sp_skill_run_verify(atlas_page.skills[h.idx], run_checks = true)
	case .Skill_Open_Editor:
		if h.idx >= 0 && h.idx < len(atlas_page.skills) {
			sk := atlas_page.skills[h.idx]
			atlas_open_file_path(sk.path, fmt.tprintf("%s/SKILL.md", sk.name))
		}
	case .Skill_Trust_Assets:
		atlas_page_click(Hit_Atlas{what = .Skill_Trust_Assets, idx = h.idx})
	case .Skill_Graduate:
		atlas_page_click(Hit_Atlas{what = .Skill_Graduate, idx = h.idx})
	// Delete… → Archived → Restore / Delete permanently
	case .Skill_Delete_Start:
		if sk, ok := sp_skill_at(h.idx); ok && !sk.locked && sk.status != "archived" && !sp_skill_busy(sk.name) do sp_md_confirm_open("delete")
	case .Skill_Archive: // Delete…'s confirmation: skill_write archive, with the version shown
		if sk, ok := sp_skill_at(h.idx); ok && !sk.locked do atlas_page_click(Hit_Atlas{what = .Skill_Archive, idx = h.idx})
	case .Skill_Unarchive: // Restore
		atlas_page_click(Hit_Atlas{what = .Skill_Unarchive, idx = h.idx})
	case .Skill_Purge_Start:
		if sk, ok := sp_skill_at(h.idx); ok && !sk.locked && sk.status == "archived" && !sp_skill_busy(sk.name) do sp_md_confirm_open("purge")
	case .Skill_Purge:
		if sk, ok := sp_skill_at(h.idx); ok && !sk.locked && sk.status == "archived" && !sp_skill_busy(sk.name) {
			name := strings.clone(sk.name, context.temp_allocator)
			_ = atlas_op_start(.Skill_Purge, core.Skill_Purge{name = name, expected_version = sk.version}, key = name, arg2 = name)
		}
	case .Skill_Native_Remove_Start: // the native Delete…
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) {
			ns := atlas_page.native_skills[h.idx]
			if ns.can_remove && !atlas_row_mutating(.Skill_Remove, ns.source_path) do sp_md_confirm_open("delete")
		}
	case .Skill_Native_Delete:
		if h.idx >= 0 && h.idx < len(atlas_page.native_skills) do atlas_skill_remove_native(atlas_page.native_skills[h.idx])
	case .Skill_Removed_Restore:
		if ad, ok := sp_skill_removed_at(h.idx); ok {
			id := strings.clone(ad.id, context.temp_allocator)
			_ = atlas_op_start(.Skill_Removed_Restore, core.Adoption_Restore{id = id}, key = id, arg2 = sp_skill_removed_name(ad))
		}
	case .Skill_Removed_Purge_Start:
		if _, ok := sp_skill_removed_at(h.idx); ok do sp_md_confirm_open("purge")
	case .Skill_Removed_Purge:
		if ad, ok := sp_skill_removed_at(h.idx); ok {
			id := strings.clone(ad.id, context.temp_allocator)
			_ = atlas_op_start(.Adoption_Purge, core.Adoption_Purge{id = id}, key = id, arg2 = sp_skill_removed_name(ad))
		}
	// the description and body
	case .Skill_Save:
		sp_skill_save(h.idx)
	case .Skill_Revert:
		sp_skill_revert()
	case .Skill_Discard:
		sp_md_confirm_close()
		sp_skill_revert()
		sp_skill_pick(sp_skill.pending)
	case .Skill_Desc_Box:
		sp_focus_field(&sp_skill.desc_field, clay.ID("sp_sk_desc_text"), clay.ID("sp_sk_desc_box"))
	case .Skill_Body_Box:
		sp_skill.body_editing = true
		sp_focus_field(&sp_skill.body_field, clay.ID("sp_sk_body_text"), clay.ID("sp_sk_body_box"))
	case .Skill_Body_Edit:
		sp_skill.body_editing = !sp_skill.body_editing
		if sp_skill.body_editing {
			// the caret at the body's start, nothing selected: typing never replaces the whole body, and
			// the detail stays at the body's top (not 400 lines down at its end)
			sp_skill.body_field.cursor, sp_skill.body_field.anchor = 0, 0
			sp_focus_field(&sp_skill.body_field, clay.ID("sp_sk_body_text"), clay.ID("sp_sk_body_box"))
		} else do sp_clear_active_field()
	// native skills
	case .Skill_Native_Open:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Open, idx = h.idx})
	case .Skill_Native_Adopt_Start:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Start, idx = h.idx})
	case .Skill_Adopt_Confirm:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Confirm})
	case .Skill_Adopt_Cancel:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Cancel})
	case .Skill_Adopt_Archive_Toggle:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Toggle_Archive})
	case .Skill_Adopt_Rename:
		atlas_page_click(Hit_Atlas{what = .Native_Skill_Adopt_Rename})
	case .Skill_Adopt_All_Start:
		atlas_page_click(Hit_Atlas{what = .Skills_Adopt_All_Start})
		sp_md_selected() // a narrow window: its confirmation shows
	case .Skill_Adopt_All_Confirm:
		atlas_page_click(Hit_Atlas{what = .Skills_Adopt_All_Confirm})
	case .Skill_Adopt_All_Cancel:
		atlas_page_click(Hit_Atlas{what = .Skills_Adopt_All_Cancel})
	case .Skill_Adopt_All_Archive_Toggle:
		atlas_page_click(Hit_Atlas{what = .Skills_Adopt_All_Toggle_Archive})
	case .Skill_Trust_All:
		atlas_page_click(Hit_Atlas{what = .Skills_Trust_All})
	case:
		return false
	}
	return true
}

// The Settings › Skills group of Atlas_Op_Kind (ui_atlas_ops.odin's atlas_op_spec delegates here):
// key is the skill's name or the backup's id, arg2 the name shown.
sp_skill_op_spec :: proc(kind: Atlas_Op_Kind) -> Atlas_Op_Spec {
	#partial switch kind {
	case .Skill_Purge:
		return {fail_msg = "Could not delete the skill permanently", invalidates = {.Skills}, refresh_on_err = true, on_done = sp_skill_op_done}
	case .Skill_Removed_Restore:
		return {fail_msg = "Could not restore the skill", invalidates = {.Skills, .Adoptions}, refresh_on_err = true, on_done = sp_skill_op_done}
	case .Adoption_Purge:
		return {fail_msg = "Could not delete the backup permanently", invalidates = {.Adoptions}, refresh_on_err = true, on_done = sp_skill_op_done}
	}
	return {}
}

@(private = "file")
sp_skill_op_done :: proc(kind: Atlas_Op_Kind, _: core.Result, _, _, name: string, _: u64, _: bool) -> bool {
	sp_md_confirm_close()
	#partial switch kind {
	case .Skill_Purge, .Adoption_Purge: toast_show(fmt.tprintf("Deleted %s permanently", name))
	case .Skill_Removed_Restore:        toast_show(fmt.tprintf("Restored %s", name))
	}
	return true
}

// The Deckhand skill at idx (false: none).
sp_skill_at :: proc(idx: int) -> (core.Atlas_Wire_Deckhand_Skill, bool) {
	if idx < 0 || idx >= len(atlas_page.skills) do return {}, false
	return atlas_page.skills[idx], true
}

// The removed skill's backup at idx, while nothing runs on it (false: none, or busy).
sp_skill_removed_at :: proc(idx: int) -> (core.Atlas_Wire_Adoption, bool) {
	if idx < 0 || idx >= len(atlas_page.adoptions) do return {}, false
	ad := atlas_page.adoptions[idx]
	if !sp_skill_is_removed(ad) || sp_skill_removed_busy(ad.id) do return {}, false
	return ad, true
}

sp_skill_removed_busy :: proc(id: string) -> bool {
	return atlas_op_in_flight(.Skill_Removed_Restore, id) || atlas_op_in_flight(.Adoption_Purge, id)
}

// Something runs on the skill (a Settings write too): its buttons wait.
sp_skill_busy :: proc(name: string) -> bool {
	return atlas_skill_mutating(name) || atlas_op_in_flight(.Skill_Purge, name) || sp_skill.write_op.active
}
