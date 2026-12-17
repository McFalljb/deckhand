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
// The rail sits in the pad right of the cell grid (its hit strip never covers a cell), and yields
// to the terminal when the program tracks the mouse or a modifier is held (⇧-click, ⌘-click).
// At rest the dots are quiet but plainly there (RAIL_REST_ALPHA of text_muted; one prompt is one
// dot); a pointer move near the right edge
// or a scroll wakes the rail, and it fades back RAIL_AWAKE_FOR later (or at once when the pointer
// leaves the window): one frame is asked for then (prompt_rails_tick), and a fade asks for frames
// only while it moves (rail_fade, on the frame's own clock), so an idle window draws nothing. The
// dot of the prompt at or above the viewport's top is the accent, larger. A gone mark (trimmed
// out of the scrollback) is a hollow dot that does nothing. Under Reduce motion nothing fades or
// flashes. A snapshot's marks above the history decoded so far wait for the decoder (no forced
// decode: prompt_view_decoded).

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:strings"
import "core:time"
import "core"
import gh "ghostty"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// One mark in a window's copy (prompt_view_message).
View_Prompt :: struct {
	ref:  gh.Tracked_Grid_Ref, // nil: gone (or waiting)
	wait: i64, // > 0: its row is this many rows above v.rail.anchor, in history not decoded yet
	at:   i64, // submitted, Unix ms
	text: string, // heap
}

SALT_RAIL :: 0x2545f491_00000000 // the flash of a jump's line (flash)

// The rail's own state in a view.
View_Rail :: struct {
	awake:   time.Tick, // last woken (pointer near the edge, a scroll, a step)
	sleep:   time.Tick, // when the awake period ends: one frame then for the fade back ({} = none due)
	stepped: bool, // a trackpad gesture over the rail already stepped (one prompt per gesture)
	anchor:  gh.Tracked_Grid_Ref, // row 0 when the list came with history still to decode
	top:     u64, // the viewport's top last drawn (a change wakes it)
	hover:   int, // the dot under the pointer (-1: none)
	press:   int, // the dot a press began on (-1: none)
	acc:     f32, // the wheel over the rail
	jumps:   i64, // jumps made (the flash's stamp)
	flash_y: u64, // the row the last jump flashed (screen)
	applied: int, // term.prompts applied (tests)
	fade_from, fade_to, fade_value: f32, // the rest-to-awake fade (rail_fade)
	fade_t0: time.Tick,
}

// Marks' rows resolved from their tracked references (resource counter: once per mark a draw).
rail_rows_resolved: int

// ---- marks from the core ----

prompt_view_clear :: proc(v: ^Term_View) {
	for m in v.prompts {
		if m.ref != nil do gh.tracked_grid_ref_free(m.ref)
		delete(m.text)
	}
	clear(&v.prompts)
	if v.rail.anchor != nil do gh.tracked_grid_ref_free(v.rail.anchor)
	v.rail.anchor = nil
	v.rail.hover, v.rail.press = -1, -1
}

prompt_view_free :: proc(v: ^Term_View) {
	prompt_view_clear(v)
	delete(v.prompts)
}

// v's copy goes (a snapshot replaces it): its marks' references first, while it is alive (the
// core sends the list again after the snapshot).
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
	// the rows from the bottom count the whole history at the offset; a snapshot's still being
	// decoded (prepended above, newest first) is not forced: a mark above what is decoded waits,
	// as rows above row 0 now (an anchor there), and is placed when the decoder ends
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
			p.ref = view_track_row(v, u64(y))
		} else if from_bottom >= 0 && v.dec != nil {
			if v.rail.anchor == nil do v.rail.anchor = view_track_row(v, 0)
			if v.rail.anchor != nil do p.wait = -y
		}
		append(&v.prompts, p)
	}
}

// The snapshot's history is all decoded (term_view_stream.odin): the marks waiting above it go on
// their rows, or are gone if the history did not reach them.
prompt_view_decoded :: proc(v: ^Term_View) {
	a := v.rail.anchor
	if a == nil do return
	v.rail.anchor = nil
	out: gh.Point_Coordinate
	ok := gh.tracked_grid_ref_point(a, .Screen, &out) == .Success
	gh.tracked_grid_ref_free(a)
	for &m in v.prompts do if m.wait > 0 {
		if y := i64(out.y) - m.wait; ok && y >= 0 do m.ref = view_track_row(v, u64(y))
		m.wait = 0
	}
	v.changed = true
}

@(private = "file")
view_track_row :: proc(v: ^Term_View, y: u64) -> gh.Tracked_Grid_Ref {
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, u32(y)}
	ref: gh.Tracked_Grid_Ref
	if gh.terminal_grid_ref_track(v.gt, pt, &ref) != .Success do return nil
	return ref
}

// Mark i's row in v's copy (screen); false: gone (or trimmed here).
prompt_view_row :: proc(v: ^Term_View, i: int) -> (y: u64, ok: bool) {
	rail_rows_resolved += 1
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

prompt_rail_shown :: proc(v: ^Term_View) -> bool {return len(v.prompts) >= 1 && prompt_rail_applies(v)} // one prompt is a dot too

// The rail's centre line and first dot (framebuffer px), and the gap between dots.
rail_geom :: proc(v: ^Term_View) -> (cx, y0, gap: f32) {
	n := len(v.prompts)
	cx = (rail_left(v) + v.x + v.w) / 2 // the middle of the pad right of the grid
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

// The grid's right edge: the rail is right of it, in the pad (never over a cell).
@(private = "file")
rail_left :: proc(v: ^Term_View) -> f32 {return min(v.x + term_pad() + f32(v.cols) * font.cell_w, v.x + v.w)}

// The dot under (x, y), -1 if none: the narrow strip along the rail only, in the pad; the
// nearest dot, within half the gap (at the ends, the hover dot's radius if that is more).
rail_hit :: proc(v: ^Term_View, x, y: f32) -> int {
	if !prompt_rail_shown(v) do return -1
	cx, y0, gap := rail_geom(v)
	if x < rail_left(v) || x >= v.x + v.w || abs(x - cx) > px(RAIL_HIT) / 2 do return -1
	n := len(v.prompts)
	i := gap > 0 ? int(math.round((y - y0) / gap)) : 0
	i = clamp(i, 0, n - 1)
	half := max(gap / 2, px(RAIL_DOT_HOVER) / 2)
	if abs(y - (y0 + f32(i) * gap)) > half do return -1
	return i
}

// Each mark's row in v's copy, resolved once (-1: gone or trimmed here), and the mark whose prompt
// is at or above the viewport's top (-1: the viewport is above them all). A draw's one pass.
rail_rows :: proc(v: ^Term_View, sb: gh.Scrollbar) -> (rows: []i64, cur: int) {
	rows = make([]i64, len(v.prompts), context.temp_allocator)
	cur = -1
	for _, i in v.prompts {
		y, ok := prompt_view_row(v, i)
		rows[i] = ok ? i64(y) : -1
		if ok && y <= sb.offset + core.PROMPT_TOP_MARGIN do cur = i
	}
	return
}

// ---- drawing ----

// The rail wakes (a pointer move near the edge, a scroll, a step): RAIL_AWAKE_FOR from now, and
// one frame asked for then (prompt_rails_tick) for the fade back.
@(private = "file")
rail_wake :: proc(v: ^Term_View, now: time.Tick) {
	if v.rail.sleep == {} do app.redraw = true // asleep: the fade in starts (awake: nothing new to draw)
	v.rail.awake = now
	v.rail.sleep = time.tick_add(now, RAIL_AWAKE_FOR)
}

// The frame loop (main.odin's frame): true once a rail's awake period ended (its fade back
// starts: fade asks for the frames while it moves). The rails ask for no other frame.
prompt_rails_tick :: proc(now: time.Tick) -> bool {
	due := false
	for _, v in term_views do if v.rail.sleep != {} && time.tick_diff(v.rail.sleep, now) >= 0 {
		v.rail.sleep = {}
		due = true
	}
	return due
}

// The pointer left the window or the window lost focus: no hover, no press, the rails fade back
// now (one frame starts it; the fade asks for the rest).
prompt_rails_reset :: proc() {
	for _, v in term_views {
		if v.rail.hover >= 0 || v.rail.awake != {} do app.redraw = true
		v.rail.hover, v.rail.press, v.rail.stepped = -1, -1, false
		v.rail.awake, v.rail.sleep = {}, {}
	}
}

// Any pointer move (main.odin's event, before anything takes it): a hovered dot no longer under
// the pointer lets go at once, whichever pane or part of the window the move went to, so the next
// layout has no card for it.
prompt_rails_pointer :: proc(x, y: f32) {
	for _, v in term_views do if v.rail.hover >= 0 && rail_hit(v, x, y) != v.rail.hover {
		v.rail.hover = -1
		app.redraw = true
	}
}

// v's rail opacity toward target (0 rest, 1 awake) at now, easing out over dur; while it moves a
// frame is asked for (shine_frame). Under Reduce motion it jumps.
@(private = "file")
rail_fade :: proc(v: ^Term_View, now: time.Tick, target: f32, dur: time.Duration) -> f32 {
	r := &v.rail
	if r.fade_to != target do r.fade_from, r.fade_to, r.fade_t0 = r.fade_value, target, now
	if state.settings.reduce_motion || r.fade_t0 == {} {
		r.fade_value = target
		return target
	}
	k := f32(time.duration_seconds(time.tick_diff(r.fade_t0, now)) / time.duration_seconds(dur))
	if k >= 1 {
		r.fade_value, r.fade_t0 = target, {}
	} else {
		e := 1 - (1 - k) * (1 - k) * (1 - k) // ease-out cubic
		r.fade_value = r.fade_from + (r.fade_to - r.fade_from) * e
		shine_frame()
	}
	return r.fade_value
}

// What a draw of v's rail reads and changes, at now: its opacity (0..1 over the rest's). A scroll
// since the last draw wakes it; nothing here asks for another frame.
prompt_rail_update :: proc(v: ^Term_View, now: time.Tick) -> f32 {
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	if sb.offset != v.rail.top {
		if sb.offset + sb.len < sb.total do rail_wake(v, now) // a scroll (not the bottom following output)
		v.rail.top = sb.offset
	}
	awake := v.rail.awake != {} && time.tick_diff(v.rail.awake, now) < RAIL_AWAKE_FOR
	k := rail_fade(v, now, awake ? 1 : 0, awake ? DUR_HOVER : DUR_SWITCH)
	return RAIL_REST_ALPHA + (1 - RAIL_REST_ALPHA) * k
}

// Over the terminal (pane_draw, after term_draw).
prompt_rail_draw :: proc(v: ^Term_View) {
	if v == nil || !prompt_rail_shown(v) do return
	th := theme()
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	alpha := prompt_rail_update(v, time.tick_now())

	// the line a jump landed on, washed in the accent and easing out
	if f := flash(v.tab_id ~ SALT_RAIL, v.rail.jumps, DUR_FLASH); f > 0 && v.rail.flash_y >= sb.offset && v.rail.flash_y < sb.offset + sb.len {
		y := v.y + term_pad() + f32(v.rail.flash_y - sb.offset) * font.cell_h
		draw_rect(v.x, y, v.w, font.cell_h, with_alpha(th.accent, RAIL_FLASH_ALPHA * f))
		shine_frame()
	}

	cx, y0, gap := rail_geom(v)
	rows, cur := rail_rows(v, sb)
	bg := core.term_colors().bg
	for _, i in v.prompts {
		cy := y0 + f32(i) * gap
		live := rows[i] >= 0 || (v.prompts[i].ref == nil && v.prompts[i].wait > 0) // waiting for the decoder: not gone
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

// The view whose hovered dot shows its card; nil when none, or when something covers the panes
// (a menu, the palette, Settings, a dialog: over_overlay, as for the rail's events).
prompt_rail_card_view :: proc(views: []^Term_View) -> ^Term_View {
	if menu.open || over_overlay() do return nil
	for x in views do if x != nil && x.rail.hover >= 0 && x.rail.hover < len(x.prompts) && prompt_rail_shown(x) do return x
	return nil
}

// The hover card: its time and first words, left of the rail (pane_chrome_overlays; "prompt_card").
prompt_rail_card_layout :: proc() {
	v := prompt_rail_card_view(views_on_screen())
	if v == nil do return
	m := v.prompts[v.rail.hover]
	th := theme()
	cx, y0, gap := rail_geom(v)
	when_ := ""
	if m.at > 0 {
		c, _ := core.unix_to_local(m.at / 1000)
		h := c.hour % 12
		when_ = fmt.tprintf("%d:%02d %s", h == 0 ? 12 : h, c.minute, c.hour < 12 ? "AM" : "PM")
	}
	max_w := min(px(RAIL_CARD_W), max(v.w - px(RAIL_HIT + SP_4), px(80)))
	words := m.text
	if words == "" do words = "(no text)"
	label := when_ != "" ? fmt.tprintf("%s · %s", when_, words) : words
	if v.prompts[v.rail.hover].ref == nil && v.prompts[v.rail.hover].wait == 0 do label = fmt.tprintf("%s · scrolled out of the history", label)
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
// took it. Only the narrow strip of the dots in the pad right of the grid, a left press and its
// release, the wheel; never while something covers the panes, the program tracks the mouse, a
// modifier is held (⇧-click extends a selection, ⌘-click opens a link) or a drag runs.
prompt_rail_event :: proc(v: ^Term_View, e: ^sapp.Event) -> bool {
	if v == nil do return false
	if over_overlay() {
		v.rail.hover, v.rail.press = -1, -1
		return false
	}
	#partial switch e.type {
	case .MOUSE_MOVE:
		if in_pane(v, e.mouse_x, e.mouse_y) && e.mouse_x >= v.x + v.w - px(RAIL_NEAR) && prompt_rail_shown(v) {
			rail_wake(v, time.tick_now()) // near the edge: the rail wakes (a move, not a draw)
		}
		if v.selecting || v.mouse_down || !rail_yields_not(v, e) {
			if v.rail.hover >= 0 do app.redraw = true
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
		cursor := v.prompts[i].ref != nil ? sapp.Mouse_Cursor.POINTING_HAND : .DEFAULT
		if sapp.isvalid() && sapp.get_mouse_cursor() != cursor do sapp.set_mouse_cursor(cursor)
		return true
	case .MOUSE_DOWN:
		v.rail.press = -1
		if e.mouse_button != .LEFT || !rail_yields_not(v, e) do return false
		i := rail_hit(v, e.mouse_x, e.mouse_y)
		if i < 0 do return false
		v.rail.press = i
		return true
	case .MOUSE_UP:
		if e.mouse_button != .LEFT || v.rail.press < 0 do return false
		i := rail_hit(v, e.mouse_x, e.mouse_y)
		if i == v.rail.press do prompt_rail_go(v, i)
		v.rail.press = -1
		return true
	case .MOUSE_SCROLL:
		return prompt_rail_scroll(v, e, scroll_info_current())
	}
	return false
}

// Neither a program tracking the mouse nor a modifier held: the pointer may be the rail's.
@(private = "file")
rail_yields_not :: proc(v: ^Term_View, e: ^sapp.Event) -> bool {
	mods := u32(sapp.MODIFIER_SHIFT | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SUPER)
	return !app_tracks_mouse(v) && e.modifiers & mods == 0
}

// The wheel over the rail: one prompt per notch of a wheel, one per trackpad gesture (its
// momentum coasts on nothing); a horizontal scroll and one the rail yields are the terminal's.
prompt_rail_scroll :: proc(v: ^Term_View, e: ^sapp.Event, info: Native_Scroll_Info) -> bool {
	if !rail_yields_not(v, e) || rail_hit(v, e.mouse_x, e.mouse_y) < 0 do return false
	dy := info.valid ? info.delta_y : e.scroll_y
	step :: proc(v: ^Term_View, dy: f32) {prompt_rail_jump(v, dy > 0 ? -1 : 1, force = true)} // up the wheel: earlier prompts
	if info.valid && info.precise {
		// a gesture's phases first, a zero-delta one too (MAY_BEGIN, ENDED): the next one steps again
		if info.phase & (NATIVE_SCROLL_PHASE_BEGAN | NATIVE_SCROLL_PHASE_MAY_BEGIN) != 0 do v.rail.acc, v.rail.stepped = 0, false
		defer if info.phase & (NATIVE_SCROLL_PHASE_ENDED | NATIVE_SCROLL_PHASE_CANCELLED) != 0 do v.rail.acc, v.rail.stepped = 0, false
		if info.momentum_phase != NATIVE_SCROLL_PHASE_NONE do return true
		if dy == 0 do return info.delta_x == 0 // a sideways swipe is the terminal's
		if !v.rail.stepped {
			v.rail.acc += dy
			if abs(v.rail.acc) * max(app.dpi, 1) >= font.cell_h { // a row's travel
				step(v, v.rail.acc)
				v.rail.stepped = true
			}
		}
		return true
	}
	if dy == 0 do return false // sideways
	if (v.rail.acc > 0 && dy < 0) || (v.rail.acc < 0 && dy > 0) do v.rail.acc = 0
	v.rail.acc += dy
	if abs(v.rail.acc) >= 1 { // a notch: one prompt, however far the wheel says it went
		step(v, v.rail.acc)
		v.rail.acc = 0
	}
	return true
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
	rail_wake(v, time.tick_now())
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
		rail_wake(v, time.tick_now())
		return true
	}
	return true // at the first prompt already: nothing further up (the key is still the rail's)
}
