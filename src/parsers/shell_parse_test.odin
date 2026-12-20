package parsers

import "core:mem"
import "core:slice"
import "core:strings"
import "core:testing"

@(test)
shell_parse_mode_isolation :: proc(t: ^testing.T) {
	// 1. Substitutions & comments in segment splitting: secret-scan mode extracts inner commands
	// and preserves `#` comments; standard mode keeps substitutions intact and drops comments.
	cmd := "# leading comment\necho \"$(cat .env)\" `printenv` '$(literal)'"
	sec_segs := shell_split_segments(cmd, SHELL_MODE_SECRET_SCAN)
	testing.expectf(t, slice.equal(sec_segs[:], []string{
		"# leading comment",
		"cat .env",
		"printenv",
		"echo \"$(cat .env)\" `printenv` '$(literal)'",
	}), "secret split: %v", sec_segs[:])

	std_segs := shell_split_segments(cmd, SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(std_segs[:], []string{
		"echo \"$(cat .env)\" `printenv` '$(literal)'",
	}), "standard split: %v", std_segs[:])

	// 2. Substitutions & comments in tokenization: standard mode preserves `$(...)`/`...` and
	// stops at `#`; secret-scan mode splits through both so nothing hides behind `#` or `$(...)`.
	seg := "FOO=$(git rev-parse HEAD) bar#keep # ~/.ssh/id_rsa"
	std_toks, std_err := shell_tokenize(seg, SHELL_MODE_STANDARD)
	testing.expect_value(t, std_err, Shell_Tok_Err.None)
	testing.expect_value(t, len(std_toks), 2)
	if len(std_toks) == 2 {
		testing.expect_value(t, std_toks[0].text, "FOO=$(git rev-parse HEAD)")
		testing.expect(t, !std_toks[0].quoted)
		testing.expect_value(t, std_toks[1].text, "bar#keep")
		testing.expect(t, !std_toks[1].quoted)
	}

	sec_toks, sec_err := shell_tokenize_texts(seg, SHELL_MODE_SECRET_SCAN)
	testing.expect_value(t, sec_err, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(sec_toks[:], []string{
		"FOO=$(git", "rev-parse", "HEAD)", "bar#keep", "#", "~/.ssh/id_rsa",
	}), "secret toks: %v", sec_toks[:])

	// 3. Quoted tracking distinguishes `"while"` from unquoted `while`.
	qtoks, _ := shell_tokenize(`while "while" 'until' foo"bar" a\ b`, SHELL_MODE_STANDARD)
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
shell_parse_posix_escapes_and_tolerant_errors :: proc(t: ^testing.T) {
	// Standard POSIX double-quote escaping (`$`, `` ` ``, `"`, `\` only) is uniform across
	// standard and secret-scan modes.
	payload := `"\" \\ \$ \` + "`" + ` \n \a"`
	want_posix := []string{"\" \\ $ ` \\n \\a"}

	std_out, e1 := shell_tokenize_texts(payload, SHELL_MODE_STANDARD)
	testing.expect_value(t, e1, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(std_out[:], want_posix), "standard: %q", std_out[:])

	sec_out, e2 := shell_tokenize_texts(payload, SHELL_MODE_SECRET_SCAN)
	testing.expect_value(t, e2, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(sec_out[:], want_posix), "secret_scan: %q", sec_out[:])

	// Newlines separate words uniformly in both modes (single-line callers enforce newline
	// rejection at their own validation boundaries).
	std_nl, _ := shell_tokenize_texts("a\nb\rc", SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(std_nl[:], []string{"a", "b", "c"}), "standard newline: %q", std_nl[:])
	sec_nl, _ := shell_tokenize_texts("a\nb\rc", SHELL_MODE_SECRET_SCAN)
	testing.expectf(t, slice.equal(sec_nl[:], []string{"a", "b", "c"}), "secret newline: %q", sec_nl[:])

	// Non-strict tokenization tolerates unclosed quotes and trailing backslash (secret-scan
	// must never drop tokens on malformed input).
	ns_toks, ns_err := shell_tokenize_texts(`cat .env "unclosed\`, SHELL_MODE_SECRET_SCAN)
	testing.expect_value(t, ns_err, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(ns_toks[:], []string{"cat", ".env", `unclosed\`}), "non-strict unclosed: %q", ns_toks[:])

	ns_bs, ns_bserr := shell_tokenize_texts(`foo\`, SHELL_MODE_STANDARD)
	testing.expect_value(t, ns_bserr, Shell_Tok_Err.None)
	testing.expectf(t, slice.equal(ns_bs[:], []string{`foo\`}), "non-strict trailing bs: %q", ns_bs[:])
}

@(test)
shell_parse_segments_redirects_heredocs_and_subshells :: proc(t: ^testing.T) {
	// Pipes, chains, fd redirects (2>&1 / <&0 must NOT split), single `&` splits in both modes.
	chain := "cmd1 2>&1 | cmd2 || cmd3 && cmd4 <&0 & cmd5; cmd6\ncmd7"
	want_chain := []string{"cmd1 2>&1", "cmd2", "cmd3", "cmd4 <&0", "cmd5", "cmd6", "cmd7"}
	s_sec := shell_split_segments(chain, SHELL_MODE_SECRET_SCAN)
	testing.expectf(t, slice.equal(s_sec[:], want_chain), "secret split: %v", s_sec[:])
	s_std := shell_split_segments(chain, SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(s_std[:], want_chain), "standard split: %v", s_std[:])

	// Nested substitutions respect SHELL_SPLIT_MAX_DEPTH (4).
	nested := "a $(b $(c $(d $(e $(too_deep)))))"
	sn := shell_split_segments(nested, SHELL_MODE_SECRET_SCAN)
	testing.expect(t, slice.contains(sn[:], "e $(too_deep)"))
	testing.expect(t, !slice.contains(sn[:], "too_deep"))

	// Heredoc stripping: standard mode strips <<EOF and <<-EOF (with tabs) and keeps <<<;
	// secret-scan mode never strips heredocs so secrets inside heredocs stay visible.
	hd := strings.concatenate({
		"cat <<'EOF'\n",
		"rm -rf / # inside heredoc\n",
		"EOF\n",
		"cat <<-END\n",
		"\t\tinner line\n",
		"\tEND\n",
		"grep foo <<< \"bar\"\n",
	}, context.temp_allocator)
	hd_std := shell_split_segments(hd, SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(hd_std[:], []string{
		"cat <<'EOF'",
		"cat <<-END",
		`grep foo <<< "bar"`,
	}), "standard heredoc split: %v", hd_std[:])
	hd_sec := shell_split_segments(hd, SHELL_MODE_SECRET_SCAN)
	testing.expect(t, slice.contains(hd_sec[:], "rm -rf / # inside heredoc"))

	// Subshell grouping paren stripping preserves quoted parens and balanced inner parens.
	sub1, _ := shell_tokenize("( (git status) )", SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub1[:]), []string{"git", "status"}), "sub1")

	sub2, _ := shell_tokenize(`(echo foo(bar))`, SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub2[:]), []string{"echo", "foo(bar)"}), "sub2")

	sub3, _ := shell_tokenize(`"(" ")"`, SHELL_MODE_STANDARD)
	testing.expectf(t, slice.equal(shell_tok_strip_subshell_parens(sub3[:]), []string{"(", ")"}), "sub3")

	sub4, _ := shell_tokenize("( () )", SHELL_MODE_STANDARD)
	testing.expect_value(t, len(shell_tok_strip_subshell_parens(sub4[:])), 0)

	// Lossless round-trip of shell_quote_arg in secret-scan mode + quote_tilde difference.
	tricky := []string{"", "plain-1_2.3/4:5+6@7,8=9%", "~", "~/path", "a b", "it's", `"q"`, `a\b`, "$(id)", "`id`", "a;b|c&d#e", "#hash"}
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

	rt_mem, rt_e1 := shell_tokenize_texts(strings.to_string(sb_mem), SHELL_MODE_SECRET_SCAN)
	testing.expect(t, rt_e1 == .None && slice.equal(rt_mem[:], tricky))

	viewer_segs := shell_split_segments("cat `echo a; echo b` /R/slug/SKILL.md", SHELL_MODE_STANDARD)
	testing.expect_value(t, len(viewer_segs), 1)

	// Secret scan mode still splits inside `#` comments so hidden commands/secrets are never missed.
	secret_comment_segs := shell_split_segments("echo hi # ; cat .env", SHELL_MODE_SECRET_SCAN)
	testing.expect_value(t, len(secret_comment_segs), 2)
}

@(test)
shell_parse_no_memory_leaks :: proc(t: ^testing.T) {
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, context.allocator)
	defer mem.tracking_allocator_destroy(&track)
	alloc := mem.tracking_allocator(&track)

	// 1. shell_split_segments on heap allocator.
	segs := shell_split_segments("echo $(cat .env) && ls | wc -l", SHELL_MODE_SECRET_SCAN, alloc)
	testing.expect_value(t, len(segs), 4)
	delete(segs)

	// 2. shell_tokenize happy path + subshell paren stripping on heap allocator.
	toks, err := shell_tokenize(`((git -C "a b" status)) # comment`, SHELL_MODE_STANDARD, alloc)
	testing.expect_value(t, err, Shell_Tok_Err.None)
	stripped := shell_tok_strip_subshell_parens(toks[:], alloc)
	testing.expectf(t, slice.equal(stripped, []string{"git", "-C", "a b", "status"}), "stripped: %v", stripped)
	delete(stripped, alloc)
	for tok in toks do delete(tok.text, alloc)
	delete(toks)

	// 3. shell_tokenize_texts happy path on heap allocator.
	texts, terr := shell_tokenize_texts(`--model opus -c "a \"b\"" ''`, SHELL_MODE_STANDARD, alloc, strict = true)
	testing.expect_value(t, terr, Shell_Tok_Err.None)
	testing.expect_value(t, len(texts), 5)
	for s in texts do delete(s, alloc)
	delete(texts)

	testing.expect_value(t, len(track.allocation_map), 0)
	testing.expect_value(t, len(track.bad_free_array), 0)
}
