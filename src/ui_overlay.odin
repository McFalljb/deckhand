package main

// Unified overlay Z-layers, bounding-box popover placement, overlay predicates,
// top-most Z-layer modal dispatch, and reusable Clay scroll helpers.

import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// ---- explicit Z-layer hierarchy ----

Z_POPOVER       :: i16(8)  // context menus, toolbar popovers, checkout switcher, outline
Z_MODAL         :: i16(20) // palette, shortcuts, setup, job_sheet, action_item, peek
Z_MODAL_PROMPT  :: i16(24) // mod_prompt (renders above job_sheet/setup/action_item if stacked)
Z_MODAL_POPOVER :: i16(30) // popover/menu opened FROM inside any modal
Z_TOAST         :: i16(40) // transient action outcome toast
Z_TOOLTIP       :: i16(50) // hover tooltips and ⌘-hover URL tips

POPOVER_MAX_H_LOGICAL :: f32(380) // caps tall dropdowns so they stay anchored instead of stretching full-screen

// ---- unified overlay predicates ----

// True while any modal sheet/dialog/scrim is open.
modal_open :: proc() -> bool {
	return palette_is_open() || shortcuts_open() || setup_open() || job_sheet_open() || mod_prompt_open() || action_item_open() || peek_is_open()
}

// Single source of truth for whether any floating overlay covers the window/panes.
// Reconciles drawer.odin's over_overlay() and browser_polish.odin's duplicate predicate.
overlay_active :: proc() -> bool {
	return modal_open() || picker_open() || menu.open || ed_outline.open || settings_open() || bell_open()
}

// Z-index for a popover/menu: elevates above any open modal automatically.
z_for_popover :: proc() -> i16 {
	return modal_open() ? Z_MODAL_POPOVER : Z_POPOVER
}

// Top-most Z-layer event dispatch for blocking modal sheets (mod_prompt > modal menu > job_sheet > action_item).
overlay_modal_event :: proc(e: ^sapp.Event) -> bool {
	if !(job_sheet_open() || mod_prompt_open() || action_item_open()) do return false
	#partial switch e.type {
	case .KEY_DOWN, .KEY_UP, .CHAR, .MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL, .CLIPBOARD_PASTED, .FILES_DROPPED:
		if e.type == .KEY_DOWN {
			app.key_in_widget = true
			app.key_taken = false
		}
		if (e.type == .CHAR || e.type == .KEY_UP) && app.key_taken do return true
		if e.type == .FILES_DROPPED do return true
		// Highest Z layer wins:
		// 1. Mod prompt (Z_MODAL_PROMPT = 24) has no child menus; beats pre-existing menus/pickers & lower modals.
		if mod_prompt_open() do return mod_prompt_event(e)
		// 2. Popover/picker/menu opened over another modal (e.g. job_sheet dropdowns at Z_MODAL_POPOVER)
		if picker_open() && modal_open() do return picker_event(e)
		if menu.open && modal_open() do return menu_event(e)
		// 3. Job sheet or Action item (Z_MODAL = 20)
		if job_sheet_open() do return job_sheet_event(e)
		return action_item_event(e)
	}
	return false
}

// ---- bounding-box popover placement ----

Popover_Placement :: struct {
	x, y, w, h: f32,
	flipped:    bool,
	scrolling:  bool,
}

// Places a popover of preferred size `(pref_w, pref_h)` relative to `anchor` = `{x, y, w, h}`
// (use `{pt.x, pt.y, 0, 0}` for pointer/context menus):
//   - Opens below `anchor` when room fits (or below has at least as much room as above).
//   - Flips above `anchor` when tight near the bottom edge.
//   - Caps height at `min(px(380), avail_side_space)` (or custom `max_h` if > 0) so long lists stay anchored.
//   - Clamps horizontally within `[margin, win_w - w - margin]`.
place_popover :: proc(anchor: [4]f32, pref_w, pref_h, win_w, win_h: f32, max_h: f32 = 0) -> Popover_Placement {
	margin := px(SP_2)
	gap := anchor[2] > 0 || anchor[3] > 0 ? px(SP_1) : f32(0)
	cap_h := max_h > 0 ? max_h : px(POPOVER_MAX_H_LOGICAL)

	below_top := anchor[1] + anchor[3] + gap
	space_below := max(f32(0), win_h - below_top - margin)
	space_above := max(f32(0), anchor[1] - gap - margin)

	flipped := false
	avail_h := space_below
	if pref_h > space_below && space_above > space_below {
		flipped = true
		avail_h = space_above
	}
	// Cap height to min(380pt, available space on chosen side); only relax on degenerate tiny windows.
	min_side := min(px(MENU_ROW_H * 2), max(win_h - 2 * margin, px(MENU_ROW_H)))
	limit_h := min(cap_h, max(avail_h, min_side))
	scrolling := pref_h > limit_h + 0.5
	final_h := scrolling ? limit_h : pref_h

	y: f32
	if flipped {
		y = anchor[1] - gap - final_h
	} else {
		y = below_top
	}
	y = clamp(y, margin, max(win_h - final_h - margin, margin))

	final_w := min(pref_w, max(win_w - 2 * margin, px(80)))
	x := clamp(anchor[0], margin, max(win_w - final_w - margin, margin))
	return Popover_Placement{
		x         = x,
		y         = y,
		w         = final_w,
		h         = final_h,
		flipped   = flipped,
		scrolling = scrolling,
	}
}

// Helper to get a Clay element's bounding box as an anchor `[4]f32{x, y, w, h}`.
anchor_of :: proc(id: clay.ElementId, fallback_pt: [2]f32 = {}) -> [4]f32 {
	if clay.GetCurrentContext() != nil {
		if d := clay.GetElementData(id); d.found && (d.boundingBox.width > 0 || d.boundingBox.height > 0) {
			b := d.boundingBox
			return {b.x, b.y, b.width, b.height}
		}
	}
	return {fallback_pt.x, fallback_pt.y, 0, 0}
}

// ---- reusable Clay scroll primitives ----

// Resets a Clay scroll container's scroll position to (0, 0). Call on every menu/popover open.
scroll_reset :: proc(container_id: clay.ElementId) {
	chrome_scroll_forget(container_id)
	if clay.GetCurrentContext() == nil do return
	if sc := clay.GetScrollContainerData(container_id); sc.found && sc.scrollPosition != nil {
		sc.scrollPosition^ = {}
	}
}

// Scrolls `container_id` just enough to keep `row_id` visible inside it (with vertical `pad` px).
scroll_keep_visible :: proc(container_id, row_id: clay.ElementId, pad: f32 = 0) {
	if clay.GetCurrentContext() == nil do return
	row := clay.GetElementData(row_id)
	if row.found do scroll_keep_rect_visible(container_id, row.boundingBox, pad)
}

// Scrolls `container_id` just enough to keep the on-screen rect `r` visible inside it; reports
// whether it scrolled.
scroll_keep_rect_visible :: proc(container_id: clay.ElementId, r: clay.BoundingBox, pad: f32 = 0) -> (moved: bool) {
	if clay.GetCurrentContext() == nil do return false
	sc := clay.GetScrollContainerData(container_id)
	list := clay.GetElementData(container_id)
	if !sc.found || sc.scrollPosition == nil || !list.found do return false
	l := list.boundingBox
	before := sc.scrollPosition.y
	if r.y < l.y + pad {
		sc.scrollPosition.y += (l.y + pad) - r.y
	} else if r.y + r.height > l.y + l.height - pad {
		sc.scrollPosition.y -= (r.y + r.height) - (l.y + l.height - pad)
	}
	// Clamp so we never scroll past top (or bottom once Clay has computed contentDimensions).
	if sc.contentDimensions.height > 0 {
		max_neg := -max(sc.contentDimensions.height - sc.scrollContainerDimensions.height, f32(0))
		sc.scrollPosition.y = clamp(sc.scrollPosition.y, max_neg, 0)
	} else if sc.scrollPosition.y > 0 {
		sc.scrollPosition.y = 0
	}
	return abs(sc.scrollPosition.y - before) > 0.5
}

// Draws a thin vertical scrollbar thumb when `content_h > view_h` (extracted from ui_files.odin).
// `scroll_y` is a positive downward offset in [0, content_h - view_h] (all units framebuffer px).
scroll_thumb :: proc(view_h, content_h, scroll_y: f32, thumb_id: clay.ElementId = {}) {
	if view_h <= 0 || content_h <= view_h + 1 do return
	th := theme()
	track_w := px(FILES_SCROLL_THUMB)
	thumb_h := max(view_h * view_h / content_h, px(24))
	thumb_h = min(thumb_h, view_h)
	range := max(content_h - view_h, f32(1))
	pos := clamp(scroll_y, 0, range) / range
	top_y := (view_h - thumb_h) * pos
	if clay.UI()({layout = {sizing = {clay.SizingFixed(track_w), clay.SizingFixed(view_h)}, layoutDirection = .TopToBottom}}) {
		if top_y > 0.5 {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(top_y)}}}) {}
		}
		decl := clay.ElementDeclaration{
			layout          = {sizing = {clay.SizingGrow(), clay.SizingFixed(thumb_h)}},
			backgroundColor = cc(with_alpha(th.text_muted, 0.55)),
			cornerRadius    = clay.CornerRadiusAll(track_w * 0.5),
		}
		if thumb_id.id != 0 {
			if clay.UI(thumb_id)(decl) {}
		} else {
			if clay.UI()(decl) {}
		}
	}
}

// Draws a thin scrollbar thumb for a live Clay scroll container (reads last frame's metrics).
scroll_thumb_clay :: proc(container_id: clay.ElementId, fallback_view_h: f32 = 0, thumb_id: clay.ElementId = {}) {
	if clay.GetCurrentContext() == nil do return
	sc := clay.GetScrollContainerData(container_id)
	if !sc.found || sc.scrollPosition == nil do return
	vh := sc.scrollContainerDimensions.height > 0 ? sc.scrollContainerDimensions.height : fallback_view_h
	ch := sc.contentDimensions.height
	if ch <= vh + 1 do return
	scroll_thumb(vh, ch, -sc.scrollPosition.y, thumb_id)
}
