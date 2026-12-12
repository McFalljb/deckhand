package main

// Settings › Skills on the master-detail layout (ui_settings_skills*.odin). Measured with 120
// Deckhand skills (one with a 400-line body) and 20 native ones at 2560×1410, 1440×900, 1000×700
// and 800×600, the sidebar open and closed, at scale 1 and 2: the page body does not scroll, no
// pane is taller than the window, the selected skill's Save and Delete… and the open confirmation
// are in view; Raw shows the whole file; a locked, Atlas learned skill's header trims the badges
// that don't fit. Then what each button sends the core (a real one, in-process, under a temp HOME):
// Delete… archives with the skill's version, a locked skill can't be deleted, Archived lists
// archived skills and removed-skill backups (Deckhand and native), Restore and Delete
// permanently, both project pickers are sp_project_options', Esc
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
	// editors a test opened (Open in editor, a problem's Open) go: the next test's tab ids start
	// over with its state and would find them (editor_of)
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	atlas_page_cleanup()
	settings_page_async_clear(abandon = false)
	sp_edit_end()
	sp_clear_active_field()
	when ODIN_TEST do sp_md_reset() // the window files are in the app build too: the hook is test-only
	sp_skill.new_open = false
	sp_skill.filter = .All
	sp_skill.view_mode = .Summary
	sp_skill.sel_is_native = false
	sp_sections_set_str(&sp_skill.sel_key, "")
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
sk_lay :: proc(w, h: f32, loc := #caller_location) {
	_ = ui_settle(w, h, 4, loc)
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
	badges := 51 // locked (51 % 17), Atlas learned (51 % 3): more badges than a narrow header holds
	if !testing.expect(t, atlas_page.skills[badges].locked && atlas_page.skills[badges].created_by == "agent", "the fixture's skill") do return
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
				sp_skill.view_mode = .Summary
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
				for id in ([]string{"sp_sk_open", "sp_sk_del"}) {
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
				// Raw, picked as its button does (the file read again, cold): the whole SKILL.md in
				// the detail's scroll, no cut at 40 lines or 3,500 bytes
				sp_md_confirm_close()
				settings_ex_click({kind = .Skill_View_Mode, idx = 1})
				sk_lay(w, h)
				rsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				testing.expectf(t, rsc.found && rsc.contentDimensions.height > 400 * px(10), "%s: Raw: all 400 lines in the detail's scroll (%v)", where_, rsc.contentDimensions.height)
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("sp_sk_raw")).found, "%s: Raw has no scroll of its own", where_)
				if rsc.found do rsc.scrollPosition.y = -rsc.contentDimensions.height
				sk_lay(w, h)
				testing.expectf(t, strings.contains(sk_texts(w, h), "400. Run `./scripts/step-399.sh"), "%s: Raw: the last line shows at the detail's end", where_)
				settings_ex_click({kind = .Skill_View_Mode, idx = 0})
				// the badges skill picked: its header trims the badges that don't fit (sp_md_header)
				// instead of pushing them past the pane
				sp_md_confirm_close()
				settings_ex_click({kind = .Skill_Select_Deckhand, idx = badges})
				sp_md_selected()
				sk_lay(w, h)
				cmds := ui_layout(w, h)
				head, hok := sk_box("sp_md_head")
				if !testing.expectf(t, hok, "%s: the badges skill's header", where_) do continue
				row, rok = sk_box("sp_md_row") // a fixed width: the pane can't grow past it
				if !testing.expectf(t, rok, "%s: the badges skill's row", where_) do continue
				right := row.x + row.width - px(SP_3) // the detail pane's padding
				testing.expectf(t, head.x + head.width <= right + 0.5, "%s: the header (%v) past the pane (%v)", where_, head, right)
				for i in 0 ..< int(cmds.length) {
					c := clay.RenderCommandArray_Get(&cmds, i32(i))
					if c.commandType != .Text && c.commandType != .Rectangle do continue
					b := c.boundingBox
					cy := b.y + b.height / 2
					if cy < head.y || cy > head.y + head.height || b.x < head.x - 0.5 || b.x > head.x + head.width do continue
					what := c.commandType == .Text ? string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]) : "a box"
					testing.expectf(t, b.x + b.width <= right + 0.5, "%s: %q (%v) past the pane's right edge (%v)", where_, what, b, right)
				}
			}
		}
	}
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

// Esc closes an open confirmation first (Settings stays, the skill stays selected); Open in editor
// opens its SKILL.md behind Settings, and a hand edit saved there changes the skill and its export.
@(test)
settings_skills_esc_and_open_in_editor :: proc(t: ^testing.T) {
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

	// Open in editor: its SKILL.md in an editor tab behind Settings (the page and the selection
	// stay); a hand edit saved there is the skill's, as Save's was: listed again, and its harness
	// export follows
	i = sk_idx("alpha")
	settings_ex_click({kind = .Skill_Open_Editor, idx = i})
	testing.expect(t, settings_page_shown(), "Settings stays")
	testing.expect_value(t, spage.section, core.Setting_Section.Skills)
	testing.expect_value(t, sp_skill.sel_key, "alpha")
	testing.expect(t, strings.has_prefix(toast.text, "Opened SKILL.md in "), toast.text)
	e: ^Editor
	for _, ed in editors do if ed.path == core.fs_real(atlas_page.skills[i].path) do e = ed
	if !testing.expect(t, e != nil, "an editor tab on its SKILL.md") do return
	ed_select_all(e)
	ed_insert(e, "---\nname: alpha\ndescription: Checks the release, edited\ncreated_by: user\nstatus: active\n---\n1. Run `make release-check`.\n")
	r := core.run_command(core.Save_File{e.tab_id}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	sk_reload()
	sk_lay(1440, 900)
	sk := atlas_page.skills[sk_idx("alpha")]
	testing.expect_value(t, sk.description, "Checks the release, edited")
	exp, _ := os.read_entire_file(fmt.tprintf("%s/pi/alpha/SKILL.md", core.skills_harness_export_root()), context.temp_allocator)
	testing.expect(t, strings.contains(string(exp), "make release-check"), "its harness export has the edit")
	testing.expect(t, strings.contains(sp_skill_file(sk.path), "make release-check"), "the detail reads the saved body")
	core.run_command(core.Close_Tab{tab_id = e.tab_id}, {kind = .UI})
	testing.expect(t, settings_page_shown(), "Settings stays")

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

// One vertical scroller per pane: one wheel step over the body text, or at the detail's top (the
// description), moves the detail by exactly one step, down and back
// up, at 800×600 and 800×480 and after a Skills → Subagents → Skills switch (which reorders Clay's
// scroll containers). Positions only: nothing here depends on how long the temp path is.
@(test)
settings_md_wheel_one_scroller :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1) // layout only: the page's rows built once, as between frames
	defer {
		core.app_frames_called = frames0
		sp_rows.built = false
		sk_teardown(base)
	}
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
		sp_skill.view_mode = .Summary
		sk_lay(W, c.h)
		settings_ex_click({kind = .Skill_Select_Deckhand, idx = SK_N - 1}) // the 400-line body
		sp_md_selected()
		scroll_reset(sp_md_scroll_id(.Detail))
		sk_lay(W, c.h)
		view := clay.GetElementData(sp_md_scroll_id(.Detail))
		if !testing.expectf(t, view.found, "%s: the detail", where_) do continue
		v := view.boundingBox
		// the detail's top (the description)
		wheel(t, fmt.tprintf("%s, at the detail's top", where_), {v.x + v.width / 2, v.y + px(20)}, c.h, step)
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

// A hand-edited SKILL.md Save would have refused (here a body the write scan refuses, then front
// matter that can't be read) is not exported until it is fixed: its row says Error and the detail
// why; one that can't be read has no row, so the page says so with Open in editor; the editor save
// toasts the problem. Fixed: exported again.
@(test)
settings_skills_bad_hand_edit_not_exported :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_add(t, "alpha")
	settings_page_open(.Skills)
	core.inbox_drain()
	sk_reload()
	path := strings.clone(atlas_page.skills[sk_idx("alpha")].path, context.temp_allocator) // the list's goes with a reload
	export := fmt.tprintf("%s/pi/alpha/SKILL.md", core.skills_harness_export_root())
	testing.expect(t, os.exists(export), "exported")
	head := "---\nname: alpha\ndescription: Checks the release\ncreated_by: user\nstatus: active\n---\n"
	save :: proc(path, text: string) {
		_ = os.write_entire_file(path, transmute([]u8)text)
		core.settings_after_save(0, path)
		core.inbox_drain()
		sk_reload()
	}

	save(path, strings.concatenate({head, "1. Run `make check`.\u202e hidden\n"}, context.temp_allocator))
	testing.expect(t, toast.err && strings.has_prefix(toast.text, "alpha/SKILL.md: refused"), toast.text)
	testing.expect(t, !os.exists(export), "not exported")
	i := sk_idx("alpha")
	if !testing.expect(t, i >= 0, "still listed") do return
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = i})
	texts := sk_texts(1440, 900)
	testing.expect(t, strings.contains(texts, "Error"), "its row's badge")
	testing.expect(t, strings.contains(texts, "Not exported until it's fixed: refused"), "the detail says why")

	save(path, "---\nname: alpha\ndescription: no closing fence\n1. Run `make check`.\n")
	testing.expect(t, toast.err && strings.contains(toast.text, "alpha/SKILL.md"), toast.text)
	testing.expect(t, sk_idx("alpha") < 0, "no row")
	testing.expect(t, strings.contains(sk_texts(1440, 900), "alpha/SKILL.md can't be read, so it isn't exported"), "the page says so")
	settings_ex_click({kind = .Skill_Problem_Open, idx = 0})
	testing.expect(t, settings_page_shown(), "Settings stays")
	testing.expect(t, strings.has_prefix(toast.text, "Opened SKILL.md in "), toast.text)

	save(path, strings.concatenate({head, "1. Run `make check`.\n"}, context.temp_allocator))
	testing.expect(t, os.exists(export), "fixed: exported again")
	testing.expect_value(t, len(atlas_page.skill_problems), 0)
}

// Open in editor from Settings (settings_open_file): the SKILL.md opens in an editor tab of the
// session under the page, behind it (open_file background): the page keeps its section, selection
// and the list's scroll, and current_session and shown_before stay; a toast names the file and the
// session, with Show. Opened again: the same tab, still behind. Show goes to the tab (the page
// ends); ⌘, then lands on the same section, selection and scroll.
@(test)
settings_skills_open_in_editor_keeps_settings :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _, _ := sk_setup()
	defer sk_teardown(base)
	sk_fixture(base)
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(base), label = strings.clone("proj")})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = strings.clone(base)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	sid := s.id
	state.current_session = sid
	settings_page_open(.Skills)
	core.inbox_drain()
	testing.expect(t, settings_page_shown() && state.current_session == 0 && state.shown_before == sid, "Settings over the session")
	last := SK_N - 1
	settings_ex_click({kind = .Skill_Select_Deckhand, idx = last})
	W, H :: 1440, 900
	sk_lay(W, H)
	lsc := clay.GetScrollContainerData(sp_md_scroll_id(.List))
	if !testing.expect(t, lsc.found, "the list scrolls") do return
	lsc.scrollPosition.y = -300
	sk_lay(W, H)
	lsc = clay.GetScrollContainerData(sp_md_scroll_id(.List))
	list_y := lsc.scrollPosition.y
	testing.expect(t, list_y < 0, "the list scrolled")

	ntabs := len(core.find_session(sid).tabs)
	toast_clear()
	settings_ex_click({kind = .Skill_Open_Editor, idx = last})
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "Settings stays")
	testing.expect_value(t, spage.section, core.Setting_Section.Skills)
	testing.expect_value(t, sp_skill.sel_key, fmt.tprintf("skill-%03d", last))
	testing.expect_value(t, state.current_session, 0)
	testing.expect_value(t, state.shown_before, sid)
	ses := core.find_session(sid)
	testing.expect_value(t, len(ses.tabs), ntabs + 1)
	ed := ses.tabs[len(ses.tabs) - 1].id
	e := editor_of(ed)
	testing.expect(t, e != nil && e.path == core.fs_real(atlas_page.skills[last].path), "an editor tab on its SKILL.md")
	testing.expect_value(t, ses.active_tab, ed) // in front in its pane, behind the page
	testing.expect_value(t, toast.text, fmt.tprintf("Opened SKILL.md in %s", core.open_session_title(ses)))
	testing.expect_value(t, toast.action, "Show")
	sk_lay(W, H)
	lsc = clay.GetScrollContainerData(sp_md_scroll_id(.List))
	testing.expect_value(t, lsc.scrollPosition.y, list_y)

	// again: the same tab, nothing new; still behind
	settings_ex_click({kind = .Skill_Open_Editor, idx = last})
	core.inbox_drain()
	testing.expect_value(t, len(core.find_session(sid).tabs), ntabs + 1)
	testing.expect(t, settings_page_shown() && state.current_session == 0 && state.shown_before == sid, "still behind")

	// Show: the tab, the page ends; ⌘,: where it was
	run, arg := toast.on_action, toast.arg
	if !testing.expect(t, run != nil, "Show") do return
	run(arg)
	core.inbox_drain()
	testing.expect_value(t, state.current_session, sid)
	testing.expect(t, !settings_page_shown(), "Show left Settings")
	sk_lay(W, H)
	settings_page_open()
	core.inbox_drain()
	sk_lay(W, H)
	sk_lay(W, H)
	testing.expect(t, settings_page_shown(), "⌘,: Settings")
	testing.expect_value(t, spage.section, core.Setting_Section.Skills)
	testing.expect_value(t, sp_skill.sel_key, fmt.tprintf("skill-%03d", last))
	lsc = clay.GetScrollContainerData(sp_md_scroll_id(.List))
	testing.expect_value(t, lsc.scrollPosition.y, list_y)
	core.run_command(core.Close_Tab{tab_id = ed}, {kind = .UI})
}

// In-process replies take the same apply path without ever entering the polling queue.
@(test)
settings_skills_native_adopt_sync_ready :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base, notes, _ := sk_setup()
	defer sk_teardown(base)
	atlas_page.tab = .Skills_Rules
	inst := fmt.tprintf("%s/home/.pi/agent/AGENTS.md", base)
	_ = os.write_entire_file(inst, transmute([]u8)string("# Local instructions\n"))
	atlas_inst_adopt_preview(inst, "global")
	_, ia := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	if !testing.expect(t, ia, toast.text) do return
	atlas_inst_adopt_confirm()
	testing.expect_value(t, toast.text, "Adopted instructions into global")
	testing.expect(t, atlas_page.drawer == nil && os.exists(fmt.tprintf("%s/instructions/AGENTS.md", notes)), "instructions adopted inline")

	for name in ([]string{"one", "two"}) {
		dir := fmt.tprintf("%s/home/.claude/skills/%s", base, name)
		os.make_directory_all(dir)
		body := fmt.tprintf("---\nname: %s\ndescription: Native skill\n---\nBody\n", name)
		_ = os.write_entire_file(fmt.tprintf("%s/SKILL.md", dir), transmute([]u8)body)
	}
	settings_page_open(.Skills)
	core.inbox_drain()
	atlas_skill_adopt_preview(fmt.tprintf("%s/home/.claude/skills/one", base))
	_, sa := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	if !testing.expect(t, sa, toast.text) do return
	settings_ex_click({kind = .Skill_Adopt_Confirm})
	testing.expect_value(t, toast.text, "Adopted skill one into Deckhand")
	testing.expect(t, atlas_page.drawer == nil && sk_idx("one") >= 0, "single skill adopted inline")
	atlas_skills_adopt_all_preview()
	_, ba := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
	if !testing.expect(t, ba, toast.text) do return
	settings_ex_click({kind = .Skill_Adopt_All_Confirm})
	testing.expect_value(t, toast.text, "Adopted 1 native skill(s) into Deckhand")
	testing.expect(t, atlas_page.drawer == nil && sk_idx("two") >= 0, "remaining skill adopted inline")
	settings_ex_click({kind = .Skill_Trust_All})
	testing.expect_value(t, toast.text, "All skill files are already synced")
	testing.expect_value(t, len(atlas_page.ops), 0)
}
