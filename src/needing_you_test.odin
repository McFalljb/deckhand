package main

// Next needing you (core/needing_you.odin; ⌥⌘A, ⌥⇧⌘A): the order (waiting, then errors, then
// finished and not seen; this Mac, then each online machine, in the order opened), cycling, the
// current session skipped unless it is the only one, offline machines left out, nothing → a toast;
// the command focuses the tab that needs you (and its pane), another machine's through the route a
// click takes; the action in the Window menu and the palette.

import "base:runtime"
import "core:testing"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
nn_reset :: proc() {
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	toast_clear()
}

// Who may send it: as focus_session (the user, scripts, Atlas; never a pi tab); the action in the
// Window menu next to the session stepping, with its shortcuts, and in the palette.
@(test)
needing_you_action_menu_and_authority :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	nn_reset()
	defer nn_reset()
	// the menu bar: Window, after Previous session
	testing.expect_value(t, menubar_keys(menubar_find("next_needing_you")), "⌥⌘A")
	testing.expect_value(t, menubar_keys(menubar_find("prev_needing_you")), "⌥⇧⌘A")
	window: []Bar_Item
	for top in MENUBAR do if top.title == "Window" do window = top.sub
	at := -1
	for it, i in window do if it.action == "prev_session" do at = i
	testing.expect(t, at >= 0 && at + 2 < len(window) && window[at + 1].action == "next_needing_you" && window[at + 2].action == "prev_needing_you", "after the session stepping")
	testing.expect_value(t, menubar_key_action(.A, u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)), "next_needing_you")
	testing.expect_value(t, menubar_key_action(.A, u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT)), "prev_needing_you")
	// always runs (the core says when nothing needs you): listed in the palette
	testing.expect(t, action_ok("next_needing_you") && action_ok("prev_needing_you"))
}
