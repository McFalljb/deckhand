package main

// A native surface's own interior: the bars a tab draws inside the rect the Lua tree placed its
// ui.surface at (ui_tree.odin's .Surface: pane_chrome_layout) and its right-click menus. Only
// what belongs to the surface: a browser tab's toolbar and its find, zoom, download, permission
// and dialog bars (browser_nav.odin, browser_polish.odin, browser_agent.odin,
// browser_annotate.odin), an app tab's bar (app_tab.odin), a terminal's ⌘F find bar
// (term_search.odin) and an editor's toolbar, breadcrumbs, find / replace / go to bars and outline
// (editor_view.odin). Everything else on screen is the Lua tree's (ui/deckhand).
//
// The bars stack at the top of the surface; the rest (pid(p, "terminal")) is where the tab's
// content draws (p.rect: ui_bridge_live_panes). A floating piece over the content (a terminal's
// find bar, a menu, the outline) is a layer of the registry above the surfaces (chrome_layer),
// drawn after them; none takes a hit region, so a press there reaches the window's handlers.

import "core:fmt"
import "core:strings"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// ---- Clay ids of a pane's bars ----

// A Clay id for an element of pane p: slot 0 gives exactly clay.ID(name), so a session with one
// pane keeps every id scripts and tests click; another slot hashes its own label ("name#slot").
pid :: proc(p: ^core.Pane, name: string) -> clay.ElementId {
	return pidi(p, name, 0)
}

// pid for an element that already takes an index (rows, buttons): slot 0 is clay.ID(name, i).
pidi :: proc(p: ^core.Pane, name: string, i: int) -> clay.ElementId {
	slot := p != nil ? p.slot : 0
	if slot == 0 do return clay.ID(name, u32(i))
	return clay.ID(fmt.tprintf("%s#%d", name, slot), u32(i)) // temp: an id lives for its frame
}

@(private = "file")
ids_pane_at: ^core.Pane

// Clay ids from now on are pane p's (pane_chrome_layout, the per-pane handlers); returns the one
// before, for ids_pane_end.
ids_pane_begin :: proc(p: ^core.Pane) -> ^core.Pane {
	old := ids_pane_at
	ids_pane_at = p
	return old
}
ids_pane_end :: proc(old: ^core.Pane) {ids_pane_at = old}

// The pane the bars' ids are for now: the one being laid out or handled, else the focused one.
ids_pane :: proc() -> ^core.Pane {return ids_pane_at != nil ? ids_pane_at : core.focused_pane()}

cid :: proc(name: string, i: u32 = 0) -> clay.ElementId {return pidi(ids_pane(), name, int(i))}

// A pane's element under x, y as the pane shows it: inside its box and its surface's rect.
pane_inside :: proc(p: ^core.Pane, id: clay.ElementId, x, y: f32) -> bool {
	if !inside(id, x, y) do return false
	if p == nil || p.frame.z <= 0 do return true // not laid out yet
	f := p.frame
	return x >= f.x && x < f.x + f.z && y >= f.y && y < f.y + f.w
}

cinside :: proc(name: string, x, y: f32, i: u32 = 0) -> bool {return pane_inside(ids_pane(), cid(name, i), x, y)}

// A bar's width across its pane: grows to it, never past it.
bar_w :: proc() -> clay.SizingAxis {return clay.SizingGrow({max = pane_width()})}

// The width (framebuffer px) of the surface the pane being laid out shows its tab in.
pane_width :: proc() -> f32 {
	if p := ids_pane(); p != nil && p.frame.z > 0 do return p.frame.z
	if app.pane.z > 0 do return app.pane.z
	return ui_win_w
}

// Something over the surfaces has the input: a Lua dialog (its focus), a surface's menu, the
// outline, a mod's prompt. The surfaces' own handlers leave the pointer alone then.
over_overlay :: proc() -> bool {
	return overlay_active() || lua_overlay_focused() || ui_bridge_overlay_active()
}

// ---- a bar's text field ----

@(private = "file")
input_weights: map[u32]u16

// The weight a field's text element was laid out in (its caret: ui_draw_field_cursor).
ui_input_weight :: proc(text_id: clay.ElementId) -> u16 {
	if w, ok := input_weights[text_id.id]; ok do return w
	return WEIGHT_REGULAR
}

// A bar's single-line field: its text clipped and scrolled so the caret shows (the caret and
// selection are drawn after the layout: ui_draw_field_cursor).
ui_text_input_inner :: proc(text_id: clay.ElementId, f: ^Text_Field, placeholder: string, focused: bool, inner_w: f32, weight: u16 = WEIGHT_REGULAR) {
	th := theme()
	w := max(inner_w, px(24))
	if !focused || w <= px(8) {
		f.scroll_x = 0
	} else {
		shown, mlo, mhi := tf_display(f, ime.marked)
		caret := ime.marked != "" ? mlo + clamp(ime.caret, 0, mhi - mlo) : clamp(f.cursor, 0, len(shown))
		cx := text_w(shown[:caret], weight)
		margin := px(CARET_W + 4)
		if cx - f.scroll_x > w - margin do f.scroll_x = cx - (w - margin)
		if cx - f.scroll_x < 0 do f.scroll_x = max(f32(0), cx - px(SP_2))
		f.scroll_x = clamp(f.scroll_x, 0, max(f32(0), text_w(shown, weight) - w + margin))
	}
	if input_weights == nil do input_weights = make(map[u32]u16, 16)
	input_weights[text_id.id] = weight
	if clay.UI(clay.ID("ui_in_clip", text_id.id))({
		layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childAlignment = {y = .Center}},
		clip = {horizontal = true, childOffset = {-f.scroll_x, 0}},
	}) {
		shown, _, _ := tf_display(f, focused ? ime.marked : "")
		if clay.UI(text_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
			if shown == "" && placeholder != "" do clay.TextDynamic(clip(placeholder, w, weight), txt_single(th.text_muted, weight))
			else do clay.TextDynamic(shown, txt_single(th.text, weight))
		}
	}
}

// The focused field of a surface's bar, its text element and its box (the focus widget names it).
surface_focused_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if ed := ui_bridge_modal_editor(ui_bridge_live); ed != nil do return editor_focused_field(ed)
	old := ids_pane_begin(core.focused_pane())
	defer ids_pane_end(old)
	switch state.focus_widget {
	case "browser_url":    return &browser_url_field, cid("br_url_text"), cid("br_url_box") // browser_nav.odin
	case "browser_find":   return &page_find_field, cid("pg_find_text"), cid("pg_find_box") // browser_polish.odin
	case "browser_prompt": return &page_prompt_field, cid("pg_prompt_text"), cid("pg_prompt_box")
	case "term_find":      return term_search_focused_field() // term_search.odin
	case "comment_new":    return &annot_draft_field, cid("annot_draft_text"), cid("annot_draft_box") // browser_annotate.odin
	case "editor_find", "editor_replace", "editor_goto": return editor_focused_field(active_editor()) // editor_view.odin
	}
	return nil, {}, {}
}

// Input for a surface's focused field (surface_focused_field): typing, paste, the caret keys, a
// press in it; a press outside ends editing and goes on. True: taken.
surface_field_event :: proc(e: ^sapp.Event) -> bool {
	f, text_id, box_id := surface_focused_field()
	if f == nil do return false
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0
	before := strings.clone(tf_text(f), context.temp_allocator)
	defer {
		if state.focus_widget == "term_find" && tf_text(f) != before do term_search_query_changed()
		platform_ime_caret_moved()
	}
	#partial switch e.type {
	case .KEY_DOWN:
		app.redraw = true
		if e.modifiers & sapp.MODIFIER_SUPER != 0 {
			#partial switch e.key_code {
			case .A:    if e.modifiers & (sapp.MODIFIER_ALT | sapp.MODIFIER_CTRL) == 0 do tf_select_all(f)
			case .UP:   tf_home(f, shift)
			case .DOWN: tf_end(f, shift)
			case .C, .X, .V, .Z: _ = tf_edit_key(f, e)
			case: return false // the menu bar's shortcuts go on
			}
			return true
		}
		#partial switch e.key_code {
		case .ENTER, .KP_ENTER:
			if state.focus_widget == "comment_new" do annot_draft_add() // the comment bar's Add
		case .ESCAPE:
			if state.focus_widget == "comment_new" do annot_draft_end() // its Cancel
			ui_do(core.Set_Focus{""})
		case .UP:   tf_home(f, shift)
		case .DOWN: tf_end(f, shift)
		case:       _ = tf_edit_key(f, e)
		}
		return true
	case .KEY_UP:
		return true
	case .CHAR:
		if tf_char(f, e) do app.redraw = true
		return true
	case .CLIPBOARD_PASTED:
		tf_insert(f, clipboard_text())
		app.redraw = true
		return true
	case .MOUSE_DOWN:
		app.redraw = true
		if !inside(box_id, e.mouse_x, e.mouse_y) {
			ime_cancel()
			ui_do(core.Set_Focus{""})
			return false
		}
		if ime.marked != "" do return true // the input method owns the caret
		tf_click(f, field_offset_at(f, text_id, e.mouse_x), app.clicks, shift)
		app.field_drag = true
		return true
	case .MOUSE_MOVE:
		if app.field_drag && e.modifiers & sapp.MODIFIER_LMB != 0 {
			tf_drag(f, field_offset_at(f, text_id, e.mouse_x))
			app.redraw = true
			return true
		}
		app.field_drag = false
	case .MOUSE_UP:
		if app.field_drag {
			app.field_drag = false
			return true
		}
	}
	return false
}

// ---- the bars, inside a placed surface ----

// The registry and native input use tab ids. Resolve doc:<id> to the pane
// showing that document before registering it, never to a numerically equal tab.
surface_doc_tab :: proc(cs: ^core.Open_Session, doc: u64) -> u64 {
	if cs == nil || doc == 0 do return 0
	match: u64
	for &p in cs.ide.panes {
		if e := editor_of(p.active); e != nil && u64(e.doc) == doc {
			if p.id == cs.ide.focused_pane do return p.active
			match = p.active
		}
	}
	return match
}

// The pane of the session on screen showing view (a tab id) now: nil when none does.
surface_pane :: proc(view: u64) -> ^core.Pane {
	cs := core.cur_view()
	if cs == nil do return nil
	for &p in core.visible_tree(cs).panes do if p.active == view do return &p
	if t := core.pane_shown(core.session_focused_pane(cs)); t != nil && t.id == view do return core.session_focused_pane(cs)
	return nil
}

// Inside a surface's element (ui_tree.odin, laid out top to bottom): its tab's bars, then the
// content's place (pid(p, "terminal")) with a terminal's floating find bar over it.
pane_chrome_layout :: proc(view: u64) {
	p := surface_pane(view)
	if p == nil {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) {}
		return
	}
	old := ids_pane_begin(p)
	defer ids_pane_end(old)
	// clipped across: a bar wider than a narrow pane hides its end rather than widening the pane
	if clay.UI(pid(p, "pane_bars"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom}, clip = {horizontal = true}}) {
		app_bar_layout(p) // an app tab that exited or stopped drawing (app_tab.odin)
		browser_bar_layout(p) // a browser tab: Back, Forward, Reload / Stop, the URL field, Annotate, its bars (browser_nav.odin)
		editor_bars_layout(p) // toolbar, breadcrumbs, find, replace, go to line, changed on disk (editor_view.odin)
	}
	if clay.UI(pid(p, "terminal"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) {
		if t := pane_view(p); t != nil && t.search.open {
			chrome_layer({pidi(p, "term_find_shadow", 0), pidi(p, "term_find_shadow", 1), pid(p, "term_find_bar")}, .Chrome_Over)
			term_search_bar_layout(p) // the floating ⌘F find bar (term_search.odin)
		}
	}
}

// Where pane p's tab content draws: below its bars, as laid out (else its surface's rect).
pane_content_rect :: proc(p: ^core.Pane) -> ([4]f32, bool) {
	d := clay.GetElementData(pid(p, "terminal"))
	if !d.found || d.boundingBox.width <= 0 || d.boundingBox.height <= 0 do return {}, false
	b := d.boundingBox
	// A crowded tab strip can give Clay's child more width than its clipped
	// surface. Size the grid and the PTY to the part the user can see.
	return uit_meet(p.frame, {b.x, b.y, b.width, b.height}), true
}

// A floating piece of a surface's chrome as a layer of the registry above the surfaces (drawn
// after them); its elements claimed. No hit region: a press there is the window's.
chrome_layer :: proc(ids: []clay.ElementId, layer: Layer) {
	owner := shadow_node(ids[len(ids) - 1])
	layer_open(layer, owner, false, false)
	for id in ids do layer_claim(shadow_node(id))
	layer_close()
}

// The floating pieces of the surfaces' chrome over everything else (ui_bridge_host_overlays):
// a surface's menu, the editor's outline, a terminal link's URL tip. The menu and the outline stay
// in the tree's room, below the confirmation bar (host_bars_h), which nothing may cover.
pane_chrome_overlays :: proc(w, h: f32) {
	top := min(host_bars_h(), h)
	if t, ok := menu.target.(Menu_Editor); ok && t.embedded != nil && !editor_modal_active(t.embedded) do menu_close()
	if menu.open {
		chrome_layer({clay.ID("menu_shadow", 0), clay.ID("menu_shadow", 1), clay.ID("menu")}, layer_of_z(z_for_popover()))
		menu_layout(w, h, top)
	}
	if ed_outline.open {
		chrome_layer({clay.ID("ed_outline_shadow", 0), clay.ID("ed_outline_shadow", 1), clay.ID("ed_outline")}, layer_of_z(z_for_popover()))
		ed_outline_layout(w, h, top)
	}
	chrome_layer({clay.ID("linktip")}, .Tooltip)
	term_link_tip_layout() // a terminal link's URL while ⌘ is held (term_links.odin)
	chrome_layer({clay.ID("prompt_card")}, .Tooltip)
	prompt_rail_card_layout() // a prompt rail dot's card (prompt_rail.odin)
}

// A soft shadow under a floating box: a darker copy of it, a little larger and lower, behind it.
overlay_shadow :: proc(name: string, z: i16) {
	col := theme().shadow
	for layer in 0 ..< 2 {
		spread := px(SHADOW_SPREAD * f32(2 - layer)) // the outer, fainter layer first
		if clay.UI(clay.ID(name, u32(layer)))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}},
			backgroundColor = cc(with_alpha(col, layer == 0 ? 0.5 : 1)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1) + spread),
			floating = {attachTo = .Parent, offset = {0, px(SHADOW_Y)}, expand = {spread, spread}, zIndex = z - 1, pointerCaptureMode = .Passthrough},
		}) {}
	}
}

// ---- a surface's right-click menu ----

Menu_Target :: union {
	Menu_Editor, // the editor's text (editor_view.odin)
	Menu_Browser, // a browser tab's page (right click) or its ⋯ (browser_polish.odin)
	Menu_Term_Link, // a link in a terminal (term_links.odin)
}

Menu :: struct {
	open:     bool,
	target:   Menu_Target,
	at:       [2]f32, // framebuffer px
	anchor:   [4]f32, // what opened it {x, y, w, h} (w = h = 0: a point)
	selected: int, // keyboard selection, -1 = none
}
menu: Menu

menu_open :: proc(target: Menu_Target, at: [2]f32) {
	menu_close()
	menu.target = target
	switch t in target {
	case Menu_Editor:
	case Menu_Browser:
		m := t
		m.link = strings.clone(t.link)
		menu.target = m
	case Menu_Term_Link:
		menu.target = Menu_Term_Link{tab_id = t.tab_id, url = strings.clone(t.url), is_file = t.is_file, line = t.line, anchor = t.anchor != "" ? strings.clone(t.anchor) : ""}
	}
	menu.anchor = {at.x, at.y, 0, 0}
	menu.at = at
	menu.selected = -1
	menu.open = true
	app.redraw = true
}

menu_close :: proc() {
	#partial switch t in menu.target {
	case Menu_Browser: delete(t.link)
	case Menu_Term_Link:
		delete(t.url)
		delete(t.anchor)
	}
	menu.target = nil
	menu.open = false
	app.redraw = true
}

// The menu's rows for its target, now (temp allocator).
menu_items :: proc() -> []core.Menu_Item {
	items := make([dynamic]core.Menu_Item, context.temp_allocator)
	switch t in menu.target {
	case Menu_Editor:
		if t.embedded == nil do editor_menu_items(t.tab_id, &items, t.overflow)
		else if editor_modal_active(t.embedded) do editor_menu_items(t.tab_id, &items, t.overflow, t.embedded)
	case Menu_Browser:   browser_menu_items(t, &items)
	case Menu_Term_Link: term_link_menu_items(t, &items)
	}
	return items[:]
}

// Runs menu row i and closes the menu.
menu_run :: proc(i: int) {
	items := menu_items()
	if i < 0 || i >= len(items) || items[i].sep || items[i].note do return
	it := items[i]
	target := menu.target
	if t, ok := target.(Menu_Editor); ok && t.embedded != nil {
		at := menu.at
		menu_close()
		if editor_modal_active(t.embedded) {
			before := t.embedded.gen
			editor_modal_tool(t.embedded, it.action, it.editor, at)
			ui_bridge_editor_changed(t.embedded, before)
		}
		return
	}
	if it.action != "" {
		menu_close()
		action_run(it.action, it.label)
		return
	}
	if it.editor != .None {
		if t, ok := target.(Menu_Editor); ok do editor_run_action(t.tab_id, it.editor)
	} else if it.copy != "" {
		if win_os.set_clipboard != nil {
			win_os.set_clipboard(it.copy)
			toast_show(fmt.tprintf("Copied: %s", it.copy))
		}
	} else if it.cmd != nil {
		ui_do_menu(it.cmd, it.label)
	} else if l, ok := target.(Menu_Term_Link); ok && l.is_file && it.label == "Open in Deckhand" {
		term_link_open_file(l.tab_id, l.url, l.line, l.anchor)
	}
	menu_close()
}

// Input while a menu is open: the keyboard moves and runs, a click outside closes it. Everything
// is consumed.
menu_event :: proc(e: ^sapp.Event) -> bool {
	#partial switch e.type {
	case .KEY_DOWN:
		app.redraw = true
		#partial switch e.key_code {
		case .ESCAPE:                   menu_close()
		case .UP:                       menu_step(-1)
		case .DOWN, .TAB:               menu_step(1)
		case .ENTER, .KP_ENTER, .SPACE: if menu.selected >= 0 do menu_run(menu.selected)
		}
		return true
	case .MOUSE_MOVE:
		if r := menu_row_at(e.mouse_x, e.mouse_y); r >= 0 && r != menu.selected {
			menu.selected = r
			app.redraw = true
		}
		return true
	case .MOUSE_DOWN:
		if r := menu_row_at(e.mouse_x, e.mouse_y); r >= 0 do menu_run(r)
		else do menu_close() // a click outside only closes it
		return true
	case .KEY_UP, .CHAR, .CLIPBOARD_PASTED, .MOUSE_UP, .MOUSE_SCROLL:
		return true
	}
	return false
}

// The menu row under x, y (-1: none).
menu_row_at :: proc(x, y: f32) -> int {
	for it, i in menu_items() do if !it.note && !it.sep && inside(clay.ID("menurow", u32(i)), x, y) do return i
	return -1
}

@(private = "file")
menu_step :: proc(d: int) {
	items := menu_items()
	if len(items) == 0 do return
	i := menu.selected
	for _ in 0 ..< len(items) {
		i = (i + d + len(items)) %% len(items)
		if !items[i].sep && !items[i].note do break
	}
	menu.selected = i
}

// The open menu, floating at its anchor, above the surfaces, in the window below top.
menu_layout :: proc(w, h, top: f32) {
	th := theme()
	items := menu_items()
	if len(items) == 0 {
		menu_close()
		return
	}
	box_h := px(2 * PAD_OVERLAY)
	need: f32 = 0
	for it in items {
		box_h += it.sep ? px(MENU_SEP_H) : px(MENU_ROW_H)
		if !it.sep do need = max(need, menu_row_need(it))
	}
	box_w := clamp(need + px(2 * PAD_OVERLAY + 2 * PAD_ROW), px(MENU_W), px(MENU_W_MAX))
	a := menu.anchor
	place := place_popover({a.x, a.y - top, a.z, a.w}, box_w, box_h, w, h - top)
	place.y += top
	inner := max(place.w - px(2 * PAD_OVERLAY + 2 * PAD_ROW), px(40))
	z := z_for_popover()
	if clay.UI(clay.ID("menu"))({
		layout = {sizing = {clay.SizingFixed(place.w), place.scrolling ? clay.SizingFixed(place.h) : clay.SizingFit()}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(PAD_OVERLAY))},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		clip = {vertical = place.scrolling},
		floating = {attachTo = .Root, offset = {place.x, place.y}, zIndex = z},
	}) {
		overlay_shadow("menu_shadow", z)
		for it, i in items {
			if it.sep {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MENU_SEP_H))}, childAlignment = {y = .Center}}}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}}, backgroundColor = cc(th.border)}) {}
				}
				continue
			}
			id := clay.ID("menurow", u32(i))
			if it.note {
				if clay.UI(id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MENU_ROW_H))}, padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0}, childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip(it.label, inner, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
				continue
			}
			bg, em := overlay(id, i == menu.selected, inside(id, app.pointer.x, app.pointer.y))
			if clay.UI(id)({
				layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(MENU_ROW_H))}, padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0}, childGap = pu(GAP_INLINE), childAlignment = {y = .Center}},
				backgroundColor = bg,
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				if it.icon != .None do icon(it.icon, mix(th.text_muted, th.text_secondary, em), HARNESS_ICON_SIZE)
				clay.TextDynamic(clip(it.label, max(inner - (menu_row_need(it) - text_w(it.label)), px(24))), txt_single(mix(th.text_secondary, th.text, em)))
				spacer()
				if it.keys != "" do clay.TextDynamic(it.keys, txt_single(th.text_muted, FONT_UI_SMALL))
				if it.check do icon(.Check, th.accent, ICON_SIZE_SM)
			}
		}
	}
}

// A menu row's width without padding: label, then the shortcut or check after a spacer.
@(private = "file")
menu_row_need :: proc(it: core.Menu_Item) -> f32 {
	w := it.note ? text_w(it.label, FONT_UI_SMALL) : text_w(it.label)
	if it.icon != .None do w += px(HARNESS_ICON_SIZE + GAP_INLINE)
	if it.keys != "" do w += text_w(it.keys, FONT_UI_SMALL) + 2 * px(GAP_INLINE)
	if it.check do w += px(ICON_SIZE_SM) + 2 * px(GAP_INLINE)
	return w
}
