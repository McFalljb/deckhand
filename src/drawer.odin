package main

// An overlay (palette, menu, popover, sheet) covers the pointer.
over_overlay :: proc() -> bool {
	return palette_is_open() || menu.open || ed_outline.open || settings_open() || shortcuts_open() || setup_open() || job_sheet_open() || mod_prompt_open() || action_item_open() || peek_is_open()
}
