package main

// Overlay Z-layers (the registry's layers, surface_registry.odin), bounding-box popover placement
// (the tree's menus and popovers, ui_tree.odin) and whether a protected host overlay is open.

import clay "../build/clay-odin"

// ---- explicit Z-layer hierarchy ----

Z_POPOVER       :: i16(8)  // context menus, toolbar popovers, checkout switcher, outline
Z_MODAL         :: i16(20) // palette, shortcuts, setup, job_sheet, action_item, peek
Z_MODAL_PROMPT  :: i16(24) // mod_prompt (renders above job_sheet/setup/action_item if stacked)
Z_MODAL_POPOVER :: i16(30) // popover/menu opened FROM inside any modal
Z_TOAST         :: i16(40) // transient action outcome toast
Z_TOOLTIP       :: i16(50) // hover tooltips and ⌘-hover URL tips

POPOVER_MAX_H_LOGICAL :: f32(380) // caps tall dropdowns so they stay anchored instead of stretching full-screen

// ---- overlay predicates ----

// True while a protected host overlay that takes every input is open (a mod's prompt).
modal_open :: proc() -> bool {
	return mod_prompt_open()
}

// Whether a host overlay covers the window (the panes, a tree tooltip of untrusted code): a mod's
// prompt, a pane's context menu or the editor's outline.
overlay_active :: proc() -> bool {
	return modal_open() || menu.open || ed_outline.open
}

// Z-index for a popover: above an open modal.
z_for_popover :: proc() -> i16 {
	// Above the owning Lua modal, below the host's confirmation layer.
	if t, ok := menu.target.(Menu_Editor); ok && editor_modal_active(t.embedded) do return Z_MODAL_PROMPT - 1
	if ed_outline.open && editor_modal_active(ed_outline.editor) do return Z_MODAL_PROMPT - 1
	return modal_open() ? Z_MODAL_POPOVER : Z_POPOVER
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
