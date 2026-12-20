package parsers

// Shared zero-dependency TOML subset scanner, value parsers, and string quoter.
// Leaf module: no references to State, Settings, or harness globals.
//
// Two scanners:
//   1. Event scanner (`Toml_Scan_Iter` / `toml_scan_next`): standard TOML key/value,
//      table header, multi-line string, and multi-line array events for `mod.toml`,
//      `service.toml`, and Codex agent `.toml` files.
//   2. Line-state scanner (`Toml_Line_State` / `toml_scan_line_state`): streaming bracket/brace
//      and multiline-string state tracker for `codex_config_digest` and header-only
//      secret-safe scanning in `ui_cp_codex_mcp`.
//
// Callers apply their own domain validation (`mod_id_ok`, port range `1024..65535`, etc.)
// on top of standard TOML syntax.

import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:unicode/utf8"

// ---- string quoting ----

// Formats s as a TOML basic string, quotes included: `"` and `\` escaped, control characters as
// \b \t \n \f \r or \uXXXX. Returns ok=false if s is not valid UTF-8.
toml_quote_string :: proc(s: string, allocator := context.temp_allocator) -> (out: string, ok: bool) {
	if !utf8.valid_string(s) do return "", false
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(s) {
		c := s[i]
		switch c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\b': strings.write_string(&b, `\b`)
		case '\t': strings.write_string(&b, `\t`)
		case '\n': strings.write_string(&b, `\n`)
		case '\f': strings.write_string(&b, `\f`)
		case '\r': strings.write_string(&b, `\r`)
		case:
			if c < 0x20 || c == 0x7f do fmt.sbprintf(&b, `\u%04X`, c)
			else do strings.write_byte(&b, c)
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b), true
}

// ---- shared quote-scanning primitives ----

// Scans from pos inside an open `"""` or `'''` string for its closing run of >=3 quotes.
// Returns content_end (before the closing 3 quotes), next_pos (past up to 5 quotes), run length q, and closed.
@(private = "file")
toml_find_ml_close :: proc(s: string, pos: int, qch: u8) -> (content_end, next_pos, q: int, closed: bool) {
	i, n := pos, len(s)
	for i < n {
		if qch == '"' && s[i] == '\\' && i + 1 < n {
			i += 2
			continue
		}
		if s[i] == qch {
			run := 0
			for i + run < n && s[i + run] == qch do run += 1
			if run >= 3 do return i + (run - 3), i + min(run, 5), run, true
			i += run
			continue
		}
		i += 1
	}
	return n, n, 0, false
}

// Scans from pos (just past opening `"` or `'`) to its closing quote on the same line.
@(private = "file")
toml_find_single_close :: proc(s: string, pos: int, qch: u8) -> (close_pos, next_pos: int, closed: bool) {
	i, n := pos, len(s)
	for i < n && s[i] != '\n' {
		if qch == '"' && s[i] == '\\' {
			if i + 1 >= n || s[i + 1] == '\n' do return n, n, false
			i += 2
			continue
		}
		if s[i] == qch do return i, i + 1, true
		i += 1
	}
	return n, n, false
}

// ---- comment stripping ----

// Strips a `# ...` comment outside quoted strings (`"..."`, `'...'`, `"""..."""`, `'''...'''`)
// on a single line.
toml_strip_comment :: proc(line: string) -> string {
	i, n := 0, len(line)
	for i < n {
		ch := line[i]
		if i + 3 <= n && (line[i:i + 3] == `"""` || line[i:i + 3] == "'''") {
			_, next_i, _, _ := toml_find_ml_close(line, i + 3, ch)
			i = next_i
			continue
		}
		if ch == '"' || ch == '\'' {
			_, next_i, _ := toml_find_single_close(line, i + 1, ch)
			i = next_i
			continue
		}
		if ch == '#' do return line[:i]
		i += 1
	}
	return line
}

// ---- string decoding ----

@(private = "file")
toml_parse_hex_rune :: proc(hex_s: string) -> (r: rune, ok: bool) {
	if len(hex_s) != 4 && len(hex_s) != 8 do return 0, false
	cp: u32 = 0
	for i in 0 ..< len(hex_s) {
		c := hex_s[i]
		d: u32
		switch {
		case c >= '0' && c <= '9': d = u32(c - '0')
		case c >= 'a' && c <= 'f': d = u32(c - 'a' + 10)
		case c >= 'A' && c <= 'F': d = u32(c - 'A' + 10)
		case:                      return 0, false
		}
		cp = (cp << 4) | d
	}
	if cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF) do return 0, false
	return rune(cp), true
}

// Unescapes the interior of a standard TOML basic string (without surrounding quotes):
// `\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`, `\uXXXX`, `\UXXXXXXXX`, plus line-ending backslash
// whitespace trimming when `multiline=true`. Rejects disallowed raw control bytes and invalid escapes.
toml_unescape_basic :: proc(
	s: string,
	multiline := false,
	allocator := context.temp_allocator,
) -> (out: string, ok: bool) {
	b := strings.builder_make(allocator)
	defer if !ok do strings.builder_destroy(&b)

	i := 0
	for i < len(s) {
		ch := s[i]
		if ch == '\\' {
			if i + 1 >= len(s) do return "", false
			nx := s[i + 1]
			switch nx {
			case '"':  strings.write_byte(&b, '"');  i += 2
			case '\\': strings.write_byte(&b, '\\'); i += 2
			case 'b':  strings.write_byte(&b, 0x08); i += 2
			case 'f':  strings.write_byte(&b, 0x0c); i += 2
			case 'n':  strings.write_byte(&b, '\n'); i += 2
			case 'r':  strings.write_byte(&b, '\r'); i += 2
			case 't':  strings.write_byte(&b, '\t'); i += 2
			case 'u':
				if i + 6 > len(s) do return "", false
				r, rok := toml_parse_hex_rune(s[i + 2:i + 6])
				if !rok || r == 0 do return "", false
				strings.write_rune(&b, r); i += 6
			case 'U':
				if i + 10 > len(s) do return "", false
				r, rok := toml_parse_hex_rune(s[i + 2:i + 10])
				if !rok || r == 0 do return "", false
				strings.write_rune(&b, r); i += 10
			case ' ', '\t', '\r', '\n':
				if !multiline do return "", false
				j := i + 1
				for j < len(s) && (s[j] == ' ' || s[j] == '\t') do j += 1
				if j + 1 < len(s) && s[j] == '\r' && s[j + 1] == '\n' do j += 2
				else if j < len(s) && s[j] == '\n' do j += 1
				else do return "", false
				for j < len(s) && (s[j] == ' ' || s[j] == '\t' || s[j] == '\n' || s[j] == '\r') do j += 1
				i = j
			case:
				return "", false
			}
			continue
		}
		if (ch < 0x20 && ch != '\t' && (!multiline || (ch != '\n' && ch != '\r'))) || ch == 0x7f {
			return "", false
		}
		if !multiline && ch == '"' do return "", false
		strings.write_byte(&b, ch)
		i += 1
	}
	return strings.to_string(b), true
}

// Scans one standard TOML string starting at src[pos] and returns its decoded value and byte
// offset immediately past its closing quote delimiter.
toml_scan_string_at :: proc(
	src: string,
	pos: int,
	allow_multiline := false,
	allocator := context.temp_allocator,
) -> (val: string, next_pos: int, ok: bool) {
	n := len(src)
	if pos < 0 || pos >= n do return "", pos, false

	// Multi-line basic `"""..."""` or literal `'''...'''`
	if allow_multiline && pos + 3 <= n && (src[pos:pos + 3] == `"""` || src[pos:pos + 3] == "'''") {
		qch := src[pos]
		v_start := pos + 3
		if v_start + 1 < n && src[v_start] == '\r' && src[v_start + 1] == '\n' do v_start += 2
		else if v_start < n && src[v_start] == '\n' do v_start += 1
		content_end, next_i, q, closed := toml_find_ml_close(src, v_start, qch)
		if !closed || q > 5 do return "", pos, false
		if qch == '"' {
			uval, uok := toml_unescape_basic(src[v_start:content_end], multiline = true, allocator = allocator)
			if !uok do return "", pos, false
			return uval, next_i, true
		}
		inner := src[v_start:content_end]
		for ch in transmute([]u8)inner {
			if (ch < 0x20 && ch != '\t' && ch != '\n' && ch != '\r') || ch == 0x7f do return "", pos, false
		}
		return strings.clone(inner, allocator), next_i, true
	}

	// Single-line basic `"..."` or literal `'...'`
	qch := src[pos]
	if qch != '"' && qch != '\'' do return "", pos, false
	close_pos, next_i, closed := toml_find_single_close(src, pos + 1, qch)
	if !closed do return "", pos, false
	if qch == '"' {
		uval, uok := toml_unescape_basic(src[pos + 1:close_pos], multiline = false, allocator = allocator)
		if !uok do return "", pos, false
		return uval, next_i, true
	}
	inner := src[pos + 1:close_pos]
	for ch in transmute([]u8)inner {
		if (ch < 0x20 && ch != '\t') || ch == 0x7f do return "", pos, false
	}
	return strings.clone(inner, allocator), next_i, true
}

// Parses a standard TOML string value (trimmed of outer whitespace): basic `"..."`, literal `'...'`,
// and (when `allow_multiline=true`) multi-line `"""..."""` and `'''...'''`.
toml_parse_string :: proc(
	raw: string,
	allocator := context.temp_allocator,
	allow_multiline := false,
) -> (val: string, ok: bool) {
	s := strings.trim_space(raw)
	if s == "" do return "", false
	v, next_pos, sok := toml_scan_string_at(s, 0, allow_multiline, allocator)
	if !sok do return "", false
	if next_pos != len(s) {
		delete(v, allocator)
		return "", false
	}
	return v, true
}

// ---- array parsers ----

// Parses a standard TOML string array `[ "a", 'b', ]` (basic or literal strings, optional trailing comma).
toml_parse_string_array :: proc(
	raw: string,
	allocator := context.temp_allocator,
) -> (items: []string, ok: bool) {
	s := strings.trim_space(raw)
	if len(s) < 2 || s[0] != '[' || s[len(s) - 1] != ']' do return nil, false
	inner := strings.trim_space(s[1:len(s) - 1])
	if inner == "" do return nil, true

	out := make([dynamic]string, 0, 4, allocator)
	defer if !ok {
		for item in out do delete(item, allocator)
		delete(out)
	}

	i := 0
	for i < len(inner) {
		for i < len(inner) && (inner[i] == ' ' || inner[i] == '\t' || inner[i] == '\n' || inner[i] == '\r') do i += 1
		if i >= len(inner) do break
		str_val, next_i, sok := toml_scan_string_at(inner, i, allow_multiline = false, allocator = allocator)
		if !sok do return nil, false
		append(&out, str_val)
		i = next_i
		for i < len(inner) && (inner[i] == ' ' || inner[i] == '\t' || inner[i] == '\n' || inner[i] == '\r') do i += 1
		if i < len(inner) {
			if inner[i] != ',' do return nil, false
			i += 1
		}
	}
	return out[:], true
}

// Parses a standard TOML base-10 integer array `[1024, 8787,]` (signed or unsigned, optional trailing comma).
toml_parse_int_array :: proc(
	raw: string,
	allocator := context.temp_allocator,
) -> (items: []int, ok: bool) {
	s := strings.trim_space(raw)
	if len(s) < 2 || s[0] != '[' || s[len(s) - 1] != ']' do return nil, false
	inner := strings.trim_space(s[1:len(s) - 1])
	if inner == "" do return nil, true

	out := make([dynamic]int, 0, 4, allocator)
	defer if !ok do delete(out)

	parts := strings.split(inner, ",", context.temp_allocator)
	for part, idx in parts {
		p := strings.trim_space(part)
		if p == "" {
			if idx == len(parts) - 1 do break
			return nil, false
		}
		start := 0
		if p[0] == '-' || p[0] == '+' {
			if len(p) == 1 do return nil, false
			start = 1
		}
		for c in transmute([]u8)p[start:] do if c < '0' || c > '9' do return nil, false
		n, nok := strconv.parse_int(p, 10)
		if !nok do return nil, false
		append(&out, n)
	}
	return out[:], true
}

// ---- table headers ----

Toml_Key_Part :: struct {
	raw:    string, // original token slice in the header line (including quotes if quoted)
	value:  string, // unquoted key value (allocated with allocator)
	quoted: bool,
}

Toml_Table_Header :: struct {
	parts:    []Toml_Key_Part,
	is_array: bool, // true for [[...]], false for [...]
}

toml_table_header_destroy :: proc(hdr: ^Toml_Table_Header, allocator := context.temp_allocator) {
	for p in hdr.parts do delete(p.value, allocator)
	delete(hdr.parts, allocator)
	hdr^ = {}
}

@(private = "file")
toml_is_bare_key_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-'
}

// Parses a `[a.b]`, `[[a.b]]`, or `[a."quoted".'lit']` table header line (ignoring any trailing
// `# ...` comment outside quotes).
toml_parse_table_header :: proc(line: string, allocator := context.temp_allocator) -> (hdr: Toml_Table_Header, ok: bool) {
	s := strings.trim_space(toml_strip_comment(line))
	inner := ""
	if strings.has_prefix(s, "[[") {
		if !strings.has_suffix(s, "]]") || len(s) < 5 do return {}, false
		hdr.is_array = true
		inner = strings.trim_space(s[2:len(s) - 2])
	} else if len(s) >= 3 && s[0] == '[' && s[len(s) - 1] == ']' {
		inner = strings.trim_space(s[1:len(s) - 1])
	} else {
		return {}, false
	}
	if inner == "" do return {}, false

	parts := make([dynamic]Toml_Key_Part, 0, 4, allocator)
	defer if !ok {
		for p in parts do delete(p.value, allocator)
		delete(parts)
	}

	i, n := 0, len(inner)
	for {
		for i < n && (inner[i] == ' ' || inner[i] == '\t') do i += 1
		if i >= n do return {}, false
		start := i
		if inner[i] == '"' || inner[i] == '\'' {
			val, next_i, sok := toml_scan_string_at(inner, i, allow_multiline = false, allocator = allocator)
			if !sok do return {}, false
			append(&parts, Toml_Key_Part{raw = inner[start:next_i], value = val, quoted = true})
			i = next_i
		} else {
			for i < n && toml_is_bare_key_byte(inner[i]) do i += 1
			if i == start do return {}, false
			seg := inner[start:i]
			append(&parts, Toml_Key_Part{raw = seg, value = strings.clone(seg, allocator), quoted = false})
		}
		for i < n && (inner[i] == ' ' || inner[i] == '\t') do i += 1
		if i >= n do break
		if inner[i] != '.' do return {}, false
		i += 1
	}

	hdr.parts = parts[:]
	return hdr, true
}

// Joins a parsed header's raw key parts with `.` (preserving quotes, normalizing spaces around `.`).
toml_table_raw_name :: proc(hdr: Toml_Table_Header, allocator := context.temp_allocator) -> string {
	if len(hdr.parts) == 0 do return ""
	b := strings.builder_make(allocator)
	for p, i in hdr.parts {
		if i > 0 do strings.write_byte(&b, '.')
		strings.write_string(&b, p.raw)
	}
	return strings.to_string(b)
}

// ---- stateful line-level scanner (config digest & header-only scanning) ----

Toml_Line_State :: struct {
	depth: int,    // open `[` and `{` count across lines outside strings
	ml:    string, // open multiline delimiter (`"""` or `'''`), or ""
}

toml_line_state_check :: proc(st: Toml_Line_State) -> bool {
	return st.depth >= 0 && (st.ml == "" || st.ml == `"""` || st.ml == "'''")
}

// One line's effect on what stays open across lines: brackets/braces outside strings, and
// multi-line strings (`"""` with backslash escape awareness, or `'''`).
toml_scan_line_state :: proc(line: string, st_in: Toml_Line_State) -> (st: Toml_Line_State) {
	st = st_in
	when #config(DECKHAND_TEST_HOOKS, true) do defer if !toml_line_state_check(st) do panic("toml: invalid line state")
	i, n := 0, len(line)
	for i < n {
		if st.ml != "" {
			_, next_i, _, closed := toml_find_ml_close(line, i, st.ml[0])
			i = next_i
			if closed do st.ml = ""
			continue
		}
		c := line[i]
		switch {
		case i + 3 <= n && line[i:i + 3] == `"""`:
			st.ml = `"""`; i += 3; continue
		case i + 3 <= n && line[i:i + 3] == "'''":
			st.ml = "'''"; i += 3; continue
		case c == '"' || c == '\'':
			_, next_i, _ := toml_find_single_close(line, i + 1, c)
			i = next_i; continue
		case c == '#':
			return
		case c == '[' || c == '{':
			st.depth += 1
		case c == ']' || c == '}':
			st.depth = max(st.depth - 1, 0)
		}
		i += 1
	}
	return
}

// ---- unified document event scanner (mod.toml, service.toml, Codex agent .toml) ----

Toml_Event_Kind :: enum { Table, Key_Value, Malformed }

Toml_Event :: struct {
	kind:      Toml_Event_Kind,
	header:    Toml_Table_Header, // populated when kind == .Table
	key:       string,            // trimmed key when kind == .Key_Value
	value:     string,            // decoded string (when is_string), joined array, or trimmed bare value
	raw:       string,            // trimmed comment-stripped line (for .Table / .Malformed diagnostics)
	is_string: bool,              // true iff value was parsed as a TOML string literal
}

Toml_Scan_Iter :: struct {
	src:       string,
	owned_src: bool,
	pos:       int,
	root_only: bool,
	failed:    bool,
}

@(private = "file")
toml_normalize_text :: proc(raw: string, allocator := context.temp_allocator) -> (out: string, owned: bool) {
	if strings.index_byte(raw, 0) < 0 && strings.index_byte(raw, '\r') < 0 {
		s := raw
		if strings.has_prefix(s, "\xef\xbb\xbf") do s = s[3:]
		return s, false
	}
	b := strings.builder_make(0, len(raw), allocator)
	for i := 0; i < len(raw); {
		ch := raw[i]
		if ch == 0 {
			i += 1
		} else if ch == '\r' {
			strings.write_byte(&b, '\n')
			i += (i + 1 < len(raw) && raw[i + 1] == '\n') ? 2 : 1
		} else {
			strings.write_byte(&b, ch)
			i += 1
		}
	}
	// Strip one leading UTF-8 BOM in-place so the returned string starts at b.buf[0].
	if len(b.buf) >= 3 && b.buf[0] == 0xef && b.buf[1] == 0xbb && b.buf[2] == 0xbf {
		copy(b.buf[:], b.buf[3:])
		resize(&b.buf, len(b.buf) - 3)
	}
	return strings.to_string(b), true
}

toml_scan_iter_init :: proc(raw: string, root_only := false, allocator := context.temp_allocator) -> Toml_Scan_Iter {
	src, owned := toml_normalize_text(raw, allocator)
	return {src = src, owned_src = owned, root_only = root_only}
}

toml_scan_iter_destroy :: proc(it: ^Toml_Scan_Iter, allocator := context.temp_allocator) {
	if it.owned_src do delete(it.src, allocator)
	it^ = {}
}

// Advances to the next `.Table`, `.Key_Value`, or `.Malformed` event.
// When `root_only=true`, stops immediately upon encountering the first `[` table header.
// On a malformed/unclosed quoted string, invalid escape, or trailing non-comment text after a
// quoted string, sets `it.failed = true` and returns false (freeing any temporary value).
toml_scan_next :: proc(it: ^Toml_Scan_Iter, allocator := context.temp_allocator) -> (ev: Toml_Event, ok: bool) {
	s, n, i := it.src, len(it.src), it.pos
	for i < n {
		for i < n && (s[i] == ' ' || s[i] == '\t' || s[i] == '\n') do i += 1
		if i >= n { it.pos = i; return {}, false }
		if s[i] == '#' {
			for i < n && s[i] != '\n' do i += 1
			continue
		}
		if s[i] == '[' {
			if it.root_only { it.pos = n; return {}, false }
			line_start := i
			for i < n && s[i] != '\n' do i += 1
			raw_line := strings.trim_space(toml_strip_comment(s[line_start:i]))
			it.pos = i
			hdr, hok := toml_parse_table_header(raw_line, allocator)
			if !hok do return {kind = .Malformed, raw = raw_line}, true
			return {kind = .Table, header = hdr, raw = raw_line}, true
		}

		k_start := i
		for i < n && s[i] != '=' && s[i] != '\n' do i += 1
		if i >= n || s[i] != '=' {
			raw_line := strings.trim_space(toml_strip_comment(s[k_start:i]))
			it.pos = i
			return {kind = .Malformed, raw = raw_line}, true
		}
		key := strings.trim_space(s[k_start:i])
		if key == "" {
			for i < n && s[i] != '\n' do i += 1
			raw_line := strings.trim_space(toml_strip_comment(s[k_start:i]))
			it.pos = i
			return {kind = .Malformed, raw = raw_line}, true
		}
		i += 1
		for i < n && (s[i] == ' ' || s[i] == '\t') do i += 1
		if i >= n || s[i] == '\n' {
			it.pos = i
			return {kind = .Key_Value, key = key, value = strings.clone("", allocator)}, true
		}

		if s[i] == '"' || s[i] == '\'' {
			val, next_i, sok := toml_scan_string_at(s, i, allow_multiline = true, allocator = allocator)
			if !sok { it.failed = true; it.pos = n; return {}, false }
			i = next_i
			for i < n && (s[i] == ' ' || s[i] == '\t') do i += 1
			if i < n && s[i] != '\n' && s[i] != '#' {
				delete(val, allocator)
				it.failed = true
				it.pos = n
				return {}, false
			}
			for i < n && s[i] != '\n' do i += 1
			it.pos = i
			return {kind = .Key_Value, key = key, value = val, is_string = true}, true
		}

		if s[i] == '[' {
			ab := strings.builder_make(allocator)
			depth := 0
			for i < n {
				ch := s[i]
				if i + 3 <= n && (s[i:i + 3] == `"""` || s[i:i + 3] == "'''") {
					_, next_i, _, _ := toml_find_ml_close(s, i + 3, ch)
					strings.write_string(&ab, s[i:next_i])
					i = next_i
					continue
				}
				if ch == '"' || ch == '\'' {
					_, next_i, _ := toml_find_single_close(s, i + 1, ch)
					strings.write_string(&ab, s[i:next_i])
					i = next_i
					continue
				}
				if ch == '#' {
					for i < n && s[i] != '\n' do i += 1
					continue
				}
				if ch == '\n' {
					strings.write_byte(&ab, ' ')
					i += 1
					continue
				}
				strings.write_byte(&ab, ch)
				if ch == '[' do depth += 1
				else if ch == ']' {
					depth -= 1
					if depth == 0 {
						i += 1
						break
					}
				}
				i += 1
			}
			if depth != 0 {
				strings.builder_destroy(&ab)
				line_end := k_start
				for line_end < n && s[line_end] != '\n' do line_end += 1
				raw_line := strings.trim_space(toml_strip_comment(s[k_start:line_end]))
				it.failed = true
				it.pos = n
				return {kind = .Malformed, raw = raw_line}, true
			}
			trail_start := i
			for i < n && s[i] != '\n' do i += 1
			trail := strings.trim_space(toml_strip_comment(s[trail_start:i]))
			if trail != "" {
				strings.write_byte(&ab, ' ')
				strings.write_string(&ab, trail)
			}
			it.pos = i
			return {kind = .Key_Value, key = key, value = strings.to_string(ab)}, true
		}

		v_start := i
		for i < n && s[i] != '\n' do i += 1
		val := strings.clone(strings.trim_space(toml_strip_comment(s[v_start:i])), allocator)
		it.pos = i
		return {kind = .Key_Value, key = key, value = val}, true
	}
	it.pos = i
	return {}, false
}
