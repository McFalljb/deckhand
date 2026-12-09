package main

// Settings › Skills on the master-detail layout (ui_settings_skills*.odin). Measured with 120
// Deckhand skills (one with a 400-line body) and 20 native ones at 2560×1410, 1440×900, 1000×700
// and 800×600, the sidebar open and closed, at scale 1 and 2: the page body does not scroll, no
// pane is taller than the window, the selected skill's Save and Delete… and the open confirmation
// are in view. Then what each button sends the core (a real one, in-process, under a temp HOME):
// Delete… archives with the skill's version, a locked skill can't be deleted, Archived lists
// archived skills and removed-skill backups (Deckhand and native), Restore and Delete
// permanently, Raw shows the whole file, both project pickers are sp_project_options', Esc
// cancels a confirmation. The user's real files are never read.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
SK_N :: 120

@(private = "file")
sk_setup :: proc() -> (base, notes, proj: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	atlas_page_cleanup()
	settings_page_async_clear(abandon = false)
	sp_edit_end()
	sp_clear_active_field()
	sp_md_confirm_close()
	sp_skill.new_open = false
	sp_skill.filter = .All
	sp_skill.view_mode = .Form
	sp_skill.sel_is_native = false
	sp_sections_set_str(&sp_skill.sel_key, "")
	sp_sections_set_str(&sp_skill.edit_name, "") // no draft left from another test
	sp_skill.body_editing = false
	tf_set(&sp_skill.search_field, "")
	toast_clear()
	if picker_open() do picker_close(cancelled = true)

	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = false}}
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	spage.on, spage.sel, spage.section = false, -1, .Appearance
	tf_set(&spage.search, "")
	state.settings.reduce_motion = true

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	os.make_directory_all(tmp)
	base = fmt.aprintf("%s/dh-spsk-%d", core.fs_real(strings.trim_right(tmp, "/")), time.now()._nsec) // real: /tmp is a symlink on macOS
	home := fmt.tprintf("%s/home", base)
	notes = fmt.aprintf("%s/notes", base)
	proj = fmt.aprintf("%s/code/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(fmt.tprintf("%s/skills", notes))
	os.make_directory_all(fmt.tprintf("%s/memory", notes))
	os.make_directory_all(fmt.tprintf("%s/.git", proj))
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
	os.unset_env("PI_KIT_NOTES_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	os.unset_env("CODEX_HOME")
	os.unset_env("COPILOT_HOME")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	state.settings.home_dir = strings.clone(notes)
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	core.harness_checklist_forget()
	append(&state.projects, core.Project{id = 1, group = .Projects, cwd = strings.clone(proj), label = strings.clone("proj")})
	state.selected_project = 1
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(proj), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
	sp_rows.built = false
	return
}

@(private = "file")
sk_teardown :: proc(base: string) {
	sp_md_confirm_close()
	if picker_open() do picker_close(cancelled = true)
	spage.on = false
	sp_clear_active_field()
	atlas_page_cleanup()
	toast_clear()
	os.remove_all(base)
}

@(private = "file")
sk_box :: proc(name: string, idx := -1) -> (clay.BoundingBox, bool) {
	d := clay.GetElementData(idx >= 0 ? clay.ID(name, u32(idx)) : clay.ID(name))
	return d.boundingBox, d.found && d.boundingBox.height > 0
}

@(private = "file")
sk_within :: proc(b, v: clay.BoundingBox) -> bool {
	e :: 0.5
	return b.x >= v.x - e && b.y >= v.y - e && b.x + b.width <= v.x + v.width + e && b.y + b.height <= v.y + v.height + e
}

@(private = "file")
sk_lay :: proc(w, h: f32) {
	for _ in 0 ..< 4 do _ = ui_layout(w, h)
}

// Every text the last layout drew, one per line.
@(private = "file")
sk_texts :: proc(w, h: f32) -> string {
	cmds := ui_layout(w, h)
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< int(cmds.length) {
		c := clay.RenderCommandArray_Get(&cmds, i32(i))
		if c.commandType != .Text do continue
		strings.write_string(&b, string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// 120 Deckhand skills (6 archived, 6 draft, 8 stale, the rest active; the last one's SKILL.md
// 400 lines long) and 20 native ones, as the inventory would list them; nothing asks the core.
@(private = "file")
sk_fixture :: proc(base: string) {
	sa := atlas_res_reset_arena(.Skills)
	skills := make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, SK_N, sa)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "---\nname: skill-%03d\ndescription: The long one\nversion: 4\n---\n", SK_N - 1)
	for i in 0 ..< 400 do fmt.sbprintf(&b, "%d. Run `./scripts/step-%d.sh --check` and verify the output mentions step %d before continuing.\n", i + 1, i, i)
	long_dir := fmt.tprintf("%s/notes/skills/skill-%03d", base, SK_N - 1)
	os.make_directory_all(long_dir)
	long_path := fmt.tprintf("%s/SKILL.md", long_dir)
	_ = os.write_entire_file(long_path, transmute([]u8)strings.to_string(b))
	for i in 0 ..< SK_N {
		status := "active"
		switch {
		case i < 6:  status = "archived"
		case i < 12: status = "draft"
		case i < 20: status = "stale"
		}
		path := i == SK_N - 1 ? long_path : fmt.tprintf("%s/notes/skills/skill-%03d/SKILL.md", base, i)
		append(&skills, core.Atlas_Wire_Deckhand_Skill{
			name         = fmt.aprintf("skill-%03d", i, allocator = sa),
			description  = fmt.aprintf("Checks step %d of the release before anyone tags it, and says what failed", i, allocator = sa),
			status       = strings.clone(status, sa),
			created_by   = strings.clone(i % 3 == 0 ? "agent" : "user", sa),
			version      = 4,
			usage_count  = i,
			last_used_ts = i % 4 == 0 ? 0 : 1_700_000_000,
			locked       = i % 17 == 0 && i != SK_N - 1,
			path         = strings.clone(path, sa),
		})
	}
	atlas_page.skills = skills
	nats := make([dynamic]core.Atlas_Wire_Native_Skill, 0, 20, sa)
	for i in 0 ..< 20 {
		append(&nats, core.Atlas_Wire_Native_Skill{
			name        = fmt.aprintf("native-%02d", i, allocator = sa),
			description = strings.clone("A skill Claude Code loads by itself", sa),
			harness     = strings.clone("claude", sa),
			account     = strings.clone("default", sa),
			source_path = fmt.aprintf("%s/home/.claude/skills/native-%02d", base, i, allocator = sa),
			can_remove  = true,
			file_count  = 1,
		})
	}
	atlas_page.native_skills = nats
	atlas_page.res[.Skills].loaded = true
	atlas_page.res[.Adoptions].loaded = true
}

@(test)
settings_skills_layout_measured :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1)
	defer {
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		core.app_frames_called = frames0
		sp_rows.built = false
		sk_teardown(base)
	}
	sk_fixture(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	last := SK_N - 1
	sizes := [4][2]f32{{2560, 1410}, {1440, 900}, {1000, 700}, {800, 600}}
	for scale in ([]f32{1, 2}) {
		app.dpi = scale
		fonts_apply(theme_font_config(theme()), scale)
		for sz in sizes {
			for sidebar in ([]bool{true, false}) {
				state.layout.left_open = sidebar
				where_ := fmt.tprintf("%.0fx%.0f scale %.0f sidebar %v", sz[0], sz[1], scale, sidebar)
				w, h := sz[0] * scale, sz[1] * scale
				win := clay.BoundingBox{0, 0, w, h}
				sp_md_back()
				sp_md_confirm_close()
				sp_skill.view_mode = .Form
				sp_skill_select_deckhand_idx(6)
				sk_lay(w, h)
				body, ok := sk_box("spbody")
				if !testing.expectf(t, ok, "%s: spbody", where_) do continue
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("spbody")).found && sk_within(body, win), "%s: the page body %v does not scroll", where_, body)
				row, rok := sk_box("sp_md_row")
				testing.expectf(t, rok && sk_within(row, body), "%s: the panes %v inside the body %v", where_, row, body)
				lp, lok := sk_box("sp_md_listpane")
				testing.expectf(t, lok && lp.height <= h && sk_within(lp, body), "%s: the list pane %v fits the body %v", where_, lp, body)
				lsc := clay.GetScrollContainerData(sp_md_scroll_id(.List))
				testing.expectf(t, lsc.found && lsc.contentDimensions.height > lsc.scrollContainerDimensions.height, "%s: the rows scroll in their pane", where_)
				// the last Deckhand skill picked (the 400-line one): kept in view, its detail shown
				sp_skill_select_deckhand_idx(last)
				sp_md_selected()
				sk_lay(w, h)
				wide := row.width >= px(SP_MD_NARROW)
				if wide {
					r, rk := sk_box("sp_sk_drow", last)
					lv, _ := sk_box("sp_md_list", int(core.Setting_Section.Skills))
					testing.expectf(t, rk && sk_within(r, lv), "%s: the picked row %v kept in view in %v", where_, r, lv)
				} else {
					_, lok = sk_box("sp_md_listpane")
					bb, bok := sk_box("sp_md_back")
					testing.expectf(t, !lok && bok && sk_within(bb, body), "%s: narrow: the detail alone, ← Back in view", where_)
				}
				dp, dok := sk_box("sp_md_detailpane")
				if !testing.expectf(t, dok, "%s: the detail", where_) do continue
				testing.expectf(t, dp.height <= h && sk_within(dp, body), "%s: the detail pane %v fits the body %v", where_, dp, body)
				for id in ([]string{"sp_sk_save", "sp_sk_del"}) {
					b, bok := sk_box(id)
					testing.expectf(t, bok && sk_within(b, dp) && sk_within(b, win), "%s: %s %v in the pinned header, in view", where_, id, b)
				}
				// the body in the detail's own scroll, last, below GOVERNANCE and VERIFY & LINT
				dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				testing.expectf(t, dsc.found && dsc.contentDimensions.height > 400 * px(10), "%s: all 400 lines in the detail's scroll (%v)", where_, dsc.contentDimensions.height)
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("sp_sk_body")).found, "%s: the body has no scroll of its own", where_)
				box, xok := sk_box("sp_sk_body")
				pin, pok := sk_box("sp_sk_pin")
				lint, lok2 := sk_box("sp_sk_lint")
				testing.expectf(t, xok && pok && lok2 && pin.y < box.y && lint.y < box.y, "%s: GOVERNANCE (%v) and VERIFY & LINT (%v) above the body (%v)", where_, pin.y, lint.y, box.y)
				// scrolled to the end: the body ends the detail, its last line in view
				if dsc.found do dsc.scrollPosition.y = -1e7
				sk_lay(w, h)
				box, _ = sk_box("sp_sk_body")
				dv, _ := sk_box("sp_md_detail", int(core.Setting_Section.Skills))
				testing.expectf(t, box.y + box.height <= dv.y + dv.height + 0.5 && dv.y + dv.height - (box.y + box.height) < px(SP_3), "%s: at the detail's end, the body %v ends it (%v)", where_, box, dv)
				testing.expectf(t, strings.contains(sk_texts(w, h), "400. Run `./scripts/step-399.sh"), "%s: the body's last line in view at the detail's end", where_)
				// scrolled down, then Delete…: the confirmation in the pinned header, in view
				sp_md_confirm_open("delete")
				sk_lay(w, h)
				for id in ([]string{"sp_md_confirm", "sp_md_confirm_ok", "sp_md_confirm_no", "sp_sk_del"}) {
					b, bok := sk_box(id)
					testing.expectf(t, bok && sk_within(b, body) && sk_within(b, win), "%s: %s %v in view with the confirmation open", where_, id, b)
				}
				body, _ = sk_box("spbody")
				testing.expectf(t, sk_within(body, win), "%s: still no page scroll", where_)
				for p in audit(ui_layout(w, h), where_, w, h = h) do testing.expectf(t, false, "%s", p)
			}
		}
	}
}

// Raw shows the whole SKILL.md, in the detail's scroll: no cut at 40 lines or 3,500 bytes.
@(test)
settings_skills_raw_not_truncated :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	sp_skill_select_deckhand_idx(SK_N - 1)
	sp_skill.view_mode = .Raw
	sk_lay(1440, 900)
	dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
	testing.expectf(t, dsc.found && dsc.contentDimensions.height > 400 * px(10), "all 400 lines in the detail's scroll (%v)", dsc.contentDimensions.height)
	testing.expect(t, !clay.GetScrollContainerData(clay.ID("sp_sk_raw")).found, "Raw has no scroll of its own")
	if dsc.found do dsc.scrollPosition.y = -dsc.contentDimensions.height
	sk_lay(1440, 900)
	testing.expect(t, strings.contains(sk_texts(1440, 900), "400. Run `./scripts/step-399.sh"), "the last line shows at the detail's end")
}

// Both project pickers (a new skill's, a skill's own) are the one project picker: one entry per
// repo (its worktrees folded in), missing folders left out, "All projects" when none is picked.
@(test)
settings_skills_project_pickers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, proj := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	// a worktree of proj (folds into it) and a project whose folder is gone
	wt := fmt.tprintf("%s/code/proj-wt", base)
	os.make_directory_all(wt)
	_ = os.write_entire_file(fmt.tprintf("%s/.git", wt), transmute([]u8)fmt.tprintf("gitdir: %s/.git/worktrees/proj-wt\n", proj))
	os.make_directory_all(fmt.tprintf("%s/.git/worktrees/proj-wt", proj))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/proj-wt/commondir", proj), transmute([]u8)string("../..\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.git/worktrees/proj-wt/gitdir", proj), transmute([]u8)fmt.tprintf("%s/.git\n", wt))
	append(&state.projects, core.Project{id = 2, group = .Projects, cwd = strings.clone(wt), label = strings.clone("proj-wt")})
	append(&state.projects, core.Project{id = 3, group = .Projects, cwd = fmt.aprintf("%s/code/gone", base), label = strings.clone("gone"), missing = true})
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_lay(1440, 900)

	same :: proc(t: ^testing.T, what: string, want: []Picker_Option) {
		testing.expectf(t, picker_open(), "%s: open", what)
		testing.expectf(t, len(picker.options) == len(want), "%s: %d options, sp_project_options has %d", what, len(picker.options), len(want))
		for o, i in picker.options {
			if i >= len(want) do break
			testing.expectf(t, o.id == want[i].id && o.label == want[i].label && o.checked == want[i].checked, "%s: option %d %q, want %q", what, i, o.label, want[i].label)
		}
		testing.expect_value(t, picker.empty_all_label, "All projects")
	}

	settings_ex_click({kind = .Skill_New_Toggle})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_New_Projects_Pick})
	same(t, "a new skill's", sp_project_options(nil))
	picker_close(cancelled = true)
	settings_ex_click({kind = .Skill_New_Cancel})

	idx := 30
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = idx})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Projects_Pick, idx = idx})
	same(t, "a skill's", sp_project_options(nil))
	for o in picker.options do testing.expectf(t, o.label != "gone" && o.label != "proj-wt", "%q listed", o.label)
	picker_close(cancelled = true)
}

// ---- what the buttons send (a real core, in-process) ----

@(private = "file")
sk_add :: proc(t: ^testing.T, name: string, body := "1. Run `make check`.\n2. Read what failed.") {
	r := core.run_command(core.Skill_Write{op = "add", name = name, description = fmt.tprintf("What %s does", name), body = body}, {kind = .UI})
	testing.expectf(t, r.ok, "add %s: %s", name, r.error)
}

@(private = "file")
sk_idx :: proc(name: string) -> int {
	for sk, i in atlas_page.skills do if sk.name == name do return i
	return -1
}

@(private = "file")
sk_reload :: proc() {
	atlas_res_refresh(.Skills, force = true)
	atlas_res_refresh(.Adoptions, force = true)
	core.inbox_drain()
}

// Delete… asks in the header; its Delete sends skill_write archive with the version the list
// showed: a skill changed since then is refused (one toast, the core's words) and stays; the
// shown version archives it, and it moves to Archived. A locked skill's Delete… is off, with
// "Unlock to delete", and does nothing.
@(test)
settings_skills_delete_archives :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_add(t, "alpha")
	sk_add(t, "beta")
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_reload()
	i := sk_idx("alpha")
	if !testing.expect(t, i >= 0, "alpha listed") do return
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = i})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Delete_Start, idx = i})
	testing.expect(t, sp_md_confirm_shown("delete"), "Delete… asks first")
	texts := sk_texts(1440, 900)
	testing.expect(t, strings.contains(texts, "Delete alpha? It moves to Archived; you can restore it."), "the confirmation says where it goes")
	cb, cok := sk_box("sp_md_confirm")
	hb, hok := sk_box("sp_md_head")
	testing.expectf(t, cok && hok && sk_within(cb, hb), "the confirmation %v in the pinned header %v", cb, hb)

	// changed since the list was read: the core refuses the old version
	v := atlas_page.skills[i].version
	r := core.run_command(core.Skill_Write{op = "update", name = "alpha", expected_version = v, description = "Changed elsewhere"}, {kind = .UI})
	testing.expectf(t, r.ok, "update: %s", r.error)
	toast_clear()
	settings_ex_click({kind = .Skill_Archive, idx = i})
	core.inbox_drain()
	testing.expect(t, toast.err && strings.contains(toast.text, "version"), "the core's refusal, once")
	sk_reload()
	i = sk_idx("alpha")
	testing.expect_value(t, atlas_page.skills[i].status, "active")

	// the version shown now: archived
	toast_clear()
	settings_ex_click({kind = .Skill_Delete_Start, idx = i})
	settings_ex_click({kind = .Skill_Archive, idx = i})
	core.inbox_drain()
	sk_reload()
	i = sk_idx("alpha")
	testing.expect_value(t, atlas_page.skills[i].status, "archived")
	testing.expect_value(t, atlas_page.skills[i].version, v + 2)
	testing.expect(t, !toast.err, "no error")
	testing.expect_value(t, toast.text, "Deleted alpha. It's in Archived.") // as Subagents says it
	testing.expect(t, !sp_md_confirm_any(), "the confirmation closed")
	sk_lay(1440, 900)
	rows := sp_skill_rows()
	for row in rows do testing.expect(t, !(row.kind == .Deckhand && row.idx == i), "not in All any more")
	sp_skill.filter = .Archived
	found := false
	for row in sp_skill_rows() do if row.kind == .Deckhand && row.idx == i do found = true
	testing.expect(t, found, "in Archived")
	sp_skill.filter = .All

	// locked: Delete… is off, and its click does nothing
	b := sk_idx("beta")
	r = core.run_command(core.Skill_Write{op = "update", name = "beta", expected_version = atlas_page.skills[b].version, locked = true}, {kind = .UI})
	testing.expectf(t, r.ok, "lock: %s", r.error)
	sk_reload()
	b = sk_idx("beta")
	act := sp_skill_delete_action(atlas_page.skills[b], b)
	testing.expect(t, act.disabled, "Delete… off")
	testing.expect_value(t, act.tip, "Unlock to delete")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = b})
	settings_ex_click({kind = .Skill_Delete_Start, idx = b})
	testing.expect(t, !sp_md_confirm_any(), "no confirmation for a locked skill")
	settings_ex_click({kind = .Skill_Archive, idx = b})
	core.inbox_drain()
	sk_reload()
	testing.expect_value(t, atlas_page.skills[sk_idx("beta")].status, "active")
}

// Archived lists archived skills, then the backups of removed ones, Deckhand and native, with the
// date removed. Restore and Delete permanently send unarchive, skill_purge, adoption_restore and
// adoption_purge; a restore whose folder is taken shows the core's error once, and nothing is
// overwritten. A native skill's Delete… is skill_remove kind=native (its backup lands in Archived).
@(test)
settings_skills_archived_restore_purge :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, notes, _ := sk_setup()
	defer sk_teardown(base)
	home := fmt.tprintf("%s/home", base)
	for n in ([]string{"old", "gone", "dup"}) do sk_add(t, n)
	nat := fmt.tprintf("%s/.claude/skills/nat-x", home)
	os.make_directory_all(nat)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", nat), transmute([]u8)string("---\nname: nat-x\ndescription: A native one\n---\nDo the native thing.\n"))
	// and a native skill that is a link to a folder elsewhere
	ext := fmt.tprintf("%s/ext/nat-link", base)
	os.make_directory_all(ext)
	_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", ext), transmute([]u8)string("---\nname: nat-link\ndescription: A linked one\n---\nDo the linked thing.\n"))
	link := fmt.tprintf("%s/.claude/skills/nat-link", home)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(ext, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator)) == .OK, "the link")
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_reload()
	// archived through the core; gone and dup removed through it (Deckhand backups)
	o := sk_idx("old")
	r := core.run_command(core.Skill_Write{op = "archive", name = "old", expected_version = atlas_page.skills[o].version}, {kind = .UI})
	testing.expectf(t, r.ok, "archive: %s", r.error)
	for n in ([]string{"gone", "dup"}) {
		r = core.run_command(core.Skill_Remove{kind = "deckhand", name = n}, {kind = .UI})
		testing.expectf(t, r.ok, "remove %s: %s", n, r.error)
	}
	sk_reload()
	// the native one: Delete… in Settings
	ni := -1
	for ns, i in atlas_page.native_skills do if ns.name == "nat-x" do ni = i
	if !testing.expect(t, ni >= 0, "the native skill listed") do return
	settings_ex_click({kind = .Skill_Select_Native, idx = ni})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Native_Remove_Start, idx = ni})
	testing.expect(t, sp_md_confirm_shown("delete"), "asks first")
	testing.expect(t, strings.contains(sk_texts(1440, 900), "Delete nat-x? It moves to Archived; you can restore it."), "native copy")
	settings_ex_click({kind = .Skill_Native_Delete, idx = ni})
	core.inbox_drain()
	sk_reload()
	testing.expect(t, !os.exists(nat), "the native folder moved to a backup")
	// the link: only the link goes (its backup is listed in Archived too)
	li := -1
	for ns, i in atlas_page.native_skills do if ns.name == "nat-link" do li = i
	if !testing.expect(t, li >= 0 && atlas_page.native_skills[li].is_symlink, "the linked skill listed, as a link") do return
	settings_ex_click({kind = .Skill_Select_Native, idx = li})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Native_Remove_Start, idx = li})
	testing.expect(t, strings.contains(sk_texts(1440, 900), "Delete the link nat-link? Only the link goes, not the folder it points to."), "link copy")
	toast_clear()
	settings_ex_click({kind = .Skill_Native_Delete, idx = li})
	core.inbox_drain()
	sk_reload()
	testing.expect_value(t, toast.text, "Removed the link nat-link. Restore it from Settings › Skills › Archived.")
	testing.expect(t, os.exists(fmt.tprintf("%s/SKILL.md", ext)), "the folder it pointed to stays")

	sp_skill.filter = .Archived
	rows := sp_skill_rows()
	kinds: [Sp_Skill_Row_Kind]int
	removed_kinds := make(map[string]int, 4, context.temp_allocator)
	for row in rows {
		kinds[row.kind] += 1
		if row.kind == .Removed do removed_kinds[atlas_page.adoptions[row.idx].kind] += 1
	}
	testing.expect_value(t, kinds[.Deckhand], 1)
	testing.expect_value(t, kinds[.Removed], 4)
	testing.expect_value(t, kinds[.Native], 0)
	testing.expect_value(t, removed_kinds["skill_removed"], 2)
	testing.expect_value(t, removed_kinds["native_skill_removed"], 2)
	sk_lay(1440, 900)
	texts := sk_texts(1440, 900)
	for want in ([]string{"ARCHIVED", "REMOVED", "Deckhand", "Native", "Removed "}) do testing.expectf(t, strings.contains(texts, want), "the list shows %q", want)

	removed :: proc(name: string) -> int {
		for ad, i in atlas_page.adoptions do if sp_skill_is_removed(ad) && sp_skill_removed_name(ad) == name do return i
		return -1
	}
	// an archived skill: Restore, then (archived again) Delete permanently
	o = sk_idx("old")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = o})
	settings_ex_click({kind = .Skill_Unarchive, idx = o})
	core.inbox_drain()
	sk_reload()
	testing.expect_value(t, atlas_page.skills[sk_idx("old")].status, "active")
	o = sk_idx("old")
	r = core.run_command(core.Skill_Write{op = "archive", name = "old", expected_version = atlas_page.skills[o].version}, {kind = .UI})
	sk_reload()
	o = sk_idx("old")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = o})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Purge_Start, idx = o})
	testing.expect(t, sp_md_confirm_shown("purge"), "Delete permanently… asks first")
	testing.expect(t, strings.contains(sk_texts(1440, 900), "Permanently delete old? This can't be undone."), "purge copy")
	settings_ex_click({kind = .Skill_Purge, idx = o})
	core.inbox_drain()
	sk_reload()
	testing.expect_value(t, sk_idx("old"), -1)
	testing.expect(t, !os.exists(fmt.tprintf("%s/skills/old", notes)), "its folder deleted")
	testing.expect(t, !sp_md_confirm_any(), "the confirmation closed")

	// a removed Deckhand skill: Restore brings it back
	g := removed("gone")
	if !testing.expect(t, g >= 0, "gone's backup") do return
	settings_ex_click({kind = .Skill_Select_Removed, idx = g})
	settings_ex_click({kind = .Skill_Removed_Restore, idx = g})
	core.inbox_drain()
	sk_reload()
	testing.expect(t, sk_idx("gone") >= 0, "gone is back")
	testing.expect_value(t, removed("gone"), -1)

	// its folder taken again: Restore is refused with the core's error, once; nothing overwritten
	sk_add(t, "dup", "A new body")
	sk_reload()
	d := removed("dup")
	if !testing.expect(t, d >= 0, "dup's backup") do return
	toast_clear()
	settings_ex_click({kind = .Skill_Removed_Restore, idx = d})
	core.inbox_drain()
	testing.expect(t, toast.err && toast.text != "", "one error toast")
	raw, _ := os.read_entire_file(fmt.tprintf("%s/skills/dup/SKILL.md", notes), context.temp_allocator)
	testing.expect(t, strings.contains(string(raw), "A new body"), "the new dup kept")
	sk_reload()
	testing.expect(t, removed("dup") >= 0, "the backup stays")

	// a removed native skill: Delete permanently deletes its backup
	toast_clear()
	n := removed("nat-x")
	if !testing.expect(t, n >= 0, "the native backup") do return
	bak := atlas_page.adoptions[n].id
	settings_ex_click({kind = .Skill_Select_Removed, idx = n})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Removed_Purge_Start, idx = n})
	testing.expect(t, sp_md_confirm_shown("purge"), "asks first")
	testing.expect(t, strings.contains(sk_texts(1440, 900), "Permanently delete nat-x? This can't be undone."), "backup purge copy")
	settings_ex_click({kind = .Skill_Removed_Purge, idx = n})
	core.inbox_drain()
	sk_reload()
	testing.expect(t, !toast.err, "no error")
	for ad in atlas_page.adoptions do testing.expect(t, ad.id != bak, "the backup is gone")
	testing.expect(t, !os.exists(fmt.tprintf("%s/adoption-backups/%s", core.home_root, bak)), "its folder deleted")
}

// Esc closes an open confirmation first (Settings stays, the skill stays selected); edits to the
// description and body are kept until Save sends skill_write update with the loaded version;
// picking another skill with unsaved edits asks first.
@(test)
settings_skills_esc_and_edit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_add(t, "alpha")
	sk_add(t, "beta")
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_reload()
	i := sk_idx("alpha")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = i})
	sk_lay(1440, 900)
	settings_ex_click({kind = .Skill_Delete_Start, idx = i})
	sk_lay(1440, 900)
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, settings_page_key(&esc), "Esc taken")
	testing.expect(t, !sp_md_confirm_any(), "the confirmation closed")
	testing.expect(t, settings_page_shown(), "Settings stays")
	testing.expect_value(t, sp_skill.sel_key, "alpha")
	testing.expect_value(t, atlas_page.skills[sk_idx("alpha")].status, "active")

	// edits: Save is off until something changes
	sk_lay(1440, 900)
	testing.expect(t, !sp_skill_dirty(), "nothing edited")
	tf_set(&sp_skill.desc_field, "Checks the release, edited")
	tf_set(&sp_skill.body_field, "1. Run `make release-check`.")
	testing.expect(t, sp_skill_dirty(), "edited")
	testing.expect(t, strings.contains(sk_texts(1440, 900), "●\nalpha\n"), "a dot on its row")
	// another skill: asks first; Cancel keeps the edits
	b := sk_idx("beta")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = b})
	testing.expect(t, sp_md_confirm_shown("discard"), "unsaved edits ask first")
	testing.expect_value(t, sp_skill.sel_key, "alpha")
	settings_page_key(&esc)
	testing.expect(t, sp_skill_dirty(), "kept")
	v := atlas_page.skills[i].version
	settings_ex_click({kind = .Skill_Save, idx = i})
	core.inbox_drain()
	sk_reload()
	sk_lay(1440, 900)
	sk := atlas_page.skills[sk_idx("alpha")]
	testing.expect_value(t, sk.description, "Checks the release, edited")
	testing.expect_value(t, sk.version, v + 1)
	raw, _ := os.read_entire_file(sk.path, context.temp_allocator)
	testing.expect(t, strings.contains(string(raw), "make release-check"), "the body saved")
	testing.expect(t, !sp_skill_dirty(), "saved: nothing left to save")

	// ↓ picks the next row, ↑ the one before; ⌘F gives the list's filter the keyboard
	down, up := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}, sapp.Event{type = .KEY_DOWN, key_code = .UP}
	settings_page_key(&down)
	testing.expect_value(t, sp_skill.sel_key, "beta")
	settings_page_key(&up)
	testing.expect_value(t, sp_skill.sel_key, "alpha")
	state.focus_widget = "settings_page"
	cmd_f := sapp.Event{type = .KEY_DOWN, key_code = .F, modifiers = sapp.MODIFIER_SUPER}
	testing.expect(t, widget_event(&cmd_f), "⌘F taken")
	testing.expect(t, spage.active_field == &sp_skill.search_field, "⌘F: the skills filter")
	// typing there hides alpha: beta is selected, and the filter keeps the keyboard
	tf_set(&sp_skill.search_field, "beta")
	sk_lay(1440, 900)
	testing.expect_value(t, sp_skill.sel_key, "beta")
	testing.expect(t, spage.active_field == &sp_skill.search_field, "still typing in the filter")
	tf_set(&sp_skill.search_field, "")
	sp_clear_active_field()
	state.focus_widget = ""
}

// The body's in-place editor grows with its text, in the detail's scroll (no scroller of its own):
// the 400-line body's caret stays in the detail's view and the window at its end, after Enter, ↑
// and a paste, and back at its start, at 1440×900 and 800×480.
@(test)
settings_skills_body_editor_keeps_caret :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	caret_in_view :: proc(t: ^testing.T, what: string, win: clay.BoundingBox) {
		sk_lay(win.width, win.height)
		cmds := ui_layout(win.width, win.height)
		box, bok := sk_box("sp_sk_body_box")
		testing.expectf(t, bok && box.height > 400 * px(10), "%s: the field %v as tall as its text", what, box)
		testing.expectf(t, !clay.GetScrollContainerData(clay.ID("sp_sk_body_box")).found, "%s: the field has no scroll of its own", what)
		dv, _ := sk_box("sp_md_detail", int(core.Setting_Section.Skills))
		r, ok := sp_skill_body_caret_rect(cmds)
		c := clay.BoundingBox{r[0], r[1], r[2], r[3]}
		testing.expectf(t, ok && sk_within(c, box) && sk_within(c, dv) && sk_within(c, win), "%s: the caret %v in the field %v, the detail %v and the window", what, c, box, dv)
	}
	for sz in ([][2]f32{{1440, 900}, {800, 480}}) {
		win := clay.BoundingBox{0, 0, sz[0], sz[1]}
		where_ := fmt.tprintf("%.0fx%.0f", sz[0], sz[1])
		sp_skill.body_editing = false
		sk_lay(sz[0], sz[1])
		settings_ex_click({kind = .Skill_Select_Deckhand, idx = SK_N - 1})
		sp_md_selected()
		sk_lay(sz[0], sz[1])
		settings_ex_click({kind = .Skill_Body_Edit})
		core.inbox_drain()
		state.focus_widget = "settings_page"
		testing.expectf(t, spage.active_field == &sp_skill.body_field, "%s: Edit body: the body field has the keyboard", where_)
		f := &sp_skill.body_field
		testing.expectf(t, strings.count(tf_text(f), "\n") >= 399, "%s: the whole body loaded", where_)
		tf_end(f, false)
		f.anchor = f.cursor
		caret_in_view(t, fmt.tprintf("%s: at the end", where_), win)
		enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
		for _ in 0 ..< 3 do testing.expect(t, settings_page_key(&enter), "Enter taken")
		caret_in_view(t, fmt.tprintf("%s: after Enter", where_), win)
		up := sapp.Event{type = .KEY_DOWN, key_code = .UP}
		for _ in 0 ..< 40 do settings_page_key(&up)
		caret_in_view(t, fmt.tprintf("%s: after ↑", where_), win)
		f.cursor, f.anchor = 0, 0
		caret_in_view(t, fmt.tprintf("%s: at the start", where_), win)
		b := strings.builder_make(context.temp_allocator)
		for i in 0 ..< 120 do fmt.sbprintf(&b, "Pasted line %d\n", i)
		tf_insert(f, strings.to_string(b))
		caret_in_view(t, fmt.tprintf("%s: after a paste", where_), win)
		// the edits dropped: the next size starts from the skill as saved
		settings_ex_click({kind = .Skill_Revert, idx = SK_N - 1})
		sp_clear_active_field()
		state.focus_widget = ""
	}
}

// While the body's editor has the keyboard, a press on the pinned header (Save, Delete…, and
// ← Back in a narrow window) is the header's: the field, as tall as its text, reaches past the
// detail's top under the header, but a press there is not on the field where it shows. Sent as
// real mouse-downs through widget_event, and ← Back through the whole event path. Edit body puts
// the caret at the body's start with nothing selected.
@(test)
settings_skills_header_clicks_while_body_edits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	centre :: proc(b: clay.BoundingBox) -> [2]f32 {return {b.x + b.width / 2, b.y + b.height / 2}}
	press :: proc(p: [2]f32) -> sapp.Event {return {type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = p.x, mouse_y = p.y}}
	for sz in ([][2]f32{{1440, 900}, {800, 480}}) {
		w, h := sz[0], sz[1]
		where_ := fmt.tprintf("%.0fx%.0f", w, h)
		sp_skill.body_editing = false
		sk_lay(w, h)
		settings_ex_click({kind = .Skill_Select_Deckhand, idx = SK_N - 1})
		sp_md_selected()
		sk_lay(w, h)
		settings_ex_click({kind = .Skill_Body_Edit})
		core.inbox_drain()
		state.focus_widget = "settings_page"
		sk_lay(w, h)
		f := &sp_skill.body_field
		testing.expectf(t, spage.active_field == f, "%s: Edit body: the body field has the keyboard", where_)
		testing.expectf(t, f.cursor == 0 && f.anchor == 0, "%s: Edit body: the caret at the start, nothing selected (%d, %d)", where_, f.cursor, f.anchor)

		// typing at the end: the detail follows the caret there, and the field reaches over the header
		tf_end(f, false)
		f.anchor = f.cursor
		tf_insert(f, "\nEdited at the end.")
		sk_lay(w, h)
		dv, _ := sk_box("sp_md_detail", int(core.Setting_Section.Skills))
		box, bok := sk_box("sp_sk_body_box")
		testing.expectf(t, bok && box.y < dv.y, "%s: the field %v reaches past the detail's top %v", where_, box, dv)
		names := [3]string{"sp_sk_save", "sp_sk_del", "sp_md_back"}
		for name in names {
			b, ok := sk_box(name)
			if name == "sp_md_back" && w > 1000 do continue // only a narrow window has ← Back
			if !testing.expectf(t, ok, "%s: %s drawn", where_, name) do continue
			p := centre(b)
			testing.expectf(t, inside(clay.ID("sp_sk_body_box"), p.x, p.y), "%s: %s under the field's box (the case)", where_, name)
			ev := press(p)
			testing.expectf(t, !widget_event(&ev), "%s: a press on %s is the header's, not the field's", where_, name)
			testing.expectf(t, spage.active_field == f, "%s: the field keeps the keyboard after the press on %s", where_, name)
		}
		// a press on the field where it shows is the field's
		in_field := [2]f32{box.x + box.width / 2, dv.y + dv.height / 2}
		ev := press(in_field)
		testing.expectf(t, widget_event(&ev), "%s: a press inside the shown field is the field's", where_)

		// narrow: ← Back through the whole event path goes back to the list
		if b, ok := sk_box("sp_md_back"); ok && w <= 1000 {
			p := centre(b)
			_ = ui_layout(w, h)
			down := press(p)
			event(&down)
			core.inbox_drain()
			up := sapp.Event{type = .MOUSE_UP, mouse_button = .LEFT, mouse_x = p.x, mouse_y = p.y}
			event(&up)
			core.inbox_drain()
			sk_lay(w, h)
			_, list_shown := sk_box("sp_md_list", int(core.Setting_Section.Skills))
			_, detail_shown := sk_box("sp_md_detail", int(core.Setting_Section.Skills))
			testing.expectf(t, list_shown && !detail_shown, "%s: ← Back, clicked while the body edits, shows the list (list %v, detail %v)", where_, list_shown, detail_shown)
		}
		settings_ex_click({kind = .Skill_Revert, idx = SK_N - 1})
		sp_clear_active_field()
		state.focus_widget = ""
	}
}

// The detail's SKILL.md (Raw, a native skill's) is read once, not at every layout; again after
// another skill is shown or the list reloads (a write), which shows the new text.
@(test)
settings_skills_file_read_once :: proc(t: ^testing.T) {
	when core.TEST_HOOKS { // the read counter
		context.allocator = runtime.heap_allocator()
		if !testing.expect(t, audit_ui(), "fonts") do return
		base, _, _ := sk_setup()
		defer sk_teardown(base)
		sk_add(t, "alpha", "1. The first body.")
		sk_add(t, "beta")
		nat := fmt.tprintf("%s/home/.claude/skills/nat-r", base)
		os.make_directory_all(nat)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", nat), transmute([]u8)string("---\nname: nat-r\ndescription: A native one\n---\nDo the native thing.\n"))
		settings_page_open(.Skills)
		core.inbox_drain()
		sk_reload()
		a := sk_idx("alpha")
		settings_ex_click({kind = .Skill_Select_Deckhand, idx = a})
		settings_ex_click({kind = .Skill_View_Mode, idx = 1})
		sk_lay(1440, 900)
		n := sp_skill_file_reads
		sk_lay(1440, 900)
		sk_lay(1440, 900)
		testing.expect_value(t, sp_skill_file_reads - n, 0) // Raw: no read per layout
		testing.expect(t, strings.contains(sk_texts(1440, 900), "The first body."), "Raw shows the file")

		// a write, then the list reloads: read again, the new text shows
		r := core.run_command(core.Skill_Write{op = "update", name = "alpha", expected_version = atlas_page.skills[a].version, body = "1. The second body."}, {kind = .UI})
		testing.expectf(t, r.ok, "update: %s", r.error)
		sk_reload()
		sk_lay(1440, 900)
		texts := sk_texts(1440, 900)
		testing.expect(t, strings.contains(texts, "The second body.") && !strings.contains(texts, "The first body."), "Raw shows the new text")
		n = sp_skill_file_reads
		sk_lay(1440, 900)
		testing.expect_value(t, sp_skill_file_reads - n, 0)

		// a native skill: its SKILL.md read once too
		ni := -1
		for ns, i in atlas_page.native_skills do if ns.name == "nat-r" do ni = i
		if !testing.expect(t, ni >= 0, "the native skill listed") do return
		settings_ex_click({kind = .Skill_Select_Native, idx = ni})
		sk_lay(1440, 900)
		testing.expect(t, strings.contains(sk_texts(1440, 900), "Do the native thing."), "its SKILL.md shows")
		n = sp_skill_file_reads
		sk_lay(1440, 900)
		sk_lay(1440, 900)
		testing.expect_value(t, sp_skill_file_reads - n, 0) // native: no read per layout
	}
}

// The detail's header keeps its badges inside it: a locked, Atlas learned skill (more badges than
// a narrow header holds) at 800×600 and 1000×700, the sidebar open and closed, trims the ones that
// don't fit (sp_md_header) instead of pushing them past the pane.
@(test)
settings_skills_header_badges_fit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	idx := 51 // locked (51 % 17), Atlas learned (51 % 3)
	if !testing.expect(t, atlas_page.skills[idx].locked && atlas_page.skills[idx].created_by == "agent", "the fixture's skill") do return
	settings_page_open(.Skills)
	core.inbox_drain()
	for sz in ([][2]f32{{800, 600}, {1000, 700}}) {
		for sidebar in ([]bool{true, false}) {
			state.layout.left_open = sidebar
			sk_lay(sz[0], sz[1])
			settings_ex_click({kind = .Skill_Select_Deckhand, idx = idx})
			sp_md_selected()
			sk_lay(sz[0], sz[1])
			cmds := ui_layout(sz[0], sz[1])
			head, ok := sk_box("sp_md_head")
			if !testing.expectf(t, ok, "%v: the header", sz) do continue
			row, rok := sk_box("sp_md_row") // a fixed width: the pane can't grow past it
			if !testing.expectf(t, rok, "%v: the row", sz) do continue
			right := row.x + row.width - px(SP_3) // the detail pane's padding
			testing.expectf(t, head.x + head.width <= right + 0.5, "%v sidebar %v: the header (%v) past the pane (%v)", sz, sidebar, head, right)
			for i in 0 ..< int(cmds.length) {
				c := clay.RenderCommandArray_Get(&cmds, i32(i))
				if c.commandType != .Text && c.commandType != .Rectangle do continue
				b := c.boundingBox
				cy := b.y + b.height / 2
				if cy < head.y || cy > head.y + head.height || b.x < head.x - 0.5 || b.x > head.x + head.width do continue
				what := c.commandType == .Text ? string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]) : "a box"
				testing.expectf(t, b.x + b.width <= right + 0.5, "%v sidebar %v: %q (%v) past the pane's right edge (%v)", sz, sidebar, what, b, right)
			}
		}
	}
}

// Unsaved edits ask "Discard your changes?" wherever another skill comes from, and the question
// shows: a narrow window's list click shows the detail; + New closes for it; a search result and
// + New → Create ask too (Create's skill is picked once listed). An edited skill archived meanwhile
// drops its draft (it can't be saved, and would keep asking).
@(test)
settings_skills_unsaved_edits_ask :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_add(t, "alpha")
	sk_add(t, "beta")
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_reload()
	W, H :: 800, 600 // narrow: one pane at a time
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	edit :: proc() {tf_set(&sp_skill.desc_field, "Checks the release, edited")}
	asked :: proc(t: ^testing.T, what: string, w, h: f32, loc := #caller_location) {
		testing.expect(t, sp_md_confirm_shown("discard"), what, loc = loc)
		testing.expect_value(t, sp_skill.sel_key, "alpha", loc = loc)
		testing.expect(t, strings.contains(sk_texts(w, h), "Discard your changes to alpha?"), what, loc = loc)
		_, shown := sk_box("sp_md_confirm")
		testing.expect(t, shown, what, loc = loc)
	}
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx("alpha")})
	sk_lay(W, H)
	edit()
	sk_lay(W, H)
	testing.expect(t, sp_skill_dirty(), "edited")

	// the list (narrow): a click on beta asks, in the detail, which shows
	sp_md_back()
	sk_lay(W, H)
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx("beta")})
	sk_lay(W, H)
	testing.expect(t, sp_md_showing_detail(), "narrow: the detail shows the question")
	asked(t, "narrow: asked", W, H)
	settings_page_key(&esc)

	// + New open: picking beta closes it, then asks
	settings_ex_click({kind = .Skill_New_Toggle})
	sk_lay(W, H)
	testing.expect(t, sp_skill.new_open, "New open")
	sp_md_back()
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx("beta")})
	testing.expect(t, !sp_skill.new_open, "New closed")
	sk_lay(W, H)
	asked(t, "New: asked", W, H)
	settings_page_key(&esc)

	// a Settings search result
	sp_clear_active_field()
	settings_ex_click({kind = .Search_Jump_Skill, idx = sk_idx("beta")})
	sk_lay(W, H)
	asked(t, "search: asked", W, H)
	settings_page_key(&esc)
	testing.expect(t, sp_skill_dirty(), "Cancel keeps the edits")

	// + New → Create: gamma is picked once listed, which asks too; Discard picks it
	settings_ex_click({kind = .Skill_New_Toggle})
	tf_set(&sp_skill.new_name_field, "gamma")
	tf_set(&sp_skill.new_desc_field, "What gamma does")
	settings_ex_click({kind = .Skill_New_Save})
	for _ in 0 ..< 20 {
		core.inbox_drain()
		sp_skill_tick()
		if !sp_skill.new_op.active do break
	}
	sk_reload()
	sk_lay(W, H)
	testing.expect(t, sk_idx("gamma") >= 0, "gamma created")
	asked(t, "Create: asked", W, H)
	settings_ex_click({kind = .Skill_Discard})
	sk_lay(W, H)
	testing.expect_value(t, sp_skill.sel_key, "gamma")
	testing.expect(t, !sp_skill_dirty(), "discarded")

	// edited, then archived meanwhile: the draft goes, nothing asks
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx("alpha")})
	sk_lay(W, H)
	edit()
	sk_lay(W, H)
	a := sk_idx("alpha")
	r := core.run_command(core.Skill_Write{op = "archive", name = "alpha", expected_version = atlas_page.skills[a].version}, {kind = .UI})
	testing.expectf(t, r.ok, "archive: %s", r.error)
	sk_reload()
	sk_lay(W, H)
	testing.expect(t, !sp_skill_dirty(), "archived: the draft dropped")
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = sk_idx("beta")})
	testing.expect(t, !sp_md_confirm_any(), "nothing asks")
	testing.expect_value(t, sp_skill.sel_key, "beta")
}

// One vertical scroller per pane: one wheel step over the body text, or over the description
// field (a horizontal clip inside the detail), moves the detail by exactly one step, down and back
// up, at 800×600 and 800×480 and after a Skills → Subagents → Skills switch (which reorders Clay's
// scroll containers). Positions only: nothing here depends on how long the temp path is.
@(test)
settings_md_wheel_one_scroller :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	W :: 800
	step := f32(3 * SCROLL_STEP * 10)
	detail_y :: proc() -> f32 {
		sc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
		return sc.found && sc.scrollPosition != nil ? sc.scrollPosition.y : 1
	}
	// one step down at `at`, then one back up: the detail moves by exactly `step` each time
	wheel :: proc(t: ^testing.T, what: string, at: [2]f32, h, step: f32) {
		y0 := detail_y()
		chrome_scroll(at, {0, -3})
		sk_lay(W, h)
		y1 := detail_y()
		testing.expectf(t, abs(y1 - (y0 - step)) < 0.5, "%s: one step down moves the detail %.1f (want %.1f)", what, y1 - y0, -step)
		chrome_scroll(at, {0, 3})
		sk_lay(W, h)
		y2 := detail_y()
		testing.expectf(t, abs(y2 - y1 - step) < 0.5, "%s: one step up moves the detail %.1f (want %.1f)", what, y2 - y1, step)
	}
	cases := []struct {
		h:      f32,
		switch_: bool,
	}{{600, false}, {480, false}, {600, true}, {480, true}}
	for c in cases {
		where_ := fmt.tprintf("800x%.0f%s", c.h, c.switch_ ? " after a section switch" : "")
		if c.switch_ {
			settings_page_open(.Subagents)
			sk_lay(W, c.h)
			settings_page_open(.Skills)
			sk_lay(W, c.h)
		}
		sp_skill.view_mode = .Form
		sk_lay(W, c.h)
		settings_ex_click({kind = .Skill_Select_Deckhand, idx = SK_N - 1}) // the 400-line body
		sp_md_selected()
		scroll_reset(sp_md_scroll_id(.Detail))
		sk_lay(W, c.h)
		view := clay.GetElementData(sp_md_scroll_id(.Detail))
		if !testing.expectf(t, view.found, "%s: the detail", where_) do continue
		v := view.boundingBox
		// the description field, at the detail's top
		desc, dok := sk_box("sp_sk_desc_box")
		if testing.expectf(t, dok && sk_within(desc, v), "%s: the description field %v in the detail %v", where_, desc, v) {
			wheel(t, fmt.tprintf("%s, over the description", where_), {desc.x + desc.width / 2, desc.y + desc.height / 2}, c.h, step)
		}
		// the body text, scrolled to the detail's top
		body, bok := sk_box("sp_sk_body")
		if !testing.expectf(t, bok, "%s: the body", where_) do continue
		if sc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail)); sc.found do sc.scrollPosition.y -= body.y - v.y
		sk_lay(W, c.h)
		body, _ = sk_box("sp_sk_body")
		at := [2]f32{body.x + body.width / 2, max(body.y, v.y) + min(v.height / 2, px(40))}
		if !testing.expectf(t, at.y > v.y && at.y < v.y + v.height && at.y < body.y + body.height, "%s: the body %v in the detail %v", where_, body, v) do continue
		wheel(t, fmt.tprintf("%s, over the body", where_), at, c.h, step)
		// the body's lines are in the detail's scroll, not in a scroller of their own
		clay.SetPointerState(at, false)
		overs := clay.GetPointerOverIds()
		n := 0
		for i in 0 ..< int(overs.length) {
			sc := clay.GetScrollContainerData(overs.internalArray[i])
			if sc.found && sc.config.vertical && sc.contentDimensions.height > sc.scrollContainerDimensions.height + 0.5 do n += 1
		}
		testing.expectf(t, n == 1, "%s: %d vertical scrollers under the pointer over the body (want 1: the detail)", where_, n)
		// on to the detail's end with the wheel there (from two steps before it): the whole body is reached
		if sc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail)); sc.found {
			sc.scrollPosition.y = min(-(sc.contentDimensions.height - sc.scrollContainerDimensions.height) + 2 * step, 0)
		}
		sk_lay(W, c.h)
		for _ in 0 ..< 10 {
			y0 := detail_y()
			chrome_scroll(at, {0, -3})
			sk_lay(W, c.h)
			if detail_y() == y0 do break
		}
		body, _ = sk_box("sp_sk_body")
		testing.expectf(t, body.height > 400 * px(10) && body.y + body.height <= v.y + v.height + 0.5, "%s: at the detail's end, the body's bottom in view (%v in %v)", where_, body, v)
	}
}
