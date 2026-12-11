package main

// tf_edit_key and tf_char (textfield.odin): the editing keys every field's handler shares, from a
// field holding "alpha beta" with the caret at its end.

import "core:testing"
import sapp "../vendor/sokol-odin/sokol/app"

@(test)
tf_edit_key_shared_keys :: proc(t: ^testing.T) {
	CMD :: sapp.MODIFIER_SUPER
	ALT :: sapp.MODIFIER_ALT
	SHIFT :: sapp.MODIFIER_SHIFT
	cases := []struct {
		key:     sapp.Keycode,
		mods:    u32,
		handled: bool,
		text:    string,
		cursor:  int,
		anchor:  int,
	} {
		{.BACKSPACE, 0, true, "alpha bet", 9, 9},
		{.BACKSPACE, ALT, true, "alpha ", 6, 6},
		{.BACKSPACE, CMD, true, "", 0, 0},
		{.DELETE, 0, true, "alpha beta", 10, 10},
		{.LEFT, 0, true, "alpha beta", 9, 9},
		{.LEFT, ALT, true, "alpha beta", 6, 6},
		{.LEFT, ALT | SHIFT, true, "alpha beta", 6, 10},
		{.LEFT, CMD, true, "alpha beta", 0, 0},
		{.LEFT, CMD | SHIFT, true, "alpha beta", 0, 10},
		{.HOME, 0, true, "alpha beta", 0, 0},
		{.END, SHIFT, true, "alpha beta", 10, 10},
		{.A, CMD, true, "alpha beta", 10, 0},
		{.X, CMD, true, "alpha beta", 10, 10}, // nothing selected: nothing cut
		{.A, 0, false, "alpha beta", 10, 10}, // typed: its CHAR's
		{.ENTER, 0, false, "alpha beta", 10, 10}, // the field's own handler's
		{.V, CMD, false, "alpha beta", 10, 10}, // .CLIPBOARD_PASTED follows
	}
	for c in cases {
		f: Text_Field
		defer delete(f.buf)
		tf_set(&f, "alpha beta")
		tf_end(&f, false)
		e := sapp.Event{type = .KEY_DOWN, key_code = c.key, modifiers = c.mods}
		testing.expectf(t, tf_edit_key(&f, &e) == c.handled, "%v %v: handled", c.key, c.mods)
		testing.expectf(t, tf_text(&f) == c.text && f.cursor == c.cursor && f.anchor == c.anchor,
			"%v %v: %q %d..%d", c.key, c.mods, tf_text(&f), f.anchor, f.cursor)
	}

	f: Text_Field
	defer delete(f.buf)
	for ch, i in ([]struct {code: u32, mods: u32} {{'a', 0}, {'b', CMD}, {0x7f, 0}, {'\t', 0}, {0xe9, SHIFT}}) {
		e := sapp.Event{type = .CHAR, char_code = ch.code, modifiers = ch.mods}
		testing.expect_value(t, tf_char(&f, &e), i == 0 || i == 4)
	}
	testing.expect_value(t, tf_text(&f), "aé")
}
