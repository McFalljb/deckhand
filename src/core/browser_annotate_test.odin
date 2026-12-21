package core

// What a page calls its elements, as one line of the chrome or of a comment pi reads (one_line,
// commands.odin). The labels themselves are the window's (src/browser_annotate_test.odin).

import "core:testing"

// Invisible format characters (zero-width, BOM, tag characters) are dropped: they could hide text
// from the user while the model reads it.
@(test)
one_line_drops_format_characters :: proc(t: ^testing.T) {
	s := "a\u200bb\u200cc\u200dd\u200ee\u200ff\ufeffg\U000E0041\U000E007Fh"
	testing.expect_value(t, one_line(s, context.temp_allocator), "abcdefgh")
	testing.expect_value(t, one_line("plain é ✓", context.temp_allocator), "plain é ✓")
	// Arabic letter mark, soft hyphen, Mongolian vowel separator, deprecated format controls,
	// interlinear annotation, Hangul fillers, variation selectors
	more := "1\u061c2\u00ad3\u180e4\u206a\u206f5\ufff9\ufffb6\u115f\u1160\u3164\uffa07\ufe00\ufe0f\U000E0100\U000E01EF8"
	testing.expect_value(t, one_line(more, context.temp_allocator), "12345678")
}
