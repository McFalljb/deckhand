package core

import "core:mem"
import "core:slice"
import "core:strings"
import "core:testing"

@(test)
shell_parse_mode_isolation :: proc(t: ^testing.T) {
	// Pin the security-critical preset flags so normalizer tweaks cannot drift secret detection.
	testing.expect(t, SHELL_SPLIT_SECRET.extract_subst)
	testing.expect(t, SHELL_SPLIT_SECRET.split_single_amp)
	testing.expect(t, !SHELL_SPLIT_SECRET.drop_comments)
	testing.expect(t, !SHELL_SPLIT_SECRET.strip_heredocs)
	testing.expect(t, !SHELL_TOK_SECRET.preserve_subst)
	testing.expect(t, !SHELL_TOK_SECRET.stop_at_comment)
	testing.expect(t, !SHELL_TOK_SECRET.strict)
	testing.expect(t, SHELL_TOK_SECRET.split_newlines)
	testing.expect_value(t, SHELL_TOK_SECRET.dquote_escape, Shell_Dquote_Escape.Permissive)

	testing.expect(t, !SHELL_SPLIT_TOOL_CALL.extract_subst)
	testing.expect(t, SHELL_SPLIT_TOOL_CALL.split_single_amp)
	testing.expect(t, SHELL_SPLIT_TOOL_CALL.drop_comments)
	testing.expect(t, SHELL_SPLIT_TOOL_CALL.strip_heredocs)
	testing.expect(t, SHELL_TOK_TOOL_CALL.preserve_subst)
	testing.expect(t, SHELL_TOK_TOOL_CALL.stop_at_comment)
	testing.expect(t, !SHELL_TOK_TOOL_CALL.strict)
	testing.expect(t, SHELL_TOK_TOOL_CALL.split_newlines)
	testing.expect_value(t, SHELL_TOK_TOOL_CALL.dquote_escape, Shell_Dquote_Escape.Permissive)

	testing.expect(t, !SHELL_SPLIT_CODEX_VIEWER.extract_subst)
	testing.expect(t, !SHELL_SPLIT_CODEX_VIEWER.split_single_amp)
	testing.expect(t, !SHELL_SPLIT_CODEX_VIEWER.drop_comments)
	testing.expect(t, !SHELL_SPLIT_CODEX_VIEWER.strip_heredocs)

	// 1. Substitutions & comments in segment splitting: secret mode extracts inner commands and keeps `#`.
	cmd := "# leading comment\necho \"$(cat .env)\" `printenv` '$(literal)'"
	sec_segs := shell_split_segments(cmd, SHELL_SPLIT_SECRET)
	testing.expectf(t, slice.equal(sec_segs[:], []string{
		"# leading comment",
		"cat .env",
		"printenv",
		"echo \"$(cat .env)\" `printenv` '$(literal)'",
	}), "secret split: %v", sec_segs[:])

	tc_segs := shell_split_segments(cmd, SHELL_SPLIT_TOOL_CALL)
	testing.expectf(t, slice.equal(tc_segs[:], []string{
		"echo \"$(cat .env)\" `printenv` '$(literal)'",
	}), "tool-call split: %v", tc_segs[:])

	// 2. Substitutions & comments in tokenization: tool-call preserves `$(...)`/`...` and stops at `#`;
	// secret mode splits through both so nothing can hide behind a `#` or inside `FOO=$(...)`.
	seg := "FOO=$(git rev-parse HEAD) bar#keep # ~/.ssh/id_rsa"
	tc_toks, tc_err := shell_tokenize(seg, SHELL_TOK_TOOL_CALL)
	testing.expect_value(t, tc_err, Shell_Tok_Err.None)
	testing.expect_value(t, len(tc_toks), 2)
	if len(tc_toks) == 2 {
		testing.expect_value(t, tc_toks[0].text, "FOO=$(git rev-parse HEAD)")
		testing.expect(t, !tc_toks[0].quoted)
		testing.expect_value(t, tc_toks[1].text, "bar#keep")
		testing.expect(t, !tc_toks[1].quoted)
	}

	sec_toks, sec_err := shell_tokenize_texts(seg, SHELL_TOK_SECRET)
	testing.expect_value(t, sec_err, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(sec_toks[:], []string{
		"FOO=$(git", "rev-parse", "HEAD)", "bar#keep", "#", "~/.ssh/id_rsa",
	}), "secret toks: %v", sec_toks[:])

	// 3. Quoted tracking distinguishes `"while"` from unquoted `while`.
	qtoks, _ := shell_tokenize(`while "while" 'until' foo"bar" a\ b`, SHELL_TOK_TOOL_CALL)
	testing.expect_value(t, len(qtoks), 5)
	if len(qtoks) == 5 {
		testing.expect(t, qtoks[0].text == "while" && !qtoks[0].quoted)
		testing.expect(t, qtoks[1].text == "while" && qtoks[1].quoted)
		testing.expect(t, qtoks[2].text == "until" && qtoks[2].quoted)
		testing.expect(t, qtoks[3].text == "foobar" && qtoks[3].quoted)
		testing.expect(t, qtoks[4].text == "a b" && !qtoks[4].quoted)
	}
}

@(test)
shell_parse_dquote_escape_and_strict_errors :: proc(t: ^testing.T) {
	// Same double-quoted payload across all 3 double-quote escape modes.
	payload := `"\" \\ \$ \` + "`" + ` \n \a"`

	perm, e1 := shell_tokenize_texts(payload, SHELL_TOK_SECRET)
	testing.expect_value(t, e1, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(perm[:], []string{"\" \\ $ ` n a"}), "permissive: %q", perm[:])

	posix, e2 := shell_tokenize_texts(payload, SHELL_TOK_FLAGS)
	testing.expect_value(t, e2, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(posix[:], []string{"\" \\ $ ` \\n \\a"}), "posix: %q", posix[:])

	minimal, e3 := shell_tokenize_texts(payload, SHELL_TOK_SKILL_VERIFY)
	testing.expect_value(t, e3, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(minimal[:], []string{"\" \\ \\$ \\` \\n \\a"}), "minimal: %q", minimal[:])

	// Single-line modes do NOT split on \r or \n; segment modes DO.
	f_nl, ferr := flags_split("a\nb")
	testing.expect_value(t, ferr, "")
	testing.expectf(t, slice.equal(f_nl, []string{"a\nb"}), "flags_split newline: %q", f_nl)

	sv_nl, sv_ok, sv_err := skill_verify_split_argv("a\nb")
	testing.expect(t, sv_ok && sv_err == "")
	testing.expectf(t, slice.equal(sv_nl, []string{"a\nb"}), "skill_verify newline: %q", sv_nl)

	sec_nl, _ := shell_tokenize_texts("a\nb\rc", SHELL_TOK_SECRET)
	testing.expectf(t, slice.equal(sec_nl[:], []string{"a", "b", "c"}), "secret newline: %q", sec_nl[:])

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

	// Non-strict modes tolerate unclosed quotes and trailing backslash.
	ns_toks, ns_err := shell_tokenize_texts(`foo "bar\`, SHELL_TOK_SECRET)
	testing.expect_value(t, ns_err, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(ns_toks[:], []string{"foo", `bar\`}), "non-strict unclosed: %q", ns_toks[:])

	ns_bs, ns_bserr := shell_tokenize_texts(`foo\`, SHELL_TOK_TOOL_CALL)
	testing.expect_value(t, ns_bserr, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(ns_bs[:], []string{`foo\`}), "non-strict trailing bs: %q", ns_bs[:])
}

@(test)
shell_parse_segments_redirects_heredocs_and_subshells :: proc(t: ^testing.T) {
	// Pipes, chains, fd redirects (2>&1 / <&0 must NOT split), single `&` option.
	chain := "cmd1 2>&1 | cmd2 || cmd3 && cmd4 <&0 & cmd5; cmd6\ncmd7"
	s_all := shell_split_segments(chain, SHELL_SPLIT_SECRET)
	testing.expectf(t, slice.equal(s_all[:], []string{
		"cmd1 2>&1", "cmd2", "cmd3", "cmd4 <&0", "cmd5", "cmd6", "cmd7",
	}), "split_single_amp=true: %v", s_all[:])

	s_codex := shell_split_segments(chain, SHELL_SPLIT_CODEX_VIEWER)
	testing.expectf(t, slice.equal(s_codex[:], []string{
		"cmd1 2>&1", "cmd2", "cmd3", "cmd4 <&0 & cmd5", "cmd6", "cmd7",
	}), "split_single_amp=false: %v", s_codex[:])

	// Nested substitutions respect SHELL_SPLIT_MAX_DEPTH (4).
	nested := "a $(b $(c $(d $(e $(too_deep)))))"
	sn := shell_split_segments(nested, SHELL_SPLIT_SECRET)
	testing.expect(t, slice.contains(sn[:], "e $(too_deep)"))
	testing.expect(t, !slice.contains(sn[:], "too_deep"))

	// Heredoc stripping: strips <<EOF and <<-EOF (with tabs) but keeps <<< here-string.
	hd := strings.concatenate({
		"cat <<'EOF'\n",
		"rm -rf / # inside heredoc\n",
		"EOF\n",
		"cat <<-END\n",
		"\t\tinner line\n",
		"\tEND\n",
		"grep foo <<< \"bar\"\n",
	}, context.temp_allocator)
	hd_segs := shell_split_segments(hd, SHELL_SPLIT_TOOL_CALL)
	testing.expectf(t, slice.equal(hd_segs[:], []string{
		"cat <<'EOF'",
		"cat <<-END",
		`grep foo <<< "bar"`,
	}), "heredoc split: %v", hd_segs[:])

	// Subshell grouping paren stripping preserves quoted parens and balanced inner parens.
	sub1, _ := shell_tokenize("( (git status) )", SHELL_TOK_TOOL_CALL)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub1[:]), []string{"git", "status"}), "sub1")

	sub2, _ := shell_tokenize(`(echo foo(bar))`, SHELL_TOK_TOOL_CALL)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub2[:]), []string{"echo", "foo(bar)"}), "sub2")

	sub3, _ := shell_tokenize(`"(" ")"`, SHELL_TOK_TOOL_CALL)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub3[:]), []string{"(", ")"}), "sub3")

	sub4, _ := shell_tokenize("( () )", SHELL_TOK_TOOL_CALL)
	testing.expect_value(t, len(shell_tok_strip_subshell_parens(sub4[:])), 0)

	// Lossless round-trip of shell_quote_arg across all modes + quote_tilde difference.
	tricky := []string{"", "plain-1_2.3/4:5+6@7,8=9%", "~", "~/path", "a b", "it's", `"q"`, `a\b`, "$(id)", "`id`", "a;b|c&d#e"}
	sb_mem := strings.builder_make(context.temp_allocator)
	sb_flg := strings.builder_make(context.temp_allocator)
	for a, i in tricky {
		if i > 0 {
			strings.write_byte(&sb_mem, ' ')
			strings.write_byte(&sb_flg, ' ')
		}
		shell_quote_arg(&sb_mem, a, quote_tilde = false)
		shell_quote_arg(&sb_flg, a, quote_tilde = true)
	}
	testing.expect(t, !strings.contains(strings.to_string(sb_mem), "'~'"))
	testing.expect(t, strings.contains(strings.to_string(sb_flg), "'~'"))

	rt_mem, rt_e1 := shell_tokenize_texts(strings.to_string(sb_mem), SHELL_TOK_SECRET)
	testing.expect(t, rt_e1 == .None && slice.equal(rt_mem[:], tricky))
	rt_flg, rt_e2 := flags_split(strings.to_string(sb_flg))
	testing.expect(t, rt_e2 == "" && slice.equal(rt_flg, tricky))
	rt_sv, rt_ok, rt_e3 := skill_verify_split_argv(strings.to_string(sb_flg))
	testing.expect(t, rt_ok && rt_e3 == "" && slice.equal(rt_sv, tricky))
}

@(test)
shell_parse_no_memory_leaks :: proc(t: ^testing.T) {
	// Exercise every allocating path under an explicit Tracking_Allocator on happy paths,
	// empty inputs, and mid-stream strict errors, asserting 0 leaks and 0 bad frees.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// 1. shell_split_segments on heap allocator.
	segs := shell_split_segments("echo $(cat .env) && ls | wc -l", SHELL_SPLIT_SECRET, alloc)
	testing.expect_value(t, len(segs), 4)
	delete(segs)

	// 2. shell_tokenize happy path + subshell paren stripping on heap allocator.
	toks, err := shell_tokenize(`((git -C "a b" status)) # comment`, SHELL_TOK_TOOL_CALL, alloc)
	testing.expect_value(t, err, Shell_Tok_Err.None)
	stripped := shell_tok_strip_subshell_parens(toks[:], alloc)
	testing.expectf(t, slice.equal(stripped, []string{"git", "-C", "a b", "status"}), "stripped: %v", stripped)
	delete(stripped, alloc)
	for tok in toks do delete(tok.text, alloc)
	delete(toks)

	// 3. shell_tokenize_texts happy path on heap allocator.
	texts, terr := shell_tokenize_texts(`--model opus -c "a \"b\"" ''`, SHELL_TOK_FLAGS, alloc)
	testing.expect_value(t, terr, Shell_Tok_Err.None)
	testing.expect_value(t, len(texts), 5)
	for s in texts do delete(s, alloc)
	delete(texts)

	// 4. Empty / whitespace-only inputs do not leak on heap allocator.
	empty_f, ef_err := flags_split("   \t  ", alloc)
	testing.expect(t, ef_err == "" && len(empty_f) == 0)

	// 5. Strict error paths after earlier tokens were already allocated must free everything.
	for bad in ([]string{`one two 'unclosed`, `one two "unclosed`, `one two three\`}) {
		f_args, f_err := flags_split(bad, alloc)
		testing.expect(t, f_args == nil && f_err != "")

		sv_args, sv_ok, sv_err := skill_verify_split_argv(bad, alloc)
		testing.expect(t, sv_args == nil && !sv_ok && sv_err != "")
	}

	// 6. skill_verify_split_argv happy path on heap allocator.
	sv_ok_args, sv_ok, sv_err := skill_verify_split_argv(`go test "./pkg" 'a b'`, alloc)
	testing.expect(t, sv_ok && sv_err == "" && len(sv_ok_args) == 4)
	for s in sv_ok_args do delete(s, alloc)
	delete(sv_ok_args, alloc)

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)

	// Codex readonly viewer parity: empty quoted tokens dropped, unquoted backslash literal,
	// and subst delimiters not skipped over `;`.
	testing.expect(t, codex_shell_seg_is_readonly_viewer(`sed -n '1p' "" /root/skills/slug/SKILL.md`))
	testing.expect(t, !codex_shell_seg_is_readonly_viewer(`\"=/R/other/SKILL.md)tail1p more `))
	viewer_segs := shell_split_segments("cat `echo a; echo b` /R/slug/SKILL.md", SHELL_SPLIT_CODEX_VIEWER)
	testing.expect_value(t, len(viewer_segs), 2)
}
