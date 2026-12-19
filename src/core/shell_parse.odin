package core

// Shared POSIX-ish shell syntactic helpers: heredoc stripping, segment splitting,
// word tokenization, subshell-paren stripping, and lossless single-argument quoting.
//
// Security-critical separation of modes:
//   - Secret detection (`SHELL_SPLIT_SECRET` / `SHELL_TOK_SECRET`) recursively extracts
//     `$(...)` and backtick substitutions, never preserves substitutions opaque inside a
//     single word, and never stops at `#` comments.
//   - Tool-call normalization (`SHELL_SPLIT_TOOL_CALL` / `SHELL_TOK_TOOL_CALL`) strips
//     heredocs, splits top-level segments only (skipping substitutions intact), preserves
//     `$(...)`/backticks inside tokens, and stops at unquoted `#` comments.
//   - Strict argv/flag splitters (`SHELL_TOK_FLAGS` / `SHELL_TOK_SKILL_VERIFY`) split a
//     single line on space/tab only, fail closed on unclosed quotes or trailing backslash,
//     and use distinct double-quote backslash rules (`Posix` vs `Minimal`).
//
// Callers MUST pass an explicit option preset so normalizer changes can never drift
// secret-detection or strict-argv security boundaries.

import "base:runtime"
import "core:strings"

SHELL_SPLIT_MAX_DEPTH :: 4

// Double-quote backslash escaping rules:
//   - Permissive: `\` escapes any next byte (`memory_shell_tokenize`, tool-call normalizer).
//   - Posix:      `\` escapes only `$`, `` ` ``, `"`, `\` (`flags_split`).
//   - Minimal:    `\` escapes only `"`, `\` (`skill_verify_split_argv`).
Shell_Dquote_Escape :: enum {
	Permissive,
	Posix,
	Minimal,
}

Shell_Split_Opts :: struct {
	extract_subst:    bool, // recursively emit segments inside `$(...)` and `` `...` `` (up to SHELL_SPLIT_MAX_DEPTH)
	skip_subst:       bool, // skip `$(...)` and `` `...` `` intact without splitting inside them (implied by extract_subst)
	split_single_amp: bool, // split on single `&` (still skips `>&` and `<&` fd redirections); `&&` always splits
	drop_comments:    bool, // omit trimmed segments starting with `#`
	strip_heredocs:   bool, // strip `<<`/`<<-` heredoc bodies (preserving `<<<`) before splitting
}

Shell_Tok_Opts :: struct {
	preserve_subst:     bool,                // keep `$(...)` and `` `...` `` intact inside the current word (outside `'...'`)
	stop_at_comment:    bool,                // stop tokenizing at unquoted `#` at token start
	strict:             bool,                // fail closed on unclosed quote or trailing unquoted `\`
	split_newlines:     bool,                // treat `\r` and `\n` as word separators (in addition to ` ` and `\t`)
	no_unquoted_escape: bool,                // treat unquoted `\` as a literal byte rather than escaping the next byte
	drop_empty_quoted:  bool,                // omit empty quoted tokens (`""`, `''`) instead of emitting `""`
	dquote_escape:      Shell_Dquote_Escape, // backslash semantics inside `"..."`
}

Shell_Tok :: struct {
	text:   string,
	quoted: bool, // true if any part of the token used `'` or `"` quotes
}

Shell_Tok_Err :: enum {
	None,
	Unclosed_Single_Quote,
	Unclosed_Double_Quote,
	Trailing_Backslash,
}

// Explicit presets pinning each caller's security boundary.
SHELL_SPLIT_SECRET :: Shell_Split_Opts{
	extract_subst    = true,
	split_single_amp = true,
	drop_comments    = false,
	strip_heredocs   = false,
}

SHELL_SPLIT_TOOL_CALL :: Shell_Split_Opts{
	extract_subst    = false,
	skip_subst       = true,
	split_single_amp = true,
	drop_comments    = true,
	strip_heredocs   = true,
}

SHELL_SPLIT_CODEX_VIEWER :: Shell_Split_Opts{
	extract_subst    = false,
	skip_subst       = false,
	split_single_amp = false,
	drop_comments    = false,
	strip_heredocs   = false,
}

SHELL_TOK_SECRET :: Shell_Tok_Opts{
	preserve_subst  = false,
	stop_at_comment = false,
	strict          = false,
	split_newlines  = true,
	dquote_escape   = .Permissive,
}

SHELL_TOK_TOOL_CALL :: Shell_Tok_Opts{
	preserve_subst  = true,
	stop_at_comment = true,
	strict          = false,
	split_newlines  = true,
	dquote_escape   = .Permissive,
}

SHELL_TOK_FLAGS :: Shell_Tok_Opts{
	preserve_subst  = false,
	stop_at_comment = false,
	strict          = true,
	split_newlines  = false,
	dquote_escape   = .Posix,
}

SHELL_TOK_SKILL_VERIFY :: Shell_Tok_Opts{
	preserve_subst  = false,
	stop_at_comment = false,
	strict          = true,
	split_newlines  = false,
	dquote_escape   = .Minimal,
}

SHELL_TOK_CODEX_VIEWER :: Shell_Tok_Opts{
	preserve_subst     = false,
	stop_at_comment    = false,
	strict             = false,
	split_newlines     = true,
	no_unquoted_escape = true,
	drop_empty_quoted  = true,
	dquote_escape      = .Permissive,
}

// Scans a `$(...)` command substitution starting at `s[i] == '$' && s[i + 1] == '('`.
// Returns the index immediately past the closing `)` (or `len(s)` if unclosed) and whether balanced.
@(private = "file")
shell_scan_dollar_paren :: proc(s: string, i: int) -> (end_pos: int, closed: bool) {
	j := i + 2
	nest := 1
	sq_in: u8 = 0
	for j < len(s) && nest > 0 {
		c2 := s[j]
		if sq_in == '\'' {
			if c2 == '\'' do sq_in = 0
			j += 1
			continue
		}
		if c2 == '\\' && j + 1 < len(s) {
			j += 2
			continue
		}
		if sq_in == '"' {
			if c2 == '"' do sq_in = 0
			j += 1
			continue
		}
		if c2 == '\'' || c2 == '"' {
			sq_in = c2
			j += 1
			continue
		}
		if c2 == '(' do nest += 1
		else if c2 == ')' do nest -= 1
		j += 1
	}
	return j, nest == 0
}

// Scans a `` `...` `` backtick substitution starting at `s[i] == '`'`.
// Returns the index immediately past the closing `` ` `` (or `len(s)`) and the exclusive end of inner content.
@(private = "file")
shell_scan_backtick :: proc(s: string, i: int) -> (end_pos: int, inner_end: int) {
	j := i + 1
	for j < len(s) {
		if s[j] == '\\' && j + 1 < len(s) {
			j += 2
			continue
		}
		if s[j] == '`' do return j + 1, j
		j += 1
	}
	return j, j
}

@(private = "file")
shell_dquote_escapes :: proc(mode: Shell_Dquote_Escape, next_byte: u8) -> bool {
	switch mode {
	case .Permissive:
		return true
	case .Posix:
		return next_byte == '$' || next_byte == '`' || next_byte == '"' || next_byte == '\\'
	case .Minimal:
		return next_byte == '"' || next_byte == '\\'
	}
	return false
}

// Strips heredoc bodies (`<<DELIM`, `<<'DELIM'`, `<<"DELIM"`, `<<-DELIM`, NOT `<<<` here-strings)
// before segment splitting so embedded scripts/code inside heredocs are never parsed as shell commands.
// Returns `cmd` directly when no `<<` is present, or a temp-allocated string otherwise.
@(private = "package")
shell_strip_heredocs :: proc(cmd: string) -> string {
	if !strings.contains(cmd, "<<") do return cmd
	b := strings.builder_make(context.temp_allocator)
	delims := make([dynamic]string, 0, 2, context.temp_allocator)
	strip_tabs := make([dynamic]bool, 0, 2, context.temp_allocator)
	cur_idx := 0

	it := cmd
	first_out := true
	for line in strings.split_lines_iterator(&it) {
		if cur_idx < len(delims) {
			chk := strip_tabs[cur_idx] ? strings.trim_left(line, "\t") : line
			chk = strings.trim_right(chk, "\r")
			if chk == delims[cur_idx] {
				cur_idx += 1
				if cur_idx == len(delims) {
					clear(&delims)
					clear(&strip_tabs)
					cur_idx = 0
				}
			}
			continue
		}
		if !first_out do strings.write_byte(&b, '\n')
		strings.write_string(&b, line)
		first_out = false

		// Scan this command line (quote-aware) for `<<` / `<<-` heredoc openers.
		q: u8 = 0
		for i := 0; i < len(line); i += 1 {
			c := line[i]
			if q == '\'' {
				if c == '\'' do q = 0
				continue
			}
			if c == '\\' && i + 1 < len(line) {
				i += 1
				continue
			}
			if q == '"' {
				if c == '"' do q = 0
				continue
			}
			if c == '\'' || c == '"' {
				q = c
				continue
			}
			if c == '#' && (i == 0 || line[i - 1] == ' ' || line[i - 1] == '\t') do break
			if c == '<' && i + 1 < len(line) && line[i + 1] == '<' {
				if i + 2 < len(line) && line[i + 2] == '<' {
					i += 2 // here-string `<<<`, not a heredoc
					continue
				}
				j := i + 2
				st := false
				if j < len(line) && line[j] == '-' {
					st = true
					j += 1
				}
				for j < len(line) && (line[j] == ' ' || line[j] == '\t') do j += 1
				if j < len(line) {
					db := strings.builder_make(context.temp_allocator)
					dq: u8 = 0
					for j < len(line) {
						ch := line[j]
						if dq != 0 {
							if ch == dq {
								dq = 0
								j += 1
								continue
							}
							strings.write_byte(&db, ch)
							j += 1
							continue
						}
						if ch == '\'' || ch == '"' {
							dq = ch
							j += 1
							continue
						}
						if ch == '\\' && j + 1 < len(line) {
							strings.write_byte(&db, line[j + 1])
							j += 2
							continue
						}
						if ch == ' ' || ch == '\t' || ch == '\r' || ch == ';' || ch == '&' || ch == '|' || ch == '>' || ch == '<' || ch == ')' {
							break
						}
						strings.write_byte(&db, ch)
						j += 1
					}
					d := strings.to_string(db)
					if d != "" {
						append(&delims, strings.clone(d, context.temp_allocator))
						append(&strip_tabs, st)
					}
				}
				i = j - 1
			}
		}
	}
	return strings.to_string(b)
}

// Splits a shell command quote-aware into segments on `;`, `\n`, `|`, `||`, `&&` (and optionally
// single `&` skipping `>&`/`<&` fd redirects), appending trimmed slices into `out`.
// When `opts.extract_subst` is true, also recursively extracts inner `$(...)` and backtick
// subshells (both unquoted and inside double quotes) up to `SHELL_SPLIT_MAX_DEPTH`.
@(private = "package")
shell_split_segments_into :: proc(cmd: string, out: ^[dynamic]string, opts: Shell_Split_Opts, depth := 0) {
	if cmd == "" || depth > SHELL_SPLIT_MAX_DEPTH do return
	src := (opts.strip_heredocs && depth == 0) ? shell_strip_heredocs(cmd) : cmd
	if src == "" do return
	quote: u8 = 0
	start := 0
	i := 0
	push_seg :: proc(out: ^[dynamic]string, s: string, drop_comments: bool) {
		t := strings.trim_space(s)
		if t == "" do return
		if drop_comments && t[0] == '#' do return
		append(out, t)
	}
	for i < len(src) {
		ch := src[i]
		if quote == '\'' {
			if ch == '\'' do quote = 0
			i += 1
			continue
		}
		if ch == '\\' && i + 1 < len(src) {
			i += 2
			continue
		}
		// Scan $(...) and `...` subshells both unquoted and inside double quotes when enabled.
		if opts.extract_subst || opts.skip_subst {
			if ch == '$' && i + 1 < len(src) && src[i + 1] == '(' {
				end_pos, closed := shell_scan_dollar_paren(src, i)
				if opts.extract_subst {
					end_inner := closed ? end_pos - 1 : end_pos
					if end_inner > i + 2 {
						shell_split_segments_into(src[i + 2:end_inner], out, opts, depth + 1)
					}
				}
				i = end_pos
				continue
			}
			if ch == '`' {
				end_pos, inner_end := shell_scan_backtick(src, i)
				if opts.extract_subst && inner_end > i + 1 {
					shell_split_segments_into(src[i + 1:inner_end], out, opts, depth + 1)
				}
				i = end_pos
				continue
			}
		}
		if quote == '"' {
			if ch == '"' do quote = 0
			i += 1
			continue
		}
		if ch == '\'' || ch == '"' {
			quote = ch
			i += 1
			continue
		}
		if ch == ';' || ch == '\n' {
			push_seg(out, src[start:i], opts.drop_comments)
			i += 1
			start = i
			continue
		}
		if ch == '|' {
			step := (i + 1 < len(src) && src[i + 1] == '|') ? 2 : 1
			push_seg(out, src[start:i], opts.drop_comments)
			i += step
			start = i
			continue
		}
		if ch == '&' {
			// Skip fd redirections like 2>&1 or >&2 or <&0.
			if i > 0 && (src[i - 1] == '>' || src[i - 1] == '<') {
				i += 1
				continue
			}
			is_and := i + 1 < len(src) && src[i + 1] == '&'
			if !is_and && !opts.split_single_amp {
				i += 1
				continue
			}
			push_seg(out, src[start:i], opts.drop_comments)
			i += is_and ? 2 : 1
			start = i
			continue
		}
		i += 1
	}
	push_seg(out, src[start:], opts.drop_comments)
}

@(private = "package")
shell_split_segments :: proc(cmd: string, opts: Shell_Split_Opts, allocator := context.temp_allocator) -> [dynamic]string {
	out := make([dynamic]string, 0, 8, allocator)
	shell_split_segments_into(cmd, &out, opts)
	return out
}

// Quote-aware tokenizer for a single shell segment or flag line, parameterized by `opts`.
// On error (only possible when `opts.strict == true`), frees any partially allocated tokens
// and returns `nil, err`.
@(private = "package")
shell_tokenize :: proc(seg: string, opts: Shell_Tok_Opts, allocator := context.temp_allocator) -> (toks: [dynamic]Shell_Tok, err: Shell_Tok_Err) {
	toks = make([dynamic]Shell_Tok, allocator)
	cur := strings.builder_make(context.temp_allocator)
	quote: u8 = 0
	was_quoted := false
	has_tok := false

	cleanup :: proc(toks: ^[dynamic]Shell_Tok, allocator: runtime.Allocator) {
		for t in toks^ do delete(t.text, allocator)
		delete(toks^)
		toks^ = nil
	}

	flush :: proc(toks: ^[dynamic]Shell_Tok, cur: ^strings.Builder, was_quoted, has_tok: ^bool, allocator: runtime.Allocator) {
		if !has_tok^ do return
		append(toks, Shell_Tok{
			text   = strings.clone(strings.to_string(cur^), allocator),
			quoted = was_quoted^,
		})
		strings.builder_reset(cur)
		was_quoted^ = false
		has_tok^ = false
	}

	i := 0
	for i < len(seg) {
		ch := seg[i]
		if quote == '\'' {
			if ch == '\'' {
				quote = 0
				i += 1
				continue
			}
			strings.write_byte(&cur, ch)
			has_tok = true
			i += 1
			continue
		}
		if opts.preserve_subst {
			if ch == '$' && i + 1 < len(seg) && seg[i + 1] == '(' {
				end_pos, _ := shell_scan_dollar_paren(seg, i)
				strings.write_string(&cur, seg[i:end_pos])
				has_tok = true
				i = end_pos
				continue
			}
			if ch == '`' {
				end_pos, _ := shell_scan_backtick(seg, i)
				strings.write_string(&cur, seg[i:end_pos])
				has_tok = true
				i = end_pos
				continue
			}
		}
		if quote == '"' {
			if ch == '"' {
				quote = 0
				i += 1
				continue
			}
			if ch == '\\' && i + 1 < len(seg) && shell_dquote_escapes(opts.dquote_escape, seg[i + 1]) {
				strings.write_byte(&cur, seg[i + 1])
				has_tok = true
				i += 2
				continue
			}
			strings.write_byte(&cur, ch)
			has_tok = true
			i += 1
			continue
		}
		if ch == '\\' && !opts.no_unquoted_escape {
			if i + 1 >= len(seg) {
				if opts.strict {
					cleanup(&toks, allocator)
					return nil, .Trailing_Backslash
				}
				strings.write_byte(&cur, ch)
				has_tok = true
				i += 1
				continue
			}
			strings.write_byte(&cur, seg[i + 1])
			has_tok = true
			i += 2
			continue
		}
		if ch == '\'' || ch == '"' {
			quote = ch
			was_quoted = true
			if !opts.drop_empty_quoted do has_tok = true
			i += 1
			continue
		}
		is_ws := ch == ' ' || ch == '\t' || (opts.split_newlines && (ch == '\r' || ch == '\n'))
		if is_ws {
			flush(&toks, &cur, &was_quoted, &has_tok, allocator)
			i += 1
			continue
		}
		// Stop at comment start when unquoted at token start.
		if opts.stop_at_comment && ch == '#' && !has_tok {
			break
		}
		strings.write_byte(&cur, ch)
		has_tok = true
		i += 1
	}

	if opts.strict && quote != 0 {
		cleanup(&toks, allocator)
		return nil, quote == '\'' ? .Unclosed_Single_Quote : .Unclosed_Double_Quote
	}
	flush(&toks, &cur, &was_quoted, &has_tok, allocator)
	return toks, .None
}

// Tokenizes `seg` and returns only the token texts, transferring ownership of each cloned string
// to the returned dynamic array (zero extra string copies, zero leaks on error).
@(private = "package")
shell_tokenize_texts :: proc(seg: string, opts: Shell_Tok_Opts, allocator := context.temp_allocator) -> (toks: [dynamic]string, err: Shell_Tok_Err) {
	raw, terr := shell_tokenize(seg, opts, allocator)
	if terr != .None do return nil, terr
	defer delete(raw)
	if len(raw) == 0 do return nil, .None
	out := make([dynamic]string, len(raw), allocator)
	for t, i in raw do out[i] = t.text
	return out, .None
}

// Extracts token texts, stripping unquoted subshell grouping parens (leading bare `(` or attached
// `(cmd`, and trailing bare `)` or unbalanced trailing `)` on the final token).
@(private = "package")
shell_tok_strip_subshell_parens :: proc(toks: []Shell_Tok, allocator := context.temp_allocator) -> []string {
	start := 0
	for start < len(toks) && !toks[start].quoted && toks[start].text == "(" {
		start += 1
	}
	end := len(toks)
	for end > start && !toks[end - 1].quoted && toks[end - 1].text == ")" {
		end -= 1
	}
	if end <= start do return nil

	first := toks[start].text
	if !toks[start].quoted {
		first = strings.trim_left(first, "(")
		if first == "" {
			start += 1
			if end <= start do return nil
			first = toks[start].text
		}
	}
	last := (end - 1 == start) ? first : toks[end - 1].text
	if !toks[end - 1].quoted {
		for len(last) > 0 && last[len(last) - 1] == ')' && strings.count(last, ")") > strings.count(last, "(") {
			last = last[:len(last) - 1]
		}
		if last == "" {
			end -= 1
			if end <= start do return nil
			last = (end - 1 == start) ? first : toks[end - 1].text
		}
	}

	out := make([]string, end - start, allocator)
	for i in start ..< end do out[i - start] = toks[i].text
	out[0] = first
	out[len(out) - 1] = last
	return out
}

// Losslessly serializes one POSIX argv element so `shell_tokenize` round-trips every argument
// verbatim regardless of spaces, quotes, empty strings, or metacharacters.
// When `quote_tilde == true`, `~` is quoted as `'~'` (matching `flags_join`); otherwise `~`
// stays unquoted (matching `memory_shell_*` argv re-serialization).
@(private = "package")
shell_quote_arg :: proc(b: ^strings.Builder, s: string, quote_tilde := false) {
	if s == "" {
		strings.write_string(b, "''")
		return
	}
	safe := true
	for i in 0 ..< len(s) {
		c := s[i]
		is_safe := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			c == '_' || c == '.' || c == '/' || c == ':' || c == '-' || c == '+' ||
			c == '@' || c == ',' || c == '=' || c == '%' || (!quote_tilde && c == '~')
		if !is_safe {
			safe = false
			break
		}
	}
	if safe {
		strings.write_string(b, s)
		return
	}
	strings.write_byte(b, '\'')
	for i in 0 ..< len(s) {
		if s[i] == '\'' {
			strings.write_string(b, "'\\''")
		} else {
			strings.write_byte(b, s[i])
		}
	}
	strings.write_byte(b, '\'')
}
