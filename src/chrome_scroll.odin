package main

// The wheel over the chrome's Clay lists (the left column's Sessions and Files, the right column,
// popovers, sheets, the Deck, Settings): one Clay scroll update per layout.
//
// Clay_UpdateScrollContainers marks every scroll container "not open this frame" and drops the
// ones already so marked: a second call before the next layout drops them all, and the next layout
// starts each list again at the top. A trackpad sends several precise deltas per frame (and its
// momentum after the fingers lift), so the list went down, back to the top, down again: it
// flickered while scrolling down (going up it only ended at the top early). The deltas between two
// layouts are summed here and applied once, at the pointer of the first of them, just before the
// next layout.

import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
pending: struct {
	at:       [2]f32,
	delta_px: [2]f32, // accumulated Clay scrollDelta units (Clay multiplies by 10 internally)
	any:      bool,
}

// A wheel event at `at` (window px) over a Clay list: applied at the next layout.
chrome_scroll :: proc(at: [2]f32, delta: [2]f32) {
	if !pending.any do pending.at = at
	scale := app.dpi > 0 ? app.dpi : 1
	pending.delta_px += delta * SCROLL_STEP * scale
	pending.any = true
}

// The wheel event's own place and deltas, using AppKit precise trackpad point deltas when available.
chrome_scroll_event :: proc(e: ^sapp.Event) {
	info := scroll_info_current()
	if info.valid && info.precise {
		if !pending.any do pending.at = {e.mouse_x, e.mouse_y}
		scale := app.dpi > 0 ? app.dpi : 1
		// Clay_UpdateScrollContainers multiplies scrollDelta by 10 internally (clay.h:4309).
		pending.delta_px += [2]f32{info.delta_x, info.delta_y} * (scale / 10.0)
		pending.any = true
		return
	}
	dx := info.valid ? info.delta_x : e.scroll_x
	dy := info.valid ? info.delta_y : e.scroll_y
	chrome_scroll({e.mouse_x, e.mouse_y}, {dx, dy})
}

// Before a layout (ui_layout): the deltas since the last one, in one Clay update.
chrome_scroll_flush :: proc() {
	if !pending.any {
		// Prune closed scroll containers once per layout so Clay's 100-slot
		// scrollContainerDatas arena never saturates between wheel events.
		if clay.GetCurrentContext() != nil do clay.UpdateScrollContainers(false, {0, 0}, 1.0 / 60)
		return
	}
	p := pending
	pending = {}
	clay.SetPointerState(p.at, false)
	clay.UpdateScrollContainers(false, p.delta_px, 1.0 / 60)
	// Clay's UpdateScrollContainers updates only the single innermost clip element under the pointer.
	// When that element is horizontal-only (e.g. an inline ui_text_input inside a vertical scroll
	// list such as nav/spbody/atlas), vertical scroll deltas were swallowed by it. Forward delta_px.y
	// to the innermost enclosing vertical scroll container that can scroll.
	if p.delta_px.y != 0 {
		overs := clay.GetPointerOverIds()
		top_clip_idx := -1
		top_vert_idx := -1
		top_vert_sc: clay.ScrollContainerData
		for i := int(overs.length) - 1; i >= 0; i -= 1 {
			eid := overs.internalArray[i]
			sc := clay.GetScrollContainerData(eid)
			if !sc.found || sc.scrollPosition == nil do continue
			if top_clip_idx == -1 do top_clip_idx = i
			if sc.config.vertical && sc.contentDimensions.height > sc.scrollContainerDimensions.height {
				top_vert_idx = i
				top_vert_sc = sc
				break
			}
		}
		if top_vert_idx >= 0 && top_clip_idx > top_vert_idx {
			max_neg := -max(top_vert_sc.contentDimensions.height - top_vert_sc.scrollContainerDimensions.height, f32(0))
			top_vert_sc.scrollPosition.y = clamp(top_vert_sc.scrollPosition.y + p.delta_px.y * 10, max_neg, 0)
		}
	}
}
