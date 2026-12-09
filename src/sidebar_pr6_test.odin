package main

// PR 6 (part 2): the sidebars.
// - Left: a hovered session or open row's buttons float over its right end (row_buttons_float): its
//   title keeps every pixel in a narrow (200 pt) column, the buttons stay inside the row, a click on
//   one hits the button, not the row, and the float's gaps keep the row hovered. A parent project
//   row keeps its buttons inline: at 200 and 300 pt (with or without its count and status mark) they
//   stay inside the row, off its "N folders" toggle, which stays clickable.
// - Right: USAGE takes at most USAGE_MAX_FRAC of the sidebar's height (its list scrolls), folds on
//   its own while the tab has open Action items, a click on its header unfolds it there for now
//   (never changing the saved fold), only on that tab (Settings and other tabs leave it be), and
//   that ends once that tab has no open Action item, whether or not it is on screen.

import "base:runtime"
import "core:fmt"
import "core:testing"
import "core"
import clay "../build/clay-odin"

@(private = "file")
sp6_reset :: proc(title: string) -> (sid, pi_tab: u64) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	ui_hover = nil
	usage_peek_tab = 0
	core.platform = {notify = proc(title, body: string) {}}
	p := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/sp6-proj", label = "sp6-proj"}
	append(&state.projects, p)
	state.selected_project = p.id
	s := core.Open_Session{id = core.new_id(), project_id = p.id, pi_session_id = "pi-sp6", cwd = "/tmp/sp6-proj", title = title}
	append(&state.sessions, core.Session{id = "pi-sp6", path = "/tmp/sp6-proj/s.jsonl", title = title})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout = {left_open = true, left_width = core.LEFT_WIDTH_DEFAULT, left_tab = .Sessions, right_open = true, right_width = core.RIGHT_WIDTH_DEFAULT}
	return s.id, s.tabs[0].id
}

// The widest text command inside box b (a row's title).
@(private = "file")
sp6_widest_text :: proc(cmds: clay.ClayArray(clay.RenderCommand), b: clay.BoundingBox) -> (string, f32) {
	best, best_w := "", f32(0)
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		cb := c.boundingBox
		if cb.y < b.y - 1 || cb.y + cb.height > b.y + b.height + 1 || cb.x < b.x - 1 || cb.x > b.x + b.width do continue
		if cb.width > best_w {
			best_w = cb.width
			best = string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length])
		}
	}
	return best, best_w
}

@(test)
pr6_sidebar_hover_buttons_float_without_shrinking_titles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		ui_hover = nil
		core.platform = {}
		state^ = core.State{}
	}
	sid, _ := sp6_reset("A rather long session title that never fits a narrow column at all")
	state.layout.left_width = 200
	cases := [2]struct {
		name:    string,
		row:     clay.ElementId,
		hover:   Hit,
		buttons: []string,
		click:   Hit,
	}{
		{"open row", clay.ID("open", 0), Hit_Open_Row(sid), {"openmore", "openclose"}, Hit_More_Open(sid)},
		{"session row", clay.ID("sess", 0), Hit_Session("pi-sp6"), {"sesspin", "sessmore", "sessclose"}, Hit_More_Session("pi-sp6")},
	}
	for c in cases {
		ui_hover = nil
		cmds := ui_layout(1280, 800)
		row := clay.GetElementData(c.row)
		if !testing.expectf(t, row.found, "%s drawn", c.name) do continue
		title0, w0 := sp6_widest_text(cmds, row.boundingBox)
		ui_hover = c.hover
		for _ in 0 ..< 2 do cmds = ui_layout(1280, 800)
		row = clay.GetElementData(c.row)
		title1, w1 := sp6_widest_text(cmds, row.boundingBox)
		testing.expectf(t, title0 == title1 && abs(w0 - w1) < 0.5, "%s: the title keeps its room on hover (%q %.1f → %q %.1f)", c.name, title0, w0, title1, w1)
		rb := row.boundingBox
		// between the float's edge and its first button: still the row (the float lets the pointer
		// through), so moving across the row never flickers its hover (the sidebar scene's sweep)
		first := clay.GetElementData(clay.ID(c.buttons[0], 0)).boundingBox
		gap_hit := chrome_hit({first.x - 2, first.y + first.height / 2})
		testing.expectf(t, gap_hit == c.hover, "%s: the float's gap keeps the row hovered (%v)", c.name, gap_hit)
		for name, i in c.buttons {
			b := clay.GetElementData(clay.ID(name, 0))
			testing.expectf(t, b.found, "%s: %s floats on hover", c.name, name)
			bb := b.boundingBox
			testing.expectf(t, bb.x >= rb.x - 0.5 && bb.x + bb.width <= rb.x + rb.width + 0.5 && bb.y >= rb.y - 0.5 && bb.y + bb.height <= rb.y + rb.height + 0.5, "%s: %s inside its row", c.name, name)
			if i == len(c.buttons) - 2 || (len(c.buttons) == 2 && i == 0) {
				h := chrome_hit({bb.x + bb.width / 2, bb.y + bb.height / 2})
				testing.expectf(t, h == c.click, "%s: a click on %s hits it (%v)", c.name, name, h)
			}
		}
	}
}

@(test)
pr6_sidebar_hover_keeps_folders_toggle_clickable :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		ui_hover = nil
		core.platform = {}
		state^ = core.State{}
	}
	for with_open in ([2]bool{false, true}) do for n_kids in ([2]int{1, 12}) {
		for lw in ([2]f32{200, 300}) {
			_, _ = sp6_reset("A session")
			state.layout.left_width = lw
			par := core.Project{id = core.new_id(), group = .Projects, cwd = "/tmp/sp6-parent", label = "sp6-parent"}
			append(&state.projects, par)
			for k in 0 ..< n_kids do append(&state.projects, core.Project{id = core.new_id(), group = .Projects, cwd = fmt.tprintf("/tmp/sp6-parent/kid%d", k), label = fmt.tprintf("kid%d", k), parent = par.id})
			if with_open do state.open_sessions[0].project_id = par.id // a count and a mark after the toggle
			where_ := fmt.tprintf("open=%v kids=%d left=%v", with_open, n_kids, lw)
			_ = ui_layout(1280, 800)
			row := -1
			for id, i in drawn.proj do if id == par.id do row = i
			if !testing.expectf(t, row >= 0, "%s: the parent row drawn", where_) do continue
			ui_hover = Hit_Project(par.id)
			for _ in 0 ..< 2 do _ = ui_layout(1280, 800)
			kids := clay.GetElementData(clay.ID("projkids", u32(row)))
			if !testing.expectf(t, kids.found, "%s: the toggle drawn on hover", where_) do continue
			kb := kids.boundingBox
			rb := clay.GetElementData(clay.ID("proj", u32(row))).boundingBox
			inside :: proc(b, r: clay.BoundingBox) -> bool {return b.x >= r.x - 0.5 && b.x + b.width <= r.x + r.width + 0.5}
			testing.expectf(t, inside(kb, rb), "%s: the toggle (%.0f..%.0f) inside the row (%.0f..%.0f)", where_, kb.x, kb.x + kb.width, rb.x, rb.x + rb.width)
			lead := rb.x + px(PAD_ROW + TREE_CHEVRON + GAP_INLINE + KIND_ICON) // past the chevron and folder icon
			hc := chrome_hit({rb.x + px(PAD_ROW + TREE_CHEVRON / 2), kb.y + kb.height / 2})
			testing.expectf(t, hc == Hit(Hit_Project(par.id)), "%s: the chevron is still the row (%v)", where_, hc)
			for name in ([3]string{"projpin", "projnew", "projmore"}) {
				b := clay.GetElementData(clay.ID(name, u32(row)))
				testing.expectf(t, b.found, "%s: %s shown", where_, name)
				bb := b.boundingBox
				testing.expectf(t, inside(bb, rb), "%s: %s (%.0f..%.0f) inside the row (%.0f..%.0f)", where_, name, bb.x, bb.x + bb.width, rb.x, rb.x + rb.width)
				testing.expectf(t, bb.x >= lead - 0.5, "%s: %s (%.0f..) right of the chevron and folder icon (..%.0f)", where_, name, bb.x, lead)
				testing.expectf(t, bb.x >= kb.x + kb.width - 0.5 || bb.x + bb.width <= kb.x + 0.5, "%s: %s (%.0f..%.0f) does not cover the toggle (%.0f..%.0f)", where_, name, bb.x, bb.x + bb.width, kb.x, kb.x + kb.width)
				hb := chrome_hit({bb.x + bb.width / 2, bb.y + bb.height / 2})
				testing.expectf(t, hb != Hit(Hit_Kids(par.id)) && hb != Hit(Hit_Project(par.id)), "%s: a click on %s hits the button (%v)", where_, name, hb)
			}
			h := chrome_hit({kb.x + kb.width / 2, kb.y + kb.height / 2})
			testing.expectf(t, h == Hit(Hit_Kids(par.id)), "%s: a click on the toggle's centre hits it (%v)", where_, h)
		}
	}
}

@(test)
pr6_usage_capped_and_folds_for_open_action_items :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer {
		ui_hover = nil
		usage_peek_tab = 0
		core.platform = {}
		state^ = core.State{}
	}
	_, pi_tab := sp6_reset("Usage")
	now := core.usage_now()
	ws := []core.Usage_Window{{used_percent = 42, window_mins = 300, resets_at = now + 3 * 3600}, {used_percent = 18, window_mins = 10080, resets_at = now + 4 * 86400}}
	accounts := make([dynamic]core.Usage_Account, 0, 12, context.temp_allocator)
	for i in 0 ..< 12 do append(&accounts, core.Usage_Account{key = fmt.tprintf("codex:/a%d", i), home = fmt.tprintf("/a%d", i), label = fmt.tprintf("Account %d", i), status = .Ok, windows = ws, read_at = now - 60})
	state.usage = accounts[:]
	defer state.usage = nil

	for h in ([2]f32{800, 1100}) {
		for _ in 0 ..< 2 do _ = ui_layout(1280, h)
		right := clay.GetElementData(clay.ID("right")).boundingBox
		box := clay.GetElementData(clay.ID("usage_box")).boundingBox
		testing.expectf(t, box.height <= right.height * USAGE_MAX_FRAC + 1, "h=%v: USAGE %.0f ≤ 35%% of %.0f", h, box.height, right.height)
		sc := clay.GetScrollContainerData(clay.ID("usage_list"))
		testing.expectf(t, sc.found && sc.contentDimensions.height > sc.scrollContainerDimensions.height, "h=%v: the accounts scroll inside it", h)
		testing.expectf(t, usage_section_shown, "h=%v: unfolded with no Action items", h)
	}

	bridge := core.Caller{kind = .Panel, tab_id = pi_tab}
	set_items :: proc(t: ^testing.T, bridge: core.Caller, n: int) {
		items := make([dynamic]core.Action_Item_In, 0, 1, context.temp_allocator)
		if n > 0 do append(&items, core.Action_Item_In{id = "ai-1", title = "Pick one", mode = .Open, status = .Open})
		r := core.run_command(core.Action_Items_Set{tab_id = bridge.tab_id, items = items[:]}, bridge)
		testing.expect(t, r.ok, r.error)
	}
	set_items(t, bridge, 1)
	_ = ui_layout(1280, 800)
	testing.expect(t, usage_folded() && !usage_section_shown, "open Action items fold USAGE")
	testing.expect(t, !state.sidebar.folded[.Usage], "without touching the user's fold")
	testing.expect(t, clay.GetElementData(clay.ID("actitem", 0)).found, "the Action item row shows above")

	usage_fold_click()
	core.inbox_drain()
	_ = ui_layout(1280, 800)
	testing.expect(t, !usage_folded() && usage_section_shown, "a header click unfolds it while the items are open")
	testing.expect(t, !state.sidebar.folded[.Usage], "the saved fold is untouched")
	usage_fold_click()
	testing.expect(t, usage_folded(), "and another folds it again")
	usage_fold_click()

	// the peek is this tab's: another session's tab with open items folds it; Settings and coming
	// back keep it
	other := core.Open_Session{id = core.new_id(), project_id = state.projects[0].id, pi_session_id = "pi-sp6b", cwd = "/tmp/sp6-proj", title = "Other"}
	append(&other.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	other.active_tab = other.tabs[0].id
	append(&state.open_sessions, other)
	first := state.current_session
	set_items(t, core.Caller{kind = .Panel, tab_id = other.tabs[0].id}, 1)
	state.current_session = other.id
	_ = ui_layout(1280, 800)
	testing.expect(t, usage_folded(), "another tab with open items: folded")
	settings_page_open(.Appearance)
	_ = ui_layout(1280, 800)
	settings_page_off()
	state.current_session = first
	_ = ui_layout(1280, 800)
	testing.expect(t, !usage_folded(), "back on the tab: still peeked")
	// the peek ends once its tab has no open item, even while another is on screen: a new item
	// there folds USAGE again
	state.current_session = other.id
	_ = ui_layout(1280, 800)
	set_items(t, bridge, 0) // its item answered
	_ = ui_layout(1280, 800)
	set_items(t, bridge, 1) // and a new one
	_ = ui_layout(1280, 800)
	state.current_session = first
	_ = ui_layout(1280, 800)
	testing.expect(t, usage_folded(), "back on the tab with a new item: folded again")
	set_items(t, core.Caller{kind = .Panel, tab_id = other.tabs[0].id}, 0)

	set_items(t, bridge, 0)
	_ = ui_layout(1280, 800)
	testing.expect_value(t, usage_peek_tab, u64(0)) // no open Action items there: the peek ends
	set_items(t, bridge, 1)
	_ = ui_layout(1280, 800)
	testing.expect(t, usage_folded(), "new open Action items fold it again")

	// saved folded: the peek shows it, the saved fold stays and comes back once the items go
	state.sidebar.folded[.Usage] = true
	usage_fold_click()
	core.inbox_drain()
	testing.expect(t, !usage_folded(), "the peek unfolds it")
	testing.expect(t, state.sidebar.folded[.Usage], "the saved fold is untouched")
	set_items(t, bridge, 0)
	_ = ui_layout(1280, 800)
	testing.expect(t, usage_folded(), "the user's own fold again once no item is open")
}
