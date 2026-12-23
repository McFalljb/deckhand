package core

// Harness logos (logos.odin) and the harness table (sidebar.odin: HARNESSES): every harness
// resolves to an icon, a logo when it has one and its glyph otherwise, and the logos rasterise
// in their own colours. No GPU: logo_render writes into a plain buffer.

import "core:testing"

@(test)
harness_table_maps_every_harness :: proc(t: ^testing.T) {
	seen: map[Icon]Harness
	defer delete(seen)
	for m, h in HARNESSES {
		testing.expectf(t, m.name != "", "%v has a name", h)
		testing.expectf(t, m.glyph != .None, "%v has a fallback glyph", h)
		ic := harness_icon(h)
		testing.expectf(t, ic != .None, "%v has an icon", h)
		if m.logo != .None {
			testing.expect_value(t, ic, m.logo)
		}
		if other, dup := seen[ic]; dup do testing.expectf(t, false, "%v and %v share an icon", h, other)
		seen[ic] = h
	}
	// the two shipped today have their real logos (Claude's unless built without it)
	testing.expect_value(t, harness_icon(.Pi), Icon.Logo_Pi)
	testing.expect_value(t, harness_icon(.Claude), LOGO_CLAUDE_ON ? Icon.Logo_Claude : Icon.Harness_Claude)
}

@(test)
harness_without_logo_falls_back_to_its_glyph :: proc(t: ^testing.T) {
	testing.expect_value(t, harness_mark_icon({name = "new", glyph = .Harness_Pi}), Icon.Harness_Pi)
	testing.expect_value(t, harness_mark_icon({name = "new", logo = .Logo_Claude, glyph = .Harness_Claude}), Icon.Logo_Claude)
}

// A dimmed row (hidden, or its folder gone) shows the plain glyph in the muted colour, not the
// logo: a logo keeps its colours, so it would stand out next to the dimmed text, and fading a
// brand mark would alter it.
@(test)
harness_row_icon_dims_to_the_glyph :: proc(t: ^testing.T) {
	for m, h in HARNESSES {
		testing.expect_value(t, harness_row_icon(h, false), harness_icon(h))
		testing.expect_value(t, harness_row_icon(h, true), m.glyph)
	}
}
