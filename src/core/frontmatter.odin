package core

// Unified Markdown YAML frontmatter fence splitter, flat/permissive parser,
// block-scalar / list helpers, and scalar quote/unquote utilities.
//
// Leaf module: depends only on Odin standard library packages (`base:runtime`,
// `core:fmt`, `core:strings`) with zero references to `State`, `Settings`, or
// harness globals.

import "base:runtime"
import "core:fmt"
import "core:strings"

// ---- Types & Options ----

Fm_Split_Opts :: struct {
	allow_trailing_ws_open:  bool, // allow [ \t]* after opening `---` (subagents, locked-skill fallback)
	allow_trailing_ws_close: bool, // allow [ \t]* after closing `---` (skills, subagents)
	reject_horizontal_rule:  bool, // treat `---\n\n...` (blank 2nd line) as Markdown <hr>, not frontmatter
	no_strip_bom:            bool, // when false (default), ignores one leading UTF-8 BOM while keeping raw byte offsets
}

Fm_Split :: struct {
	header:         string, // raw slice of full frontmatter including BOM, fences, and closing EOL (raw[:header_end]); "" if !closed
	front:          string, // raw slice between fences; if found && !closed, raw slice after opening fence to EOF
	body:           string, // raw slice after closing fence line (or original raw if !closed)
	header_end:     int,    // byte offset into raw where body begins (0 if !closed)
	bom_len:        int,    // 3 if a leading UTF-8 BOM was skipped, else 0
	found:          bool,   // opening `---` fence matched (and not rejected as horizontal rule)
	closed:         bool,   // closing `---` fence also matched
	has_key:        bool,   // at least one valid column-0 `key:` line was seen between fences
	is_empty_block: bool,   // `---\n---` empty frontmatter block
}

Fm_Parse_Mode :: enum {
	Strict,     // flat YAML subset (jobs_note): exact-case keys, space after ':', no dupes/indents/blocks, strict escapes & lists
	Permissive, // tolerant flat YAML scan: lowercases keys, skips comments/blank/malformed lines, permissive unquoting
}

Fm_Value :: struct {
	s:       string,
	list:    []string,
	is_list: bool,
}

// ---- Line & Text Helpers ----

@(private = "package")
fm_is_horiz_ws :: proc(s: string) -> bool {
	for i in 0 ..< len(s) {
		if s[i] != ' ' && s[i] != '\t' do return false
	}
	return true
}

@(private = "package")
fm_is_fence :: proc(line: string, allow_trailing_ws := true) -> bool {
	clean := strings.trim_right(line, "\r")
	if !allow_trailing_ws {
		return clean == "---"
	}
	if len(clean) < 3 || clean[:3] != "---" do return false
	return fm_is_horiz_ws(clean[3:])
}

@(private = "package")
fm_is_key_line :: proc(line: string) -> bool {
	if len(line) == 0 do return false
	c0 := line[0]
	if !((c0 >= 'A' && c0 <= 'Z') || (c0 >= 'a' && c0 <= 'z') || c0 == '_') do return false
	i := 1
	for i < len(line) {
		c := line[i]
		if (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' {
			i += 1
		} else {
			break
		}
	}
	for i < len(line) && (line[i] == ' ' || line[i] == '\t') {
		i += 1
	}
	return i < len(line) && line[i] == ':'
}

// Normalizes raw markdown text before line-oriented frontmatter parsing.
@(private = "package")
fm_normalize_text :: proc(
	raw: string,
	strip_nul := false,
	strip_bom := true,
	strip_all_boms := false,
	normalize_cr := false,
	allocator := context.temp_allocator,
) -> string {
	s := raw
	if strip_nul {
		s, _ = strings.remove_all(s, "\x00", allocator)
	}
	if strip_all_boms {
		for strings.has_prefix(s, "\xef\xbb\xbf") {
			s = s[3:]
		}
	} else if strip_bom && strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	s, _ = strings.replace_all(s, "\r\n", "\n", allocator)
	if normalize_cr {
		s, _ = strings.replace_all(s, "\r", "\n", allocator)
	}
	return s
}

// Splits a `frontmatter_split` `.front` slice into lines, trimming the single
// trailing `\n` (or `\r\n`) that separates the last frontmatter line from the closing fence.
@(private = "package")
fm_split_lines :: proc(front: string, allocator := context.temp_allocator) -> []string {
	if front == "" do return nil
	trimmed := strings.trim_suffix(front, "\n")
	trimmed = strings.trim_suffix(trimmed, "\r")
	return strings.split(trimmed, "\n", allocator)
}

// ---- Unified Fence Splitter ----

// Verifies structural postconditions of `frontmatter_split` against `raw`.
@(private = "package")
fm_split_check :: proc(raw: string, res: Fm_Split) -> bool {
	if res.bom_len != 0 && res.bom_len != 3 do return false
	if res.bom_len > len(raw) do return false
	if res.closed {
		if !res.found do return false
		if res.header_end < res.bom_len || res.header_end > len(raw) do return false
		if len(res.header) + len(res.body) != len(raw) do return false
		if res.header != raw[:res.header_end] || res.body != raw[res.header_end:] do return false
		if len(res.front) > res.header_end do return false
	} else {
		if res.header_end != 0 || res.header != "" do return false
		if res.body != raw do return false
		if !res.found && res.front != "" do return false
	}
	return true
}

// Splits raw Markdown into YAML frontmatter header/front/body slices using exact byte
// offsets into `raw`, without allocating or mutating line endings.
frontmatter_split :: proc(raw: string, opts := Fm_Split_Opts{}) -> (res: Fm_Split) {
	res.body = raw
	t := raw
	if !opts.no_strip_bom && strings.has_prefix(t, "\xef\xbb\xbf") {
		res.bom_len = 3
		t = t[3:]
	}

	nl0 := strings.index_byte(t, '\n')
	if nl0 < 0 do return
	first := t[:nl0]
	if !fm_is_fence(first, opts.allow_trailing_ws_open) do return

	start := nl0 + 1
	rest := t[start:]

	if opts.reject_horizontal_rule {
		nl1 := strings.index_byte(rest, '\n')
		line1 := strings.trim_right(nl1 >= 0 ? rest[:nl1] : rest, "\r")
		if !fm_is_fence(line1, opts.allow_trailing_ws_close) && fm_is_horiz_ws(line1) {
			return // horizontal rule `---\n\n...`, NOT frontmatter
		}
	}

	res.found = true
	at := start
	rem := rest
	for len(rem) > 0 || at <= len(t) {
		nl := strings.index_byte(rem, '\n')
		line := nl < 0 ? rem : rem[:nl]
		line_clean := strings.trim_right(line, "\r")
		if fm_is_fence(line_clean, opts.allow_trailing_ws_close) {
			end := at + len(line) + (nl < 0 ? 0 : 1)
			res.closed = true
			res.is_empty_block = (at == start)
			res.front = t[start:at]
			res.header_end = res.bom_len + end
			res.header = raw[:res.header_end]
			res.body = raw[res.header_end:]
			return
		}
		if fm_is_key_line(line_clean) {
			res.has_key = true
		}
		if nl < 0 do break
		at += nl + 1
		rem = rem[nl + 1:]
	}

	// Opening fence found without a closing fence: expose the trailing slice in `front`
	// so fail-closed safety scanners (e.g. locked-skill checks) can inspect it.
	res.front = rest
	return
}

// ---- Scalar Unquoting, Quoting & Formatting ----

@(private = "package")
fm_strip_inline_comment :: proc(raw: string) -> string {
	s := strings.trim_space(raw)
	if len(s) == 0 do return ""
	if s[0] == '"' || s[0] == '\'' do return s
	// Strip `# ...` only when at start or preceded by whitespace.
	for i in 0 ..< len(s) {
		if s[i] == '#' && (i == 0 || s[i - 1] == ' ' || s[i - 1] == '\t') {
			return strings.trim_space(s[:i])
		}
	}
	return s
}

// After a strict value: nothing, or a ` # comment` (whitespace required before `#`).
@(private = "package")
fm_tail_ok :: proc(s: string) -> bool {
	t := strings.trim_left(s, " \t")
	return t == "" || (strings.has_prefix(t, "#") && len(t) < len(s))
}

// Parses a leading single- or double-quoted YAML scalar from `s` (which must begin with `"` or `'`).
// Returns the decoded value, the unparsed suffix `rest`, whether closing quotes matched, and an
// error string (non-empty only when `strict = true`).
@(private = "package")
fm_parse_quoted :: proc(
	s: string,
	strict := false,
	allow_cr_escape := true,
	allocator := context.temp_allocator,
) -> (val: string, rest: string, ok: bool, err: string) {
	if len(s) == 0 || (s[0] != '"' && s[0] != '\'') {
		return "", s, false, ""
	}
	if len(s) < 2 {
		if strict do return "", "", false, "a quoted string that never ends"
		return "", s, false, ""
	}
	q := s[0]
	b := strings.builder_make(allocator)
	i := 1
	for i < len(s) {
		c := s[i]
		if q == '\'' {
			if c == '\'' {
				if i + 1 < len(s) && s[i + 1] == '\'' {
					strings.write_byte(&b, '\'')
					i += 2
					continue
				}
				return strings.to_string(b), s[i + 1:], true, ""
			}
		} else {
			if c == '"' {
				return strings.to_string(b), s[i + 1:], true, ""
			}
			if c == '\\' && i + 1 < len(s) {
				nx := s[i + 1]
				switch nx {
				case 'n':  strings.write_byte(&b, '\n')
				case 't':  strings.write_byte(&b, '\t')
				case '"':  strings.write_byte(&b, '"')
				case '\\': strings.write_byte(&b, '\\')
				case 'r':
					if allow_cr_escape && !strict {
						strings.write_byte(&b, '\r')
					} else if strict {
						strings.builder_destroy(&b)
						return "", "", false, "unsupported escape in a quoted string"
					} else {
						strings.write_byte(&b, nx)
					}
				case:
					if strict {
						strings.builder_destroy(&b)
						return "", "", false, "unsupported escape in a quoted string"
					}
					strings.write_byte(&b, nx)
				}
				i += 2
				continue
			}
		}
		strings.write_byte(&b, c)
		i += 1
	}
	strings.builder_destroy(&b)
	if strict {
		return "", "", false, "a quoted string that never ends"
	}
	return "", s, false, ""
}

// Strips matching outer single or double quotes from a trimmed scalar without decoding YAML escapes
// or stripping `#` comments (preserves literal path/CSV tokens such as scope globs and CSV lists).
fm_strip_outer_quotes :: proc(raw: string) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && ((s[0] == '"' && s[len(s) - 1] == '"') || (s[0] == '\'' && s[len(s) - 1] == '\'')) {
		return s[1:len(s) - 1]
	}
	return s
}

// Permissively unquotes a YAML scalar value.
// When `strip_comments` is true (subagents), trailing `# ...` comments are allowed after quotes
// and stripped after whitespace on unquoted scalars; when false (skills/scope), `#` is kept
// verbatim and quotes must wrap the entire trimmed scalar.
fm_unquote :: proc(
	raw: string,
	strip_comments := true,
	allow_cr_escape := true,
	allocator := context.temp_allocator,
) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && (s[0] == '"' || s[0] == '\'') {
		if val, rest, qok, _ := fm_parse_quoted(s, strict = false, allow_cr_escape = allow_cr_escape, allocator = allocator); qok {
			if strip_comments {
				t := strings.trim_left(rest, " \t")
				if t == "" || t[0] == '#' {
					return val
				}
			} else if rest == "" {
				return val
			}
			if allocator != context.temp_allocator {
				delete(val, allocator)
			}
		}
	}
	clean := strip_comments ? fm_strip_inline_comment(s) : s
	return allocator == context.temp_allocator ? clean : strings.clone(clean, allocator)
}

// Encodes `s` as a double-quoted YAML scalar.
fm_quote_double :: proc(
	s: string,
	escape_cr := true,
	escape_tab := true,
	allocator := context.temp_allocator,
) -> string {
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(s) {
		c := s[i]
		switch c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\n': strings.write_string(&b, `\n`)
		case '\r':
			if escape_cr {
				strings.write_string(&b, `\r`)
			} else {
				strings.write_byte(&b, c)
			}
		case '\t':
			if escape_tab {
				strings.write_string(&b, `\t`)
			} else {
				strings.write_byte(&b, c)
			}
		case:
			strings.write_byte(&b, c)
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

@(private = "package")
fm_needs_quote :: proc(s: string) -> bool {
	if len(s) == 0 do return true
	if s[0] == ' ' || s[0] == '\t' || s[len(s) - 1] == ' ' || s[len(s) - 1] == '\t' do return true
	switch s[0] {
	case '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '~':
		return true
	}
	low := strings.to_lower(s, context.temp_allocator)
	switch low {
	case "true", "false", "yes", "no", "on", "off", "null", "~":
		return true
	}
	for i in 0 ..< len(s) {
		c := s[i]
		if c == '\n' || c == '\r' || c == '\t' || c == '"' || c == '\\' || c == '[' || c == ']' || c == '{' || c == '}' || c == ',' {
			return true
		}
		if c == ':' && (i + 1 == len(s) || s[i + 1] == ' ' || s[i + 1] == '\t') {
			return true
		}
		if c == '#' && i > 0 && (s[i - 1] == ' ' || s[i - 1] == '\t') {
			return true
		}
	}
	return false
}

@(private = "package")
fm_write_scalar :: proc(b: ^strings.Builder, s: string) {
	if fm_needs_quote(s) {
		strings.write_string(b, fm_quote_double(s, allocator = context.temp_allocator))
	} else {
		strings.write_string(b, s)
	}
}

// Emits `<key>: |-2\n` with 2-space indentation so leading spaces on line 1 round-trip
// losslessly and indented `---` lines cannot close frontmatter early.
@(private = "package")
fm_write_block_scalar :: proc(b: ^strings.Builder, key, val: string) {
	strings.write_string(b, key)
	strings.write_string(b, ": |-2\n")
	for p in strings.split(val, "\n", context.temp_allocator) {
		if p == "" {
			strings.write_byte(b, '\n')
		} else {
			fmt.sbprintf(b, "  %s\n", p)
		}
	}
}

// ---- Booleans, Lists, Block Scalars & Extra Entries ----

@(private = "package")
fm_parse_bool :: proc(raw: string) -> (val: bool, ok: bool) {
	s := strings.to_lower(fm_unquote(raw, allocator = context.temp_allocator), context.temp_allocator)
	switch s {
	case "true", "yes":
		return true, true
	case "false", "no":
		return false, true
	}
	return false, false
}

@(private = "package")
fm_parse_inline_list :: proc(raw: string, allocator := context.temp_allocator) -> []string {
	s := fm_strip_inline_comment(raw)
	if s == "" do return nil
	if len(s) >= 2 && s[0] == '[' && s[len(s) - 1] == ']' {
		inner := strings.trim_space(s[1:len(s) - 1])
		if inner == "" do return nil
		out := make([dynamic]string, 0, 4, allocator)
		i := 0
		for i < len(inner) {
			for i < len(inner) && (inner[i] == ' ' || inner[i] == '\t' || inner[i] == ',') {
				i += 1
			}
			if i >= len(inner) do break
			if inner[i] == '"' || inner[i] == '\'' {
				if item, rest, qok, _ := fm_parse_quoted(inner[i:], strict = false, allow_cr_escape = true, allocator = allocator); qok {
					if item != "" do append(&out, item)
					i = len(inner) - len(rest)
				} else {
					item := fm_unquote(inner[i:], allocator = allocator)
					if item != "" do append(&out, item)
					i = len(inner)
				}
			} else {
				start := i
				for i < len(inner) && inner[i] != ',' {
					i += 1
				}
				item := strings.trim_space(inner[start:i])
				if item != "" {
					append(&out, allocator == context.temp_allocator ? item : strings.clone(item, allocator))
				}
			}
		}
		return out[:]
	}
	// Comma-separated list (e.g. `tools: Read, Grep, Glob, Bash`) or single scalar item.
	out := make([dynamic]string, 0, 4, allocator)
	for part in strings.split(s, ",", context.temp_allocator) {
		item := fm_unquote(part, allocator = allocator)
		if item != "" do append(&out, item)
	}
	return out[:]
}

@(private = "package")
fm_parse_block_list :: proc(lines: []string, start_idx: int, allocator := context.temp_allocator) -> (items: []string, next_idx: int) {
	out := make([dynamic]string, 0, 4, allocator)
	j := start_idx
	for j < len(lines) {
		l := lines[j]
		lt := strings.trim_space(l)
		if lt == "" || strings.has_prefix(lt, "#") {
			j += 1
			continue
		}
		if strings.has_prefix(lt, "- ") {
			item := fm_unquote(lt[2:], allocator = allocator)
			if item != "" do append(&out, item)
			j += 1
			continue
		}
		if lt == "-" {
			j += 1
			continue
		}
		break
	}
	return out[:], j
}

// Shared by skill and subagent descriptions. Accepts chomp indicators but
// always discards trailing blank lines, regardless of the indicator.
@(private = "package")
frontmatter_block_scalar_header :: proc(v: string) -> (folded: bool, explicit_indent: int, ok: bool) {
	if len(v) == 0 do return false, 0, false
	if v[0] != '>' && v[0] != '|' do return false, 0, false
	folded = v[0] == '>'
	rest := v[1:]
	seen_chomp := false
	seen_indent := false
	i := 0
	for i < len(rest) {
		c := rest[i]
		if (c == '-' || c == '+') && !seen_chomp {
			seen_chomp = true
			i += 1
		} else if c >= '1' && c <= '9' && !seen_indent {
			seen_indent = true
			explicit_indent = int(c - '0')
			i += 1
		} else {
			break
		}
	}
	tail := strings.trim_space(rest[i:])
	if tail != "" && !strings.has_prefix(tail, "#") do return false, 0, false
	return folded, explicit_indent, true
}

@(private = "package")
frontmatter_parse_block_scalar :: proc(lines: []string, start_idx: int, folded: bool, explicit_indent: int, allocator: runtime.Allocator) -> (val: string, next_idx: int) {
	j := start_idx
	for j < len(lines) {
		l := lines[j]
		if strings.trim_space(l) == "" {
			j += 1
			continue
		}
		if l[0] == ' ' || l[0] == '\t' {
			j += 1
			continue
		}
		break
	}
	next_idx = j
	last := j
	for last > start_idx && strings.trim_space(lines[last - 1]) == "" {
		last -= 1
	}
	if last <= start_idx do return "", next_idx

	base_indent := explicit_indent
	if base_indent <= 0 {
		min_ind := -1
		for k in start_idx ..< last {
			l := lines[k]
			if strings.trim_space(l) == "" do continue
			ind := 0
			for ind < len(l) && (l[ind] == ' ' || l[ind] == '\t') do ind += 1
			if min_ind < 0 || ind < min_ind do min_ind = ind
		}
		base_indent = max(0, min_ind)
	}

	b := strings.builder_make(allocator)
	if folded {
		prev_was_text := false
		blank_count := 0
		for k in start_idx ..< last {
			l := lines[k]
			if strings.trim_space(l) == "" {
				if prev_was_text do blank_count += 1
				continue
			}
			strip := min(base_indent, len(l))
			s_idx := 0
			for s_idx < strip && (l[s_idx] == ' ' || l[s_idx] == '\t') do s_idx += 1
			content := l[s_idx:]
			if prev_was_text {
				if blank_count == 0 {
					strings.write_byte(&b, ' ')
				} else {
					for _ in 0 ..< blank_count do strings.write_byte(&b, '\n')
				}
			}
			strings.write_string(&b, content)
			prev_was_text = true
			blank_count = 0
		}
	} else {
		for k in start_idx ..< last {
			if k > start_idx do strings.write_byte(&b, '\n')
			l := lines[k]
			if strings.trim_space(l) == "" do continue
			strip := min(base_indent, len(l))
			s_idx := 0
			for s_idx < strip && (l[s_idx] == ' ' || l[s_idx] == '\t') do s_idx += 1
			strings.write_string(&b, l[s_idx:])
		}
	}
	return strings.to_string(b), next_idx
}

// Preserves an unknown key and its continuation lines verbatim, including
// unindented list items only when the key has no inline value.
@(private = "package")
frontmatter_extra_entry :: proc(fm_lines: []string, i: int, v: string, allocator: runtime.Allocator) -> (entry: string, next_idx: int) {
	j := i + 1
	allow_zero_list := v == ""
	for j < len(fm_lines) {
		nl := fm_lines[j]
		nlt := strings.trim_space(nl)
		if nlt == "" {
			j += 1
			continue
		}
		if nl[0] == ' ' || nl[0] == '\t' {
			j += 1
			continue
		}
		if allow_zero_list && (strings.has_prefix(nlt, "- ") || nlt == "-") {
			j += 1
			continue
		}
		break
	}
	last := j
	for last > i + 1 && strings.trim_space(fm_lines[last - 1]) == "" {
		last -= 1
	}
	if last == i + 1 do return strings.clone(fm_lines[i], allocator), j
	return strings.join(fm_lines[i:last], "\n", allocator), j
}

// ---- Flat YAML Parser (Strict & Permissive) ----

@(private = "file")
fm_parse_strict_value :: proc(s: string, allocator := context.temp_allocator) -> (v: Fm_Value, err: string) {
	if s == "" do return {}, ""
	switch s[0] {
	case '"', '\'':
		val, rest, _, e := fm_parse_quoted(s, strict = true, allow_cr_escape = false, allocator = allocator)
		if e != "" do return {}, e
		if !fm_tail_ok(rest) {
			if allocator != context.temp_allocator do delete(val, allocator)
			return {}, "text after a quoted string"
		}
		return {s = val}, ""
	case '[':
		// Split items at commas outside quotes ("src/foo,bar" is one item); the list ends
		// at the first `]` outside quotes.
		parts := make([dynamic]string, context.temp_allocator)
		end, start := -1, 1
		q: u8 = 0
		scan: for i := 1; i < len(s); i += 1 {
			c := s[i]
			switch {
			case q == '"' && c == '\\':
				i += 1
			case q != 0 && c == q:
				if q == '\'' && i + 1 < len(s) && s[i + 1] == '\'' do i += 1
				else do q = 0
			case q != 0:
			case (c == '"' || c == '\'') && strings.trim_space(s[start:i]) == "":
				q = c
			case c == ',':
				append(&parts, s[start:i])
				start = i + 1
			case c == ']':
				end = i
				break scan
			}
		}
		if end < 0 do return {}, "a list that never ends (lists stay on one line)"
		if !fm_tail_ok(s[end + 1:]) do return {}, "text after a list"
		append(&parts, s[start:end])
		inner := strings.trim_space(s[1:end])
		items := make([dynamic]string, allocator)
		defer if err != "" && allocator != context.temp_allocator {
			for item in items do delete(item, allocator)
			delete(items)
		}
		if inner != "" {
			for part in parts {
				p := strings.trim_space(part)
				if p == "" do return {}, "an empty list item"
				if p[0] == '"' || p[0] == '\'' {
					val, rest, _, e := fm_parse_quoted(p, strict = true, allow_cr_escape = false, allocator = allocator)
					if e != "" do return {}, e
					if strings.trim_space(rest) != "" {
						if allocator != context.temp_allocator do delete(val, allocator)
						return {}, "text after a quoted list item"
					}
					p = val
				} else if strings.index_any(p, "[]{}:#") >= 0 {
					return {}, "nested values are not supported"
				} else if allocator != context.temp_allocator {
					p = strings.clone(p, allocator)
				}
				append(&items, p)
			}
		}
		return {list = items[:], is_list = true}, ""
	case '{', '|', '>', '&', '*', '!', '%', '@', '`':
		return {}, "only plain values, quoted strings and [a, b] lists are supported"
	}
	val := s
	if i := strings.index(s, " #"); i >= 0 do val = s[:i]
	if i := strings.index(val, "\t#"); i >= 0 do val = val[:i]
	val = strings.trim_space(val)
	if strings.has_prefix(val, "- ") do return {}, "block lists are not supported (use [a, b])"
	return {s = allocator == context.temp_allocator ? val : strings.clone(val, allocator)}, ""
}

// Parses flat `key: value` YAML frontmatter lines.
// In `.Strict` mode (used by job notes), preserves exact-case keys and fail-closed
// line-numbered errors for indented lines, missing colons/spaces, bad keys, duplicates,
// bad escapes, unclosed quotes/lists, and nested/block YAML constructs.
fm_parse_flat :: proc(
	front: string,
	mode := Fm_Parse_Mode.Strict,
	allocator := context.temp_allocator,
) -> (vals: map[string]Fm_Value, keys: [dynamic]string, err: string) {
	vals = make(map[string]Fm_Value, allocator)
	keys = make([dynamic]string, allocator)
	n := 0
	it := front
	for raw in strings.split_lines_iterator(&it) {
		n += 1
		line := strings.trim_right(raw, "\r")
		if strings.trim_space(line) == "" || strings.has_prefix(line, "#") do continue
		if line[0] == ' ' || line[0] == '\t' {
			if mode == .Strict {
				return vals, keys, fmt.tprintf("frontmatter line %d: indented lines are not supported (flat key: value only)", n)
			}
			continue
		}
		colon := strings.index_byte(line, ':')
		if colon <= 0 {
			if mode == .Strict {
				return vals, keys, fmt.tprintf("frontmatter line %d: expected key: value", n)
			}
			continue
		}
		key := line[:colon]
		if mode == .Strict {
			for c in key {
				if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-') {
					return vals, keys, fmt.tprintf("frontmatter line %d: bad key %q", n, key)
				}
			}
		} else {
			key = strings.to_lower(strings.trim_space(key), context.temp_allocator)
			if key == "" do continue
		}
		rest := line[colon + 1:]
		if mode == .Strict && len(rest) > 0 && rest[0] != ' ' && rest[0] != '\t' {
			return vals, keys, fmt.tprintf("frontmatter line %d: expected a space after %s:", n, key)
		}
		if mode == .Strict && key in vals {
			return vals, keys, fmt.tprintf("frontmatter line %d: %s is set twice", n, key)
		}
		trimmed := strings.trim_space(rest)
		if mode == .Strict {
			v, verr := fm_parse_strict_value(trimmed, allocator)
			if verr != "" {
				return vals, keys, fmt.tprintf("frontmatter line %d (%s): %s", n, key, verr)
			}
			k_store := allocator == context.temp_allocator ? key : strings.clone(key, allocator)
			vals[k_store] = v
			append(&keys, k_store)
		} else {
			v: Fm_Value
			vc := fm_strip_inline_comment(trimmed)
			if len(vc) >= 2 && vc[0] == '[' && vc[len(vc) - 1] == ']' {
				v = Fm_Value{list = fm_parse_inline_list(vc, allocator), is_list = true}
			} else {
				v = Fm_Value{s = fm_unquote(trimmed, allocator = allocator)}
			}
			if prev, exists := &vals[key]; exists {
				if allocator != context.temp_allocator {
					if prev.is_list {
						for item in prev.list do delete(item, allocator)
						delete(prev.list, allocator)
					} else {
						delete(prev.s, allocator)
					}
				}
				prev^ = v
			} else {
				k_store := allocator == context.temp_allocator ? key : strings.clone(key, allocator)
				vals[k_store] = v
				append(&keys, k_store)
			}
		}
	}
	return vals, keys, ""
}
