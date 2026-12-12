package shellguard

// The deterministic shell command matcher (zero regex, zero arbitrary rules): guard specs of
// literal words, numbers and globs (guard.odin) and the fixed command_guard rules as four built-in
// specs, shared by the core's runtime policies (src/core/runtime_policies.odin) and the CLI's
// PreToolUse hook (tools/deckhand-cli/hooks.odin). A leaf package: core packages only.

import "core:strings"

RULE_PREFER_RG           :: "prefer_rg_over_grep"
RULE_PREFER_FD           :: "prefer_fd_over_find"
RULE_TESTS_BEFORE_PUSH   :: "require_tests_before_push"
RULE_NO_FOREGROUND_SLEEP :: "no_foreground_sleep"

SLEEP_MIN_SECS :: 15 // no_foreground_sleep: a foreground `sleep` (its command, group or loop not backgrounded) this long or longer

@(private)
is_env_assignment :: proc(tok: string) -> bool {
	eq := strings.index_byte(tok, '=')
	if eq <= 0 do return false
	for i in 0 ..< eq {
		c := tok[i]
		is_alpha := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || c == '_'
		is_digit := c >= '0' && c <= '9'
		if i == 0 {
			if !is_alpha do return false
		} else {
			if !is_alpha && !is_digit do return false
		}
	}
	return true
}

@(private)
cmd_basename :: proc(tok: string) -> string {
	s := tok
	if slash := strings.last_index_byte(s, '/'); slash >= 0 {
		s = s[slash + 1:]
	}
	return s
}

// Where the command word starts: past leading env assignments (FOO=bar), shell keywords and the
// vetted wrappers (command, env, sudo, timeout, xargs, …). wait_cap: `timeout N cmd` waits at most N
// seconds. i == len(tokens): no command.
@(private)
skip_wrappers :: proc(tokens: []string, quoted: []bool) -> (i: int, wait_cap: f64) {
	wait_cap = 1e18
	for i < len(tokens) {
		tok := tokens[i]
		if tok == "" {
			i += 1
			continue
		}
		if !quoted[i] && is_env_assignment(tok) {
			i += 1
			continue
		}
		base := cmd_basename(tok)
		switch base {
		case "!", "if", "then", "else", "elif", "do", "while", "until":
			i += 1
			continue
		case "command", "builtin", "exec", "nohup", "time":
			i += 1
			for i < len(tokens) && strings.has_prefix(tokens[i], "-") {
				if tokens[i] == "--" {
					i += 1
					break
				}
				i += 1
			}
			continue
		case "env":
			i += 1
			for i < len(tokens) {
				t := tokens[i]
				if t == "--" {
					i += 1
					break
				}
				if strings.has_prefix(t, "-") {
					i += 1
					if (t == "-u" || t == "-C" || t == "-S" || t == "--unset" || t == "--chdir") && i < len(tokens) {
						i += 1
					}
					continue
				}
				if !quoted[i] && is_env_assignment(t) {
					i += 1
					continue
				}
				break
			}
			continue
		case "sudo":
			i += 1
			for i < len(tokens) {
				t := tokens[i]
				if t == "--" {
					i += 1
					break
				}
				if strings.has_prefix(t, "-") {
					i += 1
					if (t == "-u" || t == "-g" || t == "-C" || t == "-h" || t == "-p" || t == "-r" || t == "-t" || t == "-U") && i < len(tokens) {
						i += 1
					}
					continue
				}
				if !quoted[i] && is_env_assignment(t) {
					i += 1
					continue
				}
				break
			}
			continue
		case "timeout", "gtimeout":
			i += 1
			for i < len(tokens) && strings.has_prefix(tokens[i], "-") {
				t := tokens[i]
				i += 1
				if t == "--" do break
				if (t == "-s" || t == "-k" || t == "--signal" || t == "--kill-after") && i < len(tokens) do i += 1
			}
			if i < len(tokens) {
				// `timeout 0` never times out
				if d, ok := sleep_seconds(tokens[i:i + 1]); ok && d > 0 do wait_cap = min(wait_cap, d)
				i += 1
			}
			continue
		case "xargs":
			i += 1
			for i < len(tokens) && strings.has_prefix(tokens[i], "-") {
				t := tokens[i]
				if t == "--" {
					i += 1
					break
				}
				i += 1
				if (t == "-I" || t == "-n" || t == "-P" || t == "-L" || t == "-d" || t == "-E" || t == "-s") && i < len(tokens) {
					i += 1
				}
			}
			continue
		}
		break
	}
	return
}

// Value-taking global flags skipped before a command's subcommand (git -C /repo push). Other
// commands: leading flags are skipped one token each.
@(private)
flag_takes_value :: proc(cmd, flag: string) -> bool {
	switch cmd {
	case "git":
		switch flag {
		case "-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix":
			return true
		}
	}
	return false
}

// One segment against a shell spec: the command word (after wrappers) is one of spec.commands; then
// its first operand after global flags is one of spec.subcommand (when set); the arguments after
// that, up to a `--`, hold a word of args_any (when set) and none of args_none; and they parse as a
// sleep-style duration of at least duration_min_s (when set), capped by a `timeout` wrapper.
@(private)
segment_matches :: proc(spec: ^Shell_Spec, tokens: []string, quoted: []bool) -> bool {
	if len(tokens) == 0 do return false
	i, wait_cap := skip_wrappers(tokens, quoted)
	if i >= len(tokens) do return false
	cmd := cmd_basename(tokens[i])
	if !has_word(spec.commands, cmd) do return false
	j := i + 1
	if len(spec.subcommand) > 0 {
		for j < len(tokens) && strings.has_prefix(tokens[j], "-") {
			fl := tokens[j]
			j += 1
			if fl == "--" do break
			if flag_takes_value(cmd, fl) && j < len(tokens) do j += 1
		}
		if j >= len(tokens) || !has_word(spec.subcommand, tokens[j]) do return false
		j += 1
	}
	if len(spec.args_any) > 0 || len(spec.args_none) > 0 {
		any_hit := len(spec.args_any) == 0
		for k in j ..< len(tokens) {
			arg := tokens[k]
			if arg == "--" do break
			if has_word(spec.args_none, arg) do return false
			if has_word(spec.args_any, arg) do any_hit = true
		}
		if !any_hit do return false
	}
	if spec.duration_min_s > 0 {
		secs, ok := sleep_seconds(tokens[j:])
		if !ok || min(secs, wait_cap) < spec.duration_min_s do return false
	}
	return true
}

@(private)
has_word :: proc(words: []string, w: string) -> bool {
	for x in words do if x == w do return true
	return false
}

// The segment runs `wait`: it waits for what the list before it backgrounded.
@(private)
segment_is_wait :: proc(tokens: []string, quoted: []bool) -> bool {
	i, _ := skip_wrappers(tokens, quoted)
	return i < len(tokens) && cmd_basename(tokens[i]) == "wait"
}

// The seconds `sleep` waits for its operands (N, N.N, with an s/m/h/d suffix; summed; `infinity`),
// up to the first redirection. Not ok: no operand, or one that is not a literal duration ($N, --help).
@(private)
sleep_seconds :: proc(args: []string) -> (secs: f64, ok: bool) {
	for a in args {
		if strings.contains_any(a, "<>") do break
		if a == "infinity" || a == "inf" do return 1e18, true
		num, mult := a, 1.0
		if len(num) > 1 {
			switch num[len(num) - 1] {
			case 's': num = num[:len(num) - 1]
			case 'm': num, mult = num[:len(num) - 1], 60
			case 'h': num, mult = num[:len(num) - 1], 3600
			case 'd': num, mult = num[:len(num) - 1], 86400
			}
		}
		v, frac, dots, digits := 0.0, 0.1, 0, 0
		for ch in transmute([]u8)num {
			switch {
			case ch == '.':
				dots += 1
			case ch >= '0' && ch <= '9':
				digits += 1
				if dots == 0 {
					v = v * 10 + f64(ch - '0')
				} else {
					v += f64(ch - '0') * frac
					frac /= 10
				}
			case:
				return 0, false
			}
		}
		if digits == 0 || dots > 1 do return 0, false
		secs += v * mult
		ok = true
	}
	return
}

@(private)
Sleep_Sep :: enum {
	Pipe, // |, |&, &&, ||, a backtick: the AND-OR list goes on
	Term, // ;, newline, ;;: the list ends in the foreground
	Bg, // a lone &: the list ends in the background
	Open, // ( { $(
	Close, // ) }
	End,
}

@(private)
Sleep_Frame :: struct {
	kind: u8, // 0: ( ) { } $( ) or the top level; 1: if/while/until/for/select … fi/done; 2: case … esac
	list: bool, // the AND-OR list in progress has a hit: its terminator decides
	any:  bool, // a hit not backgrounded inside this frame (the frame as a whole may still be)
}

@(private)
Sleep_State :: struct {
	frames:  [dynamic]Sleep_Frame,
	bg_seen: bool, // a hit was backgrounded: a later `wait` waits for it
}

@(private)
sleep_end_list :: proc(st: ^Sleep_State, bg: bool) {
	f := &st.frames[len(st.frames) - 1]
	if f.list {
		if bg {
			st.bg_seen = true
		} else {
			f.any = true
		}
	}
	f.list = false
}

@(private)
sleep_close :: proc(st: ^Sleep_State) {
	if len(st.frames) <= 1 do return
	sleep_end_list(st, false)
	f := pop(&st.frames)
	if f.any do st.frames[len(st.frames) - 1].list = true
}

// foreground_only: one segment and the separator after it. A hit is held on its AND-OR list, and
// on each enclosing group or compound command, until the list's terminator shows whether a lone `&`
// backgrounds it. true: a foreground hit at the top level.
@(private)
sleep_step :: proc(spec: ^Shell_Spec, st: ^Sleep_State, tokens: []string, quoted: []bool, sep: Sleep_Sep) -> bool {
	first := ""
	for t, k in tokens {
		if t == "" do continue
		if !quoted[k] do first = t
		break
	}
	switch first {
	case "if", "while", "until", "for", "select":
		append(&st.frames, Sleep_Frame{kind = 1})
	case "case":
		append(&st.frames, Sleep_Frame{kind = 2})
	case "fi", "done", "esac":
		if st.frames[len(st.frames) - 1].kind != 0 do sleep_close(st)
	}
	if segment_matches(spec, tokens, quoted) || (st.bg_seen && segment_is_wait(tokens, quoted)) {
		st.frames[len(st.frames) - 1].list = true
	}
	switch sep {
	case .Pipe:
	case .Term:
		sleep_end_list(st, false)
	case .Bg:
		sleep_end_list(st, true)
	case .Open:
		append(&st.frames, Sleep_Frame{})
	case .Close:
		// in case … esac a `)` ends a pattern
		if st.frames[len(st.frames) - 1].kind == 0 do sleep_close(st)
	case .End:
		for len(st.frames) > 1 do sleep_close(st)
		sleep_end_list(st, false)
	}
	return st.frames[0].any
}

@(private)
Heredoc_Spec :: struct {
	delim:      string,
	strip_tabs: bool,
}

@(private)
parse_heredoc_delim :: proc(s: string, start: int) -> (spec: Heredoc_Spec, next_idx: int, ok: bool) {
	n := len(s)
	i := start
	if i + 1 >= n || s[i] != '<' || s[i + 1] != '<' do return {}, start, false
	// Ignore <<< here-strings.
	if i + 2 < n && s[i + 2] == '<' do return {}, start, false
	i += 2
	strip_tabs := false
	if i < n && s[i] == '-' {
		strip_tabs = true
		i += 1
	}
	for i < n && (s[i] == ' ' || s[i] == '\t') {
		i += 1
	}
	if i >= n do return {}, start, false

	b := strings.builder_make(context.temp_allocator)
	in_sq := false
	in_dq := false
	for i < n {
		c := s[i]
		if in_sq {
			if c == '\'' {
				in_sq = false
			} else {
				strings.write_byte(&b, c)
			}
			i += 1
			continue
		}
		if in_dq {
			if c == '\\' && i + 1 < n {
				strings.write_byte(&b, s[i + 1])
				i += 2
				continue
			}
			if c == '"' {
				in_dq = false
			} else {
				strings.write_byte(&b, c)
			}
			i += 1
			continue
		}
		if c == '\'' {
			in_sq = true
			i += 1
			continue
		}
		if c == '"' {
			in_dq = true
			i += 1
			continue
		}
		if c == '\\' && i + 1 < n {
			strings.write_byte(&b, s[i + 1])
			i += 2
			continue
		}
		switch c {
		case ' ', '\t', '\r', '\n', ';', '&', '|', '(', ')', '<', '>', '#':
			delim := strings.to_string(b)
			if delim == "" do return {}, start, false
			return Heredoc_Spec{delim = delim, strip_tabs = strip_tabs}, i, true
		}
		strings.write_byte(&b, c)
		i += 1
	}
	delim := strings.to_string(b)
	if delim == "" do return {}, start, false
	return Heredoc_Spec{delim = delim, strip_tabs = strip_tabs}, i, true
}

@(private)
skip_heredocs :: proc(s: string, start: int, specs: []Heredoc_Spec) -> int {
	n := len(s)
	idx := start
	for hd in specs {
		for idx < n {
			line_start := idx
			for idx < n && s[idx] != '\n' {
				idx += 1
			}
			line_end := idx
			if idx < n && s[idx] == '\n' {
				idx += 1
			}
			line := s[line_start:line_end]
			line = strings.trim_right(line, "\r")
			if hd.strip_tabs {
				line = strings.trim_left(line, "\t")
			}
			if line == hd.delim {
				break
			}
		}
	}
	return idx
}

// One of the four vetted command_guard rules: its built-in spec (builtin_guard) through match_shell.
// An unknown rule never matches.
match_command_guard :: proc(rule, command_text: string) -> bool {
	g, ok := builtin_guard(rule)
	if !ok do return false
	spec, has_shell := g.shell.?
	return has_shell && match_shell(spec, command_text)
}

// Deterministic, word-bounded shell command matcher for one shell spec (segment_matches).
// Splits command segments on unquoted &&, ||, ;, |, newlines, subshells, and command
// substitutions while skipping heredoc bodies, preserving ${...} parameter expansions,
// and ignoring quoted strings, comments, flags like `--grep`, and benign commands.
match_shell :: proc(spec: Shell_Spec, command_text: string) -> bool {
	spec := spec
	if len(spec.commands) == 0 || strings.trim_space(command_text) == "" do return false

	tokens := make([dynamic]string, 0, 16, context.temp_allocator)
	quoted := make([dynamic]bool, 0, 16, context.temp_allocator)
	pending_heredocs := make([dynamic]Heredoc_Spec, 0, 2, context.temp_allocator)
	cur := strings.builder_make(context.temp_allocator)
	in_tok := false
	tok_quoted := false
	in_single := false
	in_double := false
	param_brace_depth := 0
	arith_depth := 0
	arith_paren_depth := 0
	fg_only := spec.foreground_only
	sleep_st := Sleep_State{frames = make([dynamic]Sleep_Frame, 0, 4, context.temp_allocator)}
	append(&sleep_st.frames, Sleep_Frame{})

	flush_tok :: proc(tokens: ^[dynamic]string, quoted: ^[dynamic]bool, cur: ^strings.Builder, in_tok, tok_quoted: ^bool) {
		if !in_tok^ do return
		append(tokens, strings.clone(strings.to_string(cur^), context.temp_allocator))
		append(quoted, tok_quoted^)
		strings.builder_reset(cur)
		in_tok^ = false
		tok_quoted^ = false
	}

	n := len(command_text)
	idx := 0
	for idx < n {
		c := command_text[idx]

		if in_single {
			if c == '\'' {
				in_single = false
			} else {
				strings.write_byte(&cur, c)
			}
			idx += 1
			continue
		}

		if in_double {
			if c == '\\' && idx + 1 < n {
				strings.write_byte(&cur, command_text[idx + 1])
				idx += 2
				continue
			}
			if c == '"' {
				in_double = false
			} else {
				strings.write_byte(&cur, c)
			}
			idx += 1
			continue
		}

		// Outside quotes: shell comment at start of a token runs until newline.
		if c == '#' && !in_tok {
			for idx < n && command_text[idx] != '\n' {
				idx += 1
			}
			continue
		}

		// Backslash escape outside quotes.
		if c == '\\' && idx + 1 < n {
			next := command_text[idx + 1]
			if next == '\n' {
				// Line continuation.
				idx += 2
				continue
			}
			in_tok = true
			strings.write_byte(&cur, next)
			idx += 2
			continue
		}

		// Here-string (<<<): consume all three '<' chars so the trailing '<<' cannot be misparsed as a heredoc.
		if arith_depth == 0 && c == '<' && idx + 2 < n && command_text[idx + 1] == '<' && command_text[idx + 2] == '<' {
			flush_tok(&tokens, &quoted, &cur, &in_tok, &tok_quoted)
			idx += 3
			continue
		}

		// Heredoc redirection (<<EOF, <<'EOF', <<-EOF); skip when inside $((...)) arithmetic expansion.
		if arith_depth == 0 && c == '<' && idx + 1 < n && command_text[idx + 1] == '<' {
			if hd, next_i, ok := parse_heredoc_delim(command_text, idx); ok {
				flush_tok(&tokens, &quoted, &cur, &in_tok, &tok_quoted)
				append(&pending_heredocs, hd)
				idx = next_i
				continue
			}
		}

		if c == '\'' {
			in_single = true
			if !in_tok do tok_quoted = true
			in_tok = true
			idx += 1
			continue
		}
		if c == '"' {
			in_double = true
			if !in_tok do tok_quoted = true
			in_tok = true
			idx += 1
			continue
		}

		// Whitespace ends current token.
		if c == ' ' || c == '\t' || c == '\r' {
			flush_tok(&tokens, &quoted, &cur, &in_tok, &tok_quoted)
			idx += 1
			continue
		}

		// Arithmetic expansion $((...)): track depth so bit-shifts (<<) and bitwise/logical ops never trigger heredocs or split segments.
		if c == '$' && idx + 2 < n && command_text[idx + 1] == '(' && command_text[idx + 2] == '(' {
			arith_depth += 1
			in_tok = true
			strings.write_string(&cur, "$((")
			idx += 3
			continue
		}
		if arith_depth > 0 {
			if c == '(' {
				arith_paren_depth += 1
				in_tok = true
				strings.write_byte(&cur, c)
				idx += 1
				continue
			}
			if c == ')' {
				if arith_paren_depth > 0 {
					arith_paren_depth -= 1
					in_tok = true
					strings.write_byte(&cur, c)
					idx += 1
					continue
				}
				if idx + 1 < n && command_text[idx + 1] == ')' {
					arith_depth -= 1
					in_tok = true
					strings.write_string(&cur, "))")
					idx += 2
					continue
				}
			}
			if c == '|' || c == '&' {
				in_tok = true
				strings.write_byte(&cur, c)
				idx += 1
				continue
			}
		}

		// Parameter expansion ${...}: do not split on { or matching }.
		if c == '$' && idx + 1 < n && command_text[idx + 1] == '{' {
			param_brace_depth += 1
			in_tok = true
			strings.write_string(&cur, "${")
			idx += 2
			continue
		}
		if param_brace_depth > 0 {
			if c == '{' {
				param_brace_depth += 1
				in_tok = true
				strings.write_byte(&cur, c)
				idx += 1
				continue
			}
			if c == '}' {
				param_brace_depth -= 1
				in_tok = true
				strings.write_byte(&cur, c)
				idx += 1
				continue
			}
		}

		// Command segment separators outside quotes.
		is_sep := false
		sep_len := 1
		is_nl := false
		switch c {
		case '\n':
			is_sep = true
			is_nl = true
			arith_depth = 0
			arith_paren_depth = 0
		case ';', '|', '(', ')', '{', '}', '`':
			is_sep = true
			if c == ';' {
				arith_depth = 0
				arith_paren_depth = 0
			}
			if c == '|' && idx + 1 < n && (command_text[idx + 1] == '|' || command_text[idx + 1] == '&') {
				sep_len = 2
			}
			// ;; ;& ;;& end a case item as one separator
			if c == ';' && idx + 1 < n && (command_text[idx + 1] == ';' || command_text[idx + 1] == '&') {
				sep_len = 2
				if command_text[idx + 1] == ';' && idx + 2 < n && command_text[idx + 2] == '&' do sep_len = 3
			}
		case '&':
			// Do not split redirections like 2>&1 or <&3.
			// (and &> / &>> redirect output)
			prev_is_redir := idx > 0 && (command_text[idx - 1] == '>' || command_text[idx - 1] == '<') || idx + 1 < n && command_text[idx + 1] == '>'
			if !prev_is_redir {
				is_sep = true
				if idx + 1 < n && command_text[idx + 1] == '&' {
					sep_len = 2
				}
			}
		case '$':
			// $(cmd) starts a nested command segment (skip $((...)) arithmetic expansion).
			if idx + 1 < n && command_text[idx + 1] == '(' && !(idx + 2 < n && command_text[idx + 2] == '(') {
				is_sep = true
				sep_len = 2
			}
		}

		if is_sep {
			flush_tok(&tokens, &quoted, &cur, &in_tok, &tok_quoted)
			if fg_only {
				sep: Sleep_Sep
				switch c {
				case '\n', ';': sep = .Term
				case '&': sep = sep_len == 1 ? .Bg : .Pipe
				case '(', '{', '$': sep = .Open
				case ')', '}': sep = .Close
				case: sep = .Pipe
				}
				if sleep_step(&spec, &sleep_st, tokens[:], quoted[:], sep) do return true
			} else if segment_matches(&spec, tokens[:], quoted[:]) {
				return true
			}
			clear(&tokens)
			clear(&quoted)
			idx += sep_len
			if is_nl && len(pending_heredocs) > 0 {
				idx = skip_heredocs(command_text, idx, pending_heredocs[:])
				clear(&pending_heredocs)
			}
			continue
		}

		in_tok = true
		strings.write_byte(&cur, c)
		idx += 1
	}

	flush_tok(&tokens, &quoted, &cur, &in_tok, &tok_quoted)
	if fg_only do return sleep_step(&spec, &sleep_st, tokens[:], quoted[:], .End)
	return segment_matches(&spec, tokens[:], quoted[:])
}
