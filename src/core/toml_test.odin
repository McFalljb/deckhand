package core

// Shared TOML subset scanner, value parsers, and string quoter contracts (toml.odin).
// Covers standard TOML strings/escapes/multiline, comment stripping, nested/quoted table
// headers, string & int arrays (including trailing commas), toml_quote_string round-trips,
// unified Toml_Scan_Iter across mod.toml / service.toml / Codex agent TOML, caller domain
// validation, Codex config digest parity & header deferral, secret-safe MCP header-only
// scanning, and zero memory leaks under mem.Tracking_Allocator & ODIN_TEST_TRACK_MEMORY.

import "core:fmt"
import "core:mem"
import "core:os"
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

	// Invalid UTF-8 refused by toml_quote_string and codex_toml_string.
	_, bad_q := toml_quote_string("bad \xff utf8", alloc)
	testing.expect(t, !bad_q, "invalid UTF-8 refused")
	_, bad_c := codex_toml_string("bad \xff utf8")
	testing.expect(t, !bad_c, "codex_toml_string delegates UTF-8 refusal")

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

// ---- 3. Unified Toml_Scan_Iter across Codex agent TOML, mod.toml, and service.toml ----

@(test)
toml_unified_scanner_and_caller_validation :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// 1. Codex agent TOML: BOM + NUL + CRLF + multiline basic/literal + escapes + stopping at first [table].
	raw := "\xef\xbb\xbfname = \"reviewer\"\r\n" +
		"description = 'Checks diffs'\r" +
		"model = \"gpt-5\" # inline comment\x00\n" +
		"model_reasoning_effort = \"high\"\n" +
		"sandbox_mode = read-only # bare value\n" +
		"developer_instructions = \"\"\"\r\n" +
		"Follow \\\r\n  the rules \"strictly\" \"\"\"\"\r\n" +
		"[features]\n" +
		"name = \"must_not_override\"\n" +
		"broken = \"unclosed_after_table_ignored\n"

	fm, body, ok := subagent_parse_codex_toml(raw, alloc)
	testing.expect(t, ok, "Codex TOML should parse")
	testing.expect_value(t, fm.name, "reviewer")
	testing.expect_value(t, fm.description, "Checks diffs")
	testing.expect_value(t, fm.model, "gpt-5")
	testing.expect_value(t, fm.thinking, "high")
	testing.expect_value(t, fm.mode, "read-only")
	testing.expect_value(t, body, `Follow the rules "strictly" "`)
	delete(fm.name, alloc)
	delete(fm.description, alloc)
	delete(fm.model, alloc)
	delete(fm.thinking, alloc)
	delete(fm.mode, alloc)
	delete(body, alloc)

	// Malformed quoted string, trailing junk, or unclosed multiline array in root fails cleanly with zero leaks.
	_, _, bad_ok := subagent_parse_codex_toml("name = \"ok\"\ndescription = \"unclosed\n", alloc)
	testing.expect(t, !bad_ok, "unclosed quoted string in root must fail")
	_, _, junk_ok := subagent_parse_codex_toml("name = \"ok\" junk\n", alloc)
	testing.expect(t, !junk_ok, "trailing junk after quoted string must fail")
	_, _, arr_unclosed_ok := subagent_parse_codex_toml("name = \"ok\"\ntools = [\n  \"bash\"\nsandbox_mode = \"read-only\"\n", alloc)
	testing.expect(t, !arr_unclosed_ok, "unclosed multiline array must fail instead of swallowing subsequent keys")
	{
		it_u := toml_scan_iter_init("tools = [\n  \"bash\"\nsandbox_mode = \"read-only\"\n", allocator = alloc)
		ev_u, ok_u := toml_scan_next(&it_u, alloc)
		testing.expect(t, ok_u && ev_u.kind == .Malformed && it_u.failed, "unclosed multiline array must emit .Malformed and set failed")
		toml_scan_iter_destroy(&it_u, alloc)
	}

	// 2. Full-document Toml_Scan_Iter emits Table, Key_Value (including multiline arrays with comments), and Malformed.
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

	// 3. mod_manifest_parse & service_spec_parse accept standard TOML (literal strings, \uXXXX escapes,
	// trailing commas in arrays) while preserving all caller domain & security validations.
	{
		mod_std := "[mod]\nid = 'hello_mod'\nname = \"Hello \\u004D\"\nversion = '1.0'\napi = 1\ncapabilities = ['display',]\n"
		m, mok, merr := mod_manifest_parse(mod_std, expected_id = "hello_mod", allocator = context.temp_allocator)
		testing.expectf(t, mok && merr == "" && m.id == "hello_mod" && m.name == "Hello M" && m.capabilities == Mod_Caps{.Display},
			"standard TOML mod.toml: ok=%v err=%q m=%v", mok, merr, m)
	}
	for bad_mod in ([]string{
		"id = \"../escape\"\nversion = \"1\"\napi = 1\n",
		"id = \"hello\\u002fescape\"\nversion = \"1\"\napi = 1\n",
		"id = \"hello\"\nname = \"bad\\q\"\nversion = \"1\"\napi = 1\n",
		"id = \"hello\"\nversion = \"1\"\napi = 1\nenabled = \"true\"\n",
		"id = \"hello\" extra\nversion = \"1\"\napi = 1\n",
	}) {
		_, bok, _ := mod_manifest_parse(bad_mod, allocator = context.temp_allocator)
		testing.expectf(t, !bok, "mod_manifest_parse must reject %q", bad_mod)
	}

	{
		svc_std := "name = 'Web'\nargv = ['/bin/cat', '-u',]\nports = [8787,]\n"
		sp, sok, serr := service_spec_parse(svc_std)
		testing.expectf(t, sok && serr == "" && sp.name == "Web" && len(sp.argv) == 2 && len(sp.ports) == 1 && sp.ports[0] == 8787,
			"standard TOML service.toml: ok=%v err=%q", sok, serr)
	}
	for bad_svc in ([]string{
		"name = \"demo\"\ncmd = \"echo hi\"\nports = [-8787]\n",
		"name = \"demo\"\ncmd = \"echo hi\"\nports = [80]\n",
		"name = \"demo\"\ncmd = \"echo hi\"\nports = [70000]\n",
		"name = \"demo\"\ncmd = \"echo hi\"\nports = [8787, 8787]\n",
		"name = \"\"\"\nline1\nline2\"\"\"\ncmd = \"echo hi\"\n",
		"name = \"bad\\q\"\ncmd = \"echo hi\"\n",
		"name = \"demo\"\nargv = [\"/bin/echo\", \"before\\u0000after\"]\n",
		"name = \"demo\"\ncmd = \"echo hi\"\ncwd = \"..\\u0000x\"\n",
		"name = \"demo\"\ncmd = \"echo \\U00000000hi\"\n",
	}) {
		_, bok, _ := service_spec_parse(bad_svc)
		testing.expectf(t, !bok, "service_spec_parse must reject %q", bad_svc)
	}

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
	free_all(context.temp_allocator)
}

// ---- 4. Codex config digest parity, line-state invariants & secret-safe MCP scan ----

@(test)
toml_codex_digest_and_secret_safe_mcp :: proc(t: ^testing.T) {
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

	// Codex config digest parity: header deferral on Codex-self-only tables + `#` in quoted header +
	// escaped `\"` inside multiline string.
	tmp_dir, derr := os.make_directory_temp("", "dh-toml-test-*", context.temp_allocator)
	testing.expect(t, derr == nil, "make temp dir")
	defer os.remove_all(tmp_dir)
	cfg := fmt.tprintf("%s/config.toml", tmp_dir)

	base := "approval_policy = \"on-request\"\n\n[mcp_servers.demo]\ncommand = \"demo\"\n"
	testing.expect(t, os.write_entire_file(cfg, transmute([]u8)base) == nil)
	d0, ok0 := codex_config_digest(cfg)
	testing.expect(t, ok0)

	// Adding a [tui] table with ONLY Codex-self key defers and drops the [tui] header completely;
	// adding [projects."/w/my # app"] (quoted `#` in header) is also dropped.
	same_cases := []string{
		strings.concatenate({base, "\n[tui]\nscreen_reader_detection_done = true\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[profiles.work]\nmodel = \"o4\"\nmodel_reasoning_effort = \"high\"\n"}, context.temp_allocator),
		strings.concatenate({base, "\n[projects.\"/w/my # app\"] # trailing comment\ntrust_level = \"trusted\"\n"}, context.temp_allocator),
	}
	for s, i in same_cases {
		testing.expect(t, os.write_entire_file(cfg, transmute([]u8)s) == nil)
		d, ok := codex_config_digest(cfg)
		testing.expectf(t, ok && d == d0, "digest parity failed for self-only case %d", i)
	}

	// Adding a real user key under [tui] flushes the deferred [tui] header and changes digest.
	with_tui_user := strings.concatenate({base, "\n[tui]\nscreen_reader_detection_done = true\nnotifications = true\n"}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(cfg, transmute([]u8)with_tui_user) == nil)
	d_tui, ok_tui := codex_config_digest(cfg)
	testing.expect(t, ok_tui && d_tui != d0, "user key under [tui] must change digest")

	// Quoted ["projects"] stays in digest per documented contract.
	with_quoted_proj := strings.concatenate({base, "\n[\"projects\"]\nx = 1\n"}, context.temp_allocator)
	testing.expect(t, os.write_entire_file(cfg, transmute([]u8)with_quoted_proj) == nil)
	d_qp, ok_qp := codex_config_digest(cfg)
	testing.expect(t, ok_qp && d_qp != d0, "quoted [\"projects\"] must stay in digest")

	// Escaped \""" inside multiline string must not prematurely close """ and drop following [projects] lines.
	ml_base := "note = \"\"\"\nline \\\"\"\"\n[projects]\nkeep = 1\n\"\"\"\n"
	ml_edit := "note = \"\"\"\nline \\\"\"\"\n[projects]\nkeep = 2\n\"\"\"\n"
	testing.expect(t, os.write_entire_file(cfg, transmute([]u8)ml_base) == nil)
	d_ml1, ok_ml1 := codex_config_digest(cfg)
	testing.expect(t, os.write_entire_file(cfg, transmute([]u8)ml_edit) == nil)
	d_ml2, ok_ml2 := codex_config_digest(cfg)
	testing.expect(t, ok_ml1 && ok_ml2 && d_ml1 != d_ml2, "edit after \\\"\"\" inside multiline string must change digest")

	// Secret-safe MCP header-only scanning (ui_cp_codex_mcp).
	secret := "sk-live-secret-token-9999"
	mcp_toml := fmt.tprintf(`
prompt = """
[mcp_servers.fake_in_multiline]
"""
lit = '''
[mcp_servers.fake_in_literal]
'''
arr = [
  "[mcp_servers.fake_in_array]",
]
[mcp_servers.alpha] # %s
command = "/usr/bin/env"
url = "https://%s.example.invalid"
[mcp_servers.alpha.env]
API_KEY = "%s"
[mcp_servers."beta_2"]
bearer_token = "%s"
[mcp_servers.'gamma-3']
[mcp_servers."has.dot"]
[mcp_servers."../escape"]
[mcp_servers."-leading-dash"]
[[mcp_servers.array_table]]
`, secret, secret, secret, secret)

	cp: Ui_Control_Plane
	cp.mcp = make([dynamic]Ui_Cp_Mcp, context.temp_allocator)
	ui_cp_codex_mcp(&cp, "work", mcp_toml, "/tmp/config.toml")

	testing.expect_value(t, len(cp.mcp), 3)
	if len(cp.mcp) == 3 {
		testing.expect_value(t, cp.mcp[0].name, "alpha")
		testing.expect_value(t, cp.mcp[1].name, "beta_2")
		testing.expect_value(t, cp.mcp[2].name, "gamma-3")
	}
	for m in cp.mcp {
		testing.expect(t, m.transport == "", "codex MCP projection must not leak values into transport")
		testing.expect(t, !strings.contains(m.name, secret) && !strings.contains(m.account, secret), "secret must never leak")
	}
	free_all(context.temp_allocator)
}

}
