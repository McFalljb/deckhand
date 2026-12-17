package uilua

// A Lua theme's resolved tokens (DR-04): flat (name, value) pairs sorted by name ("accent",
// "term.ansi.1", "editor.syntax.comment", …), checked on every load by theme_check. The rules
// require readable ink (including statuses) at 4.5:1 on the six surfaces, the focus ring at 3:1
// (field outlines, line_strong, are a quiet edge: a field is told by its fill, focus by the ring), text on the accent 4.5:1, terminal text 4.5:1 (also on the
// terminal selection), its cursor 3:1, ANSI 1-6 and 9-14 3:1 (light: 1-6 4.5:1), and the
// centre column's background is the terminal's. A theme that fails falls back to the default
// with a diagnostic (reload.odin).

import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"

Rgba :: [4]u8

THEME_SURFACES := [?]string{"bg_app", "bg_sidebar", "bg_panel", "bg_elevated", "bg_field", "bg_overlay"}
// Every token a theme must give (the Theme struct's colours, src/theme.odin, and the terminal's).
THEME_REQUIRED := [?]string {
	"bg_app", "bg_sidebar", "bg_panel", "bg_elevated", "bg_field", "hover", "selected", "text", "text_secondary",
	"text_muted", "text_on_accent", "border", "accent", "selection", "scrim", "shadow", "running", "waiting", "done",
	"bg_overlay", "pressed", "focus", "line_strong", "question", "offline", "text_disabled", "radius.xl",
	"error", "term_selection", "font_family", "pane_dim", "term.fg", "term.bg", "term.cursor",
}

// "#rrggbb" or "#rrggbbaa".
parse_color :: proc(s: string) -> (c: Rgba, ok: bool) {
	if (len(s) != 7 && len(s) != 9) || s[0] != '#' do return {}, false
	hex :: proc(b: u8) -> (u8, bool) {
		switch b {
		case '0' ..= '9': return b - '0', true
		case 'a' ..= 'f': return b - 'a' + 10, true
		case 'A' ..= 'F': return b - 'A' + 10, true
		}
		return 0, false
	}
	c[3] = 255
	for i in 0 ..< (len(s) - 1) / 2 {
		hi, a := hex(s[1 + 2 * i])
		lo, b := hex(s[2 + 2 * i])
		if !a || !b do return {}, false
		c[i] = hi << 4 | lo
	}
	return c, true
}

contrast_ratio :: proc(a, b: Rgba) -> f32 {
	lin :: proc(v: u8) -> f32 {
		c := f32(v) / 255
		return c <= 0.04045 ? c / 12.92 : math.pow((c + 0.055) / 1.055, 2.4)
	}
	lum :: proc(c: Rgba) -> f32 {return 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])}
	la, lb := lum(a), lum(b)
	return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
}

// The value of token name in tokens (sorted by name), or "".
token_value :: proc(tokens: [][2]string, name: string) -> string {
	lo, hi := 0, len(tokens)
	for lo < hi {
		mid := (lo + hi) / 2
		if tokens[mid][0] < name do lo = mid + 1
		else do hi = mid
	}
	return lo < len(tokens) && tokens[lo][0] == name ? tokens[lo][1] : ""
}

// "" when tokens make a usable theme in that appearance, else the first rule it breaks
// (temp-allocated).
theme_check :: proc(tokens: [][2]string, light: bool) -> string {
	for i in 1 ..< len(tokens) do if tokens[i - 1][0] >= tokens[i][0] do return "tokens are not sorted and unique"
	// "<token>/<NN>" is a tint (UI-API.md), so a name may not hold a /
	for x in tokens do if strings.contains_rune(x[0], '/') do return fmt.tprintf("token %s: a token name may not contain / (\"name/NN\" is a tint)", x[0])
	for name in THEME_REQUIRED do if token_value(tokens, name) == "" do return fmt.tprintf("token %s is missing", name)
	col :: proc(tokens: [][2]string, name: string, err: ^string) -> Rgba {
		c, ok := parse_color(token_value(tokens, name))
		if !ok && err^ == "" do err^ = fmt.tprintf("token %s = %q is not #rrggbb[aa]", name, token_value(tokens, name))
		return c
	}
	err := ""
	need :: proc(err: ^string, what: string, fg, bg: Rgba, min: f32) {
		if err^ != "" do return
		if r := contrast_ratio(fg, bg); r < min do err^ = fmt.tprintf("%s: %.2f:1, want >= %.1f", what, r, min)
	}
	for key in ([]string{"motion.fast", "motion.base", "motion.sheet"}) {
		if ms, ok := strconv.parse_int(token_value(tokens, key)); !ok || ms < 0 || ms > 1000 do return fmt.tprintf("token %s must be 0–1000 ms", key)
	}
	for name in ([]string{"pressed", "text_disabled", "shadow", "scrim", "line_strong"}) do col(tokens, name, &err)
	for name in ([]string{"text", "text_secondary", "text_muted", "accent", "running", "waiting", "done", "error", "question", "offline", "focus"}) {
		ink := col(tokens, name, &err)
		threshold := f32(name == "focus" ? 3 : 4.5)
		for s in THEME_SURFACES do need(&err, fmt.tprintf("%s on %s", name, s), ink, col(tokens, s, &err), threshold)
	}
	accent := col(tokens, "accent", &err)
	need(&err, "text_on_accent", col(tokens, "text_on_accent", &err), accent, 4.5)
	tfg, tbg := col(tokens, "term.fg", &err), col(tokens, "term.bg", &err)
	need(&err, "term.fg", tfg, tbg, 4.5)
	need(&err, "term.fg on term_selection", tfg, col(tokens, "term_selection", &err), 4.5)
	need(&err, "term.cursor", col(tokens, "term.cursor", &err), tbg, 3)
	for i in ([]int{1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14}) {
		name := fmt.tprintf("term.ansi.%d", i + 1) // Lua arrays are 1-based: ANSI i is ansi[i + 1]
		if token_value(tokens, name) == "" {
			if err == "" do err = fmt.tprintf("token %s is missing", name)
			continue
		}
		need(&err, fmt.tprintf("ANSI %d", i), col(tokens, name, &err), tbg, light && i < 8 ? 4.5 : 3)
	}
	if err == "" && col(tokens, "bg_app", &err) != tbg do err = "bg_app is not term.bg (the centre column is the terminal's background)"
	return err
}

// fnv1a64 over name 0 value 0 …: the theme's hash on the wire (ui.full's theme.hash).
theme_hash :: proc(tokens: [][2]string) -> u64 {
	h := u64(0xcbf29ce484222325)
	for t in tokens {
		for s in t {
			for i in 0 ..< len(s) do h = (h ~ u64(s[i])) * 0x100000001b3
			h = (h ~ 0) * 0x100000001b3
		}
	}
	return h == 0 ? 1 : h
}
