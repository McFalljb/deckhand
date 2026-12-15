package main

// The panes on screen (W14: placed by the Lua tree; ui_host_bridge.odin ui_bridge_live_panes sets
// each pane's rect from where the tree placed its tab's surface): which pane an event is for,
// where a tab draws and is sized, the panes' keyboard actions, and drawing them.
//
// Pointer capture: a press belongs to the pane it started in. Until the button is up (or the
// pointer leaves the window, or the window loses focus, or the pane goes) every move and the
// release go to that pane, wherever the pointer is: a selection dragged from pane A over pane B
// keeps selecting in A. Without a button, moves and the wheel go to the pane under the pointer.
// A press in a pane without the keyboard focuses it first (synchronously: the inbox drains
// after the event, too late for this click), then acts there (click-through), on a page or an
// app too.

import "core:fmt"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

Pointer_Capture :: struct {
	pane:   u64, // the pane a press started in (0 = none held)
	window: bool, // the press started outside every pane
}
pointer_capture: Pointer_Capture

// The pane an event at (x, y) is for: the press's pane while one is held, else the pane under
// the point, else the focused one (keys; a point outside every pane).
event_pane :: proc(e: ^sapp.Event) -> ^core.Pane {
	s := core.cur()
	if s == nil {
		// another machine's session: its one pane, whose terminal is a relayed copy
		if v := core.cur_view(); v != nil do return core.session_focused_pane(v)
		return core.focused_pane()
	}
	#partial switch e.type {
	case .MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL, .MOUSE_ENTER, .MOUSE_LEAVE:
		if pointer_capture.pane != 0 {
			if p := core.session_pane(s, pointer_capture.pane); p != nil && !core.pane_zoom_hidden(s, p.id) do return p
			pointer_capture = {} // its pane went, or a zoom hides it (not drawn: nothing to drag in)
		}
		if p := pane_at(e.mouse_x, e.mouse_y); p != nil do return p
	}
	return core.focused_pane()
}

// The pane's tab is on screen: the tree placed its surface in the last layout (surface_rect). A
// pane Atlas's page stands in for is not (ui_bridge_live_panes clears its rects too).
pane_shown :: proc(p: ^core.Pane) -> bool {
	if p == nil do return false
	_, vis := surface_rect(p.active)
	return vis
}

// A press: records its pane (capture) and focuses it when it has not the keyboard.
pane_press :: proc(e: ^sapp.Event) {
	s := core.cur()
	if s == nil || len(core.visible_tree(s).panes) <= 1 do return
	if overlay_active() do return
	p := pane_at(e.mouse_x, e.mouse_y)
	if p == nil {
		pointer_capture = {window = true}
		return
	}
	pointer_capture = {pane = p.id}
	if p.id == core.visible_tree(s).focused_pane do return
	client_call(core.Focus_Pane{pane = p.id}) // now: this same click acts in it
	// the click's own drag must outlive the focus change (drags_follow_focus)
	if tab := core.active_tab(); tab != nil do app.drag_tab = tab.id
	app.redraw = true
}

// The pane the pointer was last over (0: none; a held press's pane while it is held): when it
// moves off it, that pane gets a mouse-leave (a page's hover, an app's Inspect hover).
pointer_pane: u64

pane_pointer_moved :: proc(e: ^sapp.Event) {
	now: u64
	if pointer_capture.pane != 0 && core.pane_zoom_hidden(core.cur(), pointer_capture.pane) do pointer_capture = {} // not drawn
	if pointer_capture.pane != 0 do now = pointer_capture.pane
	else if p := pane_at(e.mouse_x, e.mouse_y); p != nil do now = p.id
	if now == pointer_pane do return
	before := pointer_pane
	pointer_pane = now
	s := core.cur()
	if before == 0 || s == nil do return
	old := core.session_pane(s, before)
	if old == nil do return
	leave := sapp.Event{type = .MOUSE_LEAVE}
	browser_event(old, &leave)
	app_event(old, &leave)
}

// The button is up, the pointer left the window or the window lost focus: no capture.
pane_release :: proc() {pointer_capture = {}}

// Every terminal tab of the session on screen to its pane's rect, hidden ones too, so a tab switch
// never reflows (another machine's too: its core resizes them). A pane another's zoom hides keeps
// its terminals' sizes.
panes_fit_terms :: proc() {
	vs := core.cur_view()
	if vs == nil do return
	for tab in vs.tabs do if tab.has_term && !core.pane_zoom_hidden(vs, tab.pane) {
		r := term_target_rect(tab.id)
		if r.z > 0 do term_fit_rect(tab.id, r.x, r.y, r.z, r.w)
	}
}

// The rect a terminal tab is sized to (framebuffer px): where the tree placed its surface, else
// its pane's, else tab_rect.
term_target_rect :: proc(tab_id: u64) -> [4]f32 {
	s, tab, _ := find_tab(tab_id)
	if s == nil || tab == nil || s.id != state.current_session do return tab_rect(tab_id)
	p := core.pane_of_tab(s, tab_id)
	if p == nil || p.frame.z <= 0 do return tab_rect(tab_id)
	if p.active == tab_id && p.rect.z > 0 do return p.rect // below its bars (pane_chrome.odin)
	return p.frame // the pane's surface: the bars there are the shown tab's
}

pane_editor :: proc(p: ^core.Pane) -> ^Editor {
	if t := core.pane_shown(p); t != nil do return editor_of(t.id)
	return nil
}

pane_browser :: proc(p: ^core.Pane) -> ^Browser {
	if t := core.pane_shown(p); t != nil do return browsers[t.id]
	return nil
}

pane_app :: proc(p: ^core.Pane) -> ^App_Proc {
	if t := core.pane_shown(p); t != nil do return app_of(t.id)
	return nil
}

// Pane p's content rect (framebuffer px): its placed rect, else the window's work area (app.pane).
pane_rect :: proc(p: ^core.Pane) -> [4]f32 {
	if p != nil && p.rect.z > 0 do return p.rect
	return app.pane
}

// The pane of the current session whose content holds the point (framebuffer px), or nil. With
// no pane placed yet: the focused pane.
pane_at :: proc(x, y: f32) -> ^core.Pane {
	s := core.cur()
	if s == nil do return nil
	laid := false
	for &p in core.visible_tree(s).panes {
		if core.pane_zoom_hidden(s, p.id) do continue // another pane's zoom hides it: never hit
		r := p.frame.z > 0 ? p.frame : p.rect
		if r.z <= 0 do continue
		laid = true
		if x >= r.x && y >= r.y && x < r.x + r.z && y < r.y + r.w do return &p
	}
	return laid ? nil : core.session_focused_pane(s)
}

// Where tab `tab_id` is drawn (framebuffer px): where the tree placed its surface; else (another
// session, a pane not placed yet) its pane's place in the panes' area (app.centre), else the work
// area.
tab_rect :: proc(tab_id: u64) -> [4]f32 {
	s, tab, _ := find_tab(tab_id)
	if tab == nil do return app.pane
	p := core.session_pane(s, tab.pane)
	if p != nil && s.id == state.current_session && p.rect.z > 0 do return p.rect // below its bars (pane_chrome.odin)
	if r, vis := surface_rect(tab_id); vis && r.z > 0 do return r
	tree := core.tree_for_pane(s, tab.pane)
	if tree == nil || len(tree.panes) <= 1 || app.centre.z <= 0 do return app.pane
	for r in core.pane_rects(tree, app.centre, px(core.BORDER_W), px(core.PANE_MIN_W), px(core.PANE_MIN_H)) do if r.pane == p.id do return r.rect
	return app.pane
}

// The panes' tabs on screen (a zoom hides the others).
panes_draw :: proc(cs: ^core.Open_Session, t: ^Term_View, typing: bool) {
	for &p in core.visible_tree(cs).panes {
		if core.pane_zoom_hidden(cs, p.id) do continue
		pane_draw(&p, t, typing)
	}
}

// ---- the panes' keys and actions (actions.odin, menubar.odin) ----

// ⌘D ⇧⌘D split, ⌃⌘arrows focus, ⌃⇧⌘arrows move the tab, ⇧⌘W unsplit, ⇧⌘↩ zoom. True: taken.
pane_key :: proc(e: ^sapp.Event) -> bool {
	m := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT | sapp.MODIFIER_ALT | sapp.MODIFIER_CTRL)
	CMD :: sapp.MODIFIER_SUPER
	SH :: sapp.MODIFIER_SHIFT
	CT :: sapp.MODIFIER_CTRL
	id := ""
	#partial switch e.key_code {
	case .D:
		if m == CMD {
			if editor_takes_cmd_d() do return false // focused editable code editor: select next occurrence
			id = "split_right"
		} else if m == CMD | SH do id = "split_down"
	case .W:
		if m == CMD | SH do id = "close_pane"
	case .ENTER, .KP_ENTER:
		if m == CMD | SH do id = "zoom_pane" // ⇧⌘↩: ⌘ chords never reach a terminal's program
	case .LEFT, .RIGHT, .UP, .DOWN:
		names := [4]string{"left", "right", "up", "down"}
		k := e.key_code == .LEFT ? 0 : e.key_code == .RIGHT ? 1 : e.key_code == .UP ? 2 : 3
		if m == CMD | CT do id = fmt.tprintf("focus_pane_%s", names[k])
		else if m == CMD | CT | SH do id = fmt.tprintf("move_tab_%s", names[k])
	}
	if id == "" do return false
	a := action_by_id(id)
	if a == nil do return false
	if _, ok := a.make(); !ok do return false // not here (one pane, Home…): ⌘W's close, the menu bar's
	action_run(id)
	return true
}

pane_split_action :: proc(d: core.Pane_Dir) -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil || len(core.visible_tree(cs).panes) >= core.PANES_MAX do return nil, false
	return core.Split_Pane{direction = d}, true
}

pane_focus_action :: proc(d: core.Pane_Dir) -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil || len(core.visible_tree(cs).panes) <= 1 do return nil, false
	if core.pane_neighbour(cs, core.visible_tree(cs).focused_pane, d) == 0 do return nil, false
	return core.Focus_Pane{direction = core.enum_wire_name(d)}, true
}

pane_move_action :: proc(d: core.Pane_Dir) -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil do return nil, false
	core.session_panes_init(cs)
	tab := core.session_focused_id(cs)
	if tab == 0 do return nil, false
	if n := core.pane_neighbour(cs, core.visible_tree(cs).focused_pane, d); n != 0 do return core.Move_Tab{tab_id = tab, pane = n, index = -1}, true
	if core.pane_tab_count(cs, core.visible_tree(cs).focused_pane) <= 1 || len(core.visible_tree(cs).panes) >= core.PANES_MAX do return nil, false
	return core.Split_Pane{pane = core.visible_tree(cs).focused_pane, direction = d, tab_id = tab}, true
}

// ⇧⌘↩, the menus' Zoom pane / Restore panes: the focused pane's zoom toggles.
pane_zoom_action :: proc() -> (core.Command, bool) {
	cs := core.cur()
	if cs == nil || len(core.visible_tree(cs).panes) <= 1 do return nil, false
	return core.Zoom_Pane{}, true
}

// The current session has a zoomed pane.
pane_zoomed_now :: proc() -> bool {return core.session_zoomed(core.cur()) != 0}
