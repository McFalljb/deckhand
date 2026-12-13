package main

// The Settings page (ui_settings_page.odin): ⌘, opens it in the centre with no session shown (no
// pane laid out) and its own field; a control sends the setting's command; Esc goes back to the
// session it was opened from; it and the Deck view switch without stacking; only the user at this
// window opens it; an old saved "settings" tab shows Sessions; the layout audit at the smallest
// window, with long labels and paths, in every section and in a search.
// Under a temp HOME with a fake ~/.pi/agent: the user's real files are never read.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
sp_test_setup :: proc() {
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	spage.on, spage.sel, spage.section = false, -1, .Appearance
	sp_edit_end()
	tf_set(&spage.search, "")
	state.settings.reduce_motion = true
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-spage-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home-with-a-rather-long-name-for-the-paths-on-the-page", base)
	proj := fmt.tprintf("%s/projects/a-project-with-a-long-folder-name", home)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent/prompts", home))
	os.make_directory_all(proj)
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	core.harness_installed_probe[.Pi] = stand_in_installed
	core.harness_installed_probe[.Claude] = stand_in_installed
	core.harness_checklist_forget()
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/settings.json", home), transmute([]u8)string(`{"packages": []}`))
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/prompts/fix.md", home), transmute([]u8)string("fix"))
	// readable by others whatever the umask: a private file in pi's folder is a credential (hidden)
	os.change_mode(fmt.tprintf("%s/.pi/agent/prompts/fix.md", home), os.perm_number(0o644))
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/Deckhand-main-folder-with-a-long-name", home))
	p := core.Project{id = 1, group = .Projects, cwd = strings.clone(proj), label = strings.clone("a-project-with-a-long-folder-name")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(proj), title = strings.clone("Work")}
	append(&s.tabs, core.Tab{id = 11, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
}

// The item of the last layout that runs an action (-1: none).
@(private = "file")
sp_find :: proc(do_: Sp_Do, action := "", path := "") -> int {
	for it, k in spage.items do if it.do_ == do_ && (action == "" || it.action == action) && (path == "" || it.path == path) do return k
	return -1
}

@(test)
settings_page_opens_runs_and_goes_back :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	defer sp_test_setup()
	// ⌘, (the action): no session on screen, the page with the keyboard in its field
	action_run("settings")
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "shown")
	testing.expect(t, core.cur_view() == nil, "no session on screen: no pane gets a key")
	testing.expect_value(t, state.shown_before, u64(10))
	testing.expect_value(t, state.focus_widget, "settings_page")
	f, _, _ := focused_field()
	testing.expect(t, f == &spage.search, "its field is the search")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("spage")).found, "the page laid out")
	testing.expect(t, !clay.GetElementData(pid(core.session_focused_pane(&state.open_sessions[0]), "pane")).found, "no pane laid out under it")
	// a switch sends its command: Reduce motion
	k := sp_find(.Action, "reduce_motion")
	testing.expect(t, k >= 0, "Reduce motion's switch")
	before := state.settings.reduce_motion
	settings_page_click(k)
	core.inbox_drain()
	testing.expect_value(t, state.settings.reduce_motion, !before)
	// keyboard: Tab to the next item, Space runs it (here the second section, Sessions)
	tab := sp_key(.TAB)
	settings_page_key(&tab)
	settings_page_key(&tab)
	testing.expect_value(t, spage.sel, 1)
	space := sp_key(.SPACE)
	settings_page_key(&space)
	testing.expect_value(t, spage.section, core.Setting_Section.Sessions)
	// "This project" is the session's project, from the session the page was opened from
	testing.expect(t, strings.contains(core.settings_project_cwd(), "a-project-with-a-long-folder-name"), "this project")
	// a folder: its files in the search
	settings_page_open(.Agents)
	_ = ui_layout(1600, 900)
	pk := -1
	for it, i in spage.items do if it.do_ == .Folder && strings.has_suffix(it.path, "agent/prompts") do pk = i
	testing.expect(t, pk >= 0, "prompts/ listed")
	if pk >= 0 {
		settings_page_click(pk)
		_ = ui_layout(1600, 900)
		fk := -1
		for it, i in spage.items do if it.do_ == .Open && strings.has_suffix(it.path, "prompts/fix.md") do fk = i
		testing.expectf(t, fk >= 0, "fix.md in the folder's search %q", tf_text(&spage.search))
	}
	// Esc: the search first, then back to the session
	tf_set(&spage.search, "dock")
	_ = ui_layout(1600, 900)
	testing.expect(t, sp_find(.Action, "bell_dock") >= 0, "the search finds Badge the Dock icon")
	ev := sp_key(.ESCAPE)
	testing.expect(t, settings_page_key(&ev), "Esc taken")
	testing.expect_value(t, tf_text(&spage.search), "")
	testing.expect(t, settings_page_shown(), "still shown")
	settings_page_key(&ev)
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	testing.expect(t, !settings_page_shown(), "closed")
	testing.expect_value(t, state.current_session, u64(10))
	testing.expect_value(t, state.focus_widget, "")
}

// The palette's Edit … settings entries while the page shows (#116): no session is current there,
// so they open in the session the page was opened from, behind the page, as its own Open file
// rows do (settings_open_file): the page stays, a toast with Show; they were not listed at all.
@(test)
settings_page_palette_file_entries :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_test_setup()
	defer sp_test_setup()
	home := os.get_env("HOME", context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/.claude", home))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude/CLAUDE.md", home), transmute([]u8)string("# mine\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude/settings.json", home), transmute([]u8)string("{}\n"))
	action_run("settings")
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "shown")
	for id in ([]string{"edit_pi_settings", "edit_claude_settings", "edit_claude_md"}) {
		c, ok := action_by_id(id).make()
		testing.expectf(t, ok, "%s listed under the page", id)
		of, _ := c.(core.Open_File)
		testing.expectf(t, of.session == 10, "%s opens in the page's session: %v", id, c)
	}
	toast_clear()
	action_run("edit_claude_md")
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "the page stays")
	testing.expect_value(t, state.current_session, 0)
	testing.expect_value(t, state.shown_before, 10)
	cs := core.find_session(10)
	testing.expect(t, cs != nil && len(cs.tabs) == 2 && cs.tabs[1].title == "CLAUDE.md", "CLAUDE.md opened in it, behind")
	testing.expect(t, strings.has_prefix(toast.text, "Opened CLAUDE.md in ") && toast.action == "Show", toast.text)
	// with the session on screen: its own entries as before (no session named)
	settings_page_close()
	core.inbox_drain()
	c, ok := action_by_id("edit_claude_md").make()
	testing.expect(t, ok && c.(core.Open_File).session == 0, "the current session's")
}

@(private = "file")
sp_key :: proc(k: sapp.Keycode) -> sapp.Event {
	return {type = .KEY_DOWN, key_code = k}
}

// ⇧⌘\ and ⌘, switch between the Deck view and the page, never stacked; back goes to the session
// both were opened over.
@(test)
settings_page_and_deck_switch :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	defer sp_test_setup()
	settings_page_open()
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	testing.expect(t, settings_page_shown() && !deck_shown(), "the page")
	deck_toggle()
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	testing.expect(t, deck_shown() && !settings_page_shown(), "the deck in its place")
	testing.expect_value(t, state.focus_widget, "")
	action_run("settings")
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	testing.expect(t, settings_page_shown() && !deck_shown(), "the page again")
	testing.expect_value(t, state.shown_before, u64(10))
	settings_page_close()
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	testing.expect(t, !settings_page_shown() && !deck_shown(), "neither: not stacked")
	testing.expect_value(t, state.current_session, u64(10))
	// a session shown by any way ends it
	settings_page_open()
	core.inbox_drain()
	core.run_command(core.Focus_Session{session = 10}, {kind = .UI})
	_ = ui_layout(1600, 900)
	testing.expect(t, !settings_page_shown() && !spage.on, "a session shown: gone")
}

// Only the user at this window opens it: not an agent, a script or another machine's core; an old
// saved Settings tab shows Sessions.
@(test)
settings_page_users_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_test_setup()
	defer sp_test_setup()
	for caller in ([]core.Caller{{kind = .Control}, {kind = .Script}, {kind = .UI, hub = true}}) {
		r := core.run_command(core.Set_Focus{"settings_page"}, caller)
		testing.expectf(t, !r.ok, "%v opened it", caller)
	}
	testing.expect(t, core.run_command(core.Set_Focus{"settings_page"}, {kind = .UI}).ok, "the user")
	testing.expect(t, core.run_command(core.Set_Left_Tab{tab = .Settings}, {kind = .Control}).ok, "an old caller's set_left_tab settings: answered")
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Sessions)
}

// The layout audit: the smallest window to a wide one, Default and Large text, every section and a
// search, a control and a nav row selected: nothing overlaps or spills.
@(test)
settings_page_layout_audit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1) // cache sp_rows across layout-only audit frames
	sp_rows.built = false // never reuse cached rows from an earlier test's HOME
	defer {
		core.app_frames_called = frames0
		sp_rows.built = false
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
		sp_test_setup()
	}
	state.settings.remote_machines = true
	state.machines = make([]core.Machine_View, 1)
	state.machines[0] = {no = 1, name = "a-machine-with-a-very-long-name-indeed", status = .Needs_Login}
	settings_page_open()
	core.inbox_drain()
	problems := 0
	for size in ([]core.Text_Size{.Default, .Large}) {
		state.settings.text_size = size
		fonts_apply(theme_font_config(theme()), 1)
		for w in ([]f32{WINDOW_MIN_W, 1280, 2000}) {
			for cols in 0 ..< 2 {
				state.layout.left_open, state.layout.right_open = cols == 0, cols == 0
				views := make([dynamic]string, context.temp_allocator)
				for sec in core.Setting_Section do append(&views, fmt.tprint(sec))
				append(&views, "search:json", "search:machine", "search:nothing-matches-this")
				for v in views {
					tf_set(&spage.search, strings.has_prefix(v, "search:") ? v[len("search:"):] : "")
					for sec in core.Setting_Section do if fmt.tprint(sec) == v do spage.section = sec
					spage.sel = 3
					_ = ui_layout(w, AUDIT_H) // the items, then their boxes
					cmds := ui_layout(w, AUDIT_H)
					for b in audit(cmds, fmt.tprintf("settings page %v w=%v columns=%v %s", size, w, cols == 0, v), w) {
						problems += 1
						if problems <= 40 do testing.expectf(t, false, "%s", b)
					}
				}
			}
		}
	}
	testing.expectf(t, problems == 0, "%d layout problems", problems)
}

// The page's rows are built once while nothing they show changes, not on every frame
// (sp_rows_now): again when settings_gen moves, a state message comes, the project shown is
// another, or EDITOR_POLL passes; what it shows is a build's.
@(test)
settings_page_rows_cached :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	frames0 := core.app_frames_called
	defer {
		core.app_frames_called = frames0
		sp_test_setup()
	}
	// what a real pi folder has: packages in settings.json, local extensions, job notes
	home := os.get_env("HOME", context.temp_allocator)
	_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/settings.json", home), transmute([]u8)string(`{"packages": ["npm:pi-subagents@1", "npm:@x/pi-tools@2", "git:github.com/a/b"]}`))
	for n in ([]string{"subagent", "tools", "b", "local-one", "local-two"}) {
		os.make_directory_all(fmt.tprintf("%s/.pi/agent/extensions/%s", home, n))
		_ = os.write_entire_file(fmt.tprintf("%s/.pi/agent/extensions/%s/config.json", home, n), transmute([]u8)string("{}"))
	}
	jobs := fmt.tprintf("%s/jobs", state.settings.home_dir)
	os.make_directory_all(jobs)
	for i in 0 ..< 5 do _ = os.write_entire_file(fmt.tprintf("%s/job-%d.md", jobs, i), transmute([]u8)string("x"))
	action_run("settings")
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "shown")
	frame :: proc() {
		core.app_frames_called += 1
		_ = ui_layout(1600, 900)
	}
	b0 := sp_rows.builds
	for _ in 0 ..< 5 do frame()
	testing.expect_value(t, sp_rows.builds - b0, 1)
	// what it shows is a build's
	want := core.settings_file_rows()
	testing.expect_value(t, len(sp_rows.rows), len(want))
	if len(sp_rows.rows) == len(want) do for r, i in want do testing.expectf(t, r == sp_rows.rows[i], "row %d: %v, not %v", i, sp_rows.rows[i], r)
	// settings_gen moved: built again, once
	core.settings_gen += 1
	for _ in 0 ..< 3 do frame()
	testing.expect_value(t, sp_rows.builds - b0, 2)
	// a state message came
	client.state_gen += 1
	for _ in 0 ..< 3 do frame()
	testing.expect_value(t, sp_rows.builds - b0, 3)
	// another project shown
	other := fmt.tprintf("%s/projects/another", home)
	os.make_directory_all(other)
	state.projects[0].cwd = strings.clone(other)
	for _ in 0 ..< 3 do frame()
	testing.expect_value(t, sp_rows.builds - b0, 4)
	// EDITOR_POLL passed: a new job note shows
	_ = os.write_entire_file(fmt.tprintf("%s/job-new.md", jobs), transmute([]u8)string("x"))
	frame()
	testing.expect_value(t, sp_rows.builds - b0, 4)
	sp_rows.at = {}
	for _ in 0 ..< 3 do frame()
	testing.expect_value(t, sp_rows.builds - b0, 5)
	found := false
	for r in sp_rows.rows do if strings.has_suffix(r.path, "job-new.md") do found = true
	testing.expect(t, found, "the new job note listed")
}

// The old Settings tab's row menu, on the page's file rows (right click): pi's own config files have
// no Rename or Trash; a prompt has New file…, Rename… and Move to Trash…; New file… opens the page's
// field, and Enter makes the file and opens it in the session the page was opened from.
@(test)
settings_page_file_menu :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	// the file New file… makes is readable by others whatever this process's umask (a private
	// file in pi's folder is a credential: never opened)
	old_mask := posix.umask({.IWGRP, .IWOTH})
	defer posix.umask(old_mask)
	sp_test_setup()
	defer sp_test_setup()
	defer menu_close()
	labels :: proc() -> string {
		b := strings.builder_make(context.temp_allocator)
		for it in menu_items() do if !it.sep do fmt.sbprintf(&b, "%s|", it.label)
		return strings.to_string(b)
	}
	settings_page_open(.Agents)
	core.inbox_drain()
	_ = ui_layout(1600, 900)
	k := -1
	for it, i in spage.items do if it.do_ == .Open && strings.has_suffix(it.path, "agent/settings.json") do k = i
	if !testing.expect(t, k >= 0, "settings.json listed") do return
	settings_page_context(k, {10, 10})
	testing.expect_value(t, labels(), "Open|Open in preview|Reveal in Finder|Copy path|")
	menu_close()
	// a prompt (in its folder's search)
	tf_set(&spage.search, "fix")
	_ = ui_layout(1600, 900)
	k = -1
	for it, i in spage.items do if it.do_ == .Open && strings.has_suffix(it.path, "prompts/fix.md") do k = i
	if !testing.expect(t, k >= 0, "fix.md found") do return
	settings_page_context(k, {10, 10})
	testing.expect_value(t, labels(), "Open|Open in preview|Open Markdown preview|New file…|New folder…|Rename…|Move to Trash…|Reveal in Finder|Copy path|")
	n := -1
	for it, i in menu_items() do if it.label == "New file…" do n = i
	menu_run(n)
	testing.expect(t, !menu.open, "the menu closed")
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.New_File)
	testing.expect(t, strings.has_suffix(spage.edit.target, ".pi/agent/prompts"), "in prompts/")
	_ = ui_layout(1600, 900)
	testing.expect(t, clay.GetElementData(clay.ID("sp_edit_box")).found, "its field shows")
	f, _, _ := focused_field()
	testing.expect(t, f == &spage.edit.field, "the field has the keyboard")
	tf_set(&spage.edit.field, "new.md")
	enter := sp_key(.ENTER)
	settings_page_key(&enter)
	core.inbox_drain()
	testing.expect(t, os.exists(fmt.tprintf("%s/.pi/agent/prompts/new.md", os.get_env("HOME", context.temp_allocator))), "made")
	_ = ui_layout(1600, 900)
	testing.expect(t, settings_page_shown(), "opened behind the page: Settings stays")
	testing.expect(t, strings.has_prefix(toast.text, "Opened new.md in ") && toast.action == "Show", toast.text)
	s := core.find_session(10)
	testing.expect(t, s != nil && len(s.tabs) == 2 && s.tabs[1].title == "new.md", "in the session it was opened from")
}

// The Notifications grid (on the page now, not the gear) at every text size: its columns line up
// and every cell stays in the page's body; a changed choice is drawn; a cell's tooltip says the rule.
@(test)
settings_page_bell_grid :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	defer {
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
		sp_test_setup()
	}
	settings_page_open(.Notifications)
	core.inbox_drain()
	for size in core.Text_Size {
		state.settings.text_size = size
		fonts_apply(theme_font_config(theme()), 1)
		_ = ui_layout(WINDOW_MIN_W, AUDIT_H)
		_ = ui_layout(WINDOW_MIN_W, AUDIT_H)
		body := clay.GetElementData(clay.ID("spbody")).boundingBox
		x0: [3]f32
		cells := 0
		for it, k in spage.items do if it.do_ == .Grid {
			d := clay.GetElementData(clay.ID("spi", u32(k)))
			if !testing.expectf(t, d.found, "%v cell %v", size, it.pop) do continue
			b := d.boundingBox
			testing.expectf(t, b.x >= body.x && b.x + b.width <= body.x + body.width, "%v: %v %v leaves the page %v", size, it.pop, b, body)
			c := it.pop >= .Sound_Finished ? 2 : it.pop >= .Os_Finished ? 1 : 0
			if x0[c] == 0 do x0[c] = b.x + b.width / 2
			else do testing.expectf(t, abs(b.x + b.width / 2 - x0[c]) < 0.5, "%v: column %d not aligned", size, c)
			cells += 1
		}
		testing.expectf(t, cells == 12, "%v: %d cells", size, cells)
	}
	core.run_command(core.Set_Bell{sound = #partial [core.Bell_Group]Maybe(core.Bell_Sound){.Jobs = .Basso}}, {kind = .UI})
	cmds := ui_layout(1600, 900)
	found := false
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType == .Text && string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]) == "Basso" do found = true
	}
	testing.expect(t, found, "the changed sound is drawn")
	for it, k in spage.items do if it.do_ == .Grid && it.pop == .Sound_Waiting {
		tip := settings_page_tip(k)
		testing.expectf(t, strings.contains(tip, "background") && strings.contains(tip, "always"), "the rule in the tip: %q", tip)
	}
}

// Provider pause reason surfaces in BOTH Settings > Atlas > Atlas learning model hint and Atlas overview.
@(test)
settings_and_atlas_surface_review_provider_pause_reason :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_test_setup()
	defer {
		delete(state.settings.review_model); state.settings.review_model = ""
		delete(state.settings.investigator_model); state.settings.investigator_model = ""
		delete(state.review_provider_error); state.review_provider_error = ""
		state.settings.atlas_learns = false
		atlas_page.overview = {}
		sp_test_setup()
	}

	s := core.setting_by_id("review_model")
	testing.expect(t, s != nil, "review_model setting exists")

	// Empty atlas/review model -> standard unset hint.
	_, h_empty := sp_button_text(s)
	testing.expect_value(t, h_empty, "Not set")

	// Set review_model + provider error -> Settings hint includes the exact pause reason.
	state.settings.atlas_learns = true
	state.settings.review_model = strings.clone("missing-prov/m1")
	state.review_provider_error = strings.clone("Reviews paused: no pi extension provides 'missing-prov'")
	_, h_err := sp_button_text(s)
	testing.expectf(t, strings.contains(h_err, "missing-prov/m1") && strings.contains(h_err, "Reviews paused: no pi extension provides 'missing-prov'"), "Settings hint must surface pause reason: %q", h_err)

	// Atlas page reads ONLY live state.review_provider_error (never a stale overview snapshot).
	ov_json := `{"pending_mods":0,"pending_rules":0,"pending_proposals":0,"draft_skills":0,"total_pending":0,"review_budget":{"used_24h":0,"daily_limit":50000,"remaining":50000,"sessions_24h":0},"review_circuit":{"tripped":false,"undo_rate":0,"total_agent_changes":0,"reverted_changes":0},"review_provider_error":"Reviews paused: stale snapshot error","mod_circuit":{"tripped":false,"undo_rate":0,"total_changes":0,"reverted_changes":0},"memory":{"indexing":false,"docs":0,"chunks":0,"db_bytes":0},"paths":{"user_md":"","memory_md":"","forgotten_md":"","review_prompt_md":"","curator_report_md":"","mods_dir":""}}`
	atlas_overview_apply(core.Result{ok = true, data = ov_json})
	testing.expect_value(t, atlas_review_provider_err(), "Reviews paused: no pi extension provides 'missing-prov'")

	// Turning Atlas learns off hides any stale review_provider_error banner.
	state.settings.atlas_learns = false
	testing.expect_value(t, atlas_review_provider_err(), "")
	state.settings.atlas_learns = true

	// Clearing review_provider_error reverts BOTH Settings hint and Atlas page immediately (even with stale overview JSON).
	delete(state.review_provider_error); state.review_provider_error = ""
	_, h_ok := sp_button_text(s)
	testing.expect_value(t, h_ok, "missing-prov/m1")
	testing.expect_value(t, atlas_review_provider_err(), "")

	// Explicit investigator_model with empty atlas/review_model surfaces provider error on investigator_model + Atlas sidebar.
	si := core.setting_by_id("investigator_model")
	testing.expect(t, si != nil, "investigator_model setting exists")
	delete(state.settings.review_model); state.settings.review_model = ""
	state.settings.investigator_model = strings.clone("badprov/m1")
	state.review_provider_error = strings.clone("Atlas paused: No pi package provides 'badprov'")
	testing.expect_value(t, atlas_review_provider_err(), "Atlas paused: No pi package provides 'badprov'")
	_, h_rm_unset := sp_button_text(s)
	_, h_inv_err := sp_button_text(si)
	testing.expect_value(t, h_rm_unset, "Not set")
	testing.expectf(t, strings.contains(h_inv_err, "badprov/m1") && strings.contains(h_inv_err, "Atlas paused"), "investigator_model row surfaces error: %q", h_inv_err)

	// When both atlas/review_model and investigator_model are set, provider error attaches to investigator_model (not review_model).
	state.settings.review_model = strings.clone("good/m1")
	_, h_rm_clean := sp_button_text(s)
	_, h_inv_err2 := sp_button_text(si)
	testing.expect_value(t, h_rm_clean, "good/m1")
	testing.expectf(t, strings.contains(h_inv_err2, "badprov/m1") && strings.contains(h_inv_err2, "Atlas paused"), "investigator_model keeps error when review_model set: %q", h_inv_err2)
}

// A nav row cut short (an ellipsis drawn) names its section whole in its tooltip, and its note
// too when that is cut; a row drawn whole has none (settings_page_tip, from sp_nav's own clip).
@(test)
settings_nav_clipped_row_tip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	sp_test_setup()
	defer {
		state.settings.jobs_paused = false
		sp_test_setup()
	}
	settings_page_open(.Appearance)
	core.inbox_drain()
	state.settings.jobs_paused = true // the Jobs row's "Paused" note
	check :: proc(t: ^testing.T, w, h: f32) -> (clipped, whole: int) {
		_ = ui_layout(w, h)
		cmds := ui_layout(w, h)
		for it, k in spage.items do if it.do_ == .Nav {
			d := clay.GetElementData(sp_id(k))
			if !testing.expectf(t, d.found, "%v: row %v drawn", w, it.section) do continue
			b := d.boundingBox
			drawn: [dynamic]string
			drawn.allocator = context.temp_allocator
			for i in 0 ..< cmds.length {
				c := &cmds.internalArray[i]
				if c.commandType != .Text do continue
				cb := c.boundingBox
				if cb.x < b.x || cb.y < b.y || cb.x + cb.width > b.x + b.width + 0.5 || cb.y + cb.height > b.y + b.height + 0.5 do continue
				append(&drawn, string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]))
			}
			name := it.section == .Project ? filepath.base(core.settings_project_cwd()) : core.SETTING_SECTION_NAMES[it.section]
			name_cut := len(drawn) > 0 && strings.has_suffix(drawn[0], "…")
			note_cut := len(drawn) > 1 && strings.has_suffix(drawn[1], "…")
			tip, keys := hit_tip(Hit_Spage(k))
			testing.expect_value(t, keys, "")
			switch {
			case note_cut:
				testing.expectf(t, tip == fmt.tprintf("%s · %s", name, sp_note_of(it.section)), "%v: %v drew %v, tip %q", w, it.section, drawn[:], tip)
				clipped += 1
			case name_cut:
				testing.expectf(t, tip == name, "%v: %v drew %v, tip %q", w, it.section, drawn[:], tip)
				if it.section != .Project do clipped += 1 // the test's project: a long folder name
			case:
				testing.expectf(t, tip == "", "%v: %v drawn whole %v, yet tip %q", w, it.section, drawn[:], tip)
				whole += 1
			}
		}
		return
	}
	// the smallest window: the nav at its narrowest cuts the long names and the Jobs row's note
	clipped, whole := check(t, WINDOW_MIN_W, AUDIT_H)
	testing.expectf(t, clipped > 0 && whole > 0, "narrow: %d cut, %d whole", clipped, whole)
	for it, k in spage.items do if it.do_ == .Nav && it.section == .Agents do testing.expect_value(t, settings_page_tip(k), "Harnesses & Accounts")
	for it, k in spage.items do if it.do_ == .Nav && it.section == .Jobs do testing.expect_value(t, settings_page_tip(k), "Automation & Jobs · Paused")
	// a wide window: every section's row whole, no tooltips
	clipped, whole = check(t, 1600, 900)
	testing.expectf(t, clipped == 0 && whole > 0, "wide: %d cut, %d whole", clipped, whole)
}

@(private = "file")
sp_note_of :: proc(sec: core.Setting_Section) -> string {
	return sec == .Jobs && state.settings.jobs_paused ? "Paused" : ""
}

// A missing row's Create with no session to open it in and Atlas unable to start (pi missing:
// the core's fallback for open_file background refuses): the file is made all the same, and the
// toast says so, with why it didn't open; the row then offers Open.
@(test)
settings_page_create_says_made_when_it_cannot_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sp_test_setup()
	defer sp_test_setup()
	home := os.get_env("HOME", context.temp_allocator)
	os.make_directory_all(fmt.tprintf("%s/.claude", home))
	path := fmt.tprintf("%s/.claude/CLAUDE.md", home)
	settings_page_open()
	core.inbox_drain()
	// no session under the page, no Atlas, no pi
	for &s in state.open_sessions do s.missing = true
	state.shown_before, state.home = 0, 0
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	defer core.harness_installed_probe[.Pi] = stand_in_installed
	testing.expect(t, settings_page_shown() && settings_page_session() == 0, "the page over no session")
	toast_clear()
	settings_open_file(path, create = true)
	core.inbox_drain()
	testing.expect(t, os.exists(path), "made")
	testing.expect(t, toast.err && strings.has_prefix(toast.text, "Created CLAUDE.md, but could not open it: Atlas needs pi"), toast.text)
	testing.expect_value(t, state.home, 0)
}
