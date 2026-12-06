package main

// Scrollback search (⌘F, ⌘G, ⇧⌘G) and OSC 133 prompt jumping (⇧⌘↑, ⇧⌘↓)
// for terminal and agent tabs (pi, Claude Code, Codex, shell, Atlas).
//
// Search reads the window's Ghostty terminal copy (Term_View.gt) via
// libghostty-vt's plain-text formatter plus row wrap flags, caches the
// extracted logical lines by terminal content generation so typing and
// stepping never re-read Ghostty, and resolves exact cell columns (including
// wide characters, multi-codepoint graphemes, and soft-wrapped lines) only
// for rows that match. Matches draw under the terminal's glyphs in term_draw,
// and the find bar floats at the top-right of the terminal pane so opening or
// closing search never triggers a PTY resize or reflow.

import "core:c"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:text/regex"
import regex_vm "core:text/regex/virtual_machine"
import "core:time"
import "core:unicode"
import "core:unicode/utf8"
import "core"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"

TERM_FIND_MAX :: 10_000
TERM_FIND_MAX_ROWS :: 50_000 // cap very deep scrollbacks to the most recent rows
TERM_FIND_THROTTLE :: 250 * time.Millisecond // rate-limit automatic live-output rebuilds while streaming
TERM_FIND_Z :: i16(6) // above terminals, below tab drag (7), menus (8), palette (10), tooltips (30)

Term_Match :: struct {
	start_row: u32, // screen row (0 = top of scrollback)
	start_col: u16, // inclusive cell column
	end_row:   u32, // screen row (inclusive)
	end_col:   u16, // exclusive cell column (1..=cols)
}

Term_Row_Span :: struct {
	row:        u32, // screen row index in gt
	byte_start: int, // start offset in Term_Search.text
	byte_end:   int, // end offset in Term_Search.text (excludes trailing '\n' on non-wrapped rows)
	wraps:      bool,
}

Term_Search :: struct {
	open:                bool,
	query:               Text_Field,
	case_sensitive:      bool,
	regex:               bool,
	matches:             [dynamic]Term_Match,
	current:             int, // index into matches (-1 = none)
	capped:              bool,
	error:               string, // bad regex (owned)
	restore_agent_input: bool, // opened from Atlas Chat terminal: return focus to "agent_input"

	// Cached scrollback text (rebuilt only when terminal content changes)
	text:                string, // owned
	row_spans:           [dynamic]Term_Row_Span,
	content_gen:         u64,
	content_rows:        u64,
	content_cols:        u16,
	content_vrows:       u16,
	content_screen:      gh.Terminal_Screen,
	content_valid:       bool,
	extract_count:       int, // extraction passes run (tests)
	last_extract:        time.Tick, // last scrollback extraction (throttles live streaming rebuilds)
	pending_sync:        bool, // live output changed while throttled; term_search_pending_tick wakes redraw

	// Match cache key (query + flags + content snapshot)
	query_key:           string, // owned
	match_gen:           u64,
	match_valid:         bool,
}

term_search_free :: proc(s: ^Term_Search) {
	delete(s.query.buf)
	delete(s.matches)
	delete(s.error)
	delete(s.text)
	delete(s.row_spans)
	delete(s.query_key)
	s^ = {}
}

// Marks cached search content and matches stale (e.g. after terminal replacement or direct VT writes in tests).
term_search_invalidate :: proc(t: ^Term_View) {
	if t == nil do return
	t.search_gen += 1
	t.search.content_valid = false
	t.search.match_valid = false
}

// ---- extraction & cell coordinate mapping ----

@(private = "file")
term_row_wraps :: proc(gt: gh.Terminal, screen_row: u32) -> bool {
	ref := gh.Grid_Ref{size = size_of(gh.Grid_Ref)}
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, screen_row}
	if gh.terminal_grid_ref(gt, pt, &ref) != .Success do return false
	row: gh.Grid_Row
	if gh.grid_ref_row(&ref, &row) != .Success do return false
	wrap: bool
	gh.row_get(row, .Wrap, &wrap)
	return wrap
}

@(private = "file")
Cell_Byte :: struct {
	byte_lo: int,
	byte_hi: int,
	col:     u16,
	span:    u16, // 1 for narrow, 2 for wide
}

@(private = "file")
Row_Cell_Cache :: struct {
	valid: bool,
	row:   u32,
	cells: []Cell_Byte,
}

// Maps each non-spacer cell on screen_row to its UTF-8 byte range in the row's plain text.
@(private = "file")
term_row_cell_map :: proc(gt: gh.Terminal, screen_row: u32, cols: u16, cache: ^[2]Row_Cell_Cache) -> []Cell_Byte {
	for c in cache {
		if c.valid && c.row == screen_row do return c.cells
	}
	out := make([dynamic]Cell_Byte, 0, int(cols), context.temp_allocator)
	ref := gh.Grid_Ref{size = size_of(gh.Grid_Ref)}
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, screen_row}
	has_grapheme := false
	if gh.terminal_grid_ref(gt, pt, &ref) == .Success {
		row: gh.Grid_Row
		if gh.grid_ref_row(&ref, &row) == .Success {
			gh.row_get(row, .Grapheme, &has_grapheme)
		}
	}
	bpos := 0
	gbuf: [16]u32
	for x in 0 ..< int(cols) {
		pt.value.coordinate = {u16(x), screen_row}
		if gh.terminal_grid_ref(gt, pt, &ref) != .Success do break
		cell: gh.Cell
		if gh.grid_ref_cell(&ref, &cell) != .Success do continue
		wide: gh.Cell_Wide
		gh.cell_get(cell, .Wide, &wide)
		if wide == .Spacer_Tail || wide == .Spacer_Head do continue
		span: u16 = wide == .Wide ? 2 : 1
		blen := 1
		if has_grapheme {
			gn: c.size_t
			res := gh.grid_ref_graphemes(&ref, &gbuf[0], len(gbuf), &gn)
			if res == .Success && gn > 0 {
				blen = 0
				for i in 0 ..< int(gn) do blen += utf8.rune_size(rune(gbuf[i]))
			} else if res == .Out_Of_Space {
				blen = 3 // U+FFFD
			}
		} else {
			cp: u32
			gh.cell_get(cell, .Codepoint, &cp)
			if cp != 0 do blen = utf8.rune_size(rune(cp))
		}
		append(&out, Cell_Byte{byte_lo = bpos, byte_hi = bpos + blen, col = u16(x), span = span})
		bpos += blen
	}
	res := out[:]
	cache[1] = cache[0]
	cache[0] = {valid = true, row = screen_row, cells = res}
	return res
}

@(private = "file")
col_for_byte_start :: proc(cells: []Cell_Byte, byte_off: int, cols: u16) -> u16 {
	if len(cells) == 0 do return 0
	for cb in cells {
		if cb.byte_hi > byte_off do return cb.col
	}
	last := cells[len(cells) - 1]
	return min(last.col, cols > 0 ? cols - 1 : 0)
}

@(private = "file")
col_for_byte_end :: proc(cells: []Cell_Byte, byte_off: int, cols: u16) -> u16 {
	if len(cells) == 0 do return min(u16(1), cols)
	end_col: u16 = 0
	for cb in cells {
		if cb.byte_lo < byte_off do end_col = cb.col + cb.span
		else do break
	}
	if end_col == 0 do end_col = cells[0].col + cells[0].span
	return min(end_col, cols)
}

// True when t.gt's content/dimensions/screen differ from the cached extraction.
@(private = "file")
term_search_content_dirty :: proc(t: ^Term_View) -> bool {
	if t == nil || t.gt == nil do return false
	s := &t.search
	if !s.content_valid || s.content_gen != t.search_gen do return true
	cols, vrows: u16
	total_rows: c.size_t
	screen: gh.Terminal_Screen
	gh.terminal_get(t.gt, .Cols, &cols)
	gh.terminal_get(t.gt, .Rows, &vrows)
	gh.terminal_get(t.gt, .Total_Rows, &total_rows)
	gh.terminal_get(t.gt, .Active_Screen, &screen)
	return s.content_rows != u64(total_rows) || s.content_cols != cols || s.content_vrows != vrows || s.content_screen != screen
}

// Rebuilds s.text and s.row_spans from t.gt when terminal content has changed.
@(private = "file")
term_search_extract :: proc(t: ^Term_View) -> bool {
	s := &t.search
	if t.gt == nil {
		delete(s.text)
		s.text = ""
		clear(&s.row_spans)
		s.content_valid = false
		s.pending_sync = false
		return false
	}
	cols, vrows: u16
	total_rows: c.size_t
	screen: gh.Terminal_Screen
	gh.terminal_get(t.gt, .Cols, &cols)
	gh.terminal_get(t.gt, .Rows, &vrows)
	gh.terminal_get(t.gt, .Total_Rows, &total_rows)
	gh.terminal_get(t.gt, .Active_Screen, &screen)

	if s.content_valid &&
	   s.content_gen == t.search_gen &&
	   s.content_rows == u64(total_rows) &&
	   s.content_cols == cols &&
	   s.content_vrows == vrows &&
	   s.content_screen == screen {
		s.pending_sync = false
		return false
	}

	delete(s.text)
	s.text = ""
	clear(&s.row_spans)
	s.content_gen = t.search_gen
	s.content_rows = u64(total_rows)
	s.content_cols = cols
	s.content_vrows = vrows
	s.content_screen = screen
	s.content_valid = true
	s.extract_count += 1
	s.last_extract = time.tick_now()
	s.pending_sync = false

	if cols == 0 || total_rows == 0 do return true

	opts := gh.Formatter_Terminal_Options {
		size   = size_of(gh.Formatter_Terminal_Options),
		emit   = .Plain,
		unwrap = false,
		trim   = false,
	}
	fm: gh.Formatter
	if gh.formatter_terminal_new(nil, &fm, t.gt, opts) != .Success do return true
	defer gh.formatter_free(fm)

	ptr: [^]u8
	n: c.size_t
	if gh.formatter_format_alloc(fm, nil, &ptr, &n) != .Success do return true
	defer if ptr != nil do gh.free(nil, ptr, n)
	if n == 0 || ptr == nil do return true

	raw := string(ptr[:n])
	lines := strings.split(raw, "\n", context.temp_allocator)
	num_lines := min(len(lines), int(total_rows))
	first_row := num_lines > TERM_FIND_MAX_ROWS ? num_lines - TERM_FIND_MAX_ROWS : 0

	sb := strings.builder_make(0, int(n), context.temp_allocator)
	for y in first_row ..< num_lines {
		line := lines[y]
		wraps := len(line) > 0 && term_row_wraps(t.gt, u32(y))
		if !wraps do line = strings.trim_right(line, " ")
		b0 := strings.builder_len(sb)
		strings.write_string(&sb, line)
		b1 := strings.builder_len(sb)
		append(&s.row_spans, Term_Row_Span{row = u32(y), byte_start = b0, byte_end = b1, wraps = wraps})
		if !wraps && y + 1 < num_lines do strings.write_byte(&sb, '\n')
	}
	s.text = strings.clone(strings.to_string(sb))
	return true
}

// ---- byte-range search (plain + regex) ----

@(private = "file")
is_ascii_string :: proc(s: string) -> bool {
	for i in 0 ..< len(s) {
		if s[i] >= 0x80 do return false
	}
	return true
}

// Runs a compiled regex VM across str without slicing str, preserving string_pointer,
// last_rune, and current_rune so ^, \A, \b, and \B never spuriously re-match after earlier hits.
@(private = "file")
regex_find_in_str :: proc(vm: ^regex_vm.Machine, threads: int, str: string, base_off: int, out: ^[dynamic][2]int, limit: int) {
	vm.memory = str
	at := 0
	for at <= len(str) && len(out) < limit {
		vm.string_pointer = at
		vm.top_thread = 0
		vm.current_rune_size = 0
		if at > 0 {
			prev_r, _ := utf8.decode_last_rune(str[:at])
			vm.last_rune = prev_r
			vm.current_rune = prev_r
		} else {
			vm.last_rune = 0
			vm.current_rune = 0
		}
		for i in 0 ..< threads {
			vm.threads[i] = {}
			vm.next_threads[i] = {}
		}
		saved: ^[20]int
		ok: bool
		{
			context.allocator = context.temp_allocator
			saved, ok = regex_vm.run(vm, true)
		}
		if !ok || saved == nil do break
		lo, hi := saved[0], saved[1]
		if lo < 0 || hi < 0 do break
		if hi > lo {
			append(out, [2]int{base_off + lo, base_off + hi})
			at = hi
		} else {
			// Zero-width match: advance by one UTF-8 rune so we never loop or split a rune.
			if lo >= len(str) do break
			_, sz := utf8.decode_rune(str[lo:])
			at = lo + max(sz, 1)
		}
	}
}

@(private = "file")
plain_find_in_line :: proc(line: string, base_off: int, q: string, needle_lower: string, q_ascii: bool, case_sensitive: bool, out: ^[dynamic][2]int) {
	if case_sensitive {
		at := 0
		for {
			i := strings.index(line[at:], q)
			if i < 0 do break
			append(out, [2]int{base_off + at + i, base_off + at + i + len(q)})
			at += i + max(len(q), 1)
		}
		return
	}
	if needle_lower == "" do return
	// Pure-ASCII fast path: ASCII lowercasing is strictly 1-to-1 on byte offsets.
	if q_ascii && is_ascii_string(line) {
		hay := strings.to_lower(line, context.temp_allocator)
		at := 0
		for {
			i := strings.index(hay[at:], needle_lower)
			if i < 0 do break
			append(out, [2]int{base_off + at + i, base_off + at + i + len(needle_lower)})
			at += i + max(len(needle_lower), 1)
		}
		return
	}
	// Non-ASCII: map every lowercased UTF-8 byte back to its exact original byte offset in line.
	lb := strings.builder_make(0, len(line), context.temp_allocator)
	orig := make([dynamic]int, 0, len(line) + 1, context.temp_allocator)
	for r, idx in line {
		lr := unicode.to_lower(r)
		buf, sz := utf8.encode_rune(lr)
		strings.write_bytes(&lb, buf[:sz])
		for _ in 0 ..< sz do append(&orig, idx)
	}
	append(&orig, len(line))
	lhay := strings.to_string(lb)
	at := 0
	for {
		i := strings.index(lhay[at:], needle_lower)
		if i < 0 do break
		lo_l := at + i
		hi_l := lo_l + len(needle_lower)
		if hi_l < len(orig) && orig[hi_l] > orig[lo_l] {
			append(out, [2]int{base_off + orig[lo_l], base_off + orig[hi_l]})
		}
		at = max(hi_l, lo_l + 1)
	}
}

// Searches logical lines from newest (bottom) to oldest (top) up to max_matches, then reverses
// into chronological order so the match cap always preserves the newest/visible matches.
@(private = "file")
term_find_byte_ranges :: proc(s: ^Term_Search, text, q: string, max_matches := TERM_FIND_MAX) -> [][2]int {
	delete(s.error)
	s.error = ""
	s.capped = false
	if q == "" || text == "" || max_matches <= 0 do return nil

	if s.regex {
		flags := regex.Flags{.Multiline, .Unicode}
		if !s.case_sensitive do flags += {.Case_Insensitive}
		re, err := regex.create(q, flags, context.temp_allocator, context.temp_allocator)
		if err != nil {
			s.error = strings.clone("bad pattern")
			return nil
		}
		vm := regex_vm.create(re.program, "", context.temp_allocator)
		vm.class_data = re.class_data
		threads := max(1, regex_vm.opcode_count(vm.code) - 1)

		// Explicit multi-line patterns (\n / \r) run across the full text keeping the newest max_matches.
		if strings.contains(q, "\\n") || strings.contains(q, "\\r") || strings.contains_any(q, "\r\n") {
			all := make([dynamic][2]int, context.temp_allocator)
			regex_find_in_str(&vm, threads, text, 0, &all, max(int))
			if len(all) > max_matches {
				s.capped = true
				return all[len(all) - max_matches:]
			}
			return all[:]
		}

		rev_out := make([dynamic][2]int, context.temp_allocator)
		line_matches := make([dynamic][2]int, context.temp_allocator)
		end := len(text)
		for end >= 0 {
			start := strings.last_index_byte(text[:end], '\n') + 1
			line := text[start:end]
			if len(line) > 0 {
				clear(&line_matches)
				regex_find_in_str(&vm, threads, line, start, &line_matches, max_matches + 1)
				#reverse for m in line_matches {
					if len(rev_out) >= max_matches {
						s.capped = true
						break
					}
					append(&rev_out, m)
				}
				if s.capped do break
			}
			if start == 0 do break
			end = start - 1
		}
		slice.reverse(rev_out[:])
		return rev_out[:]
	}

	q_ascii := is_ascii_string(q)
	needle_lower := s.case_sensitive ? q : strings.to_lower(q, context.temp_allocator)
	if !s.case_sensitive && needle_lower == "" do return nil

	rev_out := make([dynamic][2]int, context.temp_allocator)
	line_matches := make([dynamic][2]int, context.temp_allocator)
	end := len(text)
	for end >= 0 {
		start := strings.last_index_byte(text[:end], '\n') + 1
		line := text[start:end]
		if len(line) > 0 {
			clear(&line_matches)
			plain_find_in_line(line, start, q, needle_lower, q_ascii, s.case_sensitive, &line_matches)
			#reverse for m in line_matches {
				if len(rev_out) >= max_matches {
					s.capped = true
					break
				}
				append(&rev_out, m)
			}
			if s.capped do break
		}
		if start == 0 do break
		end = start - 1
	}
	slice.reverse(rev_out[:])
	return rev_out[:]
}

@(private = "file")
span_at_byte_start :: proc(spans: []Term_Row_Span, byte_off: int) -> int {
	lo, hi := 0, len(spans)
	for lo < hi {
		mid := (lo + hi) / 2
		if spans[mid].byte_end <= byte_off do lo = mid + 1
		else do hi = mid
	}
	return lo
}

@(private = "file")
span_at_byte_end :: proc(spans: []Term_Row_Span, byte_end: int) -> int {
	lo, hi := 0, len(spans)
	for lo < hi {
		mid := (lo + hi) / 2
		if spans[mid].byte_start < byte_end do lo = mid + 1
		else do hi = mid
	}
	return lo - 1
}

@(private = "file")
term_map_matches :: proc(t: ^Term_View, ranges: [][2]int) {
	s := &t.search
	clear(&s.matches)
	if len(ranges) == 0 || len(s.row_spans) == 0 || t.gt == nil do return
	cols := s.content_cols
	if cols == 0 do return
	cache: [2]Row_Cell_Cache
	spans := s.row_spans[:]

	for rng in ranges {
		m_lo, m_hi := rng[0], rng[1]
		if m_hi <= m_lo do continue
		ia := span_at_byte_start(spans, m_lo)
		ib := span_at_byte_end(spans, m_hi)
		if ia >= len(spans) || ib < 0 || ia > ib do continue
		sa := spans[ia]
		sb := spans[ib]
		local_lo := max(0, m_lo - sa.byte_start)
		local_hi := min(sb.byte_end - sb.byte_start, m_hi - sb.byte_start)
		// If the match ended on a '\n' right after an empty row, skip empty trailing span.
		for local_hi <= 0 && ib > ia {
			ib -= 1
			sb = spans[ib]
			local_hi = sb.byte_end - sb.byte_start
		}
		if local_hi <= 0 do continue

		cells_a := term_row_cell_map(t.gt, sa.row, cols, &cache)
		start_col := col_for_byte_start(cells_a, local_lo, cols)
		cells_b := sb.row == sa.row ? cells_a : term_row_cell_map(t.gt, sb.row, cols, &cache)
		end_col := col_for_byte_end(cells_b, local_hi, cols)
		if sa.row == sb.row && end_col <= start_col {
			end_col = min(start_col + 1, cols)
		}
		append(&s.matches, Term_Match{
			start_row = sa.row,
			start_col = start_col,
			end_row   = sb.row,
			end_col   = end_col,
		})
	}
}

// Recomputes matches if the query, flags, or terminal content changed.
// Empty queries exit immediately without formatting scrollback. Automatic live-output rebuilds
// (force == false) are throttled by TERM_FIND_THROTTLE while output streams; explicit query/option
// edits and navigation (force == true) rebuild immediately.
// When jump is true and matches exist, selects the match nearest the viewport (preferring the
// latest match at or above the bottom of the current viewport) and scrolls to bring it into view.
term_search_update :: proc(t: ^Term_View, jump := false, force := false, max_matches := TERM_FIND_MAX) {
	if t == nil || t.gt == nil do return
	s := &t.search
	q := tf_text(&s.query)
	if q == "" {
		clear(&s.matches)
		delete(s.error)
		s.error = ""
		delete(s.query_key)
		s.query_key = ""
		s.capped = false
		s.current = -1
		s.match_valid = false
		s.pending_sync = false
		return
	}

	key := fmt.tprintf("%v|%v|%d|%s", s.case_sensitive, s.regex, max_matches, q)
	query_changed := !s.match_valid || key != s.query_key
	content_dirty := term_search_content_dirty(t)
	if !content_dirty && !query_changed {
		s.pending_sync = false
		return
	}

	content_changed := false
	if content_dirty {
		if !force && !query_changed && s.content_valid && s.last_extract != {} && time.tick_since(s.last_extract) < TERM_FIND_THROTTLE {
			s.pending_sync = true
			return
		}
		content_changed = term_search_extract(t)
	} else {
		s.pending_sync = false
	}

	if !content_changed && !query_changed do return

	prev_match: Term_Match
	had_prev := s.current >= 0 && s.current < len(s.matches)
	if had_prev do prev_match = s.matches[s.current]

	delete(s.query_key)
	s.query_key = strings.clone(key)
	s.match_gen = t.search_gen
	s.match_valid = true

	clear(&s.matches)
	delete(s.error)
	s.error = ""
	s.capped = false
	s.current = -1

	ranges := term_find_byte_ranges(s, s.text, q, max_matches)
	term_map_matches(t, ranges)
	if len(s.matches) == 0 do return

	if !query_changed && had_prev {
		// Terminal output changed while find bar stayed open: keep the closest match without yanking scroll.
		best := 0
		for m, i in s.matches {
			if m.start_row > prev_match.start_row || (m.start_row == prev_match.start_row && m.start_col >= prev_match.start_col) {
				best = i
				break
			}
			best = i
		}
		s.current = best
		return
	}

	// Pick the latest match at or above the bottom of the current viewport (natural for terminals).
	sb: gh.Scrollbar
	gh.terminal_get(t.gt, .Scrollbar, &sb)
	vis_end := sb.offset + sb.len
	pick := len(s.matches) - 1
	#reverse for m, i in s.matches {
		if u64(m.start_row) < vis_end {
			pick = i
			break
		}
	}
	s.current = pick
	if jump do term_search_scroll_to_match(t, s.matches[s.current])
}

// Scrolls t.gt's viewport so match m is comfortably visible (leaving top margin for the floating bar).
term_search_scroll_to_match :: proc(t: ^Term_View, m: Term_Match) {
	if t == nil || t.gt == nil do return
	sb: gh.Scrollbar
	gh.terminal_get(t.gt, .Scrollbar, &sb)
	if sb.len == 0 do return
	margin := min(u64(3), sb.len / 3)
	top_ok := u64(m.start_row) >= sb.offset + margin
	bot_ok := u64(m.end_row) + margin < sb.offset + sb.len
	// Also treat rows at the very top of scrollback (offset 0) as visible without unnecessary scroll.
	if sb.offset == 0 && u64(m.start_row) < sb.len && bot_ok do return
	if top_ok && bot_ok do return

	half := sb.len / 2
	target := u64(m.start_row) > half ? u64(m.start_row) - half : 0
	sv := gh.Scroll_Viewport{tag = .Row}
	sv.value.row = uint(target)
	gh.terminal_scroll_viewport(t.gt, sv)
	t.changed = true
	app.redraw = true
}

// Moves to the next (dir > 0) or previous (dir < 0) match, wrapping around.
term_search_step :: proc(t: ^Term_View, dir: int) {
	if t == nil || t.gt == nil do return
	s := &t.search
	if tf_text(&s.query) == "" do return
	term_search_update(t, jump = false, force = true)
	n := len(s.matches)
	if n == 0 do return
	if s.current < 0 || s.current >= n {
		s.current = dir > 0 ? 0 : n - 1
	} else {
		s.current = (s.current + (dir > 0 ? 1 : -1) + n) % n
	}
	term_search_scroll_to_match(t, s.matches[s.current])
	t.changed = true
	app.redraw = true
}

// ---- OSC 133 prompt jumping ----

// Scrolls by delta semantic prompts (negative = previous/up, positive = next/down) using
// Ghostty's native OSC 133 prompt markers (GHOSTTY_SCROLL_VIEWPORT_DELTA_PROMPT).
term_jump_prompt :: proc(t: ^Term_View, delta: int) -> bool {
	if t == nil || t.gt == nil || delta == 0 do return false
	before_sb, after_sb: gh.Scrollbar
	gh.terminal_get(t.gt, .Scrollbar, &before_sb)
	sv := gh.Scroll_Viewport{tag = .Delta_Prompt}
	sv.value.delta_prompt = delta
	gh.terminal_scroll_viewport(t.gt, sv)
	gh.terminal_get(t.gt, .Scrollbar, &after_sb)
	if after_sb.offset != before_sb.offset {
		t.changed = true
		app.redraw = true
		return true
	}
	return false
}

// ---- target resolution & lifecycle ----

// The focused terminal view eligible for ⌘F / prompt jumping (regular pane terminal or Atlas Chat).
term_search_target :: proc() -> ^Term_View {
	if atlas_page_shown() {
		if atlas_page.tab == .Chat && atlas_page.active_file < 0 do return agent_view()
		return nil
	}
	if deck_shown() || usage_page_shown() || settings_page_shown() do return nil
	return active_view()
}

term_search_can_step :: proc() -> bool {
	t := term_search_target()
	return t != nil && t.search.open && tf_text(&t.search.query) != ""
}

// Opens (or re-focuses) the find bar on t. Pre-fills a single-line terminal selection if present.
term_search_prepare :: proc(t: ^Term_View) {
	if t == nil || t.gt == nil do return
	ime_cancel()
	s := &t.search
	sel := core.gt_selection_text(t.gt)
	if sel != "" && len(sel) < 200 && !strings.contains_any(sel, "\r\n") {
		tf_set(&s.query, sel)
	} else {
		tf_select_all(&s.query)
	}
	s.open = true
	s.restore_agent_input = atlas_page_shown() && atlas_page.tab == .Chat
	term_search_update(t, jump = true, force = true)
	t.changed = true
	app.redraw = true
}

term_search_open :: proc() {
	if term_search_target() == nil do return
	action_run("term_find")
}

term_search_close :: proc(t: ^Term_View) {
	if t == nil do return
	s := &t.search
	restore_agent := s.restore_agent_input
	s.open = false
	s.current = -1
	clear(&s.matches)
	delete(s.error)
	s.error = ""
	delete(s.query_key)
	s.query_key = ""
	s.match_valid = false
	s.pending_sync = false
	if state.focus_widget == "term_find" {
		ui_do(core.Set_Focus{restore_agent && atlas_page_shown() && atlas_page.tab == .Chat ? "agent_input" : ""})
	}
	t.changed = true
	app.redraw = true
}

// Called by widget_event whenever the user edits the "term_find" text field.
term_search_query_changed :: proc() {
	t := term_search_target()
	if t == nil || !t.search.open do return
	term_search_update(t, jump = true, force = true)
	t.changed = true
	app.redraw = true
}

// Called before frame()'s redraw gate: returns true once a throttled live-output search rebuild
// becomes due so search results settle smoothly after streaming slows down.
term_search_pending_tick :: proc() -> bool {
	now := time.tick_now()
	due := false
	for _, v in term_views {
		if v == nil || !v.search.open || !v.search.pending_sync do continue
		if v.search.last_extract == {} || time.tick_diff(v.search.last_extract, now) >= TERM_FIND_THROTTLE {
			v.search.pending_sync = false
			v.changed = true
			due = true
		}
	}
	return due
}

// Per-frame upkeep: release "term_find" focus if the user switched away from a terminal with open search.
term_search_tick :: proc() {
	if state.focus_widget == "term_find" {
		t := term_search_target()
		if t == nil || !t.search.open do ui_do(core.Set_Focus{""})
	}
}

// Returns the focused terminal find field and its Clay ids (ui.odin focused_field).
term_search_focused_field :: proc() -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	t := term_search_target()
	if t == nil || !t.search.open do return nil, {}, {}
	if atlas_page_shown() {
		return &t.search.query, clay.ID("atlas_term_find_text"), clay.ID("atlas_term_find_box")
	}
	p := core.focused_pane()
	return &t.search.query, pid(p, "term_find_text"), pid(p, "term_find_box")
}

// ---- match highlight rendering (called inside term_draw before glyphs) ----

term_search_draw_highlights :: proc(t: ^Term_View, ox, oy: f32) {
	if t == nil || !t.search.open || t.gt == nil do return
	term_search_update(t, jump = false)
	s := &t.search
	if len(s.matches) == 0 do return

	sb: gh.Scrollbar
	gh.terminal_get(t.gt, .Scrollbar, &sb)
	if sb.len == 0 do return
	vis_lo := sb.offset
	vis_hi := sb.offset + sb.len

	// Binary search for the first match whose end_row >= vis_lo.
	lo, hi := 0, len(s.matches)
	for lo < hi {
		mid := (lo + hi) / 2
		if u64(s.matches[mid].end_row) < vis_lo do lo = mid + 1
		else do hi = mid
	}

	match_col := editor_colors().find_match
	active_col := with_alpha(theme().accent, core.theme_is_light() ? 0.35 : 0.48)

	for i := lo; i < len(s.matches); i += 1 {
		m := s.matches[i]
		if u64(m.start_row) >= vis_hi do break
		col := i == s.current ? active_col : match_col
		r0 := max(u64(m.start_row), vis_lo)
		r1 := min(u64(m.end_row), vis_hi - 1)
		for sr := r0; sr <= r1; sr += 1 {
			vr := sr - vis_lo
			c0 := sr == u64(m.start_row) ? int(m.start_col) : 0
			c1 := sr == u64(m.end_row) ? int(m.end_col) : int(t.cols)
			if c1 <= c0 do continue
			rx := ox + f32(c0) * font.cell_w
			ry := oy + f32(vr) * font.cell_h
			rw := f32(c1 - c0) * font.cell_w
			draw_rect(rx, ry, rw, font.cell_h, col)
		}
	}
}

// ---- floating find bar UI ----

@(private = "file")
term_find_shadow :: proc(p: ^core.Pane, atlas: bool) {
	col := theme().shadow
	for layer in 0 ..< 2 {
		spread := px(SHADOW_SPREAD * f32(2 - layer))
		id := atlas ? clay.ID("atlas_term_find_shadow", u32(layer)) : pidi(p, "term_find_shadow", layer)
		if clay.UI(id)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}},
			backgroundColor = cc(with_alpha(col, layer == 0 ? 0.5 : 1)),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD) + spread),
			floating = {attachTo = .Parent, offset = {0, px(SHADOW_Y)}, expand = {spread, spread}, zIndex = TERM_FIND_Z - 1, pointerCaptureMode = .Passthrough},
		}) {}
	}
}

@(private = "file")
term_find_id :: proc(p: ^core.Pane, atlas: bool, pane_name, atlas_name: string) -> clay.ElementId {
	return atlas ? clay.ID(atlas_name) : pid(p, pane_name)
}

@(private = "file")
term_find_bar_draw :: proc(t: ^Term_View, p: ^core.Pane, atlas: bool, avail_w: f32) {
	if t == nil || !t.search.open do return
	term_search_update(t, jump = false)
	s := &t.search
	th := theme()
	focused := state.focus_widget == "term_find" && (atlas ? atlas_page_shown() : core.pane_keys(p))

	max_bar := max(avail_w - px(2 * SP_2), px(220))
	field_w := clamp(max_bar - px(260), px(110), px(EDITOR_FIELD_W))

	bar_id := term_find_id(p, atlas, "term_find_bar", "atlas_term_find_bar")
	box_id := term_find_id(p, atlas, "term_find_box", "atlas_term_find_box")
	text_id := term_find_id(p, atlas, "term_find_text", "atlas_term_find_text")
	case_id := term_find_id(p, atlas, "term_find_case", "atlas_term_find_case")
	regex_id := term_find_id(p, atlas, "term_find_regex", "atlas_term_find_regex")
	prev_id := term_find_id(p, atlas, "term_find_prev", "atlas_term_find_prev")
	next_id := term_find_id(p, atlas, "term_find_next", "atlas_term_find_next")
	close_id := term_find_id(p, atlas, "term_find_close", "atlas_term_find_close")

	if clay.UI(bar_id)({
		clip = {horizontal = true},
		layout = {
			sizing = {clay.SizingFit({max = max_bar}), clay.SizingFixed(px(EDITOR_BAR_H))},
			padding = {pu(SP_2), pu(SP_2), 0, 0},
			childGap = pu(SP_1),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		floating = {
			attachTo = .Parent,
			attachment = {element = .RightTop, parent = .RightTop},
			offset = {-px(SP_2), px(SP_2)},
			zIndex = TERM_FIND_Z,
		},
	}) {
		term_find_shadow(p, atlas)
		// Query field
		if clay.UI(box_id)({
			clip = {horizontal = true},
			layout = {
				sizing = {clay.SizingFixed(field_w), clay.SizingFixed(px(BUTTON_H))},
				padding = {pu(SP_2), pu(SP_2), 0, 0},
				childAlignment = {y = .Center},
			},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			border = {color = cc(focused ? th.accent : th.border), width = {pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), 0}},
		}) {
			shown, _, _ := tf_display(&s.query, focused ? ime.marked : "")
			if clay.UI(text_id)({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
				if shown == "" && !focused do clay.TextDynamic("Find", txt(th.text_muted))
				else do clay.TextDynamic(shown, txt(th.text))
			}
		}
		// Toggles: Aa (case sensitive), .* (regex)
		term_find_toggle(case_id, "Aa", s.case_sensitive)
		term_find_toggle(regex_id, ".*", s.regex)
		// Match count / error
		count := "No matches"
		if s.error != "" do count = s.error
		else if len(s.matches) > 0 do count = fmt.tprintf("%d of %d%s", s.current + 1, len(s.matches), s.capped ? "+" : "")
		else if tf_text(&s.query) == "" do count = ""
		if count != "" {
			if clay.UI()({layout = {padding = {pu(SP_1), pu(SP_1), 0, 0}, childAlignment = {y = .Center}}}) {
				clay.TextDynamic(count, txt(s.error != "" ? th.error : th.text_muted))
			}
		}
		// Navigation & close buttons
		term_find_button(prev_id, "↑")
		term_find_button(next_id, "↓")
		term_find_button(close_id, "×")
	}
}

@(private = "file")
term_find_toggle :: proc(id: clay.ElementId, label: string, on: bool) {
	th := theme()
	hovered := clay.PointerOver(id)
	bg := on ? with_alpha(th.accent, 0.35) : (hovered ? mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER) : th.bg_elevated)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		clay.TextDynamic(label, txt(on ? th.text : th.text_muted, WEIGHT_BOLD))
	}
}

@(private = "file")
term_find_button :: proc(id: clay.ElementId, label: string) {
	th := theme()
	hovered := clay.PointerOver(id)
	bg := mix(th.bg_elevated, th.text, hovered ? TINT_BUTTON_HOVER : TINT_BUTTON)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(bg),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		clay.TextDynamic(label, txt(th.text))
	}
}

// Clay: floating find bar inside a pane's "terminal" element (ui.odin).
term_search_bar_layout :: proc(p: ^core.Pane) {
	t := pane_view(p)
	if t == nil || !t.search.open do return
	term_find_bar_draw(t, p, false, pane_width())
}

// Clay: floating find bar inside Atlas Chat's "atlas_term" element (ui_atlas_page.odin).
atlas_term_search_bar_layout :: proc() {
	if !atlas_page_shown() || atlas_page.tab != .Chat || atlas_page.active_file >= 0 do return
	t := agent_view()
	if t == nil || !t.search.open do return
	w := centre_width()
	if _, _, tw, _, ok := atlas_term_rect(); ok && tw > 0 do w = tw
	term_find_bar_draw(t, nil, true, w)
}

// Earliest Clay command index for any visible terminal find bar/shadow so main.odin draws it above terminals.
term_search_overlay_start :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> i32 {
	best := cmds.length
	check_id :: proc(cmds: clay.ClayArray(clay.RenderCommand), id: clay.ElementId, best: ^i32) {
		for i in 0 ..< best^ {
			if cmds.internalArray[i].id == id.id {
				best^ = i
				return
			}
		}
	}
	if atlas_page_shown() {
		if t := agent_view(); t != nil && t.search.open {
			check_id(cmds, clay.ID("atlas_term_find_shadow", 0), &best)
			check_id(cmds, clay.ID("atlas_term_find_bar"), &best)
		}
		return best
	}
	cs := core.cur_view()
	if cs == nil do return best
	if len(cs.panes) > 1 {
		for &p in cs.panes {
			if t := pane_view(&p); t != nil && t.search.open {
				check_id(cmds, pidi(&p, "term_find_shadow", 0), &best)
				check_id(cmds, pid(&p, "term_find_bar"), &best)
			}
		}
	} else if p := core.session_focused_pane(cs); p != nil {
		if t := pane_view(p); t != nil && t.search.open {
			check_id(cmds, pidi(p, "term_find_shadow", 0), &best)
			check_id(cmds, pid(p, "term_find_bar"), &best)
		}
	}
	return best
}

// ---- keyboard & mouse events ----

// Handles ⌘F, ⌘G, ⇧⌘G, Enter, Shift+Enter, Esc, ⇧⌘↑, ⇧⌘↓, and mouse events on the find bar.
// Returns true if consumed (preventing clicks/keys from leaking to the underlying PTY).
term_search_event :: proc(pn: ^core.Pane, e: ^sapp.Event) -> bool {
	if over_overlay() do return false
	atlas := atlas_page_shown()
	t: ^Term_View
	if atlas {
		if atlas_page.tab != .Chat || atlas_page.active_file >= 0 do return false
		t = agent_view()
	} else {
		if e.type == .KEY_DOWN do t = term_search_target()
		else do t = pane_view(pn)
	}
	if t == nil do return false

	mods := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT)
	only_cmd := mods == sapp.MODIFIER_SUPER
	shift_cmd := mods == (sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)

	#partial switch e.type {
	case .KEY_DOWN:
		w := state.focus_widget
		term_keys := w == "" || w == "term_find" || (atlas && w == "agent_input")
		if term_keys && mods & sapp.MODIFIER_SUPER != 0 {
			#partial switch e.key_code {
			case .F:
				if only_cmd {
					term_search_open()
					app.key_taken = true
					return true
				}
			case .G:
				if t.search.open && (only_cmd || shift_cmd) {
					term_search_step(t, shift_cmd ? -1 : 1)
					app.key_taken = true
					return true
				}
			case .UP:
				if shift_cmd {
					term_jump_prompt(t, -1)
					app.key_taken = true
					return true
				}
			case .DOWN:
				if shift_cmd {
					term_jump_prompt(t, 1)
					app.key_taken = true
					return true
				}
			}
		}
		if w == "term_find" && t.search.open {
			shift := mods & sapp.MODIFIER_SHIFT != 0
			no_mod := mods == 0
			#partial switch e.key_code {
			case .ENTER, .KP_ENTER:
				term_search_step(t, shift ? -1 : 1)
				app.key_taken = true
				return true
			case .UP:
				if no_mod {
					term_search_step(t, -1)
					app.key_taken = true
					return true
				}
			case .DOWN:
				if no_mod {
					term_search_step(t, 1)
					app.key_taken = true
					return true
				}
			case .ESCAPE:
				term_search_close(t)
				app.key_taken = true
				return true
			}
		}

	case .MOUSE_DOWN:
		if !t.search.open do return false
		bar_hit :: proc(pn: ^core.Pane, atlas: bool, pane_name, atlas_name: string, mx, my: f32) -> bool {
			if atlas do return inside(clay.ID(atlas_name), mx, my)
			return pane_inside(pn, pid(pn, pane_name), mx, my)
		}
		if !bar_hit(pn, atlas, "term_find_bar", "atlas_term_find_bar", e.mouse_x, e.mouse_y) do return false
		if e.mouse_button != .LEFT do return true // swallow right/middle click on bar so it doesn't reach PTY

		switch {
		case bar_hit(pn, atlas, "term_find_prev", "atlas_term_find_prev", e.mouse_x, e.mouse_y):
			term_search_step(t, -1)
		case bar_hit(pn, atlas, "term_find_next", "atlas_term_find_next", e.mouse_x, e.mouse_y):
			term_search_step(t, 1)
		case bar_hit(pn, atlas, "term_find_case", "atlas_term_find_case", e.mouse_x, e.mouse_y):
			t.search.case_sensitive = !t.search.case_sensitive
			term_search_update(t, jump = true, force = true)
			t.changed = true
		case bar_hit(pn, atlas, "term_find_regex", "atlas_term_find_regex", e.mouse_x, e.mouse_y):
			t.search.regex = !t.search.regex
			term_search_update(t, jump = true, force = true)
			t.changed = true
		case bar_hit(pn, atlas, "term_find_close", "atlas_term_find_close", e.mouse_x, e.mouse_y):
			term_search_close(t)
		case bar_hit(pn, atlas, "term_find_box", "atlas_term_find_box", e.mouse_x, e.mouse_y):
			if state.focus_widget != "term_find" {
				ui_do(core.Set_Focus{"term_find"})
			}
			// Let widget_event place/drag the caret when focus is active; otherwise swallow so PTY never gets the click.
			if state.focus_widget == "term_find" do return false
		}
		app.redraw = true
		return true

	case .MOUSE_MOVE:
		if !t.search.open || t.selecting || app.field_drag do return false
		over := atlas ? inside(clay.ID("atlas_term_find_bar"), e.mouse_x, e.mouse_y) : pane_inside(pn, pid(pn, "term_find_bar"), e.mouse_x, e.mouse_y)
		if !over do return false
		over_box := atlas ? inside(clay.ID("atlas_term_find_box"), e.mouse_x, e.mouse_y) : pane_inside(pn, pid(pn, "term_find_box"), e.mouse_x, e.mouse_y)
		app.pointer = {e.mouse_x, e.mouse_y}
		clay.SetPointerState(app.pointer, false)
		cursor: sapp.Mouse_Cursor = over_box ? .IBEAM : .POINTING_HAND
		if sapp.get_mouse_cursor() != cursor do sapp.set_mouse_cursor(cursor)
		app.redraw = true
		return true

	case .MOUSE_SCROLL:
		if !t.search.open do return false
		over := atlas ? inside(clay.ID("atlas_term_find_bar"), e.mouse_x, e.mouse_y) : pane_inside(pn, pid(pn, "term_find_bar"), e.mouse_x, e.mouse_y)
		if over do return true
	}
	return false
}
