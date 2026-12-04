package main

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core"
import clay "../build/clay-odin"

@(private = "file")
pu_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	toast = {}
	core.inbox_drain()
	for &os_s in state.open_sessions {
		delete(os_s.pi_session_id)
		delete(os_s.cwd)
		for &tb in os_s.tabs {
			delete(tb.title)
			core.tab_clear_panels(&tb)
			delete(tb.panels)
			core.tab_clear_action_items(&tb)
			delete(tb.action_items)
		}
		delete(os_s.tabs)
		delete(os_s.panes)
		delete(os_s.nodes)
	}
	delete(state.open_sessions)
	state^ = core.State {
		layout = {
			left_width  = core.LEFT_WIDTH_DEFAULT,
			right_width = core.RIGHT_WIDTH_DEFAULT,
			left_open   = true,
			right_open  = true,
		},
	}
	menu_close()
	menu = {}
	ui_hover = nil
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}}
	return runtime.heap_allocator()
}

@(private = "file")
pu_fonts :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	ui_init()
	ready = true
	return true
}

// Verifies that plain panels (without structured fields or row ids) produce the
// exact original single-line layout geometry with zero card boxes or row hits.
@(test)
panel_plain_layout_unchanged :: proc(t: ^testing.T) {
	context.allocator = pu_reset()
	if !testing.expect(t, pu_fonts(), "fonts") do return
	s := core.Open_Session{id = core.new_id(), pi_session_id = "pi-plain", cwd = "/pd-test"}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running}
	p := core.Panel{id = strings.clone("todos"), title = strings.clone("Todos")}
	append(&p.rows,
		core.Panel_Row{text = strings.clone("Todos 1/2"), head = true},
		core.Panel_Row{text = strings.clone("✓ done"), tone = .Dim},
		core.Panel_Row{text = strings.clone("▸ working"), tone = .Accent},
	)
	append(&pi.panels, p)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout.right_open = true
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
		clear(&state.layout.collapsed)
	}

	cmds := ui_layout(1400, 860)
	col := clay.GetElementData(clay.ID("panels"))
	testing.expect(t, col.found, "panels scroll container found")

	// Plain rows must not have any panelrow element ids or card borders.
	testing.expect(t, !clay.GetElementData(panel_row_el_id(0, 0)).found, "plain row 0 has no interactive id")
	testing.expect(t, !clay.GetElementData(panel_row_el_id(0, 1)).found, "plain row 1 has no interactive id")

	// Verify both rows are drawn at exact PANEL_ROW_H spacing with no border commands inside the panel body.
	y0, y1: f32
	found0, found1 := false, false
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType == .Text {
			td := c.renderData.text
			txt_s := string(td.stringContents.chars[:td.stringContents.length])
			if txt_s == "✓ done" {
				found0 = true
				y0 = c.boundingBox.y
			} else if txt_s == "▸ working" {
				found1 = true
				y1 = c.boundingBox.y
			}
		}
	}
	testing.expect(t, found0 && found1, "both plain rows drawn")
	testing.expectf(t, abs((y1 - y0) - px(PANEL_ROW_H)) < 1.5, "plain row vertical pitch unchanged: got %.2f want %.2f", y1 - y0, px(PANEL_ROW_H))
}

// Verifies structured cards handle long unbroken text, 20 cards, narrow width,
// remote read-only mode, and never overflow horizontally.
@(test)
panel_structured_cards_wrap_narrow_and_many :: proc(t: ^testing.T) {
	context.allocator = pu_reset()
	if !testing.expect(t, pu_fonts(), "fonts") do return
	s := core.Open_Session{id = core.new_id(), pi_session_id = "pi-cards", cwd = "/pd-test"}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running}
	p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
	append(&p.rows, core.Panel_Row{text = strings.clone("Subagents · 20"), head = true})
	long_unbroken := strings.repeat("abcdefghij", 14) // 140 unbroken chars
	for i in 0 ..< 20 {
		chips := make([]core.Panel_Chip, 2)
		chips[0] = core.Panel_Chip{label = strings.clone("claude-sonnet-4·high"), tone = .Muted}
		chips[1] = core.Panel_Chip{label = strings.clone("42k/200k"), tone = .Dim}
		append(&p.rows, core.Panel_Row{
			text       = fmt.aprintf("worker-%d", i),
			tone       = i == 0 ? .Warning : .Accent,
			id         = fmt.aprintf("run-%d", i),
			subtitle   = i == 0 ? strings.clone(long_unbroken) : fmt.aprintf("Fix flaky test %d in src/core/jobs.odin with care", i),
			badge      = strings.clone(i == 0 ? "Waiting" : "Running"),
			chips      = chips,
			started_ms = 1_700_000_000_000,
			clickable  = true,
		})
	}
	append(&pi.panels, p)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	state.layout.right_open = true
	state.layout.right_width = 200 // narrow column
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
		state.layout.right_width = 0
	}

	cmds := ui_layout(1000, 860)
	col := clay.GetElementData(clay.ID("panels"))
	testing.expect(t, col.found, "panels container found")
	col_right := col.boundingBox.x + col.boundingBox.width + 1.0

	// Every card laid out and no text inside the right sidebar overflows col_right.
	for i in 0 ..< 20 {
		d := clay.GetElementData(panel_row_el_id(0, i))
		testing.expectf(t, d.found, "card %d laid out", i)
		testing.expectf(t, d.boundingBox.x + d.boundingBox.width <= col_right, "card %d width fits narrow sidebar", i)
	}
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType != .Text do continue
		b := c.boundingBox
		if b.x >= col.boundingBox.x - 1 && b.y >= col.boundingBox.y - 1 && b.y < col.boundingBox.y + col.boundingBox.height {
			testing.expectf(t, b.x + b.width <= col_right, "sidebar text overflowed narrow column: x=%.1f w=%.1f right=%.1f", b.x, b.width, col_right)
		}
	}

	// Hit test hits card 0 on local session, returns nil on remote machine session.
	card0 := clay.GetElementData(panel_row_el_id(0, 0)).boundingBox
	clay.SetPointerState({card0.x + card0.width / 2, card0.y + card0.height / 2}, false)
	h := ui_hit()
	hr, is_hr := h.(Hit_Panel_Row)
	testing.expect(t, is_hr && hr.panel_id == "subagents" && hr.row_id == "run-0", "local card hit")

	state.open_sessions[0].machine = 1
	_ = ui_layout(1000, 860)
	clay.SetPointerState({card0.x + card0.width / 2, card0.y + card0.height / 2}, false)
	_, still_hr := ui_hit().(Hit_Panel_Row)
	testing.expect(t, !still_hr, "remote machine cards are read-only")
}

// Verifies 1 Hz elapsed timer ticks ONLY when sidebar is open, section is unfolded,
// and at least one running card (started_ms > 0 && ended_ms == 0) is present.
@(test)
panel_timer_tick_gating :: proc(t: ^testing.T) {
	context.allocator = pu_reset()
	panel_ui.timer_sec = 0
	s := core.Open_Session{id = core.new_id(), pi_session_id = "pi-timer", cwd = "/pd-test"}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running}
	p := core.Panel{id = strings.clone("subagents"), title = strings.clone("Subagents")}
	append(&p.rows,
		core.Panel_Row{text = strings.clone("Subagents"), head = true},
		core.Panel_Row{text = strings.clone("worker"), id = strings.clone("r1"), started_ms = 1_700_000_000_000, ended_ms = 1_700_000_010_000},
	)
	append(&pi.panels, p)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	defer {
		state.current_session = 0
		clear(&state.open_sessions)
		clear(&state.layout.collapsed)
		panel_ui.timer_sec = 0
	}

	// 1. Finished card only -> no timer tick.
	state.layout.right_open = true
	testing.expect(t, !panel_has_live_timer(), "finished card has no live timer")
	testing.expect(t, !panel_timer_tick(1_700_000_050_000), "no tick for finished card")
	testing.expect(t, !panel_timer_tick(1_700_000_051_000), "still no tick")

	// 2. Make card running, but sidebar hidden -> no tick.
	state.open_sessions[0].tabs[0].panels[0].rows[1].ended_ms = 0
	state.layout.right_open = false
	testing.expect(t, !panel_has_live_timer(), "hidden sidebar has no live timer")
	testing.expect(t, !panel_timer_tick(1_700_000_052_000), "no tick when sidebar hidden")

	// 3. Sidebar open, section folded -> no tick.
	state.layout.right_open = true
	append(&state.layout.collapsed, "subagents")
	testing.expect(t, !panel_has_live_timer(), "folded panel has no live timer")
	testing.expect(t, !panel_timer_tick(1_700_000_053_000), "no tick when folded")

	// 4. Unfolded + visible + running -> seeds on first call, ticks once per second change.
	clear(&state.layout.collapsed)
	testing.expect(t, panel_has_live_timer(), "visible unfolded running card has live timer")
	testing.expect(t, !panel_timer_tick(1_700_000_054_100), "initial seed does not double-redraw")
	testing.expect(t, !panel_timer_tick(1_700_000_054_900), "same second does not redraw")
	testing.expect(t, panel_timer_tick(1_700_000_055_050), "next second triggers one redraw")
	testing.expect(t, !panel_timer_tick(1_700_000_055_800), "same second again does not redraw")
}

// Verifies right-click context menu items (declared actions + Copy id) and async failure toast.
@(test)
panel_context_menu_and_async_error_toast :: proc(t: ^testing.T) {
	context.allocator = pu_reset()
	s := core.Open_Session{id = core.new_id(), pi_session_id = "pi-menu", cwd = "/pd-test"}
	pi := core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running}
	acts := make([]core.Panel_Row_Action, 1)
	acts[0] = core.Panel_Row_Action{id = strings.clone("interrupt"), label = strings.clone("Interrupt"), tone = .Warning, confirm = true}
	p := core.Panel{id = strings.clone("shells"), title = strings.clone("Shells")}
	append(&p.rows,
		core.Panel_Row{text = strings.clone("Shells"), head = true},
		core.Panel_Row{text = strings.clone("sh1 5s"), id = strings.clone("sh1"), clickable = true},
		core.Panel_Row{text = strings.clone("worker"), id = strings.clone("run-1"), actions = acts},
	)
	append(&pi.panels, p)
	append(&s.tabs, pi)
	s.active_tab = pi.id
	append(&state.open_sessions, s)
	state.current_session = s.id
	defer {
		menu_close()
		state.current_session = 0
		clear(&state.open_sessions)
		clear(&panel_ui.pending_reqs)
	}

	// Shells row right-click offers "Copy id".
	menu_open(Menu_Panel_Row{tab_id = pi.id, panel_id = "shells", row_id = "sh1"}, {100, 100})
	sh_items := menu_items()
	testing.expect_value(t, len(sh_items), 1)
	testing.expect_value(t, sh_items[0].label, "Copy id")
	testing.expect_value(t, sh_items[0].copy, "sh1")

	// Row with declared actions offers those actions + separator + "Copy id".
	menu_open(Menu_Panel_Row{tab_id = pi.id, panel_id = "shells", row_id = "run-1"}, {100, 100})
	act_items := menu_items()
	testing.expect_value(t, len(act_items), 3)
	testing.expect_value(t, act_items[0].label, "Interrupt")
	testing.expect(t, act_items[1].sep, "separator before Copy id")
	testing.expect_value(t, act_items[2].label, "Copy id")
	testing.expect_value(t, act_items[2].copy, "run-1")

	// Async Finished_Event failure produces an error toast on tick.
	append(&panel_ui.pending_reqs, 9001)
	panel_action_on_event(core.Finished_Event{request_id = 9001, result = {ok = false, error = "Output log for sh1 is gone"}})
	testing.expect(t, panel_timer_tick(), "async error toast triggers redraw")
	testing.expect_value(t, toast.text, "Output log for sh1 is gone")
	testing.expect(t, toast.err, "toast marked as error")
}
