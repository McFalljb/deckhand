package core

import "core:mem"
import "core:strings"
import "core:testing"

@(test)
frontmatter_split_raw_spans_bom_and_hr :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)

	// 1. Byte-exact raw slice preservation across LF, CRLF, trailing fence whitespace, and single UTF-8 BOM.
	Span_Case :: struct {
		label, raw:  string,
		reject_hr:   bool,
		found:       bool,
		closed:      bool,
		has_key:     bool,
		empty_block: bool,
		bom_len:     int,
		want_front:  string,
		want_body:   string,
	}

	cases := []Span_Case{
		{
			label      = "lf basic (default/note)",
			raw        = "---\nid: a1\nenabled: true\n---\n# Body\n",
			found      = true,
			closed     = true,
			has_key    = true,
			want_front = "id: a1\nenabled: true\n",
			want_body  = "# Body\n",
		},
		{
			label      = "crlf + bom byte-exact (note)",
			raw        = "\xef\xbb\xbf---\r\nid: a1\r\n---\r\nBody\r\n",
			found      = true,
			closed     = true,
			has_key    = true,
			bom_len    = 3,
			want_front = "id: a1\r\n",
			want_body  = "Body\r\n",
		},
		{
			label       = "empty block no trailing eol",
			raw         = "\xef\xbb\xbf---\r\n---",
			reject_hr   = true,
			found       = true,
			closed      = true,
			empty_block = true,
			bom_len     = 3,
			want_front  = "",
			want_body   = "",
		},
		{
			label      = "trailing ws on both fences + crlf",
			raw        = "\xef\xbb\xbf--- \t\r\nname: worker\r\n---\t\r\nPrompt\r\n",
			reject_hr  = true,
			found      = true,
			closed     = true,
			has_key    = true,
			bom_len    = 3,
			want_front = "name: worker\r\n",
			want_body  = "Prompt\r\n",
		},
		{
			label      = "default splitter also accepts trailing ws on opening fence",
			raw        = "--- \t\nname: s\n---\nBody",
			found      = true,
			closed     = true,
			has_key    = true,
			want_front = "name: s\n",
			want_body  = "Body",
		},
		{
			label     = "non-whitespace after opening dashes rejected",
			raw       = "---x\nname: s\n---\nBody",
			found     = false,
			closed    = false,
			want_body = "---x\nname: s\n---\nBody",
		},
		{
			label     = "subagent horizontal rule rejected",
			raw       = "---\n\n# Heading\n\n---\nAfter",
			reject_hr = true,
			found     = false,
			closed    = false,
			want_body = "---\n\n# Heading\n\n---\nAfter",
		},
		{
			label     = "subagent ws-only 2nd line rejected as hr",
			raw       = "---\n  \t \nname: a\n---\nBody",
			reject_hr = true,
			found     = false,
			closed    = false,
			want_body = "---\n  \t \nname: a\n---\nBody",
		},
		{
			label      = "mandatory fence allows blank 2nd line",
			raw        = "---\n\nid: a1\n---\nBody",
			found      = true,
			closed     = true,
			has_key    = true,
			want_front = "\nid: a1\n",
			want_body  = "Body",
		},
		{
			label      = "indented dashes never close frontmatter early",
			raw        = "---\ndescription: |-2\n  line1\n  ---\n  line2\n---\nBody",
			found      = true,
			closed     = true,
			has_key    = true,
			want_front = "description: |-2\n  line1\n  ---\n  line2\n",
			want_body  = "Body",
		},
		{
			label      = "unclosed exposes trailing front slice",
			raw        = "\xef\xbb\xbf--- \nname: broken\nlocked: true\n",
			found      = true,
			closed     = false,
			has_key    = true,
			bom_len    = 3,
			want_front = "name: broken\nlocked: true\n",
			want_body  = "\xef\xbb\xbf--- \nname: broken\nlocked: true\n",
		},
		{
			label      = "closed without key line",
			raw        = "---\njust plain prose\n---\nBody",
			reject_hr  = true,
			found      = true,
			closed     = true,
			has_key    = false,
			want_front = "just plain prose\n",
			want_body  = "Body",
		},
		{
			label     = "double bom only strips one",
			raw       = "\xef\xbb\xbf\xef\xbb\xbf---\nname: a\n---\nBody",
			found     = false,
			closed    = false,
			bom_len   = 3,
			want_body = "\xef\xbb\xbf\xef\xbb\xbf---\nname: a\n---\nBody",
		},
	}

	closed_hits, unclosed_hits, hr_hits := 0, 0, 0
	for c in cases {
		sp := frontmatter_split(c.raw, reject_horizontal_rule = c.reject_hr)
		testing.expectf(t, fm_split_check(c.raw, sp), "%s: split invariant failed: %v", c.label, sp)
		testing.expectf(t, sp.found == c.found, "%s: found=%v want %v", c.label, sp.found, c.found)
		testing.expectf(t, sp.closed == c.closed, "%s: closed=%v want %v", c.label, sp.closed, c.closed)
		testing.expectf(t, sp.has_key == c.has_key, "%s: has_key=%v want %v", c.label, sp.has_key, c.has_key)
		testing.expectf(t, sp.is_empty_block == c.empty_block, "%s: is_empty_block=%v want %v", c.label, sp.is_empty_block, c.empty_block)
		testing.expectf(t, sp.bom_len == c.bom_len, "%s: bom_len=%d want %d", c.label, sp.bom_len, c.bom_len)
		testing.expectf(t, sp.front == c.want_front, "%s: front=%q want %q", c.label, sp.front, c.want_front)
		testing.expectf(t, sp.body == c.want_body, "%s: body=%q want %q", c.label, sp.body, c.want_body)
		if sp.closed {
			// Verify zero-copy byte-exactness against raw.
			testing.expectf(t, raw_data(sp.header) == raw_data(c.raw), "%s: header must alias raw", c.label)
			testing.expectf(t, strings.concatenate({sp.header, sp.body}, context.temp_allocator) == c.raw, "%s: header+body == raw", c.label)
			closed_hits += 1
		} else if sp.found {
			unclosed_hits += 1
		} else if c.reject_hr {
			hr_hits += 1
		}
	}
	testing.expect(t, closed_hits >= 7 && unclosed_hits >= 1 && hr_hits >= 2, "all split branches exercised")

	// subagent_split_raw_frontmatter preserves CRLF + BOM byte-exact prefix.
	raw_crlf := "\xef\xbb\xbf---\r\nname: reviewer\r\n# keep comment\r\n---\r\nBody\r\n"
	pfx, body, ok := subagent_split_raw_frontmatter(raw_crlf)
	testing.expect(t, ok, "crlf+bom split ok")
	testing.expect_value(t, pfx, "\xef\xbb\xbf---\r\nname: reviewer\r\n# keep comment\r\n---\r\n")
	testing.expect_value(t, body, "Body\r\n")
	testing.expect_value(t, strings.concatenate({pfx, body}, context.temp_allocator), raw_crlf)
}

@(test)
frontmatter_strict_flat_and_unified_unquote :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)

	// Exact strict error messages (jobs_note contract).
	Strict_Err_Case :: struct {
		front, want_err: string,
	}
	strict_errs := []Strict_Err_Case{
		{"  indented: 1\n", "frontmatter line 1: indented lines are not supported (flat key: value only)"},
		{"no colon line\n", "frontmatter line 1: expected key: value"},
		{"bad key: 1\n", `frontmatter line 1: bad key "bad key"`},
		{"key:nospace\n", "frontmatter line 1: expected a space after key:"},
		{"id: a\nid: b\n", "frontmatter line 2: id is set twice"},
		{"x: \"bad\\x\"\n", "frontmatter line 1 (x): unsupported escape in a quoted string"},
		{"x: \"unclosed\n", "frontmatter line 1 (x): a quoted string that never ends"},
		{"x: \"ok\" trailing\n", "frontmatter line 1 (x): text after a quoted string"},
		{"x: \"ok\"#nospace\n", "frontmatter line 1 (x): text after a quoted string"},
		{"x: [a, b\n", "frontmatter line 1 (x): a list that never ends (lists stay on one line)"},
		{"x: [a] extra\n", "frontmatter line 1 (x): text after a list"},
		{"x: [a, ]\n", "frontmatter line 1 (x): an empty list item"},
		{"x: [\"a\" extra]\n", "frontmatter line 1 (x): text after a quoted list item"},
		{"x: [a:b]\n", "frontmatter line 1 (x): nested values are not supported"},
		{"x: |\n", "frontmatter line 1 (x): only plain values, quoted strings and [a, b] lists are supported"},
		{"x: {a: 1}\n", "frontmatter line 1 (x): only plain values, quoted strings and [a, b] lists are supported"},
		{"x: - a\n", "frontmatter line 1 (x): block lists are not supported (use [a, b])"},
	}
	for tc in strict_errs {
		_, _, err := fm_parse_flat(tc.front)
		testing.expectf(t, err == tc.want_err, "strict %q:\n got: %q\nwant: %q", tc.front, err, tc.want_err)
	}

	// Valid strict parse preserves case, standard YAML escapes (\n \r \t \" \\), comments, and quoted commas in lists.
	strict_ok := "Id: a1 # comment\nsummary: \"line1\\r\\n\\t\\\"q\\\"\\\\\" # c\nsingle: 'it''s ok'\nitems: [\"src/a,b\", 'c''d', plain] # list\nempty_list: []\n"
	svals, skeys, serr := fm_parse_flat(strict_ok)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, len(skeys), 5)
	testing.expect_value(t, svals["Id"].s, "a1")
	testing.expect_value(t, svals["summary"].s, "line1\r\n\t\"q\"\\")
	testing.expect_value(t, svals["single"].s, "it's ok")
	testing.expect(t, svals["items"].is_list && len(svals["items"].list) == 3, "3 list items")
	testing.expect_value(t, svals["items"].list[0], "src/a,b")
	testing.expect_value(t, svals["items"].list[1], "c'd")
	testing.expect_value(t, svals["items"].list[2], "plain")
	testing.expect(t, svals["empty_list"].is_list && len(svals["empty_list"].list) == 0, "empty list")

	// Unified YAML unquoting strips trailing `#` comments and decodes quotes/escapes uniformly.
	testing.expect_value(t, fm_unquote("fix issue #42"), "fix issue")
	testing.expect_value(t, fm_unquote(`"fix issue #42"`), "fix issue #42")
	testing.expect_value(t, fm_unquote(`"quoted" # tail`), "quoted")
	testing.expect_value(t, fm_unquote(`'it''s' # tail`), "it's")
	testing.expect_value(t, fm_unquote("bar#keep"), "bar#keep")
}

@(test)
frontmatter_locked_skill_and_subagent_lint_parity :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)

	// Unclosed / corrupt locked skill fallback parity.
	testing.expect(t, skill_raw_frontmatter_is_locked("\xef\xbb\xbf---\nname: broken\nlocked: true\n"), "BOM + unclosed locked")
	testing.expect(t, skill_raw_frontmatter_is_locked("--- \t\n\nlocked: \"true\" # note"), "trailing ws + blank line + unclosed locked")
	testing.expect(t, !skill_raw_frontmatter_is_locked("---\nname: ok\nlocked: false\n---\nlocked: true\n"), "locked: true in body ignored")
	testing.expect(t, !skill_raw_frontmatter_is_locked("plain markdown\nlocked: true\n"), "no fence ignored")

	// skill_parse_frontmatter accepts trailing ws on fences uniformly, rejects non-ws `---x` and unclosed fences.
	meta_ws, body_ws, ok_ws, err_ws := skill_parse_frontmatter("--- \t\nname: x # note\n---\t\nBody")
	testing.expectf(t, ok_ws && err_ws == "" && meta_ws.name == "x" && body_ws == "Body", "trailing ws fence accepted: ok=%v err=%q name=%q", ok_ws, err_ws, meta_ws.name)
	_, _, ok_open, err_open := skill_parse_frontmatter("---x\nname: x\n---\nBody")
	testing.expect(t, !ok_open && err_open == "missing YAML frontmatter opening delimiter (---)", err_open)
	_, _, ok_close, err_close := skill_parse_frontmatter("---\nname: x\n")
	testing.expect(t, !ok_close && err_close == "missing YAML frontmatter closing delimiter (---)", err_close)

	// Subagent lint & parse parity on edge cases.
	unclosed_issues := subagent_lint_raw_frontmatter("---\nname: a\n")
	testing.expect(t, len(unclosed_issues) == 1 && unclosed_issues[0].code == "malformed_frontmatter", "unclosed flagged")
	_, _, unclosed_has := subagent_parse_md("---\nname: a\n")
	testing.expect(t, !unclosed_has, "unclosed parse_md returns has_fm=false")

	nokey_issues := subagent_lint_raw_frontmatter("---\njust text\n---\nBody")
	testing.expect(t, len(nokey_issues) == 1 && nokey_issues[0].code == "malformed_frontmatter", "no-key flagged")
	_, _, nokey_has := subagent_parse_md("---\njust text\n---\nBody")
	testing.expect(t, !nokey_has, "no-key parse_md returns has_fm=false")

	hr_issues := subagent_lint_raw_frontmatter("---\n\n# Heading\n")
	testing.expect_value(t, len(hr_issues), 0)
	empty_issues := subagent_lint_raw_frontmatter("---\n---\nBody")
	testing.expect_value(t, len(empty_issues), 0)
}

@(test)
frontmatter_roundtrip_and_zero_memory_leaks :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// Scalar quote -> unquote round-trip under Tracking_Allocator.
	samples := []string{
		"",
		"plain-value",
		" leading and trailing ",
		"true",
		"key: value",
		"quote \"here\" and \\ slash",
		"line1\nline2\tindented\rraw",
		"comment # inside",
		"~/workspace/project",
	}
	for s in samples {
		q := fm_quote_double(s, allocator = alloc)
		u := fm_unquote(q, allocator = alloc)
		testing.expectf(t, u == s, "quote/unquote roundtrip %q -> %q -> %q", s, q, u)
		delete(q, alloc)
		delete(u, alloc)

		b := strings.builder_make(alloc)
		fm_write_scalar(&b, s)
		encoded := strings.to_string(b)
		decoded := fm_unquote(encoded, allocator = alloc)
		testing.expectf(t, decoded == s, "write_scalar/unquote roundtrip %q -> %q -> %q", s, encoded, decoded)
		delete(decoded, alloc)
		strings.builder_destroy(&b)
	}

	// Unquote rejection path (trailing garbage after quote) must not leak.
	rej := fm_unquote(`"abc" trailing`, allocator = alloc)
	testing.expect_value(t, rej, `"abc" trailing`)
	delete(rej, alloc)

	// Block scalar write -> parse round-trip on explicit allocator.
	blk_orig := "  leading spaces\n---\n\nkey: value"
	bb := strings.builder_make(alloc)
	fm_write_block_scalar(&bb, "description", blk_orig)
	blk_lines := strings.split(strings.trim_suffix(strings.to_string(bb), "\n"), "\n", context.temp_allocator)
	folded, exp_ind, is_blk := frontmatter_block_scalar_header(strings.trim_space(strings.trim_prefix(blk_lines[0], "description:")))
	testing.expect(t, is_blk && !folded && exp_ind == 2, "|-2 header parsed")
	blk_got, blk_next := frontmatter_parse_block_scalar(blk_lines, 1, folded, exp_ind, alloc)
	testing.expect_value(t, blk_got, blk_orig)
	testing.expect_value(t, blk_next, len(blk_lines))
	delete(blk_got, alloc)
	strings.builder_destroy(&bb)

	// Strict flat parser (happy & error paths) on Tracking_Allocator.
	destroy_flat :: proc(vals: ^map[string]Fm_Value, keys: ^[dynamic]string, alloc := context.allocator) {
		for _, v in vals {
			if v.is_list {
				for item in v.list do delete(item, alloc)
				delete(v.list, alloc)
			} else {
				delete(v.s, alloc)
			}
		}
		for k in keys^ do delete(k, alloc)
		delete(vals^)
		delete(keys^)
	}

	sv, sk, se := fm_parse_flat("id: x1\ntouches: [\"a,b\", c]\n", alloc)
	testing.expect_value(t, se, "")
	testing.expect_value(t, sv["id"].s, "x1")
	destroy_flat(&sv, &sk, alloc)

	// Error path after partial allocations must still be cleanly destroyable with zero leaks.
	sv_err, sk_err, se_err := fm_parse_flat("id: x1\nbad: [\"a\", \"unclosed]\n", alloc)
	testing.expect(t, se_err != "", "strict error returned")
	destroy_flat(&sv_err, &sk_err, alloc)

	// Clean lint returns empty slice without heap allocation.
	clean_issues := subagent_lint_raw_frontmatter("---\nname: a\nmode: writer\n---\nBody\n", alloc)
	testing.expect_value(t, len(clean_issues), 0)
	// Scalar & unknown keys with empty value / inline comment / comment before column-0 block list must lint clean.
	for lint_ok_src in ([]string{
		"---\nmode:\n- writer\n---\nBody.\n",
		"---\ncustom_list: # allowed\n- one\n---\nBody.\n",
		"---\nmode: # default\n- writer\n---\nBody.\n",
		"---\ncustom_list:\n# note\n- one\n---\nBody.\n",
		"---\nmode:\n# note\n- writer\n---\nBody.\n",
	}) {
		iss := subagent_lint_raw_frontmatter(lint_ok_src, alloc)
		testing.expect_value(t, len(iss), 0)
	}
	// Indented user comment after an empty scalar key must be preserved in fm.extra_lines on parse.
	cmt_fm, _, cmt_ok := subagent_parse_md("---\nname:\n  # user comment\nmode: writer\n---\nBody.\n", context.temp_allocator)
	testing.expect(t, cmt_ok && len(cmt_fm.extra_lines) == 1 && cmt_fm.extra_lines[0] == "  # user comment")
	// Dirty lint allocates only issues + messages; freeing leaves zero leaks.
	dirty_issues := subagent_lint_raw_frontmatter("---\nmode: bogus\nnot yaml\n---\nBody\n", alloc)
	testing.expect_value(t, len(dirty_issues), 2)
	for iss in dirty_issues do delete(iss.message, alloc)
	delete(dirty_issues, alloc)

	// Claude-native adopt: quoted CSV, multi-quoted, and YAML list all yield ["Bash", "Edit"];
	// `effort: high # note` strips the YAML inline comment and maps cleanly to `thinking: high`.
	for dis_line in ([]string{
		`disallowedTools: "Bash, Edit"`,
		`disallowedTools: "Bash","Edit"`,
		`disallowedTools: "Bash", "Edit"`,
		`disallowedTools: ["Bash", "Edit"]`,
	}) {
		adopt_in := strings.concatenate({"---\nname: guard\n", dis_line, "\neffort: high # keep note\n---\nBody.\n"}, context.temp_allocator)
		adopt_out, adopt_err := subagent_convert_native_to_canonical(Subagent_Custom_File{format = "md"}, adopt_in, "guard", context.temp_allocator)
		testing.expect_value(t, adopt_err, "")
		adopt_fm, _, adopt_ok := subagent_parse_md(adopt_out, context.temp_allocator)
		testing.expect(t, adopt_ok)
		testing.expect_value(t, len(adopt_fm.exclude_tools), 2)
		if len(adopt_fm.exclude_tools) == 2 {
			testing.expect_value(t, adopt_fm.exclude_tools[0], "Bash")
			testing.expect_value(t, adopt_fm.exclude_tools[1], "Edit")
		}
		testing.expect_value(t, adopt_fm.thinking, "high")
	}

	// Scope CSV uses unified YAML unquoting (`''` in single quotes, `\\` in double quotes, `#` comments stripped),
	// and scope_format_lines round-trips paths containing `#` (e.g. `"/tmp/project #2"`) losslessly.
	sc_bs, sc_bs_ok, sc_bs_err := scope_parse_axis_csv("scope_projects", `"/tmp/a\\b" # comment`, context.temp_allocator)
	testing.expect(t, sc_bs_ok && sc_bs_err == "" && len(sc_bs) == 1 && sc_bs[0] == `/tmp/a\b`)
	sc_sq, sc_sq_ok, sc_sq_err := scope_parse_axis_csv("scope_projects", `'/tmp/it''s'`, context.temp_allocator)
	testing.expect(t, sc_sq_ok && sc_sq_err == "" && len(sc_sq) == 1 && sc_sq[0] == `/tmp/it's`)
	{
		sc_orig: Artifact_Scope
		testing.expect(t, scope_parse_line(&sc_orig, "scope_projects", `"/tmp/project #2"`))
		testing.expect(t, !sc_orig.invalid && len(sc_orig.projects) == 1 && sc_orig.projects[0] == "/tmp/project #2")
		sb := strings.builder_make(context.temp_allocator)
		scope_format_lines(&sb, sc_orig)
		formatted := strings.to_string(sb)
		val_line := strings.trim_space(strings.trim_prefix(strings.trim_suffix(formatted, "\n"), "scope_projects:"))
		sc_rt: Artifact_Scope
		testing.expect(t, scope_parse_line(&sc_rt, "scope_projects", val_line))
		testing.expectf(t, !sc_rt.invalid && len(sc_rt.projects) == 1 && sc_rt.projects[0] == "/tmp/project #2",
			"scope_format_lines round-trip for # path failed: formatted=%q got=%v", formatted, sc_rt.projects)
	}

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
}
