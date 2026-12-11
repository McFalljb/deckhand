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

import "base:runtime"
import "core"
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

// Persistent chrome scroll lists whose scroll position survives temporary hide/show
// (e.g. toggling ⌘B, switching Sessions <-> Files, or opening Settings and returning)
// even while Clay's once-per-layout prune clears closed containers to avoid stale-pointer aliasing.
@(private = "file")
PERSIST_SCROLL_NAMES :: [?]string{"nav", "jobs_list", "deckscroll", "spbody", "upbody", "atlas_tab_scroll", "right"}

// And lists with one Clay id per index (clay.ID(name, i), i < n): each Settings section's
// master-detail list and detail (sp_md_scroll_id, ui_settings_md.odin), across sections and
// hide/show (a file opened from the page, then Show, then ⌘,: where it was).
@(private = "file")
PERSIST_SCROLL_INDEXED :: [?]struct {
	name: string,
	n:    u32,
}{{"sp_md_list", len(core.Setting_Section)}, {"sp_md_detail", len(core.Setting_Section)}}

@(private = "file")
saved_scroll: map[u32][2]f32

@(private = "file")
live_scroll: map[u32]bool

chrome_scroll_forget :: proc(id: clay.ElementId) {
	delete_key(&saved_scroll, id.id)
}

// Call right after clay.EndLayout() so persistent chrome lists remember their scroll offset
// while visible and restore it when they reappear after being hidden.
chrome_scroll_sync :: proc() {
	if clay.GetCurrentContext() == nil do return
	if saved_scroll.allocator.procedure == nil do saved_scroll = make(map[u32][2]f32, 16, runtime.heap_allocator())
	if live_scroll.allocator.procedure == nil do live_scroll = make(map[u32]bool, 16, runtime.heap_allocator())
	for name in PERSIST_SCROLL_NAMES do chrome_scroll_persist(clay.ID(name))
	for l in PERSIST_SCROLL_INDEXED do for i in 0 ..< l.n do chrome_scroll_persist(clay.ID(l.name, i))
}

@(private = "file")
chrome_scroll_persist :: proc(id: clay.ElementId) {
	sc := clay.GetScrollContainerData(id)
	el := clay.GetElementData(id)
	now_live := sc.found && sc.scrollPosition != nil && el.found
	was_live := live_scroll[id.id]
	if now_live {
		if !was_live {
			if pos, has := saved_scroll[id.id]; has && sc.scrollPosition.x == 0 && sc.scrollPosition.y == 0 {
				if sc.contentDimensions.width > 0 {
					max_x := -max(sc.contentDimensions.width - sc.scrollContainerDimensions.width, f32(0))
					sc.scrollPosition.x = clamp(pos.x, max_x, 0)
				} else {
					sc.scrollPosition.x = min(pos.x, f32(0))
				}
				if sc.contentDimensions.height > 0 {
					max_y := -max(sc.contentDimensions.height - sc.scrollContainerDimensions.height, f32(0))
					sc.scrollPosition.y = clamp(pos.y, max_y, 0)
				} else {
					sc.scrollPosition.y = min(pos.y, f32(0))
				}
				if sc.scrollPosition.x != 0 || sc.scrollPosition.y != 0 do app.redraw = true
			}
		}
		if sc.scrollPosition.x != 0 || sc.scrollPosition.y != 0 {
			saved_scroll[id.id] = sc.scrollPosition^
		} else {
			delete_key(&saved_scroll, id.id)
		}
		live_scroll[id.id] = true
	} else {
		live_scroll[id.id] = false
	}
}

// Before a layout (ui_layout): the deltas since the last one, in one Clay update.
chrome_scroll_flush :: proc() {
	if !pending.any {
		// Prune closed scroll containers once per layout so Clay's 100-slot scrollContainerDatas
		// arena never saturates and stale layoutElement pointers cannot alias new containers.
		// Persistent chrome lists preserve their offset across hide/show via chrome_scroll_sync().
		if clay.GetCurrentContext() != nil do clay.UpdateScrollContainers(false, {0, 0}, 1.0 / 60)
		return
	}
	p := pending
	pending = {}
	clay.SetPointerState(p.at, false)
	// Clay's UpdateScrollContainers scrolls one clip element under the pointer: of those, the last in
	// its array (not the innermost), and the once-per-layout prune reorders that array. When it picks
	// a horizontal-only one (an inline ui_text_input inside a vertical list such as nav, spbody, atlas
	// or a Settings detail), the vertical delta is lost: forward it to the innermost enclosing
	// vertical scroller that can scroll, unless Clay moved that one itself (then it would move twice).
	// Settings never nests one vertical scroller in another (ui_settings_md.odin): Clay can't route
	// the wheel between them.
	target: clay.ElementId
	target_y: f32
	if p.delta_px.y != 0 {
		overs := clay.GetPointerOverIds()
		top_clip_idx := -1
		for i := int(overs.length) - 1; i >= 0; i -= 1 {
			sc := clay.GetScrollContainerData(overs.internalArray[i])
			if !sc.found || sc.scrollPosition == nil do continue
			if top_clip_idx == -1 do top_clip_idx = i
			if sc.config.vertical && sc.contentDimensions.height > sc.scrollContainerDimensions.height {
				if top_clip_idx > i {
					target = overs.internalArray[i]
					// as Clay clamps it before applying the wheel
					target_y = clamp(sc.scrollPosition.y, -(sc.contentDimensions.height - sc.scrollContainerDimensions.height), 0)
				}
				break
			}
		}
	}
	clay.UpdateScrollContainers(false, p.delta_px, 1.0 / 60)
	if target.id == 0 do return
	// looked up again: the update's prune moves entries in Clay's array
	if sc := clay.GetScrollContainerData(target); sc.found && sc.scrollPosition != nil && abs(sc.scrollPosition.y - target_y) < 0.01 {
		sc.scrollPosition.y = clamp(target_y + p.delta_px.y * 10, -(sc.contentDimensions.height - sc.scrollContainerDimensions.height), 0)
	}
}
