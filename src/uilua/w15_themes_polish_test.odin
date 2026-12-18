package uilua

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import lua "../lua_sandbox"

// In the alternate Looks the status colours and muted ink label small text, not just
// glyphs. Require 4.5:1 even in dark mode and for the subtitle of the selected session, and for
// selected text on the translucent sel over every surface a selection sits on.
@(test)
w15_alternate_look_small_text_contrast :: proc(t: ^testing.T) {
	vm, err := lua.ui_vm_create({})
	testing.expect_value(t, err, "")
	defer lua.ui_vm_destroy(vm)
	for look in ([]string{"study06", "graphite", "warm", "ghostty"}) {
		path := fmt.tprintf("deckhand/themes/%s.lua", look)
		data, read_err := os.read_entire_file(fmt.tprintf("%s/%s", UI_DIR, path), context.temp_allocator)
		testing.expect(t, read_err == nil, path)
		testing.expect_value(t, lua.ui_vm_load(vm, path, string(data), BUNDLED_PROVIDER, path, context.temp_allocator), "")
		for mode in ([]string{"dark", "light"}) {
			tokens, terr := lua.ui_vm_theme_tokens(vm, path, mode, context.temp_allocator)
			testing.expect_value(t, terr, "")
			get :: proc(tokens: [][2]string, key: string) -> Rgba {
				c, ok := parse_color(token_value(tokens, key))
				assert(ok, key)
				return c
			}
			over :: proc(bg, fg: Rgba) -> (c: Rgba) {
				a := int(fg[3])
				for i in 0 ..< 3 do c[i] = u8((int(bg[i])*(255-a) + int(fg[i])*a + 127)/255)
				c[3] = 255
				return
			}
			for wash in ([]string{"", "hover", "pressed"}) {
				layer: Rgba
				if wash != "" do layer = get(tokens, wash)
				primary := over(get(tokens, "accent"), layer)
				testing.expect(t, contrast_ratio(get(tokens, "text_on_accent"), primary) >= 4.5)
				for surface in ([]string{"bg", "rail", "pop", "bg_panel", "bg_field", "bg_overlay", "sel", "selected", "atlas_bg", "atlas_sel", "dock_bg", "dock_sel"}) {
					base := over(over(get(tokens, "bg_app"), get(tokens, surface)), layer)
					for ink in ([]string{"fg", "muted", "text_muted", "hi", "green", "warm", "purple", "running", "error", "question", "offline", "atlas_accent", "dock_accent", "focus"}) {
						fg, bg := get(tokens, ink), base
						outline := ink == "focus" // line_strong is a quiet field edge (POLISH-V2.md): no 3:1 rule
						if !outline && ink != "fg" && ink != "muted" && ink != "text_muted" {
							tint := fg
							tint[3] = 15 // status badge, six percent over the row's interaction state
							bg = over(base, tint)
						}
						ratio := contrast_ratio(fg, bg)
						testing.expectf(t, ratio >= (outline ? 3 : 4.5), "%s %s: %s on %s + %s %.2f:1", look, mode, ink, surface, wash, ratio)
					}
				}
			}
			// sel is translucent (an accent tint): a selected row sits on whichever surface holds it,
			// a menu's (bg_overlay) included, under hover and press. Its text stays 4.5:1 there.
			for surface in ([]string{"bg_app", "bg_sidebar", "bg_panel", "bg_elevated", "bg_overlay"}) {
				for wash in ([]string{"", "hover", "pressed"}) {
					layer: Rgba
					if wash != "" do layer = get(tokens, wash)
					base := over(over(get(tokens, surface), get(tokens, "sel")), layer)
					for ink in ([]string{"text", "text_secondary", "text_muted", "accent"}) {
						ratio := contrast_ratio(get(tokens, ink), base)
						testing.expectf(t, ratio >= 4.5, "%s %s: %s on sel over %s + %s %.2f:1", look, mode, ink, surface, wash, ratio)
					}
				}
			}
			for pair in tokens {
				if !strings.has_prefix(pair[0], "editor.syntax.") && !strings.has_prefix(pair[0], "editor.diff_") && pair[0] != "editor.line_number" do continue
				for layer in ([]string{"bg_app", "editor.current_line", "editor.find_match", "selection"}) {
					bg := over(get(tokens, "bg_app"), get(tokens, layer))
					testing.expectf(t, contrast_ratio(get(tokens, pair[0]), bg) >= 4.5, "%s %s %s on %s", look, mode, pair[0], layer)
				}
			}
		}
	}
}
