package core

// Shared TOML subset scanner, value parsers, and string quoter contracts (toml.odin).
// Covers strict vs permissive string/escape/multiline modes, comment stripping, nested/quoted
// table headers, string & int arrays, toml_quote_string round-trips, Codex agent TOML parsing,
// Codex config digest parity & header deferral, secret-safe MCP header-only scanning, and
// zero memory leaks on both success and failure paths under ODIN_TEST_TRACK_MEMORY=true.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

when ODIN_TEST {

// ---- 1. Strict vs permissive string/escape/multiline contracts + quote round-trip ----

@(test)
toml_strings_strict_permissive_and_roundtrip :: proc(t: ^testing.T) {
	// Strict mode accepts only single-line basic `"..."` with \" \\ \n \r \t and >= 0x20.
	{
		v, ok := toml_parse_string(`  "hello \"world\" \\ \n\r\t"  `, context.allocator, strict_basic_strings = true)
		defer delete(v)
		testing.expect(t, ok, "strict basic string must parse")
		testing.expect_value(t, v, "hello \"world\" \\ \n\r\t")
	}
	{
		v, ok := toml_parse_string(`""`, context.allocator, strict_basic_strings = true)
		defer delete(v)
		testing.expect(t, ok && v == "", "strict empty basic string")
	}

	strict_reject := []string{
		`'literal'`,
		`"""multiline"""`,
		`'''multiline'''`,
		`"unknown \x escape"`,
		`"bell \b"`,
		`"form \f"`,
		`"unicode \u0041"`,
		`"unicode \U00000041"`,
		"\"raw\x01ctrl\"",
		"\"raw\tctrl\"",
		`"unclosed`,
		`"trailing\`,
		`"a" "b"`,
		`bare`,
		``,
	}
	for raw in strict_reject {
		v, ok := toml_parse_string(raw, context.allocator, strict_basic_strings = true)
		testing.expectf(t, !ok && v == "", "strict mode must reject %q", raw)
	}

	// Verify mod_manifest_parse and service_spec_parse keep strict rejection (no security relaxation).
	mod_bad := []string{
		"id = 'hello'\nversion = \"1\"\napi = 1\n",
		"id = \"\"\"hello\"\"\"\nversion = \"1\"\napi = 1\n",
		"id = \"hello\\u0031\"\nversion = \"1\"\napi = 1\n",
		"id = \"hello\"\nname = \"hello\\b\"\nversion = \"1\"\napi = 1\n",
	}
	for src in mod_bad {
		_, ok, _ := mod_manifest_parse(src, allocator = context.temp_allocator)
		testing.expectf(t, !ok, "mod_manifest_parse must stay strict on %q", src)
	}
	svc_bad := []string{
		"name = 'Web'\nargv = [\"/bin/cat\"]\n",
		"name = \"\"\"Web\"\"\"\nargv = [\"/bin/cat\"]\n",
		"name = \"Web\\u0021\"\nargv = [\"/bin/cat\"]\n",
		"name = \"Web\"\nargv = ['/bin/cat']\n",
	}
	for src in svc_bad {
		_, ok, _ := service_spec_parse(src)
		testing.expectf(t, !ok, "service_spec_parse must stay strict on %q", src)
	}

	// Permissive mode accepts literal strings, full TOML escapes, and (when enabled) multiline strings.
	{
		v, ok := toml_parse_string(`'C:\raw\path'`, context.allocator, strict_basic_strings = false)
		defer delete(v)
		testing.expect(t, ok && v == `C:\raw\path`, "permissive literal string")
	}
	{
		v, ok := toml_parse_string(`"\b\f\n\r\t\"\\\u00E9\U0001F600"`, context.allocator, strict_basic_strings = false)
		defer delete(v)
		testing.expect(t, ok && v == "\b\f\n\r\t\"\\é😀", "permissive full escapes")
	}
	// Multiline basic: strips first immediate newline, supports line-ending backslash and 0-2 trailing quotes.
	{
		src := "\"\"\"\nline1\\\n   \t line2 \"q\" \"\"\"\""
		v, ok := toml_parse_string(src, context.allocator, strict_basic_strings = false, allow_multiline = true)
		defer delete(v)
		testing.expect(t, ok, "multiline basic string must parse")
		testing.expect_value(t, v, "line1line2 \"q\" \"")
	}
	// Multiline literal: no escaping, strips first immediate newline, supports 2 trailing quotes (5 total).
	{
		src := "'''\nraw \\n text'''''"
		v, ok := toml_parse_string(src, context.allocator, strict_basic_strings = false, allow_multiline = true)
		defer delete(v)
		testing.expect(t, ok, "multiline literal string must parse")
		testing.expect_value(t, v, "raw \\n text''")
	}
	// Permissive still rejects >5 closing quotes, surrogate escapes, unknown escapes, and multiline when disabled.
	perm_reject := []string{
		`"\uD800"`,
		`"\U00110000"`,
		`"\u123"`,
		`"\q"`,
		`"unclosed`,
		`'unclosed`,
	}
	for raw in perm_reject {
		v, ok := toml_parse_string(raw, context.allocator, strict_basic_strings = false, allow_multiline = true)
		testing.expectf(t, !ok && v == "", "permissive mode must reject %q", raw)
	}
	{
		_, ok_dis := toml_parse_string(`"""a"""`, context.allocator, strict_basic_strings = false, allow_multiline = false)
		testing.expect(t, !ok_dis, "multiline must be rejected when allow_multiline=false")
		_, ok_six := toml_parse_string(`"""a""""""`, context.allocator, strict_basic_strings = false, allow_multiline = true)
		testing.expect(t, !ok_six, "6 consecutive closing quotes must be rejected")
	}

	// Exhaustive toml_quote_string round-trip across every ASCII byte 0..127 + multibyte UTF-8.
	for b in 0 ..< 128 {
		orig := fmt.tprintf("pre%cpost", byte(b))
		quoted, qok := toml_quote_string(orig, context.allocator)
		testing.expectf(t, qok, "quote byte 0x%02x", b)
		parsed, pok := toml_parse_string(quoted, context.allocator, strict_basic_strings = false)
		testing.expectf(t, pok && parsed == orig, "round-trip byte 0x%02x: quoted=%s parsed=%q", b, quoted, parsed)
		delete(quoted)
		delete(parsed)
	}
	utf8_sample := "café — 日本語 😀 \"quoted\" \\path\\ \n\t\r\b\f\x01\x7f"
	q_utf8, q_ok := toml_quote_string(utf8_sample, context.allocator)
	defer delete(q_utf8)
	testing.expect(t, q_ok)
	p_utf8, p_ok := toml_parse_string(q_utf8, context.allocator, strict_basic_strings = false)
	defer delete(p_utf8)
	testing.expect(t, p_ok && p_utf8 == utf8_sample, "UTF-8 round-trip")

	// Invalid UTF-8 refused by toml_quote_string and codex_toml_string.
	_, bad_q := toml_quote_string("bad \xff utf8", context.allocator)
	testing.expect(t, !bad_q, "invalid UTF-8 refused")
	_, bad_c := codex_toml_string("bad \xff utf8")
	testing.expect(t, !bad_c, "codex_toml_string delegates UTF-8 refusal")
	free_all(context.temp_allocator)
}

// ---- 2. Comment stripping, table headers, and arrays ----

@(test)
toml_comments_headers_and_arrays :: proc(t: ^testing.T) {
	// Comments inside vs outside strings.
	testing.expect_value(t, toml_strip_comment(`k = "a#b" # tail`, strict_basic_strings = true), `k = "a#b" `)
	testing.expect_value(t, toml_strip_comment(`k = "a\"#b" # tail`, strict_basic_strings = true), `k = "a\"#b" `)
	testing.expect_value(t, toml_strip_comment(`k = "a\\"#tail`, strict_basic_strings = true), `k = "a\\"`)
	// In strict mode, literal '...' does not shield `#`.
	testing.expect_value(t, toml_strip_comment(`k = 'a#b'`, strict_basic_strings = true), `k = 'a`)
	// In permissive mode, literal '...' and inline triple-quoted strings shield `#`.
	testing.expect_value(t, toml_strip_comment(`k = 'a#b' # tail`, strict_basic_strings = false), `k = 'a#b' `)
	testing.expect_value(t, toml_strip_comment(`k = 'a\' # tail`, strict_basic_strings = false), `k = 'a\' `)
	testing.expect_value(t, toml_strip_comment(`k = """a"b#c""" # tail`, strict_basic_strings = false), `k = """a"b#c""" `)
	testing.expect_value(t, toml_strip_comment(`k = '''a'b#c''' # tail`, strict_basic_strings = false), `k = '''a'b#c''' `)

	// Table headers: bare, nested, array-table, quoted with dots/#, spacing normalization.
	{
		hdr, ok := toml_parse_table_header(`[section] # comment`, context.allocator)
		defer toml_table_header_destroy(&hdr, context.allocator)
		testing.expect(t, ok && !hdr.is_array && len(hdr.parts) == 1 && hdr.parts[0].value == "section" && !hdr.parts[0].quoted)
	}
	{
		hdr, ok := toml_parse_table_header(`[[ a . b ]]`, context.allocator)
		defer toml_table_header_destroy(&hdr, context.allocator)
		testing.expect(t, ok && hdr.is_array && len(hdr.parts) == 2 && hdr.parts[0].value == "a" && hdr.parts[1].value == "b")
		raw_name := toml_table_raw_name(hdr, context.allocator)
		defer delete(raw_name)
		testing.expect_value(t, raw_name, "a.b")
	}
	{
		hdr, ok := toml_parse_table_header(`[projects . "/w/my # app.v1"] # trailing`, context.allocator)
		defer toml_table_header_destroy(&hdr, context.allocator)
		testing.expect(t, ok && !hdr.is_array && len(hdr.parts) == 2)
		testing.expect(t, !hdr.parts[0].quoted && hdr.parts[0].value == "projects")
		testing.expect(t, hdr.parts[1].quoted && hdr.parts[1].value == "/w/my # app.v1")
		raw_name := toml_table_raw_name(hdr, context.allocator)
		defer delete(raw_name)
		testing.expect_value(t, raw_name, `projects."/w/my # app.v1"`)
	}
	{
		hdr, ok := toml_parse_table_header(`["quoted".'lit.key']`, context.allocator)
		defer toml_table_header_destroy(&hdr, context.allocator)
		testing.expect(t, ok && len(hdr.parts) == 2 && hdr.parts[0].quoted && hdr.parts[0].value == "quoted" && hdr.parts[1].quoted && hdr.parts[1].value == "lit.key")
	}

	bad_headers := []string{``, `[]`, `[[]]`, `[a.]`, `[.a]`, `[a..b]`, `[a b]`, `[[a]`, `[a]]`, `["unclosed]`, `['unclosed]`}
	for bh in bad_headers {
		hdr, ok := toml_parse_table_header(bh, context.allocator)
		testing.expectf(t, !ok && len(hdr.parts) == 0, "malformed header must fail cleanly: %q", bh)
	}

	// String arrays (strict vs permissive) + leak-free rejection.
	{
		arr, ok := toml_parse_string_array(`["a", "b\"c", ]`, context.allocator, strict_basic_strings = true)
		defer {
			for s in arr do delete(s)
			delete(arr)
		}
		testing.expect(t, ok && len(arr) == 2 && arr[0] == "a" && arr[1] == `b"c`)
	}
	{
		arr, ok := toml_parse_string_array(`[]`, context.allocator, strict_basic_strings = true)
		testing.expect(t, ok && len(arr) == 0 && arr == nil)
	}
	{
		_, ok_lit := toml_parse_string_array(`["ok", 'bad']`, context.allocator, strict_basic_strings = true)
		testing.expect(t, !ok_lit, "strict string array rejects literal string without leaking earlier item")
		arr, ok_perm := toml_parse_string_array(`["ok", 'good']`, context.allocator, strict_basic_strings = false)
		defer {
			for s in arr do delete(s)
			delete(arr)
		}
		testing.expect(t, ok_perm && len(arr) == 2 && arr[0] == "ok" && arr[1] == "good")
	}
	for bad_arr in ([]string{`"not array"`, `["a" "b"]`, `["a", unquoted]`, `["unclosed]`, `[,]`}) {
		_, ok := toml_parse_string_array(bad_arr, context.allocator, strict_basic_strings = true)
		testing.expectf(t, !ok, "bad string array must fail cleanly: %q", bad_arr)
	}

	// Int arrays (unsigned/signed, trailing comma toggle).
	{
		nums, ok := toml_parse_int_array(`[8787, 8788]`, context.allocator, unsigned_only = true, allow_trailing_comma = false)
		defer delete(nums)
		testing.expect(t, ok && len(nums) == 2 && nums[0] == 8787 && nums[1] == 8788)
	}
	{
		_, ok_tc := toml_parse_int_array(`[8787,]`, context.allocator, unsigned_only = true, allow_trailing_comma = false)
		testing.expect(t, !ok_tc, "trailing comma rejected when disabled")
		_, ok_sign := toml_parse_int_array(`[+8787]`, context.allocator, unsigned_only = true, allow_trailing_comma = false)
		testing.expect(t, !ok_sign, "sign rejected when unsigned_only=true")
		nums, ok_signed := toml_parse_int_array(`[-1, +2, 3,]`, context.allocator, unsigned_only = false, allow_trailing_comma = true)
		defer delete(nums)
		testing.expect(t, ok_signed && len(nums) == 3 && nums[0] == -1 && nums[1] == 2 && nums[2] == 3)
	}
	free_all(context.temp_allocator)
}

// ---- 3. Codex agent TOML scanner (subagent_parse_codex_toml) + Toml_Scan_Iter ----

@(test)
toml_codex_agent_and_scan_iter :: proc(t: ^testing.T) {
	// BOM + NUL + CRLF + multiline basic/literal + escapes + stopping at first [table].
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

	fm, body, ok := subagent_parse_codex_toml(raw, context.allocator)
	defer {
		delete(fm.name)
		delete(fm.description)
		delete(fm.model)
		delete(fm.thinking)
		delete(fm.mode)
		delete(body)
	}
	testing.expect(t, ok, "Codex TOML should parse")
	testing.expect_value(t, fm.name, "reviewer")
	testing.expect_value(t, fm.description, "Checks diffs")
	testing.expect_value(t, fm.model, "gpt-5")
	testing.expect_value(t, fm.thinking, "high")
	testing.expect_value(t, fm.mode, "read-only")
	testing.expect_value(t, body, `Follow the rules "strictly" "`)

	// Malformed quoted string in root fails cleanly with zero leaks.
	_, _, bad_ok := subagent_parse_codex_toml("name = \"ok\"\ndescription = \"unclosed\n", context.allocator)
	testing.expect(t, !bad_ok, "unclosed quoted string in root must fail")

	// Toml_Scan_Iter full-document mode emits both Table and Key_Value events cleanly.
	it := toml_scan_iter_init("\xef\xbb\xbfa = \"1\"\r\n[sec.\"x\"]\nb = '2'\n", root_only = false, allocator = context.allocator)
	defer toml_scan_iter_destroy(&it, context.allocator)
	events := 0
	for ev in toml_scan_next(&it, context.allocator) {
		events += 1
		switch ev.kind {
		case .Key_Value:
			delete(ev.value)
		case .Table:
			hdr := ev.header
			toml_table_header_destroy(&hdr, context.allocator)
		}
	}
	testing.expect(t, !it.failed && events == 3, "expected 3 events (kv, table, kv)")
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

	// service_spec_parse public boundary: baseline with valid ports succeeds, while trailing comma
	// and explicit '+' sign fail specifically on ports validation.
	_, svc_ok_base, svc_err_base := service_spec_parse("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787]\n")
	testing.expectf(t, svc_ok_base && svc_err_base == "", "baseline service_spec_parse failed: %s", svc_err_base)
	_, svc_ok_comma, svc_err_comma := service_spec_parse("name = \"demo\"\ncmd = \"echo hi\"\nports = [8787,]\n")
	testing.expectf(t, !svc_ok_comma && strings.contains(svc_err_comma, "ports"), "service_spec_parse must reject trailing comma in ports, got: %q", svc_err_comma)
	_, svc_ok_plus, svc_err_plus := service_spec_parse("name = \"demo\"\ncmd = \"echo hi\"\nports = [+8787]\n")
	testing.expectf(t, !svc_ok_plus && strings.contains(svc_err_plus, "ports"), "service_spec_parse must reject signed +port, got: %q", svc_err_plus)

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
