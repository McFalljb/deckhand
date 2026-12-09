package main

// An overlay (palette, menu, popover, sheet) covers the pointer.
over_overlay :: proc() -> bool {
	return overlay_active()
}
