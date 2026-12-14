package uilua

import "core:fmt"
import "core:os"
import "core:testing"
import lua "../lua_sandbox"

// In the alternate Looks the status colours and muted ink label small text, not just
// glyphs. Require 4.5:1 even in dark mode and for the subtitle of the selected session.
@(test)
w15_alternate_look_small_text_contrast :: proc(t: ^testing.T) {
	vm, err := lua.ui_vm_create({})
	testing.expect_value(t, err, "")
	defer lua.ui_vm_destroy(vm)
	for look in ([]string{"graphite", "warm", "ghostty"}) {
		path := fmt.tprintf("deckhand/themes/%s.lua", look)
		data, read_err := os.read_entire_file(fmt.tprintf("%s/%s", UI_DIR, path), context.temp_allocator)
		testing.expect(t, read_err == nil, path)
		testing.expect_value(t, lua.ui_vm_load(vm, path, string(data), BUNDLED_PROVIDER, path, context.temp_allocator), "")
		for mode in ([]string{"dark", "light"}) {
			tokens, terr := lua.ui_vm_theme_tokens(vm, path, mode, context.temp_allocator)
			testing.expect_value(t, terr, "")
			for surface in ([]string{"bg", "rail", "pop", "bg_panel", "bg_field", "sel"}) {
				bg, ok := parse_color(token_value(tokens, surface))
				testing.expect(t, ok, surface)
				for ink in ([]string{"fg", "muted", "text_muted", "hi", "green", "warm", "purple", "running", "error"}) {
					if surface == "sel" && ink != "fg" && ink != "muted" do continue
					fg, valid := parse_color(token_value(tokens, ink))
					ratio := contrast_ratio(fg, bg)
					testing.expectf(t, valid && ratio >= 4.5, "%s %s: %s on %s %.2f:1", look, mode, ink, surface, ratio)
				}
			}
		}
	}
}
