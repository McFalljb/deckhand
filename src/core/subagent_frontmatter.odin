package core

// Canonical YAML frontmatter parser, round-trip serializer, slug validator,
// portable harness tool mapper, and skill directory resolver for Deckhand
// single-file subagent definitions:
//   - <notes_root>/instructions/agents/<slug>.md
//   - <project>/.deckhand/agents/<slug>.md

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"

SUBAGENT_SLUG_MAX :: 64

Subagent_Frontmatter :: struct {
	name:               string,
	description:        string,
	mode:               string, // "" | "writer" | "read-only"
	model:              string,
	thinking:           string, // "" | "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
	fallback_models:    []string,
	cross_provider:     bool,
	has_cross_provider: bool,
	tools:              []string,
	exclude_tools:      []string,
	skills:             []string,
	has_skills:         bool,
	mcp_servers:        []string,
	has_mcp_servers:    bool,
	harnesses:          []string,
	projects:           []string,
	async:              bool,
	has_async:          bool,
	timeout_ms:         int,
	extra_lines:        []string, // preserved unknown keys and user comments
}

// Validates canonical subagent / skill slug: [a-z0-9][a-z0-9_-]*, max 64 chars.
subagent_slug_valid :: proc(slug: string) -> bool {
	if len(slug) == 0 || len(slug) > SUBAGENT_SLUG_MAX do return false
	for i in 0 ..< len(slug) {
		c := slug[i]
		is_alnum := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		if i == 0 {
			if !is_alnum do return false
		} else {
			if !is_alnum && c != '_' && c != '-' do return false
		}
	}
	return true
}

subagent_mode_normalize :: proc(raw: string) -> (norm: string, ok: bool) {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	switch s {
	case "":
		return "", true
	case "writer":
		return "writer", true
	case "read-only", "readonly":
		return "read-only", true
	}
	return "", false
}

subagent_thinking_valid :: proc(raw: string) -> (norm: string, ok: bool) {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	switch s {
	case "", "off", "minimal", "low", "medium", "high", "xhigh", "max":
		return s, true
	}
	return "", false
}

subagent_harness_valid :: proc(raw: string) -> (norm: string, ok: bool) {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	switch s {
	case "pi", "claude", "agy", "copilot", "codex":
		return s, true
	}
	return "", false
}

@(private = "file")
subagent_fm_is_horiz_ws :: proc(s: string) -> bool {
	for i in 0 ..< len(s) {
		if s[i] != ' ' && s[i] != '\t' do return false
	}
	return true
}

@(private = "file")
subagent_fm_is_fence :: proc(line: string) -> bool {
	if len(line) < 3 || line[:3] != "---" do return false
	return subagent_fm_is_horiz_ws(line[3:])
}

@(private = "file")
subagent_fm_is_key_line :: proc(line: string) -> bool {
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

@(private = "file")
subagent_fm_strip_inline_comment :: proc(raw: string) -> string {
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

@(private = "file")
subagent_fm_unquote :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := strings.trim_space(raw)
	if len(s) >= 2 && s[0] == '"' {
		b := strings.builder_make(allocator)
		i := 1
		closed := false
		for i < len(s) {
			if s[i] == '\\' && i + 1 < len(s) {
				nx := s[i + 1]
				switch nx {
				case '"':  strings.write_byte(&b, '"')
				case '\\': strings.write_byte(&b, '\\')
				case 'n':  strings.write_byte(&b, '\n')
				case 'r':  strings.write_byte(&b, '\r')
				case 't':  strings.write_byte(&b, '\t')
				case:      strings.write_byte(&b, nx)
				}
				i += 2
			} else if s[i] == '"' {
				closed = true
				i += 1
				break
			} else {
				strings.write_byte(&b, s[i])
				i += 1
			}
		}
		if closed {
			rest := strings.trim_left(s[i:], " \t")
			if rest == "" || rest[0] == '#' {
				return strings.to_string(b)
			}
		}
		strings.builder_destroy(&b)
	}
	if len(s) >= 2 && s[0] == '\'' {
		b := strings.builder_make(allocator)
		i := 1
		closed := false
		for i < len(s) {
			if s[i] == '\'' {
				if i + 1 < len(s) && s[i + 1] == '\'' {
					strings.write_byte(&b, '\'')
					i += 2
				} else {
					closed = true
					i += 1
					break
				}
			} else {
				strings.write_byte(&b, s[i])
				i += 1
			}
		}
		if closed {
			rest := strings.trim_left(s[i:], " \t")
			if rest == "" || rest[0] == '#' {
				return strings.to_string(b)
			}
		}
		strings.builder_destroy(&b)
	}
	clean := subagent_fm_strip_inline_comment(s)
	return strings.clone(clean, allocator)
}

@(private = "file")
subagent_fm_needs_quote :: proc(s: string) -> bool {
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

@(private = "file")
subagent_fm_quote :: proc(s: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(s) {
		c := s[i]
		switch c {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\n': strings.write_string(&b, `\n`)
		case '\r': strings.write_string(&b, `\r`)
		case '\t': strings.write_string(&b, `\t`)
		case:      strings.write_byte(&b, c)
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

@(private = "package")
subagent_fm_write_scalar :: proc(b: ^strings.Builder, s: string) {
	if subagent_fm_needs_quote(s) {
		strings.write_string(b, subagent_fm_quote(s, context.temp_allocator))
	} else {
		strings.write_string(b, s)
	}
}

@(private = "file")
subagent_fm_parse_bool :: proc(raw: string) -> (val: bool, ok: bool) {
	s := strings.to_lower(subagent_fm_unquote(raw, context.temp_allocator), context.temp_allocator)
	switch s {
	case "true", "yes":
		return true, true
	case "false", "no":
		return false, true
	}
	return false, false
}

@(private = "file")
subagent_fm_parse_inline_list :: proc(raw: string, allocator := context.temp_allocator) -> []string {
	s := subagent_fm_strip_inline_comment(raw)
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
				q := inner[i]
				start := i
				i += 1
				for i < len(inner) {
					if q == '"' && inner[i] == '\\' && i + 1 < len(inner) {
						i += 2
						continue
					}
					if q == '\'' && inner[i] == '\'' && i + 1 < len(inner) && inner[i + 1] == '\'' {
						i += 2
						continue
					}
					if inner[i] == q {
						i += 1
						break
					}
					i += 1
				}
				item := subagent_fm_unquote(inner[start:i], allocator)
				if item != "" do append(&out, item)
			} else {
				start := i
				for i < len(inner) && inner[i] != ',' {
					i += 1
				}
				item := strings.trim_space(inner[start:i])
				if item != "" do append(&out, strings.clone(item, allocator))
			}
		}
		return out[:]
	}
	// Comma-separated list (e.g. `tools: Read, Grep, Glob, Bash`) or single scalar item
	out := make([dynamic]string, 0, 4, allocator)
	for part in strings.split(s, ",", context.temp_allocator) {
		item := subagent_fm_unquote(part, allocator)
		if item != "" do append(&out, item)
	}
	return out[:]
}

@(private = "file")
subagent_fm_parse_block_list :: proc(lines: []string, start_idx: int, allocator := context.temp_allocator) -> (items: []string, next_idx: int) {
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
			item := subagent_fm_unquote(lt[2:], allocator)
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

@(private = "file")
subagent_fm_block_scalar_header :: proc(v: string) -> (folded: bool, explicit_indent: int, ok: bool) {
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

@(private = "file")
subagent_fm_parse_block_scalar :: proc(lines: []string, start_idx: int, folded: bool, explicit_indent: int, allocator: runtime.Allocator) -> (val: string, next_idx: int) {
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

// Parses a canonical Deckhand subagent markdown file into structured YAML frontmatter + body.
// Leaves plain markdown and markdown starting with a horizontal rule (`---\n\n...`) untouched
// (`has_fm = false`). Preserves unknown frontmatter keys and user comments in `fm.extra_lines`.
subagent_parse_md :: proc(raw: string, allocator := context.temp_allocator) -> (fm: Subagent_Frontmatter, body: string, has_fm: bool) {
	s, _ := strings.remove_all(raw, "\x00", context.temp_allocator)
	if strings.has_prefix(s, "\xef\xbb\xbf") {
		s = s[3:]
	}
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)

	nl0 := strings.index_byte(s, '\n')
	if nl0 < 0 {
		return {}, strings.clone(strings.trim_space(s), allocator), false
	}
	first := s[:nl0]
	if !subagent_fm_is_fence(first) {
		return {}, strings.clone(strings.trim_space(s), allocator), false
	}

	rest := s[nl0 + 1:]
	nl1 := strings.index_byte(rest, '\n')
	line1 := nl1 >= 0 ? rest[:nl1] : rest

	// Empty frontmatter: `---\n---`
	if subagent_fm_is_fence(line1) {
		after := nl1 >= 0 ? rest[nl1 + 1:] : ""
		return {}, strings.clone(strings.trim_space(after), allocator), true
	}
	// Blank second line: horizontal rule `---\n\n...`, NOT frontmatter.
	if subagent_fm_is_horiz_ws(line1) {
		return {}, strings.clone(strings.trim_space(s), allocator), false
	}

	// Find closing `---` line at column 0 and require at least one YAML `key:` line.
	lines := strings.split(rest, "\n", context.temp_allocator)
	end_idx := -1
	has_key := false
	pos := 0
	for l, idx in lines {
		if subagent_fm_is_fence(l) {
			end_idx = idx
			break
		}
		if subagent_fm_is_key_line(l) {
			has_key = true
		}
		pos += len(l) + 1
	}
	if end_idx < 0 || !has_key {
		return {}, strings.clone(strings.trim_space(s), allocator), false
	}

	fm_lines := lines[:end_idx]
	extra := make([dynamic]string, 0, 4, allocator)
	i := 0
	for i < len(fm_lines) {
		l := fm_lines[i]
		lt := strings.trim_space(l)
		if lt == "" {
			i += 1
			continue
		}
		if strings.has_prefix(lt, "#") {
			append(&extra, strings.clone(l, allocator))
			i += 1
			continue
		}
		// Indented stray line outside a block key
		if l[0] == ' ' || l[0] == '\t' {
			i += 1
			continue
		}
		colon := strings.index_byte(lt, ':')
		if colon <= 0 {
			i += 1
			continue
		}
		k := strings.to_lower(strings.trim_space(lt[:colon]), context.temp_allocator)
		v := strings.trim_space(lt[colon + 1:])

		parse_list_field :: proc(v: string, fm_lines: []string, idx: int, alloc: runtime.Allocator) -> (items: []string, next_idx: int) {
			vc := subagent_fm_strip_inline_comment(v)
			if vc == "" {
				return subagent_fm_parse_block_list(fm_lines, idx + 1, alloc)
			}
			return subagent_fm_parse_inline_list(vc, alloc), idx + 1
		}

		switch k {
		case "name":
			fm.name = subagent_fm_unquote(v, allocator)
			i += 1
		case "description":
			if folded, exp_ind, is_blk := subagent_fm_block_scalar_header(v); is_blk {
				fm.description, i = subagent_fm_parse_block_scalar(fm_lines, i + 1, folded, exp_ind, allocator)
			} else {
				fm.description = subagent_fm_unquote(v, allocator)
				i += 1
			}
		case "mode":
			if norm, ok := subagent_mode_normalize(subagent_fm_unquote(v, context.temp_allocator)); ok {
				fm.mode = strings.clone(norm, allocator)
			}
			i += 1
		case "model":
			fm.model = subagent_fm_unquote(v, allocator)
			i += 1
		case "thinking":
			if norm, ok := subagent_thinking_valid(subagent_fm_unquote(v, context.temp_allocator)); ok {
				fm.thinking = strings.clone(norm, allocator)
			}
			i += 1
		case "fallbackmodels", "fallback_models":
			fm.fallback_models, i = parse_list_field(v, fm_lines, i, allocator)
		case "crossprovider", "cross_provider":
			if bv, ok := subagent_fm_parse_bool(v); ok {
				fm.cross_provider = bv
				fm.has_cross_provider = true
			}
			i += 1
		case "tools":
			fm.tools, i = parse_list_field(v, fm_lines, i, allocator)
		case "excludetools", "exclude_tools":
			fm.exclude_tools, i = parse_list_field(v, fm_lines, i, allocator)
		case "skills":
			fm.skills, i = parse_list_field(v, fm_lines, i, allocator)
			fm.has_skills = true
		case "mcpservers", "mcp_servers":
			fm.mcp_servers, i = parse_list_field(v, fm_lines, i, allocator)
			fm.has_mcp_servers = true
		case "harnesses":
			raw_h: []string
			raw_h, i = parse_list_field(v, fm_lines, i, context.temp_allocator)
			valid_h := make([dynamic]string, 0, len(raw_h), allocator)
			for h in raw_h {
				if nh, ok := subagent_harness_valid(h); ok {
					if !slice.contains(valid_h[:], nh) {
						append(&valid_h, strings.clone(nh, allocator))
					}
				}
			}
			fm.harnesses = valid_h[:]
		case "projects":
			fm.projects, i = parse_list_field(v, fm_lines, i, allocator)
		case "async":
			if bv, ok := subagent_fm_parse_bool(v); ok {
				fm.async = bv
				fm.has_async = true
			}
			i += 1
		case "timeoutms", "timeout_ms":
			sv := subagent_fm_unquote(v, context.temp_allocator)
			if n, ok := strconv.parse_int(sv); ok && n >= 0 {
				fm.timeout_ms = n
			}
			i += 1
		case:
			// Preserve unknown frontmatter entry verbatim (single-line or multi-line block/list).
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
			if last == i + 1 {
				append(&extra, strings.clone(l, allocator))
			} else {
				append(&extra, strings.join(fm_lines[i:last], "\n", allocator))
			}
			i = j
		}
	}
	if len(extra) > 0 {
		fm.extra_lines = extra[:]
	}

	body_start := pos + len(lines[end_idx])
	if body_start < len(rest) && rest[body_start] == '\n' do body_start += 1
	b_raw := body_start <= len(rest) ? strings.trim_space(rest[body_start:]) : ""
	return fm, strings.clone(b_raw, allocator), true
}

@(private = "file")
subagent_fm_has_any :: proc(fm: Subagent_Frontmatter) -> bool {
	return fm.name != "" ||
		fm.description != "" ||
		fm.mode != "" ||
		fm.model != "" ||
		fm.thinking != "" ||
		len(fm.fallback_models) > 0 ||
		fm.has_cross_provider ||
		len(fm.tools) > 0 ||
		len(fm.exclude_tools) > 0 ||
		len(fm.skills) > 0 ||
		fm.has_skills ||
		len(fm.mcp_servers) > 0 ||
		fm.has_mcp_servers ||
		len(fm.harnesses) > 0 ||
		len(fm.projects) > 0 ||
		fm.has_async ||
		fm.timeout_ms > 0 ||
		len(fm.extra_lines) > 0
}

@(private = "file")
subagent_fm_write_list :: proc(b: ^strings.Builder, key: string, items: []string) {
	strings.write_string(b, key)
	strings.write_string(b, ": [")
	for item, idx in items {
		if idx > 0 do strings.write_string(b, ", ")
		subagent_fm_write_scalar(b, item)
	}
	strings.write_string(b, "]\n")
}

// Serializes canonical subagent frontmatter + body back to markdown.
// Omits empty/unset fields cleanly, and omits the `---` block entirely when all
// frontmatter fields are empty/unset so plain `.md` files stay clean.
subagent_serialize_md :: proc(fm: Subagent_Frontmatter, body: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	trimmed_body := strings.trim_space(body)

	if !subagent_fm_has_any(fm) {
		if trimmed_body != "" {
			strings.write_string(&b, trimmed_body)
			strings.write_byte(&b, '\n')
		}
		return strings.to_string(b)
	}

	strings.write_string(&b, "---\n")
	if fm.name != "" {
		strings.write_string(&b, "name: ")
		subagent_fm_write_scalar(&b, fm.name)
		strings.write_byte(&b, '\n')
	}
	if fm.description != "" {
		if strings.index_byte(fm.description, '\n') >= 0 {
			strings.write_string(&b, "description: |-2\n")
			for p in strings.split(fm.description, "\n", context.temp_allocator) {
				if p == "" {
					strings.write_byte(&b, '\n')
				} else {
					fmt.sbprintf(&b, "  %s\n", p)
				}
			}
		} else {
			strings.write_string(&b, "description: ")
			subagent_fm_write_scalar(&b, fm.description)
			strings.write_byte(&b, '\n')
		}
	}
	if fm.mode != "" {
		strings.write_string(&b, "mode: ")
		subagent_fm_write_scalar(&b, fm.mode)
		strings.write_byte(&b, '\n')
	}
	if fm.model != "" {
		strings.write_string(&b, "model: ")
		subagent_fm_write_scalar(&b, fm.model)
		strings.write_byte(&b, '\n')
	}
	if fm.thinking != "" {
		strings.write_string(&b, "thinking: ")
		subagent_fm_write_scalar(&b, fm.thinking)
		strings.write_byte(&b, '\n')
	}
	if len(fm.fallback_models) > 0 {
		subagent_fm_write_list(&b, "fallbackModels", fm.fallback_models)
	}
	if fm.has_cross_provider {
		fmt.sbprintf(&b, "crossProvider: %s\n", fm.cross_provider ? "true" : "false")
	}
	if len(fm.tools) > 0 {
		subagent_fm_write_list(&b, "tools", fm.tools)
	}
	if len(fm.exclude_tools) > 0 {
		subagent_fm_write_list(&b, "excludeTools", fm.exclude_tools)
	}
	if len(fm.skills) > 0 || fm.has_skills {
		subagent_fm_write_list(&b, "skills", fm.skills)
	}
	if len(fm.mcp_servers) > 0 || fm.has_mcp_servers {
		subagent_fm_write_list(&b, "mcpServers", fm.mcp_servers)
	}
	if len(fm.harnesses) > 0 {
		subagent_fm_write_list(&b, "harnesses", fm.harnesses)
	}
	if len(fm.projects) > 0 {
		subagent_fm_write_list(&b, "projects", fm.projects)
	}
	if fm.has_async {
		fmt.sbprintf(&b, "async: %s\n", fm.async ? "true" : "false")
	}
	if fm.timeout_ms > 0 {
		fmt.sbprintf(&b, "timeoutMs: %d\n", fm.timeout_ms)
	}
	for ef in fm.extra_lines {
		if strings.trim_space(ef) == "" do continue
		strings.write_string(&b, ef)
		strings.write_byte(&b, '\n')
	}
	strings.write_string(&b, "---\n")

	if trimmed_body != "" {
		strings.write_byte(&b, '\n')
		strings.write_string(&b, trimmed_body)
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// ---- portable capability -> harness tool mapping ----

@(private = "file")
subagent_append_unique :: proc(out: ^[dynamic]string, val: string, allocator: runtime.Allocator) {
	if val == "" do return
	for existing in out^ {
		if existing == val do return
	}
	append(out, strings.clone(val, allocator))
}

// Verified agy 1.5.25 built-in tool names; unknown/foreign tools are dropped to avoid agy hangs.
@(private = "package")
subagent_agy_tool_allowed :: proc(t: string) -> bool {
	switch t {
	case "read_file",
		"edit_file",
		"write_file",
		"run_command",
		"search_web",
		"send_message",
		"list_resources",
		"read_resource",
		"update_steps",
		"ask_question",
		"manage_task",
		"schedule":
		return true
	}
	return false
}

@(private = "file")
subagent_expand_tool_token :: proc(out: ^[dynamic]string, token, harness: string, allocator: runtime.Allocator) {
	t := strings.trim_space(token)
	if t == "" do return
	switch harness {
	case "pi":
		switch t {
		case "read":
			subagent_append_unique(out, "read", allocator)
			subagent_append_unique(out, "ls", allocator)
		case "search":
			subagent_append_unique(out, "grep", allocator)
			subagent_append_unique(out, "find", allocator)
		case "edit":
			subagent_append_unique(out, "edit", allocator)
			subagent_append_unique(out, "write", allocator)
		case "execute":
			subagent_append_unique(out, "bash", allocator)
		case "web":
			subagent_append_unique(out, "web_search", allocator)
			subagent_append_unique(out, "source_check", allocator)
			subagent_append_unique(out, "fetch_content", allocator)
			subagent_append_unique(out, "get_search_content", allocator)
		case:
			subagent_append_unique(out, t, allocator)
		}
	case "claude":
		switch t {
		case "read":
			subagent_append_unique(out, "Read", allocator)
		case "search":
			subagent_append_unique(out, "Grep", allocator)
			subagent_append_unique(out, "Glob", allocator)
		case "edit":
			subagent_append_unique(out, "Edit", allocator)
			subagent_append_unique(out, "Write", allocator)
			subagent_append_unique(out, "NotebookEdit", allocator)
		case "execute":
			subagent_append_unique(out, "Bash", allocator)
		case "web":
			subagent_append_unique(out, "WebSearch", allocator)
			subagent_append_unique(out, "WebFetch", allocator)
		case:
			subagent_append_unique(out, t, allocator)
		}
	case "agy":
		switch t {
		case "read":
			subagent_append_unique(out, "read_file", allocator)
		case "search":
			subagent_append_unique(out, "read_file", allocator)
		case "edit":
			subagent_append_unique(out, "edit_file", allocator)
			subagent_append_unique(out, "write_file", allocator)
		case "execute":
			subagent_append_unique(out, "run_command", allocator)
		case "web":
			subagent_append_unique(out, "search_web", allocator)
		case:
			if subagent_agy_tool_allowed(t) {
				subagent_append_unique(out, t, allocator)
			}
		}
	case "copilot":
		switch t {
		case "read":
			subagent_append_unique(out, "read", allocator)
			subagent_append_unique(out, "ls", allocator)
		case "search":
			subagent_append_unique(out, "grep", allocator)
			subagent_append_unique(out, "glob", allocator)
		case "edit":
			subagent_append_unique(out, "edit", allocator)
			subagent_append_unique(out, "write", allocator)
		case "execute":
			subagent_append_unique(out, "bash", allocator)
		case "web":
			subagent_append_unique(out, "web_search", allocator)
			subagent_append_unique(out, "web_fetch", allocator)
		case:
			subagent_append_unique(out, t, allocator)
		}
	case "codex":
		switch t {
		case "read":
			subagent_append_unique(out, "read", allocator)
		case "search":
			subagent_append_unique(out, "search", allocator)
		case "edit":
			subagent_append_unique(out, "edit", allocator)
			subagent_append_unique(out, "write", allocator)
		case "execute":
			subagent_append_unique(out, "shell", allocator)
		case "web":
			subagent_append_unique(out, "web_search", allocator)
		case:
			subagent_append_unique(out, t, allocator)
		}
	case:
		subagent_append_unique(out, t, allocator)
	}
}

// Maps portable capability tokens (`read`, `search`, `edit`, `execute`, `web`) and explicit
// tool names in `fm.tools` / `fm.exclude_tools` onto target harness tool names.
// When `fm.tools` is empty and `fm.mode == "read-only"`, returns the harness's default
// read-only toolset; when `fm.mode == "writer"` (or unset) and `fm.tools` is empty,
// `tools` is nil (unrestricted/default writer tools) while `disallowed` still reflects `excludeTools`.
subagent_map_tools_for_harness :: proc(
	fm: Subagent_Frontmatter,
	harness: string,
	allocator := context.temp_allocator,
) -> (tools: []string, disallowed: []string) {
	h := strings.to_lower(strings.trim_space(harness), context.temp_allocator)
	dis_list := make([dynamic]string, 0, len(fm.exclude_tools), allocator)
	for ex in fm.exclude_tools {
		subagent_expand_tool_token(&dis_list, ex, h, allocator)
	}

	raw_tools := make([dynamic]string, 0, len(fm.tools) + 4, context.temp_allocator)
	if len(fm.tools) > 0 {
		for tok in fm.tools {
			subagent_expand_tool_token(&raw_tools, tok, h, context.temp_allocator)
		}
	} else if fm.mode == "read-only" {
		for tok in ([3]string{"read", "search", "execute"}) {
			subagent_expand_tool_token(&raw_tools, tok, h, context.temp_allocator)
		}
	}

	if len(raw_tools) > 0 {
		filtered := make([dynamic]string, 0, len(raw_tools), allocator)
		for t in raw_tools {
			if slice.contains(dis_list[:], t) do continue
			subagent_append_unique(&filtered, t, allocator)
		}
		tools = filtered[:]
	}
	// Never let a read-only agent collapse to an unrestricted toolset when all allowed tools are
	// excluded: explicitly disallow the target harness's write/edit tools instead.
	if fm.mode == "read-only" && len(tools) == 0 {
		subagent_expand_tool_token(&dis_list, "edit", h, allocator)
	}
	if len(dis_list) > 0 {
		disallowed = dis_list[:]
	}
	return tools, disallowed
}

// ---- skill slug -> directory resolution ----

@(private = "file")
subagent_skill_dir_has_file :: proc(dir: string) -> bool {
	if dir == "" || memory_is_symlink_path(dir) do return false
	if !os.is_dir(dir) do return false
	md := fmt.tprintf("%s/SKILL.md", dir)
	if memory_is_symlink_path(md) do return false
	return os.is_file(md)
}

// Resolves Deckhand skill slugs against:
//   1. <project_cwd>/.deckhand/skills/<slug> (if project_cwd is set)
//   2. <notes_root>/skills/<slug>
//   3. <data_dir>/harness-skills/pi/<slug>
//   4. <pi_integration_dir>/skills/<slug> (bundled skills)
subagent_resolve_skill_dirs :: proc(
	skills: []string,
	project_cwd: string,
	allocator := context.temp_allocator,
) -> []string {
	if len(skills) == 0 do return nil
	out := make([dynamic]string, 0, len(skills), allocator)
	seen := make(map[string]bool, len(skills), context.temp_allocator)

	proj_clean := strings.trim_right(strings.trim_space(project_cwd), "/")
	notes_skills := strings.trim_right(skills_store_dir(context.temp_allocator), "/")
	exp_root := strings.trim_right(skills_harness_export_root(context.temp_allocator), "/")
	bundled_root := strings.trim_right(pi_integration_dir(), "/")

	for raw_slug in skills {
		slug := strings.trim_space(raw_slug)
		if !subagent_slug_valid(slug) do continue

		candidates := [4]string {
			proj_clean != "" ? fmt.tprintf("%s/.deckhand/skills/%s", proj_clean, slug) : "",
			notes_skills != "" ? fmt.tprintf("%s/%s", notes_skills, slug) : "",
			exp_root != "" ? fmt.tprintf("%s/pi/%s", exp_root, slug) : "",
			bundled_root != "" ? fmt.tprintf("%s/skills/%s", bundled_root, slug) : "",
		}
		for cand in candidates {
			if cand == "" do continue
			if subagent_skill_dir_has_file(cand) {
				if !seen[cand] {
					seen[strings.clone(cand, context.temp_allocator)] = true
					append(&out, strings.clone(cand, allocator))
				}
				break
			}
		}
	}
	return out[:]
}

// ---- frontmatter lint & Codex TOML conversion helpers ----

Subagent_Fm_Lint_Issue :: struct {
	code:      string, // "malformed_frontmatter" | "invalid_mode" | "invalid_thinking" | "invalid_harness" | "unknown_model"
	severity:  string, // "error" (not exported to the staged harnesses: subagent_export_raw_ok) | "warning"
	message:   string,
	pi_effect: string, // an error's: what pi, which reads the file itself (integrations/pi/lib/agents.ts parseAgentMarkdown), does with it
}

// What an error in a profile file means (Settings' detail, the save toast, GUIDE): the staged
// exports skip the file (subagent_export_raw_ok); pi reads it itself, tolerantly.
subagent_lint_gate_text :: proc(iss: Subagent_Fm_Lint_Issue) -> string {
	return fmt.tprintf("Not exported to Claude, Codex, Copilot or agy until it's fixed (a built-in role uses its default there); pi reads the file itself and %s", iss.pi_effect)
}

// Inspects raw subagent markdown for malformed YAML frontmatter fences or invalid enum values
// (mode, thinking, harnesses) that subagent_parse_md tolerantly ignores: errors. Everything the
// parser reads as front matter (lists inline or in blocks, indented or not; block scalars) lints
// clean. A model pi's list doesn't have (subagent_model_warning): a warning, never an error.
subagent_lint_raw_frontmatter :: proc(raw: string, allocator := context.temp_allocator) -> []Subagent_Fm_Lint_Issue {
	out := make([dynamic]Subagent_Fm_Lint_Issue, 0, 4, allocator)
	s, _ := strings.remove_all(raw, "\x00", context.temp_allocator)
	if strings.has_prefix(s, "\xef\xbb\xbf") do s = s[3:]
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)

	nl0 := strings.index_byte(s, '\n')
	if nl0 < 0 do return nil
	first := s[:nl0]
	if !subagent_fm_is_fence(first) do return nil

	rest := s[nl0 + 1:]
	nl1 := strings.index_byte(rest, '\n')
	line1 := nl1 >= 0 ? rest[:nl1] : rest
	if subagent_fm_is_fence(line1) do return nil
	if subagent_fm_is_horiz_ws(line1) do return nil // horizontal rule

	lines := strings.split(rest, "\n", context.temp_allocator)
	end_idx := -1
	has_key := false
	for l, idx in lines {
		if subagent_fm_is_fence(l) {
			end_idx = idx
			break
		}
		if subagent_fm_is_key_line(l) {
			has_key = true
		}
	}
	if end_idx < 0 {
		append(&out, Subagent_Fm_Lint_Issue{
			code     = "malformed_frontmatter",
			severity = "error",
			message  = "YAML frontmatter starts with '---' but has no closing '---' fence",
			pi_effect = "reads the whole file as the prompt",
		})
		return out[:]
	}
	if !has_key {
		append(&out, Subagent_Fm_Lint_Issue{
			code     = "malformed_frontmatter",
			severity = "error",
			message  = "YAML frontmatter block contains no valid 'key: value' entries",
			pi_effect = "reads the whole file as the prompt",
		})
		return out[:]
	}

	fm_lines := lines[:end_idx]
	i := 0
	for i < len(fm_lines) {
		l := fm_lines[i]
		lt := strings.trim_space(l)
		if lt == "" || strings.has_prefix(lt, "#") || l[0] == ' ' || l[0] == '\t' {
			i += 1
			continue
		}
		colon := strings.index_byte(lt, ':')
		if colon <= 0 {
			append(&out, Subagent_Fm_Lint_Issue{
				code     = "malformed_frontmatter",
				severity = "error",
				message  = fmt.aprintf("malformed YAML frontmatter line: %q", lt, allocator = allocator),
				pi_effect = "skips that line",
			})
			i += 1
			continue
		}
		k := strings.to_lower(strings.trim_space(lt[:colon]), context.temp_allocator)
		v := strings.trim_space(lt[colon + 1:])
		switch k {
		case "mode":
			val := subagent_fm_unquote(v, context.temp_allocator)
			if _, ok := subagent_mode_normalize(val); !ok {
				append(&out, Subagent_Fm_Lint_Issue{
					code     = "invalid_mode",
					severity = "error",
					message  = fmt.aprintf("invalid mode %q (expected writer or read-only)", val, allocator = allocator),
					pi_effect = "ignores it (the default mode: the built-in role's, else writer)",
				})
			}
			i += 1
		case "thinking":
			val := subagent_fm_unquote(v, context.temp_allocator)
			if _, ok := subagent_thinking_valid(val); !ok {
				append(&out, Subagent_Fm_Lint_Issue{
					code     = "invalid_thinking",
					severity = "error",
					message  = fmt.aprintf("invalid thinking %q (expected off, minimal, low, medium, high, xhigh, or max)", val, allocator = allocator),
					pi_effect = "ignores it (the default thinking)",
				})
			}
			i += 1
		case "harnesses":
			vc := subagent_fm_strip_inline_comment(v)
			raw_h: []string
			if vc == "" {
				raw_h, i = subagent_fm_parse_block_list(fm_lines, i + 1, context.temp_allocator)
			} else {
				raw_h = subagent_fm_parse_inline_list(vc, context.temp_allocator)
				i += 1
			}
			for h in raw_h {
				if _, ok := subagent_harness_valid(h); !ok {
					append(&out, Subagent_Fm_Lint_Issue{
						code     = "invalid_harness",
						severity = "error",
						message  = fmt.aprintf("invalid harness %q (expected pi, claude, agy, copilot, or codex)", h, allocator = allocator),
						pi_effect = "ignores that name",
					})
				}
			}
			continue
		case:
			i += 1
		}
		// a key with no value: a block list may follow, its items at column 0 as well (`tools:` then
		// `- read`), as subagent_parse_md reads them
		if subagent_fm_strip_inline_comment(v) == "" {
			_, i = subagent_fm_parse_block_list(fm_lines, i, context.temp_allocator)
		}
	}
	if fm, _, has_fm := subagent_parse_md(raw, context.temp_allocator); has_fm {
		if w := subagent_model_warning(fm, allocator); w != "" {
			append(&out, Subagent_Fm_Lint_Issue{code = "unknown_model", severity = "warning", message = w})
		}
	}
	return out[:]
}

// A warning (never an error: nothing is refused for it) when pi's model list has come in and
// neither the profile's model nor any of its fallbackModels is in it, matched as pi matches
// (pi_model_listed), and none is a name a harness it targets takes itself: Claude's sonnet, opus
// and haiku, agy's tiers (default, flash, pro, flash_lite), a codex/… id. "": none.
subagent_model_warning :: proc(fm: Subagent_Frontmatter, allocator := context.temp_allocator) -> string {
	cands := make([dynamic]string, 0, 1 + len(fm.fallback_models), context.temp_allocator)
	if t := strings.trim_space(fm.model); t != "" && !strings.equal_fold(t, "inherit") do append(&cands, t)
	for c in fm.fallback_models do if t := strings.trim_space(c); t != "" && !strings.equal_fold(t, "inherit") do append(&cands, t)
	if len(cands) == 0 do return ""
	targets :: proc(fm: Subagent_Frontmatter, h: string) -> bool {
		return len(fm.harnesses) == 0 || slice.contains(fm.harnesses, h)
	}
	for c in cands {
		listed, loaded := pi_model_listed(c)
		if !loaded || listed do return ""
		low := strings.to_lower(c, context.temp_allocator)
		switch {
		case targets(fm, "claude") && (low == "sonnet" || low == "opus" || low == "haiku"),
		     targets(fm, "agy") && (low == "default" || low == "flash" || low == "pro" || low == "flash_lite" || low == "flash-lite"),
		     targets(fm, "codex") && strings.has_prefix(low, "codex/"):
			return ""
		}
	}
	return fmt.aprintf("unknown model %q: pi's model list doesn't have it%s", cands[0], len(cands) > 1 ? " (nor its fallbackModels)" : "", allocator = allocator)
}

@(private = "file")
subagent_toml_parse_hex_rune :: proc(hex_s: string) -> (r: rune, ok: bool) {
	if len(hex_s) != 4 && len(hex_s) != 8 do return 0, false
	cp: u32 = 0
	for i in 0 ..< len(hex_s) {
		c := hex_s[i]
		d: u32
		if c >= '0' && c <= '9' {
			d = u32(c - '0')
		} else if c >= 'a' && c <= 'f' {
			d = u32(c - 'a' + 10)
		} else if c >= 'A' && c <= 'F' {
			d = u32(c - 'A' + 10)
		} else {
			return 0, false
		}
		cp = (cp << 4) | d
	}
	if cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF) {
		return 0, false
	}
	return rune(cp), true
}

@(private = "file")
subagent_toml_unescape_basic :: proc(s: string, allocator := context.temp_allocator) -> (out: string, ok: bool) {
	b := strings.builder_make(allocator)
	i := 0
	for i < len(s) {
		if s[i] == '\\' {
			if i + 1 >= len(s) do return "", false
			nx := s[i + 1]
			switch nx {
			case '"':  strings.write_byte(&b, '"'); i += 2
			case '\\': strings.write_byte(&b, '\\'); i += 2
			case 'b':  strings.write_byte(&b, 0x08); i += 2
			case 'f':  strings.write_byte(&b, 0x0c); i += 2
			case 'n':  strings.write_byte(&b, '\n'); i += 2
			case 'r':  strings.write_byte(&b, '\r'); i += 2
			case 't':  strings.write_byte(&b, '\t'); i += 2
			case 'u':
				if i + 6 > len(s) do return "", false
				r, rok := subagent_toml_parse_hex_rune(s[i + 2:i + 6])
				if !rok do return "", false
				strings.write_rune(&b, r)
				i += 6
			case 'U':
				if i + 10 > len(s) do return "", false
				r, rok := subagent_toml_parse_hex_rune(s[i + 2:i + 10])
				if !rok do return "", false
				strings.write_rune(&b, r)
				i += 10
			case ' ', '\t', '\n':
				// TOML line-ending backslash (optional horizontal whitespace before newline)
				// trims the newline and all subsequent whitespace/newlines.
				j := i + 1
				for j < len(s) && (s[j] == ' ' || s[j] == '\t') do j += 1
				if j >= len(s) || s[j] != '\n' do return "", false
				j += 1
				for j < len(s) && (s[j] == ' ' || s[j] == '\t' || s[j] == '\n' || s[j] == '\r') {
					j += 1
				}
				i = j
			case:
				return "", false
			}
		} else {
			strings.write_byte(&b, s[i])
			i += 1
		}
	}
	return strings.to_string(b), true
}

// Parses a Codex `.toml` subagent file (`name`, `description`, `developer_instructions`,
// `model`, `model_reasoning_effort`, `sandbox_mode`) into canonical Subagent_Frontmatter + body.
@(private = "package")
subagent_parse_codex_toml :: proc(raw: string, allocator := context.temp_allocator) -> (fm: Subagent_Frontmatter, body: string, ok: bool) {
	s, _ := strings.remove_all(raw, "\x00", context.temp_allocator)
	if strings.has_prefix(s, "\xef\xbb\xbf") do s = s[3:]
	s, _ = strings.replace_all(s, "\r\n", "\n", context.temp_allocator)
	s, _ = strings.replace_all(s, "\r", "\n", context.temp_allocator)

	in_root := true
	parsed_any := false
	i := 0
	n := len(s)
	for i < n {
		for i < n && (s[i] == ' ' || s[i] == '\t' || s[i] == '\n') {
			i += 1
		}
		if i >= n do break
		if s[i] == '#' {
			for i < n && s[i] != '\n' do i += 1
			continue
		}
		if s[i] == '[' {
			in_root = false
			for i < n && s[i] != '\n' do i += 1
			continue
		}
		if !in_root {
			for i < n && s[i] != '\n' do i += 1
			continue
		}
		k_start := i
		for i < n && s[i] != '=' && s[i] != '\n' {
			i += 1
		}
		if i >= n || s[i] != '=' {
			for i < n && s[i] != '\n' do i += 1
			continue
		}
		key := strings.to_lower(strings.trim_space(s[k_start:i]), context.temp_allocator)
		i += 1
		for i < n && (s[i] == ' ' || s[i] == '\t') do i += 1
		if i >= n do break

		val := ""
		if i + 3 <= n && s[i:i + 3] == `"""` {
			i += 3
			if i < n && s[i] == '\n' do i += 1
			v_start := i
			closed := false
			for i < n {
				if s[i] == '\\' && i + 1 < n {
					i += 2
					continue
				}
				if s[i] == '"' {
					q := 0
					for i + q < n && s[i + q] == '"' do q += 1
					if q < 3 {
						i += q
						continue
					}
					if q > 5 {
						return {}, "", false
					}
					// TOML allows 0-2 trailing quotes immediately before the closing `"""`.
					content_end := i + (q - 3)
					uval, uok := subagent_toml_unescape_basic(s[v_start:content_end], allocator)
					if !uok do return {}, "", false
					val = uval
					i += q
					closed = true
					break
				}
				i += 1
			}
			if !closed do return {}, "", false
			for i < n && s[i] != '\n' do i += 1
		} else if i + 3 <= n && s[i:i + 3] == `'''` {
			i += 3
			if i < n && s[i] == '\n' do i += 1
			v_start := i
			closed := false
			for i < n {
				if s[i] == '\'' {
					q := 0
					for i + q < n && s[i + q] == '\'' do q += 1
					if q < 3 {
						i += q
						continue
					}
					if q > 5 {
						return {}, "", false
					}
					content_end := i + (q - 3)
					val = strings.clone(s[v_start:content_end], allocator)
					i += q
					closed = true
					break
				}
				i += 1
			}
			if !closed do return {}, "", false
			for i < n && s[i] != '\n' do i += 1
		} else if s[i] == '"' {
			i += 1
			v_start := i
			closed := false
			for i < n && s[i] != '\n' {
				if s[i] == '\\' && i + 1 < n {
					i += 2
					continue
				}
				if s[i] == '"' {
					uval, uok := subagent_toml_unescape_basic(s[v_start:i], allocator)
					if !uok do return {}, "", false
					val = uval
					i += 1
					closed = true
					break
				}
				i += 1
			}
			if !closed do return {}, "", false
			for i < n && s[i] != '\n' do i += 1
		} else if s[i] == '\'' {
			i += 1
			v_start := i
			closed := false
			for i < n && s[i] != '\n' {
				if s[i] == '\'' {
					val = strings.clone(s[v_start:i], allocator)
					i += 1
					closed = true
					break
				}
				i += 1
			}
			if !closed do return {}, "", false
			for i < n && s[i] != '\n' do i += 1
		} else {
			v_start := i
			for i < n && s[i] != '\n' do i += 1
			val = strings.clone(subagent_fm_strip_inline_comment(s[v_start:i]), allocator)
		}

		switch key {
		case "name":
			fm.name = val
			parsed_any = true
		case "description":
			fm.description = val
			parsed_any = true
		case "developer_instructions":
			body = strings.clone(strings.trim_space(val), allocator)
			parsed_any = true
		case "model":
			fm.model = val
			parsed_any = true
		case "model_reasoning_effort":
			if norm, tok := subagent_thinking_valid(val); tok && norm != "" {
				fm.thinking = strings.clone(norm, allocator)
			}
			parsed_any = true
		case "sandbox_mode":
			low := strings.to_lower(strings.trim_space(val), context.temp_allocator)
			if low == "read-only" {
				fm.mode = strings.clone("read-only", allocator)
			} else if low == "workspace-write" || low == "danger-full-access" {
				fm.mode = strings.clone("writer", allocator)
			}
			parsed_any = true
		}
	}
	return fm, body, parsed_any
}
