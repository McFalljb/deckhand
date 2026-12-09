package main

// Settings polish, lane L45 (v0.23.1): Policies & Guardrails and Extensions & Mods as master-detail
// pages (ui_settings_md.odin), measured with 25 policies and 25 mods at 2560×1410, 1440×900,
// 1000×700 and 800×600, the sidebar open and closed, at scale 1 and 2: the body does not scroll, no
// pane is taller than the window, the selected item's header actions (and Save/Cancel while
// editing, the Restart without mods confirmation) sit in view. Then the Folders row "Remove missing
// projects" (its count's rule, hidden at 0, the confirmation sending projects_forget_missing and
// the reply's count in the toast), the sidebar's Show hidden link to it, the inline confirmations
// of Restart without mods and of an overlay's Remove and Reject, the policy editor's project
// picker (sp_project_options), and Esc cancelling each confirmation. Under a temp HOME.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
POL_N :: 25
@(private = "file")
pt_caps := []string{"ui.rows", "state.read"}
@(private = "file")
pt_pending_caps := []string{"ui.rows", "net.fetch"}

@(private = "file")
pt_setup :: proc() -> (base, proj: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	atlas_page_cleanup()
	settings_page_async_clear(abandon = false)
	sp_edit_end()
	sp_clear_active_field()
	sp_md_confirm_close()
	sp_pol.editing = false
	sp_sections_set_str(&sp_pol.selected_id, "")
	sp_sections_set_str(&sp_pol.err, "")
	tf_set(&sp_pol.search, "")
	sp_sections_set_str(&sp_mods.selected_id, "")
	tf_set(&sp_mods.search, "")
	sp_overlays.loaded = false
	sp_sections_set_str(&sp_overlays.err, "")
	toast_clear()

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
	base = fmt.aprintf("%s/dh-sp-l45-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	proj = fmt.aprintf("%s/code/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(fmt.tprintf("%s/.git", proj))
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
	os.unset_env("PI_KIT_NOTES_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	state.settings.home_dir = strings.clone(fmt.tprintf("%s/notes", base))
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
pt_teardown :: proc(base: string) {
	sp_md_confirm_close()
	spage.on = false
	sp_clear_active_field()
	sp_pol.editing = false
	atlas_page.policies = {}
	atlas_page.mods = nil
	atlas_page_cleanup()
	toast_clear()
	os.remove_all(base)
}

// 25 policies and 25 mods, as loaded (their loads marked done, so nothing replaces them).
@(private = "file")
pt_fixtures :: proc() {
	context.allocator = runtime.heap_allocator()
	for res in ([]Atlas_Resource{.Policies, .Ledger, .Mods, .Overview}) do atlas_page.res[res].loaded = true
	nudge := strings.builder_make()
	for i in 0 ..< 60 do fmt.sbprintf(&nudge, "Line %d: step back, read the last error in full and try a different command before retrying.\n", i)
	for i in 0 ..< POL_N {
		append(&atlas_page.policies, core.Atlas_Wire_Policy{
			id = fmt.aprintf("policy-%02d-with-a-longish-name", i),
			kind = i % 3 == 2 ? core.POLICY_KIND_COMMAND_GUARD : (i % 3 == 1 ? core.POLICY_KIND_EXACT_RETRY : core.POLICY_KIND_ERROR_STREAK),
			rule = i % 3 == 2 ? core.POLICY_RULE_PREFER_RG : "",
			enabled = i % 4 != 0,
			threshold = 3,
			max_triggers_per_session = 3,
			scope_harnesses = i % 2 == 0 ? "pi,claude" : "",
			shadow_mode = i % 5 == 0,
			shadow_until_ts = time.now()._nsec / 1e9 + 86400 * 3,
			shadow_active = i % 5 == 0,
			shadow_hits_7d = i,
			why = "Agents kept retrying the same failing build command in long sessions.",
			created_by = "user",
			created_ts = 1_700_000_000,
			updated_ts = 1_760_000_000,
			nudge_text = strings.to_string(nudge),
		})
	}
	mods := make([]core.Atlas_Wire_Mod, POL_N)
	for i in 0 ..< POL_N {
		mods[i] = core.Atlas_Wire_Mod{
			id = fmt.aprintf("mod-%02d", i),
			name = fmt.aprintf("Mod number %02d", i),
			version = "1.2.0",
			description = "Hides finished rows and adds a status line to the right column.",
			status = i == POL_N - 1 ? "pending_approval" : (i % 3 == 0 ? "disabled" : "loaded"),
			hash = "abc",
			caps = pt_caps,
			pending_caps = i == POL_N - 1 ? pt_pending_caps : nil,
			errors = i % 4,
			created_by = "user",
		}
	}
	atlas_page.mods = mods
}

@(private = "file")
pt_box :: proc(name: string, idx := -1) -> (clay.BoundingBox, bool) {
	d := clay.GetElementData(idx >= 0 ? clay.ID(name, u32(idx)) : clay.ID(name))
	return d.boundingBox, d.found && d.boundingBox.height > 0
}

@(private = "file")
pt_within :: proc(b, v: clay.BoundingBox) -> bool {
	e :: 0.5
	return b.x >= v.x - e && b.y >= v.y - e && b.x + b.width <= v.x + v.width + e && b.y + b.height <= v.y + v.height + e
}

@(private = "file")
pt_lay :: proc(w, h: f32) {
	for _ in 0 ..< 4 do _ = ui_layout(w, h)
}

// The page body, the panes and the boxes named: each inside the body and the window.
@(private = "file")
pt_check_md :: proc(t: ^testing.T, where_: string, w, h: f32, ids: []string) {
	win := clay.BoundingBox{0, 0, w, h}
	body, ok := pt_box("spbody")
	if !testing.expectf(t, ok, "%s: spbody", where_) do return
	testing.expectf(t, !clay.GetScrollContainerData(clay.ID("spbody")).found && pt_within(body, win), "%s: the page body %v does not scroll", where_, body)
	for pane in ([]string{"sp_md_listpane", "sp_md_detailpane"}) {
		b, bok := pt_box(pane)
		if bok do testing.expectf(t, b.height <= h && pt_within(b, body), "%s: %s %v fits the body %v", where_, pane, b, body)
	}
	dp, dok := pt_box("sp_md_detailpane")
	testing.expectf(t, dok, "%s: the detail shows", where_)
	for id in ids {
		b, bok := pt_box(id)
		testing.expectf(t, bok && pt_within(b, body) && pt_within(b, win), "%s: %s %v in view", where_, id, b)
		if bok && dok && (strings.has_prefix(id, "sp_pol_") || (strings.has_prefix(id, "sp_mod_") && !strings.has_prefix(id, "sp_mod_safe"))) {
			testing.expectf(t, pt_within(b, dp), "%s: %s in the detail's pinned header", where_, id)
		}
	}
}

@(test)
settings_polish_policies_mods_measured :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _ := pt_setup()
	frames0 := core.app_frames_called
	core.app_frames_called = max(frames0, 1)
	defer {
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		core.app_frames_called = frames0
		sp_rows.built = false
		pt_teardown(base)
	}
	pt_fixtures()
	testing.expect(t, sp_section_is_master_detail(.Policies) && sp_section_is_master_detail(.Mods), "both sections use the layout")
	sizes := [4][2]f32{{2560, 1410}, {1440, 900}, {1000, 700}, {800, 600}}
	last := POL_N - 1
	for scale in ([]f32{1, 2}) {
		app.dpi = scale
		fonts_apply(theme_font_config(theme()), scale)
		for sz in sizes {
			for sidebar in ([]bool{true, false}) {
				state.layout.left_open = sidebar
				w, h := sz[0] * scale, sz[1] * scale
				// Policies: the last one picked, then its editor
				where_ := fmt.tprintf("policies %.0fx%.0f scale %.0f sidebar %v", sz[0], sz[1], scale, sidebar)
				settings_page_open(.Policies)
				core.inbox_drain()
				sp_md_back()
				sp_pol.editing = false
				pt_lay(w, h)
				settings_ex_click({kind = .Pol_Select, idx = last})
				pt_lay(w, h)
				pt_check_md(t, where_, w, h, {"sp_pol_edit_btn", "sp_pol_tog"})
				if row, rok := pt_box("sp_pol_row", last); rok {
					lv, _ := pt_box("sp_md_list", int(core.Setting_Section.Policies))
					testing.expectf(t, pt_within(row, lv), "%s: the last row %v kept in view in %v", where_, row, lv)
				}
				// the 60-line nudge, last, in the detail's own scroll: at its end the nudge ends it, not cut
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("sp_pol_nudge")).found, "%s: the nudge has no scroll of its own", where_)
				if nsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail)); nsc.found do nsc.scrollPosition.y = -100000
				pt_lay(w, h)
				nb, nok := pt_box("sp_pol_nudge")
				ndv, _ := pt_box("sp_md_detail", int(core.Setting_Section.Policies))
				testing.expectf(t, nok && nb.height > 60 * px(10) && nb.y + nb.height <= ndv.y + ndv.height + 0.5 && ndv.y + ndv.height - (nb.y + nb.height) < px(SP_3), "%s: the whole nudge %v ends the detail %v", where_, nb, ndv)
				scroll_reset(sp_md_scroll_id(.Detail))
				pt_lay(w, h)
				edit_y, _ := pt_box("sp_pol_edit_btn")
				lp, _ := pt_box("sp_md_listpane")
				dp, _ := pt_box("sp_md_detailpane")
				settings_ex_click({kind = .Pol_Edit_Start, idx = last})
				pt_lay(w, h)
				pt_check_md(t, where_, w, h, {"sp_pol_save", "sp_pol_cancel"})
				save_y, _ := pt_box("sp_pol_save")
				dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				if dsc.found do dsc.scrollPosition.y = -10000 // the form scrolled down: Save stays put
				pt_lay(w, h)
				pt_check_md(t, fmt.tprintf("%s (form scrolled)", where_), w, h, {"sp_pol_save", "sp_pol_cancel"})
				sp_clear_active_field()
				settings_ex_click({kind = .Pol_Cancel})
				fmt.printf("L45-MEASURE %s: list %.0f detail %.0f Edit y %.0f Save y %.0f (viewport %.0f)\n", where_, lp.height, dp.height, edit_y.y, save_y.y, h - 40 * scale)
				cmds := ui_layout(w, h)
				for p in audit(cmds, where_, w, h = h) do testing.expectf(t, false, "%s", p)

				// Mods: the last one (pending: Approve), then Restart without mods asking
				where_ = fmt.tprintf("mods %.0fx%.0f scale %.0f sidebar %v", sz[0], sz[1], scale, sidebar)
				settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Mods)})
				sp_md_back()
				pt_lay(w, h)
				settings_ex_click({kind = .Mod_Select, idx = last})
				pt_lay(w, h)
				pt_check_md(t, where_, w, h, {"sp_mod_ok", "sp_mod_dis", "sp_mod_rev"})
				ok_y, _ := pt_box("sp_mod_ok")
				settings_ex_click({kind = .Mod_Restart_Start})
				pt_lay(w, h)
				pt_check_md(t, fmt.tprintf("%s (restart asking)", where_), w, h, {"sp_mod_safe", "sp_mod_safe_confirm", "sp_mod_safe_ok", "sp_mod_safe_no", "sp_mod_ok"})
				lp, _ = pt_box("sp_md_listpane")
				dp, _ = pt_box("sp_md_detailpane")
				fmt.printf("L45-MEASURE %s: list %.0f detail %.0f Approve y %.0f (viewport %.0f)\n", where_, lp.height, dp.height, ok_y.y, h - 40 * scale)
				cmds = ui_layout(w, h)
				for p in audit(cmds, where_, w, h = h) do testing.expectf(t, false, "%s", p)
				sp_md_confirm_close()
			}
		}
	}
}

@(private = "file")
pt_key :: proc(k: sapp.Keycode) -> sapp.Event {return {type = .KEY_DOWN, key_code = k}}

// Missing folders: count, exclusions, hidden at 0, the inline confirmation (Esc and Cancel close
// it), and Remove sending projects_forget_missing with the listed folders only (one gone since
// the last scan stays), its reply's count in the toast.
@(test)
settings_polish_folders_remove_missing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _ := pt_setup()
	defer pt_teardown(base)
	settings_page_open(.Sessions)
	core.inbox_drain()
	pt_lay(1440, 900)
	testing.expect_value(t, sp_missing_project_count(), 0)
	_, shown := pt_box("sp_forget_start")
	testing.expect(t, !shown, "no missing folders: no row")

	gone := fmt.tprintf("%s/gone", base)
	add :: proc(id: u64, cwd: string, missing: bool, machine: u64 = 0) {
		append(&state.projects, core.Project{id = id, group = .Projects, cwd = strings.clone(cwd), label = strings.clone(cwd[strings.last_index_byte(cwd, '/') + 1:]), missing = missing, machine = machine})
	}
	add(2, fmt.tprintf("%s-a", gone), true) // counted
	add(3, fmt.tprintf("%s-b", gone), true) // counted
	add(4, fmt.tprintf("%s-pinned", gone), true) // pinned: stays
	append(&state.sidebar.pinned_projects, strings.clone(fmt.tprintf("%s-pinned", gone)))
	add(5, fmt.tprintf("%s-open", gone), true) // an open tab (also what waiting work needs): stays
	so := core.Open_Session{id = 20, project_id = 5, pi_session_id = strings.clone("s20"), cwd = strings.clone(fmt.tprintf("%s-open", gone)), title = strings.clone("Open")}
	append(&so.tabs, core.Tab{id = 21, kind = core.Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	so.active_tab = 21
	core.session_panes_init(&so)
	append(&state.open_sessions, so)
	add(6, fmt.tprintf("%s-remote", gone), true, machine = 2) // another machine's: not this Mac's list
	add(7, fmt.tprintf("%s/code/proj2", base), false) // there
	os.make_directory_all(fmt.tprintf("%s/code/proj2", base))
	add(8, fmt.tprintf("%s-unscanned", gone), false) // gone since the last scan: not listed, so not sent
	testing.expect_value(t, sp_missing_project_count(), 2)
	cmd := sp_forget_missing_cmd()
	testing.expectf(t, len(cmd.cwds) == 2 && cmd.cwds[0] == fmt.tprintf("%s-a", gone) && cmd.cwds[1] == fmt.tprintf("%s-b", gone), "Remove sends the listed folders only: %v", cmd.cwds)

	pt_lay(1440, 900)
	b, ok := pt_box("sp_forget_start")
	testing.expect(t, ok, "the row shows with 2")
	if ok {
		card, cok := pt_box("spbody")
		testing.expect(t, cok && pt_within(b, card), "the row in the body")
	}
	// Remove… asks inline; Esc closes it
	settings_ex_click({kind = .Folders_Forget_Start})
	pt_lay(1440, 900)
	_, cok := pt_box("sp_forget_confirm")
	testing.expect(t, cok && sp_md_confirm_shown(SP_FORGET_CONFIRM), "the confirmation in the row")
	_, lok := pt_box("sp_row_confirm_list")
	testing.expect(t, lok, "the names in a scroll box")
	for sz in ([][2]f32{{1440, 900}, {800, 600}}) {
		pt_lay(sz[0], sz[1])
		for p in audit(ui_layout(sz[0], sz[1]), fmt.tprintf("folders %v", sz), sz[0], h = sz[1]) do testing.expectf(t, false, "%s", p)
	}
	esc := pt_key(.ESCAPE)
	testing.expect(t, settings_page_key(&esc), "Esc taken")
	testing.expect(t, !sp_md_confirm_any() && settings_page_shown(), "Esc closed the confirmation, Settings stays")
	// Cancel closes it too, and nothing was sent
	settings_ex_click({kind = .Folders_Forget_Start})
	settings_ex_click({kind = .Md_Confirm_Cancel})
	testing.expect(t, !sp_md_confirm_any(), "Cancel closed it")
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	// Confirm without asking first: nothing
	settings_ex_click({kind = .Folders_Forget_Confirm})
	testing.expect_value(t, len(state.settings.forgotten_projects), 0)
	// Remove 2: the core forgets exactly those two
	settings_ex_click({kind = .Folders_Forget_Start})
	pt_lay(1440, 900)
	settings_ex_click({kind = .Folders_Forget_Confirm})
	core.inbox_drain()
	for _ in 0 ..< 20 {
		if !atlas_op_in_flight(.Projects_Forget_Missing) do break
		atlas_ops_poll()
	}
	testing.expectf(t, len(state.settings.forgotten_projects) == 2, "projects_forget_missing forgot 2 (%v)", state.settings.forgotten_projects[:])
	testing.expect_value(t, toast.text, "Removed 2 missing projects from Deckhand's list")
	testing.expect(t, !toast.err, "a success toast after the reply")
	testing.expect_value(t, sp_missing_project_count(), 0)
	pt_lay(1440, 900)
	_, shown = pt_box("sp_forget_start")
	testing.expect(t, !shown, "back at 0: the row hides")
	for p in state.projects do testing.expectf(t, p.id != 2 && p.id != 3, "project %d left the list", p.id)
	kept := false
	for p in state.projects do if p.id == 8 do kept = true
	testing.expect(t, kept, "the project the confirmation did not list stays")
}

// The sidebar's Show hidden view links to the row; the link opens Settings at Folders.
@(test)
settings_polish_sidebar_link_opens_folders :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _ := pt_setup()
	defer pt_teardown(base)
	append(&state.projects, core.Project{id = 2, group = .Projects, cwd = strings.clone(fmt.tprintf("%s/gone", base)), label = strings.clone("gone"), missing = true})
	pt_lay(1440, 900)
	_, shown := pt_box("forgetmissing")
	testing.expect(t, !shown, "not without Show hidden")
	state.sidebar.show_hidden = true
	pt_lay(1440, 900)
	b, ok := pt_box("forgetmissing")
	if !testing.expect(t, ok, "Show hidden: the link shows") do return
	at := [2]f32{b.x + b.width / 2, b.y + b.height / 2}
	clay.SetPointerState(at, false)
	hit := sidebar_hit()
	_, is_link := hit.(Hit_Forget_Missing)
	testing.expect(t, is_link, "the link's hit")
	sidebar_click(hit, at)
	core.inbox_drain()
	testing.expect(t, settings_page_shown(), "Settings opened")
	testing.expect_value(t, spage.section, core.Setting_Section.Sessions)
	testing.expect_value(t, spage.card, "Folders")
	pt_lay(1440, 900)
	_, lit := pt_box("sp_card_focus")
	_, row := pt_box("sp_forget_start")
	testing.expect(t, lit && row, "the Folders card, lit, with its Remove… row")
	clay.SetPointerState({-1, -1}, false)
	// nothing missing: no link
	state.projects[len(state.projects) - 1].missing = false
	settings_page_close()
	core.inbox_drain()
	pt_lay(1440, 900)
	_, shown = pt_box("forgetmissing")
	testing.expect(t, !shown, "no missing project: no link")
}

// Restart without mods asks inline beside its button; Esc and Cancel close it; OK runs it.
@(test)
settings_polish_restart_without_mods_confirms :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _ := pt_setup()
	defer pt_teardown(base)
	pt_fixtures()
	settings_page_open(.Mods)
	core.inbox_drain()
	pt_lay(1440, 900)
	settings_ex_click({kind = .Mod_Restart_Start})
	testing.expect(t, sp_md_confirm_shown(SP_MODS_RESTART_CONFIRM), "it asks")
	testing.expect(t, !state.settings.mods_paused, "nothing ran yet")
	pt_lay(1440, 900)
	cb, cok := pt_box("sp_mod_safe_confirm")
	bb, bok := pt_box("sp_mod_safe")
	testing.expect(t, cok && bok && cb.y >= bb.y && cb.y - (bb.y + bb.height) < 60, "the confirmation right under its button")
	esc := pt_key(.ESCAPE)
	settings_page_key(&esc)
	testing.expect(t, !sp_md_confirm_any() && settings_page_shown(), "Esc closed it")
	settings_ex_click({kind = .Mod_Restart_Confirm})
	testing.expect(t, !state.settings.mods_paused, "OK without the question: nothing")
	settings_ex_click({kind = .Mod_Restart_Start})
	settings_ex_click({kind = .Md_Confirm_Cancel})
	testing.expect(t, !sp_md_confirm_any() && !state.settings.mods_paused, "Cancel: nothing ran")
	settings_ex_click({kind = .Mod_Restart_Start})
	settings_ex_click({kind = .Mod_Restart_Confirm})
	core.inbox_drain()
	for _ in 0 ..< 20 {
		if !atlas_op_in_flight(.Mod_Restart_Safe) do break
		atlas_ops_poll()
	}
	testing.expect(t, state.settings.mods_paused, "restart_without_mods ran: mods paused")
	testing.expect(t, !sp_md_confirm_any(), "the question went")
	pt_lay(1440, 900)
	_, rok := pt_box("sp_mod_resume")
	testing.expect(t, rok, "paused: Resume mods shows")
	settings_ex_click({kind = .Mod_Resume})
	core.inbox_drain()
	testing.expect(t, !state.settings.mods_paused, "Resume mods")
}

// An overlay's Remove and Reject ask inline under its row; Esc closes it; OK sends the command.
@(test)
settings_polish_overlay_confirmations :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, _ := pt_setup()
	defer pt_teardown(base)
	settings_page_open(.Agents)
	core.inbox_drain()
	r := core.run_command(core.Harness_Overlay_Set{harness = .Claude, row_id = "claude", min_version = "9.9.9", why = "test overlay"}, {kind = .UI})
	if !testing.expectf(t, r.ok, "Harness_Overlay_Set: %s", r.error) do return
	sp_overlays_refresh()
	if !testing.expect(t, sp_overlays.loaded && len(sp_overlays.list.overlays) == 1, "one overlay") do return
	pt_lay(1440, 900)
	settings_ex_click({kind = .Overlay_Remove, idx = 0})
	testing.expect_value(t, len(sp_overlays.list.overlays), 1) // asked, not removed
	pt_lay(1440, 900)
	_, cok := pt_box("sp_ov_confirm")
	testing.expect(t, cok && sp_md_confirm_any(), "the confirmation under the row")
	esc := pt_key(.ESCAPE)
	settings_page_key(&esc)
	testing.expect(t, !sp_md_confirm_any(), "Esc closed it")
	testing.expect_value(t, len(sp_overlays.list.overlays), 1)
	// Reject asks too, and its OK sends harness_overlay_approve with reject (refused here: the
	// overlay is not pending; exactly one error toast with the core's text)
	settings_ex_click({kind = .Overlay_Reject, idx = 0})
	testing.expect(t, sp_md_confirm_any(), "Reject asks")
	settings_ex_click({kind = .Overlay_Confirm, idx = 0, idx2 = 0})
	core.inbox_drain()
	sp_sections_tick()
	testing.expect(t, toast.err && strings.contains(toast.text, "not pending"), "reject sent: the core's error in the toast")
	toast_clear()
	// Remove, confirmed: gone
	settings_ex_click({kind = .Overlay_Remove, idx = 0})
	settings_ex_click({kind = .Overlay_Confirm, idx = 0, idx2 = 1})
	core.inbox_drain()
	sp_sections_tick()
	testing.expect_value(t, len(sp_overlays.list.overlays), 0)
	testing.expect_value(t, toast.text, "Harness overlay removed")
}

// The policy editor's Projects ▾ is the one project picker (sp_project_options): missing folders
// left out, the repository's name; Apply writes the scope; Esc closes the editor.
@(test)
settings_polish_policy_picker_and_escape :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base, proj := pt_setup()
	defer {
		if picker_open() do picker_close(cancelled = true)
		pt_teardown(base)
	}
	pt_fixtures()
	append(&state.projects, core.Project{id = 2, group = .Projects, cwd = strings.clone(fmt.tprintf("%s/gone", base)), label = strings.clone("gone"), missing = true})
	settings_page_open(.Policies)
	core.inbox_drain()
	pt_lay(1440, 900)
	settings_ex_click({kind = .Pol_Edit_Start, idx = 3})
	pt_lay(1440, 900)
	settings_ex_click({kind = .Pol_Projects_Pick})
	if !testing.expect(t, picker_open(), "the picker opened") do return
	want := sp_project_options(nil)
	testing.expect_value(t, len(picker.options), len(want))
	for o, i in picker.options do if i < len(want) {
		testing.expect_value(t, o.id, want[i].id)
		testing.expect_value(t, o.label, want[i].label)
	}
	for o in picker.options do testing.expectf(t, !strings.contains(o.id, "gone"), "a missing folder left out (%s)", o.id)
	testing.expect_value(t, picker.empty_all_label, "All projects")
	ids := []string{core.scope_canonical_project(proj, context.temp_allocator)}
	picker.cb.on_apply(ids, picker.cb.user_data)
	picker_close(cancelled = true)
	testing.expect_value(t, tf_text(&sp_pol.projects_field), ids[0])
	// Esc: the field, then the editor (its changes dropped), Settings stays
	pt_lay(1440, 900)
	esc := pt_key(.ESCAPE)
	if spage.active_field != nil do settings_page_key(&esc)
	testing.expect(t, sp_pol.editing, "the editor stays after the field")
	settings_page_key(&esc)
	testing.expect(t, !sp_pol.editing && settings_page_shown(), "Esc closed the editor, Settings stays")
}
