package main

// The Settings master-detail layout (ui_settings_md.odin), measured with a test-only section that
// uses it (120 rows, a 400-line body): at 2560×1410, 1440×900, 1000×700 and 800×600, the sidebar
// open and closed, at scale 1 and 2, the page body does not scroll, no pane is taller than the
// window, the pinned header's actions and its inline confirmation sit inside the body, a narrow
// body shows one pane with ← Back, the width stays capped, the selected row is kept in view.
// Then Esc's order (field, confirmation, drawer, narrow detail, search, back), ↑/↓, ⌘F, the
// section switch, the nav at the smallest window and the list's scroll across hide and show.
// Under a temp HOME: the user's real files are never read.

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
MD_ROWS :: 120

@(private = "file")
md_demo: struct {
	sel:      int,
	filter:   Text_Field,
	drawer:   bool, // the section's own drawer (its Esc hook closes it)
	body:     string,
	step_n:   int,
	frames0:  u64, // core.app_frames_called before md_setup
}

@(private = "file")
md_demo_step :: proc(d: int) {
	md_demo.step_n += 1
	md_demo.sel = clamp(md_demo.sel + d, 0, MD_ROWS - 1)
	sp_md_selected()
}

@(private = "file")
md_demo_escape :: proc() -> bool {
	if !md_demo.drawer do return false
	md_demo.drawer = false
	return true
}

@(private = "file")
md_demo_section :: proc(w: f32) {
	th := theme()
	md := sp_md_begin(w, {step = md_demo_step, filter = &md_demo.filter, filter_text = clay.ID("md_demo_q_text"), filter_box = clay.ID("md_demo_q_box"), escape = md_demo_escape})
	if sp_md_row(md) {
		if sp_md_list(md) {
			ui_text_input({box_id = clay.ID("md_demo_q_box"), text_id = clay.ID("md_demo_q_text"), field = &md_demo.filter, placeholder = "Filter…", focused = sp_field_focused(&md_demo.filter), width = md.list_inner_w, height = ROW_H, radius = RADIUS_SM, weight = FONT_UI_SMALL})
			if sp_md_scroll(.List) {
				for i in 0 ..< MD_ROWS {
					rid := clay.ID("md_demo_row", u32(i))
					if clay.UI(rid)({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(40))}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}}}) {
						clay.TextDynamic(fmt.tprintf("item-%03d", i), txt_single(th.text))
					}
					if i == md_demo.sel do sp_md_keep_selected(rid)
				}
			}
		}
		name := fmt.tprintf("item-%03d", md_demo.sel)
		if sp_md_detail(md, name) {
			confirm := Sp_Md_Confirm{text = fmt.tprintf("Delete %s? It moves to Archived; you can restore it.", name), ok_label = "Delete", ok = {kind = .None, idx = 2}}
			actions := []Sp_Md_Action{
				{id = clay.ID("md_demo_save"), label = "Save", hit = {kind = .None, idx = 1}, primary = true},
				{id = clay.ID("md_demo_revert"), label = "Revert", hit = {kind = .None, idx = 3}},
				{id = clay.ID("md_demo_del"), label = "Delete…", hit = {kind = .None, idx = 4}, warn = true},
			}
			sp_md_header(md, name, {{"Active", th.done}, {"Atlas learned", th.accent}}, actions, sp_md_confirm_shown("delete") ? &confirm : nil)
			if sp_md_scroll(.Detail, SP_2) {
				if md_demo.drawer do clay.Text("A drawer", txt_single(th.text))
				for j in 0 ..< 60 do clay.TextDynamic(fmt.tprintf("Setting %d", j), txt_single(th.text_secondary))
				sp_long_text(clay.ID("md_demo_body"), md_demo.body, md.detail_inner_w) // long text last
			}
		}
	}
}

@(private = "file")
md_setup :: proc() -> (base: string) {
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	ui_hover = nil
	deck = {cards = deck.cards}
	spage.on, spage.sel, spage.section = false, -1, .Appearance
	sp_edit_end()
	sp_clear_active_field()
	when ODIN_TEST do sp_md_reset() // the window files are in the app build too: the hook is test-only
	tf_set(&spage.search, "")
	state.settings.reduce_motion = true
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base = fmt.aprintf("%s/dh-spmd-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	proj := fmt.tprintf("%s/code/proj", base)
	os.make_directory_all(fmt.tprintf("%s/.pi/agent", home))
	os.make_directory_all(proj)
	os.set_env("HOME", home)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("XDG_CONFIG_HOME")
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

	b := strings.builder_make()
	for i in 0 ..< 400 do fmt.sbprintf(&b, "%d. Run `./scripts/step-%d.sh --check` and verify the output mentions step %d before continuing.\n", i + 1, i, i)
	md_demo.body = strings.to_string(b)
	md_demo.sel, md_demo.drawer, md_demo.step_n = 0, false, 0
	tf_set(&md_demo.filter, "")
	sp_md_demo, sp_md_demo_section = md_demo_section, .Skills
	// layout only, nothing on disk changes: the page's rows built once, as between the app's frames
	// (sp_rows_now builds them at every layout until a frame has run)
	md_demo.frames0 = core.app_frames_called
	core.app_frames_called = max(md_demo.frames0, 1)
	sp_rows.built = false
	return
}

@(private = "file")
md_teardown :: proc(base: string) {
	core.app_frames_called = md_demo.frames0
	sp_rows.built = false
	sp_md_demo = nil
	sp_md_confirm_close()
	spage.on = false
	sp_clear_active_field()
	delete(md_demo.body)
	md_demo.body = ""
	os.remove_all(base)
}

@(private = "file")
md_box :: proc(name: string, idx := -1) -> (clay.BoundingBox, bool) {
	d := clay.GetElementData(idx >= 0 ? clay.ID(name, u32(idx)) : clay.ID(name))
	return d.boundingBox, d.found && d.boundingBox.height > 0
}

@(private = "file")
md_within :: proc(b, v: clay.BoundingBox) -> bool {
	e :: 0.5
	return b.x >= v.x - e && b.y >= v.y - e && b.x + b.width <= v.x + v.width + e && b.y + b.height <= v.y + v.height + e
}

// Lays out a few times (the last layout's boxes feed keep-in-view and the persisted scrolls).
@(private = "file")
md_lay :: proc(w, h: f32, loc := #caller_location) {
	_ = ui_settle(w, h, 4, loc)
}

@(test)
settings_md_layout_measured :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base := md_setup()
	defer {
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		md_teardown(base)
	}
	settings_page_open(.Skills)
	core.inbox_drain()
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
				// back to the list, the first row, nothing open
				sp_md_back()
				sp_md_confirm_close()
				md_demo.sel = 0
				md_lay(w, h)
				body, ok := md_box("spbody")
				if !testing.expectf(t, ok, "%s: spbody", where_) do continue
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("spbody")).found && md_within(body, win), "%s: the page body %v does not scroll", where_, body)
				row, rok := md_box("sp_md_row")
				testing.expectf(t, rok && md_within(row, body), "%s: the row %v inside the body %v", where_, row, body)
				testing.expectf(t, row.width <= px(SP_MD_MAX_W) + 0.5, "%s: the width cap (%v)", where_, row.width)
				wide := row.width >= px(SP_MD_NARROW)
				lp, lok := md_box("sp_md_listpane")
				dp, dok := md_box("sp_md_detailpane")
				testing.expectf(t, lok, "%s: the list shows", where_)
				testing.expectf(t, lp.height <= h && md_within(lp, body), "%s: the list pane %v fits the body %v", where_, lp, body)
				lsc := clay.GetScrollContainerData(sp_md_scroll_id(.List))
				testing.expectf(t, lsc.found && lsc.contentDimensions.height > lsc.scrollContainerDimensions.height, "%s: the 120 rows scroll in their pane", where_)
				if !wide {
					testing.expectf(t, !dok, "%s: narrow: the list alone", where_)
					// a click on a row: the detail alone, with ← Back
					md_demo.sel = 119
					sp_md_selected()
					md_lay(w, h)
					_, lok = md_box("sp_md_listpane")
					dp, dok = md_box("sp_md_detailpane")
					testing.expectf(t, !lok && dok, "%s: narrow: the detail alone", where_)
					bb, bok := md_box("sp_md_back")
					testing.expectf(t, bok && md_within(bb, body), "%s: ← Back in view", where_)
				} else {
					testing.expectf(t, dok, "%s: wide: both panes", where_)
					_, bok := md_box("sp_md_back")
					testing.expectf(t, !bok, "%s: wide: no ← Back", where_)
					// the last row picked: kept in view in its pane
					md_demo.sel = 119
					sp_md_selected()
					md_lay(w, h)
					r, rk := md_box("md_demo_row", 119)
					lv, _ := md_box("sp_md_list", int(sp_md_demo_section))
					testing.expectf(t, rk && md_within(r, lv), "%s: row 120 %v kept in view in %v", where_, r, lv)
				}
				dp, dok = md_box("sp_md_detailpane")
				if !testing.expectf(t, dok, "%s: the detail", where_) do continue
				testing.expectf(t, dp.height <= h && md_within(dp, body) && md_within(dp, win), "%s: the detail pane %v fits the body %v", where_, dp, body)
				for id in ([]string{"md_demo_save", "md_demo_revert", "md_demo_del"}) {
					b, bok := md_box(id)
					testing.expectf(t, bok && md_within(b, dp), "%s: %s %v in the pinned header, in view", where_, id, b)
				}
				dsc := clay.GetScrollContainerData(sp_md_scroll_id(.Detail))
				testing.expectf(t, dsc.found && dsc.contentDimensions.height > dsc.scrollContainerDimensions.height, "%s: the detail scrolls on its own", where_)
				// the long text in the detail's own scroll, last: at the detail's end its bottom is in view
				testing.expectf(t, dsc.found && dsc.contentDimensions.height > 400 * px(10), "%s: all 400 lines in the detail's scroll (%v)", where_, dsc.contentDimensions.height)
				testing.expectf(t, !clay.GetScrollContainerData(clay.ID("md_demo_body")).found, "%s: the long text has no scroll of its own", where_)
				if dsc.found do dsc.scrollPosition.y = -1e7
				md_lay(w, h)
				box, xok := md_box("md_demo_body")
				dv, _ := md_box("sp_md_detail", int(sp_md_demo_section))
				testing.expectf(t, xok && box.height > 400 * px(10) && box.y + box.height <= dv.y + dv.height + 0.5 && dv.y + dv.height - (box.y + box.height) < px(SP_3), "%s: at the detail's end, the long text %v ends it (%v)", where_, box, dv)
				// scrolled down, then Delete…: the confirmation in the pinned header, in view
				sp_md_confirm_open("delete")
				md_lay(w, h)
				for id in ([]string{"sp_md_confirm", "sp_md_confirm_ok", "sp_md_confirm_no", "md_demo_del"}) {
					b, bok := md_box(id)
					testing.expectf(t, bok && md_within(b, body) && md_within(b, win), "%s: %s %v in view with the confirmation open", where_, id, b)
				}
				body, _ = md_box("spbody")
				testing.expectf(t, md_within(body, win), "%s: still no page scroll", where_)
				// the layout audit: nothing overflows or overlaps
				cmds := ui_layout(w, h)
				for p in audit(cmds, where_, w, h = h) do testing.expectf(t, false, "%s", p)
			}
		}
	}
}

@(private = "file")
md_key :: proc(k: sapp.Keycode, mods: u32 = 0) -> sapp.Event {
	return {type = .KEY_DOWN, key_code = k, modifiers = mods}
}

// Esc closes the innermost thing first: a field, the inline confirmation, the section's drawer,
// the narrow detail (back to the list, the selection kept), the search, then Settings itself.
// An Atlas drawer Settings draws (Skills' Remove) closes before Settings does (it closed it).
@(test)
settings_md_escape_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base := md_setup()
	defer md_teardown(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	W, H :: 800, 600
	md_lay(W, H)
	testing.expect(t, sp_md_filter_box_found(), "the narrow list shows its filter")
	sp_focus_field(&md_demo.filter, clay.ID("md_demo_q_text"), clay.ID("md_demo_q_box"))
	md_lay(W, H)
	esc := md_key(.ESCAPE)
	testing.expect(t, settings_page_key(&esc), "Esc taken")
	testing.expect(t, spage.active_field == nil, "1: the field")
	testing.expect(t, settings_page_shown(), "1: Settings stays")
	md_demo.sel = 40
	sp_md_selected()
	md_lay(W, H)
	sp_md_confirm_open("delete")
	md_demo.drawer = true
	md_lay(W, H)
	settings_page_key(&esc)
	testing.expect(t, !sp_md_confirm_any(), "2: the confirmation")
	testing.expect(t, md_demo.drawer, "2: the drawer stays")
	settings_page_key(&esc)
	testing.expect(t, !md_demo.drawer, "3: the drawer")
	testing.expect(t, sp_md_showing_detail(), "3: the detail stays")
	md_lay(W, H)
	settings_page_key(&esc)
	testing.expect(t, !sp_md_showing_detail(), "4: back to the list")
	testing.expect_value(t, md_demo.sel, 40)
	md_lay(W, H)
	r, rok := md_box("md_demo_row", 40)
	lv, _ := md_box("sp_md_list", int(sp_md_demo_section))
	testing.expectf(t, rok && md_within(r, lv), "the selected row %v in view in %v", r, lv)
	tf_set(&spage.search, "dock")
	md_lay(W, H)
	settings_page_key(&esc)
	testing.expect_value(t, tf_text(&spage.search), "")
	testing.expect(t, settings_page_shown(), "5: the search, Settings stays")
	md_lay(W, H)
	settings_page_key(&esc)
	core.inbox_drain()
	md_lay(W, H)
	testing.expect(t, !settings_page_shown(), "6: Settings closes")

	// Cancel closes the confirmation too
	settings_page_open(.Skills)
	core.inbox_drain()
	md_lay(1440, 900)
	sp_md_confirm_open("delete")
	md_lay(1440, 900)
	sp_md_click({kind = .Md_Confirm_Cancel})
	testing.expect(t, !sp_md_confirm_any(), "Cancel closes the confirmation")

	// Skills (today's, not master-detail): Esc with the Remove drawer open closes the drawer
	sp_md_demo = nil
	atlas_page.drawer = Atlas_Drawer_Skill_Remove{kind = strings.clone("deckhand"), name = strings.clone("skill-001"), expected_version = 2}
	md_lay(1440, 900)
	testing.expect(t, settings_page_key(&esc), "Esc taken")
	testing.expect(t, atlas_page.drawer == nil, "the Remove drawer closed")
	testing.expect(t, settings_page_shown(), "Settings stays")
	settings_page_key(&esc)
	core.inbox_drain()
	md_lay(1440, 900)
	testing.expect(t, !settings_page_shown(), "then Settings closes")
}

@(private = "file")
sp_md_filter_box_found :: proc() -> bool {
	_, ok := md_box("md_demo_q_box")
	return ok
}

// ↑/↓ move the list's selection (also from its filter), ⌘F gives the filter the keyboard (from
// the narrow detail: the list first); another section starts over; the list keeps its scroll
// across another section and back, and across Settings closing and opening.
@(test)
settings_md_keys_and_scroll :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base := md_setup()
	defer md_teardown(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	md_lay(1440, 900)
	down, up := md_key(.DOWN), md_key(.UP)
	settings_page_key(&down)
	settings_page_key(&down)
	settings_page_key(&up)
	testing.expect_value(t, md_demo.sel, 1)
	testing.expect_value(t, md_demo.step_n, 3)
	// ⌘F while the page has the keyboard (main.odin's widget_event), then ↓ from the filter
	state.focus_widget = "settings_page"
	cmd_f := md_key(.F, sapp.MODIFIER_SUPER)
	testing.expect(t, widget_event(&cmd_f), "⌘F taken")
	testing.expect(t, spage.active_field == &md_demo.filter, "⌘F: the list's filter")
	md_lay(1440, 900)
	settings_page_key(&down)
	testing.expect_value(t, md_demo.sel, 2)
	sp_clear_active_field()
	// narrow: ↑/↓ stay in the list; a click shows the detail; ⌘F goes back to the list's filter
	md_lay(800, 600)
	settings_page_key(&down)
	testing.expect(t, !sp_md_showing_detail(), "↓ stays in the list")
	sp_md_selected()
	md_lay(800, 600)
	testing.expect(t, sp_md_showing_detail(), "a click: the detail")
	settings_page_key(&down)
	testing.expect_value(t, md_demo.sel, 3) // not stepped from the detail
	testing.expect(t, widget_event(&cmd_f), "⌘F taken")
	testing.expect(t, !sp_md_showing_detail() && spage.active_field == &md_demo.filter, "⌘F: the list and its filter")
	sp_clear_active_field()
	state.focus_widget = ""
	// a section without the layout: ⌘F does what it did (nothing), ↑/↓ step the nav
	settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Appearance)})
	md_lay(1440, 900)
	state.focus_widget = "settings_page"
	testing.expect(t, widget_event(&cmd_f), "⌘F still taken")
	testing.expect(t, spage.active_field == nil, "no filter there")
	state.focus_widget = ""
	settings_page_key(&down)
	testing.expect(t, spage.sel >= 0, "↓ steps the page's items")
	// the list's scroll: kept across another section and back, and across closing and opening
	settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Skills)})
	md_lay(1440, 900)
	lsc := clay.GetScrollContainerData(sp_md_scroll_id(.List))
	if !testing.expect(t, lsc.found, "the list") do return
	lsc.scrollPosition.y = -px(1200)
	md_lay(1440, 900)
	settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Appearance)})
	md_lay(1440, 900)
	settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Skills)})
	md_lay(1440, 900)
	lsc = clay.GetScrollContainerData(sp_md_scroll_id(.List))
	testing.expectf(t, lsc.found && abs(lsc.scrollPosition.y + px(1200)) < 1, "the list's scroll kept (%v)", lsc.scrollPosition.y)
	esc := md_key(.ESCAPE)
	settings_page_key(&esc)
	core.inbox_drain()
	md_lay(1440, 900)
	testing.expect(t, !settings_page_shown(), "closed")
	settings_page_open(.Skills)
	core.inbox_drain()
	md_lay(1440, 900)
	lsc = clay.GetScrollContainerData(sp_md_scroll_id(.List))
	testing.expectf(t, lsc.found && abs(lsc.scrollPosition.y + px(1200)) < 1, "the list's scroll kept across closing (%v)", lsc.scrollPosition.y)
}

// Every section stays reachable in the nav at the smallest windows: with the sidebar open at
// 800×600 all rows show without scrolling the nav; a short window's rows are shorter, never under
// SEGMENT_H, and below that the nav scrolls.
@(test)
settings_md_nav_fits_small_windows :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base := md_setup()
	defer {
		app.dpi = 1
		fonts_apply(theme_font_config(theme()), 1)
		md_teardown(base)
	}
	sp_md_demo = nil
	settings_page_open(.Appearance)
	core.inbox_drain()
	for scale in ([]f32{1, 2}) {
		app.dpi = scale
		fonts_apply(theme_font_config(theme()), scale)
		for size in ([][2]f32{{800, 600}, {1440, 900}}) {
			w, h := size[0] * scale, size[1] * scale
			md_lay(w, h)
			nav, ok := md_box("spnav")
			if !testing.expect(t, ok, "the nav") do continue
			rows := 0
			for it, k in spage.items {
				if it.do_ != .Nav do continue
				rows += 1
				b, bok := md_box("spi", k)
				testing.expectf(t, bok && md_within(b, nav), "%v at scale %v: %v's row %v inside the nav %v", size, scale, it.section, b, nav)
				testing.expectf(t, b.height >= px(SEGMENT_H) - 1, "%v: rows at least SEGMENT_H (%v)", size, b.height)
				if size[1] >= 900 do testing.expectf(t, abs(b.height - px(POPOVER_ROW_H)) < 1, "a tall window: full rows (%v)", b.height)
			}
			testing.expect_value(t, rows, len(core.Setting_Section)) // and This project
		}
		// shorter still: the rows at SEGMENT_H, the rest a scroll away
		md_lay(800 * scale, WINDOW_MIN_H * scale)
		sc := clay.GetScrollContainerData(clay.ID("spnav"))
		testing.expect(t, sc.found && sc.config.vertical, "the nav scrolls")
		if b, ok := md_box("spi", 0); ok do testing.expectf(t, abs(b.height - px(SEGMENT_H)) < 1, "the shortest rows (%v)", b.height)
	}
}

// A resize keeps the selected row in view: the window gets shorter, then narrower, and the row
// picked near the list's end stays inside the list's viewport, without another pick.
@(test)
settings_md_resize_keeps_selected :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	base := md_setup()
	defer md_teardown(base)
	settings_page_open(.Skills)
	core.inbox_drain()
	state.layout.left_open = false // both panes at every size below
	md_lay(1440, 900)
	md_demo.sel = 60
	sp_md_selected()
	md_lay(1440, 900)
	for size in ([][2]f32{{1440, 900}, {1440, 600}, {1100, 600}, {1440, 1100}, {1100, 700}}) {
		md_lay(size[0], size[1])
		r, rok := md_box("md_demo_row", 60)
		lv, _ := md_box("sp_md_list", int(sp_md_demo_section))
		testing.expectf(t, rok && md_within(r, lv), "%v: the selected row %v in view in %v", size, r, lv)
	}
	testing.expect_value(t, md_demo.sel, 60)
}
