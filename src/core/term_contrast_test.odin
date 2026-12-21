package core

// Contrast of every look in both appearances (WCAG 2 ratios): body and
// secondary text 4.5:1 on every surface text sits on, muted text, the accent
// and status colours 3:1 (status colours also mark text: 4.5:1 in the light
// variants), text on the accent 4.5:1, terminal text 4.5:1 and its colours
// 1-6 and 9-14 3:1 on the terminal background.

import "core:fmt"
import "core:testing"

@(test)
term_contrast :: proc(t: ^testing.T) {
	check :: proc(t: ^testing.T, what: string, fg, bg: Rgba, min: f32) {
		r := contrast_ratio(fg, bg)
		testing.expectf(t, r >= min, "%s: %.2f:1, want >= %.1f", what, r, min)
	}
	for look in Theme_Id do for light in ([]bool{false, true}) {
		tc := term_colors_of(look, light)
		name := fmt.tprintf("%s %s", enum_wire_name(look), light ? "light" : "dark")
		check(t, fmt.tprintf("%s term_fg", name), tc.fg, tc.bg, 4.5)
		check(t, fmt.tprintf("%s term_cursor", name), tc.cursor, tc.bg, 3)
		for i in ([]int{1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14}) {
			// light variants: the normal colours carry text, 4.5:1
			want := light && i < 8 ? f32(4.5) : 3
			check(t, fmt.tprintf("%s ansi %d", name, i), tc.ansi[i], tc.bg, want)
		}
		testing.expectf(t, (contrast_ratio(tc.fg, tc.bg) > 1) && (light == (lab_of(tc.fg).l < lab_of(tc.bg).l)), "%s: variant is the wrong way round", name)
	}
}
