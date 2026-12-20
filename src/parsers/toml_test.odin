package parsers

// Shared TOML subset scanner, value parsers, and string quoter contracts (toml.odin).
// Covers standard TOML strings/escapes/multiline, comment stripping, nested/quoted table
// headers, string & int arrays (including trailing commas), toml_quote_string round-trips,
// unified Toml_Scan_Iter and line-state invariants, and zero memory leaks.

import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"

when ODIN_TEST {

// ---- 1. Standard TOML string/escape/multiline contracts + quote round-trip ----

@(test)
toml_strings_standard_and_roundtrip :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// Standard basic strings with full TOML escapes.
	{
		v, ok := toml_parse_string(`  "hello \"world\" \\ \b\f\n\r\t\u00E9\U0001F600"  `, alloc)
		defer delete(v, alloc)
		testing.expect(t, ok, "standard basic string must parse")
		testing.expect_value(t, v, "hello \"world\" \\ \b\f\n\r\té😀")
	}
	{
		v, ok := toml_parse_string(`""`, alloc)
		defer delete(v, alloc)
		testing.expect(t, ok && v == "", "empty basic string")
	}
	// Literal single-line strings.
	{
		v, ok := toml_parse_string(`'C:\raw\path'`, alloc)
		defer delete(v, alloc)
		testing.expect(t, ok && v == `C:\raw\path`, "literal string")
	}
	// Multiline basic: strips first immediate newline, supports line-ending backslash and 0-2 trailing quotes.
	{
		src := "\"\"\"\nline1\\\n   \t line2 \"q\" \"\"\"\""
		v, ok := toml_parse_string(src, alloc, allow_multiline = true)
		defer delete(v, alloc)
		testing.expect(t, ok, "multiline basic string must parse")
		testing.expect_value(t, v, "line1line2 \"q\" \"")
	}
	// Multiline literal: no escaping, strips first immediate newline, supports 2 trailing quotes (5 total).
	{
		src := "'''\nraw \\n text'''''"
		v, ok := toml_parse_string(src, alloc, allow_multiline = true)
		defer delete(v, alloc)
		testing.expect(t, ok, "multiline literal string must parse")
		testing.expect_value(t, v, "raw \\n text''")
	}

	// Standard TOML still rejects invalid escapes, NUL unicode escapes (\u0000 / \U00000000),
	// disallowed control chars, surrogates, >5 quotes, unclosed strings, trailing junk, and
	// multiline when disabled.
	bad_strings := []string{
		`"\u0000"`,
		`"\U00000000"`,
		`"\uD800"`,
		`"\U00110000"`,
		`"\u123"`,
		`"\q"`,
		"\"raw\x01ctrl\"",
		"'raw\x01ctrl'",
		`"unclosed`,
		`'unclosed`,
		`"trailing\`,
		`"a" "b"`,
		`bare`,
		``,
	}
	for raw in bad_strings {
		v, ok := toml_parse_string(raw, alloc, allow_multiline = true)
		testing.expectf(t, !ok && v == "", "invalid TOML string must be rejected: %q", raw)
	}
	{
		_, ok_dis := toml_parse_string(`"""a"""`, alloc, allow_multiline = false)
		testing.expect(t, !ok_dis, "multiline must be rejected when allow_multiline=false")
		_, ok_six := toml_parse_string(`"""a""""""`, alloc, allow_multiline = true)
		testing.expect(t, !ok_six, "6 consecutive closing quotes must be rejected")
	}

	// Exhaustive toml_quote_string round-trip across ASCII bytes 1..127 + multibyte UTF-8;
	// byte 0x00 quotes as \u0000 and is refused on decode so NUL can never sneak past raw checks.
	{
		q0, q0_ok := toml_quote_string("pre\x00post", alloc)
		testing.expect(t, q0_ok && q0 == `"pre\u0000post"`)
		p0, p0_ok := toml_parse_string(q0, alloc)
		testing.expect(t, !p0_ok && p0 == "", "NUL escape \\u0000 must be refused on decode")
		delete(q0, alloc)
	}
	for b in 1 ..< 128 {
		orig := fmt.tprintf("pre%cpost", byte(b))
		quoted, qok := toml_quote_string(orig, alloc)
		testing.expectf(t, qok, "quote byte 0x%02x", b)
		parsed, pok := toml_parse_string(quoted, alloc)
		testing.expectf(t, pok && parsed == orig, "round-trip byte 0x%02x: quoted=%s parsed=%q", b, quoted, parsed)
		delete(quoted, alloc)
		delete(parsed, alloc)
	}
	utf8_sample := "café — 日本語 😀 \"quoted\" \\path\\ \n\t\r\b\f\x01\x7f"
	q_utf8, q_ok := toml_quote_string(utf8_sample, alloc)
	testing.expect(t, q_ok)
	p_utf8, p_ok := toml_parse_string(q_utf8, alloc)
	testing.expect(t, p_ok && p_utf8 == utf8_sample, "UTF-8 round-trip")
	delete(q_utf8, alloc)
	delete(p_utf8, alloc)

	// Invalid UTF-8 refused by toml_quote_string.
	_, bad_q := toml_quote_string("bad \xff utf8", alloc)
	testing.expect(t, !bad_q, "invalid UTF-8 refused")

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
	free_all(context.temp_allocator)
}

// ---- 2. Comment stripping, table headers, and arrays ----

@(test)
toml_comments_headers_and_arrays :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// Comments inside vs outside all standard TOML string forms.
	testing.expect_value(t, toml_strip_comment(`k = "a#b" # tail`), `k = "a#b" `)
	testing.expect_value(t, toml_strip_comment(`k = "a\"#b" # tail`), `k = "a\"#b" `)
	testing.expect_value(t, toml_strip_comment(`k = "a\\"#tail`), `k = "a\\"`)
	testing.expect_value(t, toml_strip_comment(`k = 'a#b' # tail`), `k = 'a#b' `)
	testing.expect_value(t, toml_strip_comment(`k = 'a\' # tail`), `k = 'a\' `)
	testing.expect_value(t, toml_strip_comment(`k = """a"b#c""" # tail`), `k = """a"b#c""" `)
	testing.expect_value(t, toml_strip_comment(`k = '''a'b#c''' # tail`), `k = '''a'b#c''' `)

	// Table headers: bare, nested, array-table, quoted with dots/#, spacing normalization.
	{
		hdr, ok := toml_parse_table_header(`[section] # comment`, alloc)
		testing.expect(t, ok && !hdr.is_array && len(hdr.parts) == 1 && hdr.parts[0].value == "section" && !hdr.parts[0].quoted)
		toml_table_header_destroy(&hdr, alloc)
	}
	{
		hdr, ok := toml_parse_table_header(`[[ a . b ]]`, alloc)
		testing.expect(t, ok && hdr.is_array && len(hdr.parts) == 2 && hdr.parts[0].value == "a" && hdr.parts[1].value == "b")
		raw_name := toml_table_raw_name(hdr, alloc)
		testing.expect_value(t, raw_name, "a.b")
		delete(raw_name, alloc)
		toml_table_header_destroy(&hdr, alloc)
	}
	{
		hdr, ok := toml_parse_table_header(`[projects . "/w/my # app.v1"] # trailing`, alloc)
		testing.expect(t, ok && !hdr.is_array && len(hdr.parts) == 2)
		testing.expect(t, !hdr.parts[0].quoted && hdr.parts[0].value == "projects")
		testing.expect(t, hdr.parts[1].quoted && hdr.parts[1].value == "/w/my # app.v1")
		raw_name := toml_table_raw_name(hdr, alloc)
		testing.expect_value(t, raw_name, `projects."/w/my # app.v1"`)
		delete(raw_name, alloc)
		toml_table_header_destroy(&hdr, alloc)
	}
	{
		hdr, ok := toml_parse_table_header(`["quoted".'lit.key']`, alloc)
		testing.expect(t, ok && len(hdr.parts) == 2 && hdr.parts[0].quoted && hdr.parts[0].value == "quoted" && hdr.parts[1].quoted && hdr.parts[1].value == "lit.key")
		toml_table_header_destroy(&hdr, alloc)
	}

	bad_headers := []string{``, `[]`, `[[]]`, `[a.]`, `[.a]`, `[a..b]`, `[a b]`, `[[a]`, `[a]]`, `["unclosed]`, `['unclosed]`}
	for bh in bad_headers {
		hdr, ok := toml_parse_table_header(bh, alloc)
		testing.expectf(t, !ok && len(hdr.parts) == 0, "malformed header must fail cleanly: %q", bh)
	}

	// String arrays: basic + literal strings, trailing commas, leak-free rejection.
	{
		arr, ok := toml_parse_string_array(`["a", 'b\c', "d\"e", ]`, alloc)
		testing.expect(t, ok && len(arr) == 3 && arr[0] == "a" && arr[1] == `b\c` && arr[2] == `d"e`)
		for s in arr do delete(s, alloc)
		delete(arr, alloc)
	}
	{
		arr, ok := toml_parse_string_array(`[]`, alloc)
		testing.expect(t, ok && len(arr) == 0 && arr == nil)
	}
	for bad_arr in ([]string{`"not array"`, `["a" "b"]`, `["a", unquoted]`, `["unclosed]`, `[,]`, `["ok", "\q"]`}) {
		_, ok := toml_parse_string_array(bad_arr, alloc)
		testing.expectf(t, !ok, "bad string array must fail cleanly: %q", bad_arr)
	}

	// Int arrays: signed & unsigned base-10 integers, optional trailing comma.
	{
		nums, ok := toml_parse_int_array(`[-1, +2, 8787,]`, alloc)
		testing.expect(t, ok && len(nums) == 3 && nums[0] == -1 && nums[1] == 2 && nums[2] == 8787)
		delete(nums, alloc)
	}
	for bad_nums in ([]string{`[1,,2]`, `[+]`, `[-]`, `[1.5]`, `["1"]`, `123`}) {
		_, ok := toml_parse_int_array(bad_nums, alloc)
		testing.expectf(t, !ok, "bad int array must fail cleanly: %q", bad_nums)
	}

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
	free_all(context.temp_allocator)
}

// ---- 3. Unified Toml_Scan_Iter ----

@(test)
toml_unified_scanner :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	{
		it_u := toml_scan_iter_init("tools = [\n  \"bash\"\nsandbox_mode = \"read-only\"\n", allocator = alloc)
		ev_u, ok_u := toml_scan_next(&it_u, alloc)
		testing.expect(t, ok_u && ev_u.kind == .Malformed && it_u.failed, "unclosed multiline array must emit .Malformed and set failed")
		toml_scan_iter_destroy(&it_u, alloc)
	}

	// Full-document Toml_Scan_Iter emits Table, Key_Value (including multiline arrays with comments), and Malformed.
	doc := "\xef\xbb\xbfa = \"1\"\r\n[sec.\"x\"]\narr = [\n  'one', # item comment\n  \"two]\", # bracket in string\n]\nbad line\n"
	it := toml_scan_iter_init(doc, root_only = false, allocator = alloc)
	kinds := make([dynamic]Toml_Event_Kind, context.temp_allocator)
	arr_val := ""
	for ev in toml_scan_next(&it, alloc) {
		append(&kinds, ev.kind)
		switch ev.kind {
		case .Key_Value:
			if ev.key == "arr" {
				arr_val = strings.clone(ev.value, context.temp_allocator)
			}
			delete(ev.value, alloc)
		case .Table:
			hdr := ev.header
			toml_table_header_destroy(&hdr, alloc)
		case .Malformed:
		}
	}
	failed := it.failed
	toml_scan_iter_destroy(&it, alloc)
	testing.expect(t, !failed && len(kinds) == 4, "expected 4 events (kv, table, kv, malformed)")
	if len(kinds) == 4 {
		testing.expect(t, kinds[0] == .Key_Value && kinds[1] == .Table && kinds[2] == .Key_Value && kinds[3] == .Malformed)
	}
	parsed_arr, arr_ok := toml_parse_string_array(arr_val, context.temp_allocator)
	testing.expectf(t, arr_ok && len(parsed_arr) == 2 && parsed_arr[0] == "one" && parsed_arr[1] == "two]", "multiline array: %v", parsed_arr)

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
	free_all(context.temp_allocator)
}

// ---- 4. Line-state invariants ----

@(test)
toml_line_state_invariants :: proc(t: ^testing.T) {
	// Line-state invariant sweep: depth >= 0, valid ml, handles escaped \""" inside """.
	st: Toml_Line_State
	lines := []string{
		`note = """`,
		`escaped \""" inside multiline`,
		`[projects]`,
		`still inside """`,
		`args = [`,
		`  "[mcp_servers.fake]",`,
		`]`,
		`]]]`, // unbalanced closing brackets clamp to 0
	}
	for l, idx in lines {
		st = toml_scan_line_state(l, st)
		testing.expectf(t, toml_line_state_check(st), "line state invariant violated at line %d", idx)
		if idx == 0 || idx == 1 || idx == 2 {
			testing.expectf(t, st.ml == `"""`, "line %d should remain inside multiline string", idx)
		}
		if idx == 3 {
			testing.expect(t, st.ml == "", "line 3 should close multiline string")
		}
		if idx == 4 || idx == 5 {
			testing.expect(t, st.depth == 1, "array lines should have depth 1")
		}
		if idx == 6 || idx == 7 {
			testing.expect(t, st.depth == 0, "depth must close and never go negative")
		}
	}
}

}
