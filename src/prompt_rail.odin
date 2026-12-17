package main

// The prompt rail (docs/GUIDE.md "Prompt rail"): in an agent tab's terminal, a column of dots at
// the right edge, one per prompt the user submitted, vertically centred. Click a dot: the
// terminal scrolls its prompt near the top and the line flashes faintly; hover: a card with its
// time and first words; the wheel over the rail steps a prompt per notch; ⇧⌘↑/↓ step between
// them too (term_search.odin's term_jump_prompt). Settings' "Prompt rail" turns it off.
//
// The marks are the core's (core/prompt_marks.odin): it sends each window's copy the list as
// `term.prompts` at an exact stream offset, rows counted from the bottom of the screen. The copy
// is byte-equal to the core's terminal at that offset, so a tracked reference made there on row
// total-1-from_bottom is the core's row; from then on libghostty moves it through scrolling,
// trims and reflow in step with the core's (prompt_view_message).
//
// At rest the dots are faint (RAIL_REST_ALPHA of text_muted); the pointer near the right edge or
// a scroll wakes the rail (RAIL_AWAKE), and it fades back RAIL_AWAKE_FOR later. The dot of the
// prompt at or above the viewport's top is the accent, larger. A gone mark (trimmed out of the
// scrollback) is a hollow dot that does nothing. Under Reduce motion nothing fades or flashes.

import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:time"
import "core"
import gh "ghostty"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// One mark in a window's copy (prompt_view_message).
View_Prompt :: struct {
	ref:  gh.Tracked_Grid_Ref, // nil: gone
	at:   i64, // submitted, Unix ms
	text: string, // heap
}

SALT_RAIL :: 0x2545f491_00000000 // the flash of a jump's line (flash)

// The rail's own state in a view.
View_Rail :: struct {
	awake:   time.Tick, // last woken (pointer near the edge, a scroll, a step)
	top:     u64, // the viewport's top last drawn (a change wakes it)
	hover:   int, // the dot under the pointer (-1: none)
	press:   int, // the dot a press began on (-1: none)
	acc:     f32, // the wheel over the rail
	jumps:   i64, // jumps made (the flash's stamp)
	flash_y: u64, // the row the last jump flashed (screen)
	applied: int, // term.prompts applied (tests)
}

// ---- marks from the core ----

prompt_view_clear :: proc(v: ^Term_View) {
	for m in v.prompts {
		if m.ref != nil do gh.tracked_grid_ref_free(m.ref)
		delete(m.text)
	}
	clear(&v.prompts)
	v.rail.hover, v.rail.press = -1, -1
}

prompt_view_free :: proc(v: ^Term_View) {
	prompt_view_clear(v)
	delete(v.prompts)
}

// A snapshot replaced v's copy: its marks were the old copy's (the core sends the list again).
prompt_view_snapshot :: proc(v: ^Term_View) {prompt_view_clear(v)}

// `term.prompts` (term_view_json), at the copy's offset: the core sends it after the DATA up to its
// offset and the RESIZEs at it (core/term_stream.odin). At another offset the rows would be
// another copy's: it is dropped (a snapshot brings the list again).
prompt_view_message :: proc(v: ^Term_View, obj: json.Object) {
	off, has := obj["offset"].(json.Integer)
	if !has || off < 0 do return
	if u64(off) != v.offset {
		fmt.eprintfln("Deckhand: prompt marks at offset %d, the window's copy is at %d: dropped", off, v.offset)
		return
	}
	prompt_view_clear(v)
	v.rail.applied += 1
	v.changed = true
	term_view_history_finish(v) // the rows from the bottom count the whole history
	total := core.gt_total_rows(v.gt)
	if list, ok := obj["marks"].(json.Array); ok do for x in list {
		m, mok := x.(json.Object)
		if !mok do continue
		from_bottom := i64(m["from_bottom"].(json.Integer) or_else -1)
		p := View_Prompt {
			at   = i64(m["at"].(json.Integer) or_else 0),
			text = strings.clone(core.cut_utf8(core.one_line(m["text"].(json.String) or_else "", context.temp_allocator), core.PROMPT_TEXT_MAX)),
		}
		// a row above the copy's history (a snapshot sent with less of it) is gone here
		if y := i64(total) - 1 - from_bottom; from_bottom >= 0 && y >= 0 {
			pt := gh.Point{tag = .Screen}
			pt.value.coordinate = {0, u32(y)}
			if gh.terminal_grid_ref_track(v.gt, pt, &p.ref) != .Success do p.ref = nil
		}
		append(&v.prompts, p)
	}
}

// Mark i's row in v's copy (screen); false: gone (or trimmed here).
prompt_view_row :: proc(v: ^Term_View, i: int) -> (y: u64, ok: bool) {
	r := v.prompts[i].ref
	if r == nil do return 0, false
	out: gh.Point_Coordinate
	if gh.tracked_grid_ref_point(r, .Screen, &out) != .Success do return 0, false
	return u64(out.y), true
}

// The marks' rows from the bottom of v's copy (-1: gone; temp): what the core's are (tests).
prompt_view_from_bottom :: proc(v: ^Term_View) -> []i64 {
	out := make([]i64, len(v.prompts), context.temp_allocator)
	total := u64(v.gt != nil ? core.gt_total_rows(v.gt) : 0)
	for _, i in v.prompts {
		y, ok := prompt_view_row(v, i)
		out[i] = ok && y < total ? i64(total - 1 - y) : -1
	}
	return out
}

// ---- when it shows ----

// v's tab is an agent tab with the rail on, its copy on the primary screen.
prompt_rail_applies :: proc(v: ^Term_View) -> bool {
	if v == nil || v.gt == nil || state.settings.prompt_rail_off do return false
	_, tab, _ := find_tab(v.tab_id)
	if tab == nil || !core.prompt_tab(tab) do return false
	screen: gh.Terminal_Screen
	gh.terminal_get(v.gt, .Active_Screen, &screen)
	return screen == .Primary
}

prompt_rail_shown :: proc(v: ^Term_View) -> bool {return len(v.prompts) >= 2 && prompt_rail_applies(v)}

// The rail's centre line and first dot (framebuffer px), and the gap between dots.
@(private = "file")
rail_geom :: proc(v: ^Term_View) -> (cx, y0, gap: f32) {
	n := len(v.prompts)
	cx = v.x + v.w - px(RAIL_INSET)
	room := v.h - 2 * px(RAIL_MARGIN)
	gap = n > 1 ? min(px(RAIL_GAP), room / f32(n - 1)) : 0
	y0 = v.y + v.h / 2 - gap * f32(n - 1) / 2
	return
}

// Dot i's centre (framebuffer px; test mode's `rail`).
prompt_rail_dot :: proc(v: ^Term_View, i: int) -> [2]f32 {
	cx, y0, gap := rail_geom(v)
	return {cx, y0 + f32(i) * gap}
}

// The dot under (x, y), -1 if none: the narrow strip along the rail only.
@(private = "file")
rail_hit :: proc(v: ^Term_View, x, y: f32) -> int {
	if !prompt_rail_shown(v) do return -1
	cx, y0, gap := rail_geom(v)
	if abs(x - cx) > px(RAIL_HIT) / 2 do return -1
	half := max(gap / 2, px(RAIL_DOT_HOVER) / 2)
	i := int((y - y0 + half) / max(gap, 1))
	if gap == 0 do i = 0
	if y < y0 - half || i < 0 || i >= len(v.prompts) do return -1
	return i
}

// The mark whose prompt is at or above the viewport's top (-1: the viewport is above them all).
@(private = "file")
rail_current :: proc(v: ^Term_View, sb: gh.Scrollbar) -> int {
	cur := -1
	for _, i in v.prompts do if y, ok := prompt_view_row(v, i); ok && y <= sb.offset + core.PROMPT_TOP_MARGIN do cur = i
	return cur
}

// ---- drawing ----

// Over the terminal (pane_draw, after term_draw).
prompt_rail_draw :: proc(v: ^Term_View) {
	if v == nil || !prompt_rail_shown(v) do return
	th := theme()
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	now := time.tick_now()
	if sb.offset != v.rail.top {
		if sb.offset + sb.len < sb.total do v.rail.awake = now // a scroll (not the bottom following output)
		v.rail.top = sb.offset
	}
	if v.rail.hover >= 0 && rail_hit(v, app.pointer.x, app.pointer.y) != v.rail.hover do v.rail.hover = -1 // the pointer left (another pane's moves)
	if !in_pane(v, app.pointer.x, app.pointer.y) || app.pointer.x < v.x + v.w - px(RAIL_NEAR) {
		// out of reach
	} else do v.rail.awake = now
	awake := v.rail.awake != {} && time.tick_diff(v.rail.awake, now) < RAIL_AWAKE_FOR
	if awake do shine_frame() // the fade back needs a frame when its time comes
	k := fade(clay.ID("prompt_rail", u32(v.tab_id)), 0, awake ? 1 : 0, awake ? DUR_HOVER : DUR_SWITCH)
	alpha := RAIL_REST_ALPHA + (1 - RAIL_REST_ALPHA) * k

	// the line a jump landed on, washed in the accent and easing out
	if f := flash(v.tab_id ~ SALT_RAIL, v.rail.jumps, DUR_FLASH); f > 0 && v.rail.flash_y >= sb.offset && v.rail.flash_y < sb.offset + sb.len {
		y := v.y + term_pad() + f32(v.rail.flash_y - sb.offset) * font.cell_h
		draw_rect(v.x, y, v.w, font.cell_h, with_alpha(th.accent, RAIL_FLASH_ALPHA * f))
		shine_frame()
	}

	cx, y0, gap := rail_geom(v)
	cur := rail_current(v, sb)
	bg := core.term_colors().bg
	for _, i in v.prompts {
		cy := y0 + f32(i) * gap
		live := v.prompts[i].ref != nil
		if live do if _, ok := prompt_view_row(v, i); !ok do live = false
		d := px(RAIL_DOT)
		col := with_alpha(th.text_muted, alpha)
		if i == cur {
			d = px(RAIL_DOT_CURRENT)
			col = with_alpha(th.accent, max(alpha, RAIL_CURRENT_ALPHA))
		}
		if i == v.rail.hover && live do d = px(RAIL_DOT_HOVER)
		r := clay.CornerRadiusAll(d / 2)
		draw_round_rect(cx - d / 2, cy - d / 2, d, d, r, col)
		if !live { // gone: a ring
			in_d := d - 2 * max(1, app.dpi)
			draw_round_rect(cx - in_d / 2, cy - in_d / 2, in_d, in_d, clay.CornerRadiusAll(in_d / 2), bg)
		}
	}
}

// The hover card: its time and first words, left of the rail (pane_chrome_overlays; "prompt_card").
prompt_rail_card_layout :: proc() {
	v: ^Term_View
	for x in views_on_screen() do if x != nil && x.rail.hover >= 0 && x.rail.hover < len(x.prompts) && prompt_rail_shown(x) {
		v = x
		break
	}
	if v == nil || menu.open do return
	m := v.prompts[v.rail.hover]
	th := theme()
	cx, y0, gap := rail_geom(v)
	when_ := ""
	if m.at > 0 {
		c, _ := core.unix_to_local(m.at / 1000)
		h := c.hour % 12
		when_ = fmt.tprintf("%d:%02d %s", h == 0 ? 12 : h, c.minute, c.hour < 12 ? "AM" : "PM")
	}
	max_w := min(px(RAIL_CARD_W), max(v.w - px(RAIL_INSET + SP_4), px(80)))
	words := m.text
	if words == "" do words = "(no text)"
	label := when_ != "" ? fmt.tprintf("%s · %s", when_, words) : words
	if v.prompts[v.rail.hover].ref == nil do label = fmt.tprintf("%s · scrolled out of the history", label)
	text := strings.clone(clip(label, max_w - px(2 * SP_2), FONT_UI_SMALL), context.temp_allocator)
	w := min(max_w, text_width(text, .UI_Small) + px(2 * SP_2))
	x := max(v.x, cx - px(RAIL_HIT) - w)
	y := clamp(y0 + f32(v.rail.hover) * gap - px(TIP_H) / 2, v.y, v.y + v.h - px(TIP_H))
	if clay.UI(clay.ID("prompt_card"))({
		layout = {sizing = {clay.SizingFit({max = max_w}), clay.SizingFixed(px(TIP_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		floating = {attachTo = .Root, offset = {x, y}, zIndex = Z_TOOLTIP},
	}) {
		clay.TextDynamic(text, txt_single(th.text, FONT_UI_SMALL))
	}
}

// ---- input ----

// The pointer's events over v's pane (main.odin, before the terminal's own): true if the rail
// took it. Only the narrow strip of the dots; a selection drag or a press elsewhere is the
// terminal's.
prompt_rail_event :: proc(v: ^Term_View, e: ^sapp.Event) -> bool {
	if v == nil || over_overlay() do return false
	#partial switch e.type {
	case .MOUSE_MOVE:
		if v.selecting || v.mouse_down {
			v.rail.hover = -1
			return false
		}
		i := rail_hit(v, e.mouse_x, e.mouse_y)
		if i != v.rail.hover {
			v.rail.hover = i
			app.redraw = true
		}
		if i < 0 do return false
		app.pointer = {e.mouse_x, e.mouse_y} // main.odin's own move handling is skipped
		v.rail.awake = time.tick_now()
		cursor := v.prompts[i].ref != nil ? sapp.Mouse_Cursor.POINTING_HAND : .DEFAULT
		if sapp.isvalid() && sapp.get_mouse_cursor() != cursor do sapp.set_mouse_cursor(cursor)
		return true
	case .MOUSE_DOWN:
		i := rail_hit(v, e.mouse_x, e.mouse_y)
		if i < 0 || e.mouse_button != .LEFT do return false
		v.rail.press = i
		return true
	case .MOUSE_UP:
		if v.rail.press < 0 do return false
		i := rail_hit(v, e.mouse_x, e.mouse_y)
		if i == v.rail.press do prompt_rail_go(v, i)
		v.rail.press = -1
		return true
	case .MOUSE_SCROLL:
		if rail_hit(v, e.mouse_x, e.mouse_y) < 0 do return false
		v.rail.acc += e.scroll_y
		if abs(v.rail.acc) >= 1 {
			prompt_rail_jump(v, v.rail.acc > 0 ? -1 : 1, force = true) // up the wheel: earlier prompts
			v.rail.acc = 0
		}
		return true
	}
	return false
}

// Scrolls v so mark i's prompt is PROMPT_TOP_MARGIN rows from the top, and flashes its line.
// A gone mark does nothing.
prompt_rail_go :: proc(v: ^Term_View, i: int) -> bool {
	y, ok := prompt_view_row(v, i)
	if !ok do return false
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	sv := gh.Scroll_Viewport{tag = .Row}
	sv.value.row = uint(core.prompt_top_for(y, sb.total, sb.len))
	gh.terminal_scroll_viewport(v.gt, sv)
	v.rail.jumps += 1
	v.rail.flash_y = y
	v.rail.awake = time.tick_now()
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	v.rail.top = sb.offset
	v.changed = true
	app.redraw = true
	return true
}

// ⇧⌘↑/↓ (delta -1, 1) in an agent tab with marks, and the wheel over the rail: to the prompt
// before or after the viewport's top; past the last one, back to the bottom. False: not this
// tab's (the OSC 133 jump runs instead). force: the rail's own wheel (it shows, so it applies).
prompt_rail_jump :: proc(v: ^Term_View, delta: int, force := false) -> bool {
	if v == nil || (!force && !prompt_rail_applies(v)) do return false
	tops := make([dynamic]u64, 0, len(v.prompts), context.temp_allocator)
	idx := make([dynamic]int, 0, len(v.prompts), context.temp_allocator)
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	for _, i in v.prompts do if y, ok := prompt_view_row(v, i); ok {
		append(&tops, core.prompt_top_for(y, sb.total, sb.len))
		append(&idx, i)
	}
	if len(tops) == 0 do return false
	if j, ok := core.prompt_step(tops[:], sb.offset, delta); ok do return prompt_rail_go(v, idx[j])
	if delta > 0 && sb.offset + sb.len < sb.total { // past the last prompt: the live end
		view_scroll_bottom(v)
		v.rail.awake = time.tick_now()
		app.redraw = true
		return true
	}
	return true // at the first prompt already: nothing further up (the key is still the rail's)
}
