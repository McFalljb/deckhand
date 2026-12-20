package core

// Caller-specific contracts for the shared frontmatter, TOML and shell parsers.

import "core:fmt"
import "core:mem"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"

when ODIN_TEST {

@(test)
frontmatter_locked_skill_and_subagent_lint_parity :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)

	// subagent_split_raw_frontmatter preserves CRLF + BOM byte-exact prefix.
	raw_crlf := "\xef\xbb\xbf---\r\nname: reviewer\r\n# keep comment\r\n---\r\nBody\r\n"
	pfx, body, ok := subagent_split_raw_frontmatter(raw_crlf)
	testing.expect(t, ok, "crlf+bom split ok")
	testing.expect_value(t, pfx, "\xef\xbb\xbf---\r\nname: reviewer\r\n# keep comment\r\n---\r\n")
	testing.expect_value(t, body, "Body\r\n")
	testing.expect_value(t, strings.concatenate({pfx, body}, context.temp_allocator), raw_crlf)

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
frontmatter_caller_roundtrip_and_zero_memory_leaks :: proc(t: ^testing.T) {
	defer free_all(context.temp_allocator)
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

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

@(test)
toml_unified_scanner_and_caller_validation :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	_, bad_c := codex_toml_string("bad \xff utf8")
	testing.expect(t, !bad_c, "codex_toml_string delegates UTF-8 refusal")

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

	// 2. mod_manifest_parse & service_spec_parse accept standard TOML (literal strings, \uXXXX escapes,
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

@(test)
toml_codex_digest_and_secret_safe_mcp :: proc(t: ^testing.T) {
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

@(test)
shell_parse_flags_and_skill_verify :: proc(t: ^testing.T) {
	payload := `"\" \\ \$ \` + "`" + ` \n \a"`
	want_posix := []string{"\" \\ $ ` \\n \\a"}

	flg_out, flg_err := flags_split(payload)
	testing.expect_value(t, flg_err, "")
	testing.expectf(t, slice.equal(flg_out, want_posix), "flags_split: %q", flg_out)

	sv_out, sv_ok, sv_err := skill_verify_split_argv(payload)
	testing.expect(t, sv_ok && sv_err == "")
	testing.expectf(t, slice.equal(sv_out, want_posix), "skill_verify: %q", sv_out)

	// Exact error wording parity for flags_split.
	_, err_sq := flags_split("foo 'unclosed")
	testing.expect_value(t, err_sq, "a ' quote is not closed")
	_, err_dq := flags_split(`foo "unclosed`)
	testing.expect_value(t, err_dq, `a " quote is not closed`)
	_, err_dq_bs := flags_split(`foo "unclosed\`)
	testing.expect_value(t, err_dq_bs, `a " quote is not closed`)
	_, err_bs := flags_split(`foo bar\`)
	testing.expect_value(t, err_bs, "a backslash at the end of the flags")

	// Exact error wording parity for skill_verify_split_argv.
	_, ok_e, err_e := skill_verify_split_argv("   \t ")
	testing.expect(t, !ok_e)
	testing.expect_value(t, err_e, "empty verify command")
	_, ok_sq, err_vsq := skill_verify_split_argv("go test 'unclosed")
	testing.expect(t, !ok_sq)
	testing.expect_value(t, err_vsq, "unclosed quote in verify command")
	_, ok_dq, err_vdq := skill_verify_split_argv(`go test "unclosed`)
	testing.expect(t, !ok_dq)
	testing.expect_value(t, err_vdq, "unclosed quote in verify command")
	_, ok_bs, err_vbs := skill_verify_split_argv(`go test \`)
	testing.expect(t, !ok_bs)
	testing.expect_value(t, err_vbs, "trailing backslash in verify command")

	tricky := []string{"", "plain-1_2.3/4:5+6@7,8=9%", "~", "~/path", "a b", "it's", `"q"`, `a\b`, "$(id)", "`id`", "a;b|c&d#e", "#hash"}
	joined := flags_join(tricky)
	rt_flg, rt_e2 := flags_split(joined)
	testing.expect(t, rt_e2 == "" && slice.equal(rt_flg, tricky))
	rt_sv, rt_ok, rt_e3 := skill_verify_split_argv(joined)
	testing.expect(t, rt_ok && rt_e3 == "" && slice.equal(rt_sv, tricky))
}

@(test)
shell_parse_codex_readonly_viewer :: proc(t: ^testing.T) {
	// Codex readonly viewer uses standard POSIX semantics: preserves empty quoted tokens (so
	// `sed -n '1p' "" path` is rejected as invalid 4-arg sed), rejects invalid env-var syntax,
	// unclosed quotes, and unquoted/double-quoted command substitutions, and ignores `#` comments
	// when extracting read skill paths.
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`sed -n '1p' "" /root/skills/slug/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`\"=/R/other/SKILL.md)tail1p more `))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`cat "unclosed /root/skills/slug/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`X=$(touch /tmp/marker) cat /root/skills/slug/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`X="$(touch /tmp/marker)" cat /root/skills/slug/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("X=`touch /tmp/marker` cat /root/skills/slug/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer("X=\"`touch /tmp/marker`\" cat /root/skills/slug/SKILL.md"))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`cat /R/skills/real/SKILL.md file\ #2 $(touch /tmp/marker)`))
	testing.expect(t, codex_shell_seg_is_readonly_viewer(`FOO=1 cat /root/skills/slug/SKILL.md`))
	testing.expect(t, codex_shell_seg_is_readonly_viewer(`X='$(literal)' cat /root/skills/slug/SKILL.md`))
	testing.expect(t, codex_shell_seg_is_readonly_viewer(`X="\$(literal)" cat /root/skills/slug/SKILL.md`))

	// Commented skill paths and commented semicolons after `#` must NOT be split or credited as read.
	comment_dst := make([dynamic]string, context.temp_allocator)
	codex_extract_shell_readonly_skill_reads("sed -n 1p /tmp/other # /R/skills/commented-skill/SKILL.md", {"/R/skills"}, &comment_dst, context.temp_allocator)
	testing.expectf(t, len(comment_dst) == 0, "commented skill path must not be credited, got: %v", comment_dst[:])
	comment_semi_dst := make([dynamic]string, context.temp_allocator)
	codex_extract_shell_readonly_skill_reads("sed -n 1p /tmp/other # ignored; cat /R/skills/fake/SKILL.md", {"/R/skills"}, &comment_semi_dst, context.temp_allocator)
	testing.expectf(t, len(comment_semi_dst) == 0, "commented semicolon must not start a fake cat segment, got: %v", comment_semi_dst[:])
	multiline_comment_dst := make([dynamic]string, context.temp_allocator)
	codex_extract_shell_readonly_skill_reads("sed -n 1p /tmp/other # ignored; cat /R/skills/fake/SKILL.md\ncat /R/skills/next/SKILL.md", {"/R/skills"}, &multiline_comment_dst, context.temp_allocator)
	testing.expectf(t, len(multiline_comment_dst) == 1 && multiline_comment_dst[0] == "next", "line after comment must still be credited, got: %v", multiline_comment_dst[:])
	real_dst := make([dynamic]string, context.temp_allocator)
	codex_extract_shell_readonly_skill_reads("sed -n '1p' /R/skills/real-skill/SKILL.md # /R/skills/commented-skill/SKILL.md", {"/R/skills"}, &real_dst, context.temp_allocator)
	testing.expectf(t, len(real_dst) == 1 && real_dst[0] == "real-skill", "real skill credited without commented skill, got: %v", real_dst[:])
}

@(test)
shell_parse_callers_no_memory_leaks :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// 1. Empty / whitespace-only inputs do not leak on heap allocator.
	empty_f, ef_err := flags_split("   \t  ", alloc)
	testing.expect(t, ef_err == "" && len(empty_f) == 0)

	// 2. Strict error paths after earlier tokens were already allocated must free everything.
	for bad in ([]string{`one two 'unclosed`, `one two "unclosed`, `one two three\`}) {
		f_args, f_err := flags_split(bad, alloc)
		testing.expect(t, f_args == nil && f_err != "")

		sv_args, sv_ok, sv_err := skill_verify_split_argv(bad, alloc)
		testing.expect(t, sv_args == nil && !sv_ok && sv_err != "")
	}

	// 3. skill_verify_split_argv happy path on heap allocator.
	sv_ok_args, sv_ok, sv_err := skill_verify_split_argv(`go test "./pkg" 'a b'`, alloc)
	testing.expect(t, sv_ok && sv_err == "" && len(sv_ok_args) == 4)
	for s in sv_ok_args do delete(s, alloc)
	delete(sv_ok_args, alloc)

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
}

}
