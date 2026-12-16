package main

// Device-local tools live outside the inspected tree. Neither moving the
// toolbar nor changing the target changes the desk's layout or focus.
import "core:fmt"
import "core:math"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

Inspect_Mode :: enum {Navigate, Annotate, Region}
Inspect_Position :: struct {
	u, v: f32, // fraction of the available space; edges survive window resizes
	set: bool,
}

inspect_bar_box :: proc(w, h: f32) -> [4]f32 {
	margin := px(8)
	width := min(max(0, w - 2*margin), px(inspect.mini ? 184 : 494))
	height := px(inspect.mini ? 42 : 76)
	p := inspect.pos
	if !p.set do p = {0.5, 1, true}
	x := margin + p.u * max(0, w - width - 2*margin)
	y := margin + p.v * max(0, h - height - 2*margin)
	if y < px(38) && x < px(84) do y = px(38)
	if len(state.pending_confirmations) > 0 || quit_notice.shown do y = max(y, px(84))
	return {x, y, width, height}
}

inspect_move_bar :: proc(x, y: f32, release: bool) {
	r := inspect.bar_rect
	margin := px(8)
	fraction :: proc(value, room: f32, snap: bool) -> f32 {
		if room <= 0 do return 0.5
		if snap && min(value, room-value) < px(32) do return value < room/2 ? 0 : 1
		return clamp(value / room, 0, 1)
	}
	inspect.pos = {fraction(x - inspect.grab.x - margin, inspect.window.x - r.z - 2*margin, release),
	               fraction(y - inspect.grab.y - margin, inspect.window.y - r.w - 2*margin, release), true}
	inspect.dragging = !release
}

inspect_generation :: proc() -> u64 {
	if b := ui_bridge_live; b != nil && b.host.cur != nil do return b.host.cur.number
	return 0
}

inspect_status :: proc(sess: ^core.Open_Session) -> string {
	if inspect_generation() > inspect.baseline do return "UI reloaded"
	if sess == nil do return "Not linked"
	for &tab in sess.tabs do if tab.agent == .Working do return "Working"
	for &tab in sess.tabs do if tab.question || tab.waiting do return "Needs you"
	for &tab in sess.tabs do if tab.agent == .Error do return "Error"
	for &tab in sess.tabs do if tab.agent == .Idle do return "Idle"
	return "Linked"
}

INSPECT_ORANGE :: core.Rgba{246, 153, 64, 255}

inspect_control :: proc(key, label: string, width: f32, active := false, disabled := false) {
	th := theme()
	id := clay.ID(key)
	hover := !disabled && inside(id, app.pointer.x, app.pointer.y)
	bg, fg := th.bg_elevated, th.text
	if active {bg, fg = INSPECT_ORANGE, {33, 24, 17, 255}}
	else if hover do bg = mix(bg, fg, 0.12)
	if disabled && !active do fg = th.text_muted
	if clay.UI(id)({layout = {sizing = {clay.SizingFixed(width), clay.SizingFixed(px(28))}, childAlignment = {x = .Center, y = .Center}},
		backgroundColor = cc(bg), cornerRadius = clay.CornerRadiusAll(px(6))}) {
		clay.TextDynamic(clip(label, max(0, width-px(6)), FONT_UI_SMALL), txt_single(fg, FONT_UI_SMALL))
	}
}

inspect_toolbar :: proc(w, h: f32, sess: ^core.Open_Session) {
	th := theme()
	r := inspect_bar_box(w, h)
	inspect.window, inspect.bar_rect = {w, h}, r
	count := core.comments_open_count(sess)
	remote := sess != nil && sess.machine != 0
	locked := inspect.composing || inspect.choosing || inspect.review
	line := clay.LayoutConfig{childGap = pu(4), childAlignment = {y = .Center}}
	if clay.UI(clay.ID("inspect_bar"))({
		layout = {sizing = {clay.SizingFixed(r.z), clay.SizingFixed(r.w)}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(7)), childGap = pu(6)},
		floating = {attachTo = .Root, offset = {r.x, r.y}, zIndex = Z_TOOLTIP},
		backgroundColor = cc(th.bg_elevated), border = {color = cc(mix(th.bg_elevated, th.text, 0.32)), width = clay.BorderOutside(pu(1))},
		cornerRadius = clay.CornerRadiusAll(px(12)),
	}) {
		if clay.UI()({layout = line}) {
			inspect_control("inspect_move", "⠿", px(24))
			if inspect.mini {
				inspect_control("inspect_expand", fmt.tprintf("Inspect · %d  ▴", count), r.z-px(42), true)
			} else {
				mode := inspect.option && inspect.mode == .Navigate ? Inspect_Mode.Annotate : inspect.mode
				unit := (r.z-px(14+24+56+30+5*4))/3
				inspect_control("inspect_navigate", "Navigate", unit, mode == .Navigate, locked)
				inspect_control("inspect_annotate", "Annotate", unit, mode == .Annotate, locked)
				inspect_control("inspect_region", "Region", unit, mode == .Region, locked)
				inspect_control("inspect_collapse", "−", px(30), disabled = locked)
				inspect_control("inspect_exit", "Done", px(56), disabled = inspect.composing)
			}
		}
		if !inspect.mini && clay.UI()({layout = line}) {
			caption := inspect_title(sess)
			room := r.z - px(14+8+114+82)
			if sess != nil {
				status := inspect_status(sess)
				name := clip(caption, max(0, room - text_w(status, FONT_UI_SMALL) - px(42)), FONT_UI_SMALL)
				caption = fmt.tprintf("%s · %s", name, status)
			}
			inspect_control("inspect_dest", fmt.tprintf("%s ▾", caption), room, disabled = inspect.editing != 0)
			review := fmt.tprintf("Review (%d)", count)
			if remote {
				review = "Review remotely"
				for &m in state.machines do if m.no == sess.machine do review = fmt.tprintf("Review on %s", m.name)
			}
			inspect_control("inspect_review", review, px(114), inspect.review, remote || inspect.composing)
			send := !inspect.composing && sess != nil && (remote || count > 0)
			inspect_control("inspect_send", "Send now", px(82), send, !send)
		}
	}
}

inspect_set_mode :: proc(mode: Inspect_Mode) {
	inspect.mode, inspect.hover, inspect.option, inspect.selecting = mode, 0, false, false
	if sapp.isvalid() do sapp.set_mouse_cursor(.DEFAULT)
}

// Store the rectangle in logical window points in the existing bounded UI
// metadata. Never take a screenshot or read pixels from an embedded surface.
inspect_rect :: proc(x, y: f32) -> [4]f32 {
	x, y := clamp(x, 0, inspect.window.x), clamp(y, 0, inspect.window.y)
	a := inspect.start
	return {min(a.x,x), min(a.y,y), math.abs(a.x-x), math.abs(a.y-y)}
}
