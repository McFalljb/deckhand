package main

// The Attention view's relation a transcript cannot state; tests/ui/attention.ui and
// tests/cmd/attention.cmd hold the rest.

import "core:fmt"
import "core:testing"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// Many rows in a short window: ↓ to the last one scrolls it into the list's view.
@(test)
attention_keyboard_row_scrolls_into_view :: proc(t: ^testing.T) {
	tk_window_reset()
	context.allocator = core.tk_state(t)
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer ui_tr_reset()
	state.layout.left_open = true
	state.sidebar.view = .Attention
	for i in u64(0) ..< 40 do core.tr_session(1000 + i * 10, fmt.tprintf("Job %d", i), fmt.tprintf("%d:working:%dm", 1001 + i * 10, 40 - i))
	filter_focus()
	core.inbox_drain()
	ev := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	for _ in 0 ..< 40 {
		_ = ui_layout(1200, 500)
		widget_event(&ev)
	}
	for _ in 0 ..< 3 do _ = ui_layout(1200, 500)
	nav := clay.GetElementData(clay.ID("nav")).boundingBox
	for sid, i in drawn.open do if sid == attention_sel {
		r := clay.GetElementData(clay.ID("open", u32(i))).boundingBox
		testing.expectf(t, r.y >= nav.y - 0.5 && r.y + r.height <= nav.y + nav.height + 0.5, "the keyboard's row in view: row %v, list %v", r, nav)
		return
	}
	testing.expect(t, false, "the keyboard's row is drawn")
}
