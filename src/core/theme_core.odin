package core

// From src/theme.odin: the core uses these, the window keeps
// the rest of that file.

// ---- type ----
// UI text (system font, two sizes) and code (the look's terminal family),
// in logical px; the text layer scales by the display (font.odin). The UI
// sizes follow Settings.text_size (the gear's "Text size"); code stays put.
TYPE_CODE_PX :: 14

// The chrome's text size. Default first: the zero value, not saved.
Text_Size :: enum {
	Default,
	Small,
	Medium,
	Large,
}

BORDER_W :: 1 // dividers

LEFT_MIN :: 200

LEFT_MAX :: 480

RIGHT_MIN :: 240

RIGHT_MAX :: 560

PANE_MIN_W :: 240 // a pane's content, at least (logical px; ~28 columns); split_pane refuses less

PANE_MIN_H :: 140 // (~6 rows)

Theme_Id :: enum {
	Graphite,
	Warm,
	Ghostty,
	Study06, // the Lua window's default look (ui/deckhand/themes/study06.lua)
	// Deckhand 2.0's looks (docs/plans/gpui-frontend-rewrite.md, W2-A): until their own palettes
	// land, each mirrors an existing one (theme_placeholders_fill). Last: grow-only wire names.
	Standard,
	Deckhand,
}

// A per-look table's placeholder looks, filled from the looks they copy until they have palettes
// of their own (term_palette.odin, the window's theme.odin, ui/deckhand/themes/*.lua): Standard is
// Graphite's, Deckhand Study 06's. Called at init on each table that leaves them out (#partial).
theme_placeholders_fill :: proc "contextless" (table: ^[Theme_Id]$T) {
	table[.Standard] = table[.Graphite]
	table[.Deckhand] = table[.Study06]
}

// Light or dark, independent of the look: `system` follows the OS
// appearance (State.system_light, reported by the platform layer).
Appearance :: enum {
	System,
	Light,
	Dark,
}
