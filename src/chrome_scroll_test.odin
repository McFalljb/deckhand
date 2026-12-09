package main

// A trackpad scroll of the left column: macOS sends several wheel events per frame (precise
// deltas, then momentum). The list goes steadily down, never back to the top in between.

import "base:runtime"
import "core:fmt"
import "core:testing"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
cs_ui :: proc() -> bool {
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

@(test)
sidebar_trackpad_scroll_is_monotonic :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State {
		layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true},
	}
	if !testing.expect(t, cs_ui(), "fonts") do return
	for i in 0 ..< 150 do append(&state.projects, core.Project{id = u64(1000 + i), group = .Projects, cwd = fmt.aprintf("/pd-test/p%d", i), label = fmt.aprintf("project %d", i)})
	defer clear(&state.projects)
	_ = ui_layout(1400, 860)
	b := clay.GetElementData(clay.ID("nav")).boundingBox
	if !testing.expect(t, b.height > 0, "the list is laid out") do return
	at := [2]f32{b.x + b.width / 2, b.y + b.height / 2}
	last: f32 = 0
	for frame in 0 ..< 20 { // at most 120 px a frame: within the list (about 4000 px)
		// one to three precise deltas between two frames, as main.odin's event gets them
		wheel := sapp.Event{type = .MOUSE_SCROLL, mouse_x = at.x, mouse_y = at.y, scroll_y = -0.4}
		for _ in 0 ..< 1 + frame % 3 do chrome_scroll_event(&wheel)
		_ = ui_layout(1400, 860)
		d := clay.GetScrollContainerData(clay.ID("nav"))
		if !testing.expect(t, d.found, "the list scrolls") do return
		y := d.scrollPosition.y
		testing.expectf(t, y < last, "frame %d: the offset went on down (%v after %v)", frame, y, last)
		last = y
	}
	// the deltas are applied once, at the next layout: none is left over
	_ = ui_layout(1400, 860)
	testing.expectf(t, clay.GetScrollContainerData(clay.ID("nav")).scrollPosition.y == last, "a layout without the wheel stays put")
}

// The wheel over a text field's horizontal clip inside a vertical list moves the list by one step,
// whichever of the two Clay's array holds last (Clay scrolls that one; the vertical delta is
// forwarded to the list only when Clay didn't move it): never two.
@(test)
chrome_scroll_forward_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, cs_ui(), "fonts") do return
	// 0: nothing; 1: the field alone; 2: the field in the list
	lay :: proc(what: int) {
		clay.SetLayoutDimensions({800, 600})
		chrome_scroll_flush()
		clay.BeginLayout()
		field :: proc() {
			if clay.UI(clay.ID("cs_field"))({layout = {sizing = {clay.SizingFixed(200), clay.SizingFixed(30)}}, clip = {horizontal = true, childOffset = clay.GetScrollOffset()}}) {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(400), clay.SizingFixed(20)}}}) {}
			}
		}
		switch what {
		case 1:
			field()
		case 2:
			if clay.UI(clay.ID("cs_list"))({layout = {sizing = {clay.SizingFixed(300), clay.SizingFixed(300)}, layoutDirection = .TopToBottom}, clip = {vertical = true, childOffset = clay.GetScrollOffset()}}) {
				field()
				if clay.UI()({layout = {sizing = {clay.SizingFixed(300), clay.SizingFixed(3000)}}}) {}
			}
		}
		_ = clay.EndLayout(1.0 / 60)
	}
	for field_first in ([]bool{true, false}) {
		lay(0) // neither is left in Clay's array
		lay(0)
		if field_first do lay(1) // the field's entry made first: the list's comes after it
		for _ in 0 ..< 3 do lay(2)
		b := clay.GetElementData(clay.ID("cs_field")).boundingBox
		y0 := clay.GetScrollContainerData(clay.ID("cs_list")).scrollPosition
		if !testing.expectf(t, b.height > 0 && y0 != nil && y0.y == 0, "field first %v: the list at its top, the field in it", field_first) do continue
		chrome_scroll({b.x + 20, b.y + 10}, {0, -3})
		lay(2)
		y := clay.GetScrollContainerData(clay.ID("cs_list")).scrollPosition.y
		want := -f32(3 * SCROLL_STEP * 10)
		testing.expectf(t, abs(y - want) < 0.5, "field first %v: one step down moves the list to %v (want %v)", field_first, y, want)
	}
}
