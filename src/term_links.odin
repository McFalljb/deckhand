package main

// Links in terminal tabs, as Ghostty and iTerm do them: an OSC 8 hyperlink
// (libghostty-vt keeps its URI per cell), a web URL in the text (http, https,
// mailto), or a local file path in the text (absolute, ~/, relative to the
// tab/session cwd, or file://, with optional :line, :line:col, #Lline or
// #anchor; soft-wrapped rows are read as one line). Holding ⌘ underlines the
// link under the pointer, shows a hand and a tip with where it goes (OSC 8
// text may differ from its target); ⌘-click opens web links in the default
// browser (mailto: the mail app), ⇧⌘-click in a browser tab of the terminal's
// session, and local file paths directly in Deckhand's built-in Markdown or
// Editor tab (or an in-Atlas file tab when clicked from Atlas's terminal).
// Right-click (⌃-click) opens a context menu. ⌘ is needed because a plain
// click selects, or goes to the program when it tracks the mouse (pi does).
//
// Web links open via the terminal_link command (the user's only): only http,
// https and mailto ever pass term_url_allowed, so file:, javascript:, data:
// and custom schemes are never handed to the OS. Local file links are verified
// to exist as regular non-credential files on disk (never resolved for remote
// machine tabs) and open inside Deckhand via Show_File.

import "core:c"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:unicode"
import "core:unicode/utf8"
import "core"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"

LINK_MAX_ROWS :: 8 // soft-wrapped rows read either side of the pointer's
LINK_TIP_MAX :: 160 // runes of a URL shown in the tip

// ---- which URLs open ----

// term_url_allowed and ascii_prefix: src/core/term_links_core.odin (the core checks terminal_link).

// The URL as shown in the tip and the menu: one line, at most max runes
// (max >= 2). What follows scheme://host (a mail address: up to its ?) is
// cut in its middle; a host too long for max is cut in its middle too,
// keeping its last LINK_HOST_TAIL runes, so the registrable domain shows
// (https://accounts.goo…evil.io). Temp-allocated.
LINK_HOST_TAIL :: 30
link_label :: proc(url: string, max: int) -> string {
	s := core.one_line(url, context.temp_allocator)
	if strings.rune_count(s) <= max do return s
	head, scheme := "", ""
	if k := strings.index(s, "://"); k >= 0 {
		end := len(s)
		if j := strings.index_any(s[k + 3:], "/?#"); j >= 0 do end = k + 3 + j
		head, scheme = s[:end], s[:k + 3]
	} else if core.ascii_prefix(s, "mailto:") {
		end := len(s)
		if j := strings.index_byte(s, '?'); j >= 0 do end = j
		head, scheme = s[:end], s[:len("mailto:")]
	}
	b := strings.builder_make(context.temp_allocator)
	write :: proc(b: ^strings.Builder, rr: []rune) {for r in rr do strings.write_rune(b, r)}
	hr := utf8.string_to_runes(head, context.temp_allocator)
	if len(hr) >= max {
		// the host (or address) alone does not fit: its middle goes
		sr := utf8.string_to_runes(scheme, context.temp_allocator)
		host := hr[len(sr):]
		avail := max - len(sr) - 1 // the …
		if avail < 2 {
			write(&b, hr[:max - 1])
			strings.write_string(&b, "…")
			return strings.to_string(b)
		}
		tail := min(LINK_HOST_TAIL, avail - 1)
		write(&b, sr)
		write(&b, host[:avail - tail])
		strings.write_string(&b, "…")
		write(&b, host[len(host) - tail:])
		return strings.to_string(b)
	}
	rr := utf8.string_to_runes(s[len(head):], context.temp_allocator)
	budget := max - len(hr) - 1 // the …
	write(&b, hr)
	if budget >= 2 {
		front := (budget + 1) / 2
		write(&b, rr[:front])
		strings.write_string(&b, "…")
		write(&b, rr[len(rr) - (budget - front):])
	} else do strings.write_string(&b, "…")
	return strings.to_string(b)
}

// ---- URLs in text ----

// Whether r may be part of a URL in text: printable ASCII but for spaces,
// quotes-like delimiters and a few never in URLs; letters and digits of other
// scripts (an IRI). Box drawing and empty cells end it.
@(private = "file")
url_rune :: proc(r: rune) -> bool {
	if r <= 0x20 || r == 0x7f do return false
	if r < 0x80 {
		switch r {
		case '<', '>', '"', '`', '{', '}', '|', '\\', '^':
			return false
		}
		return true
	}
	return unicode.is_letter(r) || unicode.is_digit(r)
}

@(private = "file")
ascii_lower :: proc(r: rune) -> rune {return r >= 'A' && r <= 'Z' ? r + ('a' - 'A') : r}

@(private = "file")
word_rune :: proc(r: rune) -> bool {return r > 0 && (unicode.is_letter(r) || unicode.is_digit(r))}

// The URL in rs (one rune per cell) that covers index at: its first and last
// index. A URL starts with http://, https:// or mailto: (any case) at the
// start of a word; trailing punctuation and closing brackets it did not
// open are not part of it.
find_url_at :: proc(rs: []rune, at: int) -> (lo, hi: int, ok: bool) {
	PREFIXES :: [?]string{"https://", "http://", "mailto:"}
	if at < 0 || at >= len(rs) do return 0, 0, false
	i := 0
	for i < len(rs) {
		plen := 0
		prev := i - 1
		for prev >= 0 && rs[prev] == SPACER do prev -= 1
		if prev < 0 || !word_rune(rs[prev]) {
			for p in PREFIXES {
				if i + len(p) > len(rs) do continue
				match := true
				for k in 0 ..< len(p) do if ascii_lower(rs[i + k]) != rune(p[k]) {
					match = false
					break
				}
				if match {
					plen = len(p)
					break
				}
			}
		}
		if plen == 0 {
			i += 1
			continue
		}
		end := i + plen
		// a wide character's second cell (SPACER) belongs to the character before it
		for end < len(rs) && (url_rune(rs[end]) || (rs[end] == SPACER && url_rune(rs[end - 1]))) do end += 1
		// trim: punctuation that ends a sentence, then closing brackets without an opener
		for end > i + plen {
			last := rs[end - 1]
			trim := false
			switch last {
			case '.', ',', ':', ';', '!', '?', '\'', '*':
				trim = true
			case ')', ']':
				open: rune = last == ')' ? '(' : '['
				opens, closes := 0, 0
				for r in rs[i:end] {
					if r == open do opens += 1
					else if r == last do closes += 1
				}
				trim = closes > opens
			}
			if !trim do break
			end -= 1
		}
		if end > i + plen && at >= i && at < end do return i, end - 1, true
		i = max(end, i + 1)
	}
	return 0, 0, false
}

// ---- file paths in text ----

@(private = "file")
parse_pos_int :: proc(s: string) -> (int, bool) {
	if len(s) == 0 || len(s) > 10 do return 0, false
	for i in 0 ..< len(s) do if s[i] < '0' || s[i] > '9' do return 0, false
	n, ok := strconv.parse_int(s)
	return n, ok && n >= 1 && n <= 1073741824
}

// Splits optional :line, :line:col, (line:col), (line), #Lline, #Lline-Lend, or #anchor from a plain file path.
@(private = "file")
file_split_suffix :: proc(s: string) -> (base: string, line: int, anchor: string) {
	if h := strings.index_byte(s, '#'); h > 0 {
		line, anchor = core.file_parse_fragment(s[h + 1:])
		return s[:h], line, anchor
	}
	// Odin / MSVC compiler error format: path/file.odin(12:5) or path/file.odin(12)
	if strings.has_suffix(s, ")") {
		if lp := strings.last_index_byte(s, '('); lp > 0 {
			inner := s[lp + 1:len(s) - 1]
			if colon := strings.index_byte(inner, ':'); colon > 0 {
				if n1, ok1 := parse_pos_int(inner[:colon]); ok1 {
					if _, ok2 := parse_pos_int(inner[colon + 1:]); ok2 {
						return s[:lp], n1, ""
					}
				}
			} else if n1, ok1 := parse_pos_int(inner); ok1 {
				return s[:lp], n1, ""
			}
		}
	}
	if c2 := strings.last_index_byte(s, ':'); c2 > 0 {
		if n2, ok2 := parse_pos_int(s[c2 + 1:]); ok2 {
			if c1 := strings.last_index_byte(s[:c2], ':'); c1 > 0 {
				if n1, ok1 := parse_pos_int(s[c1 + 1:c2]); ok1 {
					return s[:c1], n1, ""
				}
			}
			return s[:c2], n2, ""
		}
	}
	return s, 0, ""
}

// Whether base looks like a file path (absolute, ~/, ./, ../, contains '/', or has a file extension).
// Bare words without a slash or extension are rejected to avoid false positives on prose.
@(private = "file")
file_has_shape :: proc(base: string) -> bool {
	if base == "" || base == "/" || base == "." || base == ".." do return false
	if strings.has_prefix(base, "/") || strings.has_prefix(base, "~/") || strings.has_prefix(base, "./") || strings.has_prefix(base, "../") do return true
	if strings.contains(base, "/") do return true
	dot := strings.last_index_byte(base, '.')
	if dot <= 0 || dot >= len(base) - 1 do return false
	ext := base[dot + 1:]
	if len(ext) > 16 do return false
	for i in 0 ..< len(ext) {
		c := ext[i]
		ok := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '+' || c == '_' || c == '-'
		if !ok do return false
	}
	return true
}

// Resolves a candidate file:// URI or plain path against cwd; succeeds only if
// the resolved path exists on disk as a regular file and is not a slow/device/credential file.
// Refuses slow paths (/net, /Volumes) and runs cheap stat before expensive realpath/credential checks.
@(private = "file")
resolve_file_candidate :: proc(cand, cwd: string) -> (path: string, line: int, anchor: string, ok: bool) {
	if len(cand) == 0 || len(cand) > 1024 do return
	check_clean :: proc(p: string) -> (string, bool) {
		clean, _ := filepath.clean(p, context.temp_allocator)
		if clean == "" || core.term_file_precheck_refused(clean) do return "", false
		if core.path_kind(clean) != .File do return "", false
		if core.term_file_refused(clean) do return "", false
		return clean, true
	}
	if core.ascii_prefix(cand, "file://") {
		p, l, a, pok := core.file_url_parse(cand, context.temp_allocator)
		if !pok do return
		if clean, cok := check_clean(p); cok {
			if a != "" && !core.md_is_markdown_path(clean) do a = ""
			return clean, l, a, true
		}
		if l == 0 && a == "" {
			base, l2, a2 := file_split_suffix(p)
			if base != p {
				if bclean, bok := check_clean(base); bok {
					if a2 != "" && !core.md_is_markdown_path(bclean) do a2 = ""
					return bclean, l2, a2, true
				}
			}
		}
		return
	}
	resolve_plain :: proc(base, cwd: string) -> (string, bool) {
		if !file_has_shape(base) do return "", false
		p := ""
		if strings.has_prefix(base, "~/") {
			home := os.get_env("HOME", context.temp_allocator)
			if home == "" do return "", false
			p = strings.concatenate({strings.trim_right(home, "/"), base[1:]}, context.temp_allocator)
		} else if filepath.is_abs(base) {
			p = base
		} else {
			if cwd == "" do return "", false
			p, _ = filepath.join({cwd, base}, context.temp_allocator)
		}
		return check_clean(p)
	}
	base, l, a := file_split_suffix(cand)
	if clean, cok := resolve_plain(base, cwd); cok {
		if a != "" && !core.md_is_markdown_path(clean) do a = ""
		return clean, l, a, true
	}
	// If suffix stripping split on '#' (e.g. a filename literally containing '#' like notes#2.md), retry whole candidate.
	if base != cand {
		if clean, cok := resolve_plain(cand, cwd); cok {
			return clean, 0, "", true
		}
	}
	return
}

// The file path in rs (one rune per cell) that covers index at: its first and
// last cell indices, resolved absolute path, and optional line/anchor.
// Only matches paths that exist as regular non-credential files on disk.
find_file_at :: proc(rs: []rune, at: int, cwd: string) -> (lo, hi: int, path: string, line: int, anchor: string, ok: bool) {
	if at < 0 || at >= len(rs) do return
	cur := at
	if rs[cur] == SPACER && cur > 0 do cur -= 1
	if !url_rune(rs[cur]) do return
	raw_lo := cur
	for raw_lo > 0 {
		prev := raw_lo - 1
		if url_rune(rs[prev]) {
			raw_lo = prev
		} else if rs[prev] == SPACER && prev > 0 && url_rune(rs[prev - 1]) {
			raw_lo = prev - 1
		} else {
			break
		}
	}
	raw_end := cur + 1
	for raw_end < len(rs) && (url_rune(rs[raw_end]) || (rs[raw_end] == SPACER && url_rune(rs[raw_end - 1]))) do raw_end += 1

	try_span :: proc(rs: []rune, cand_lo, raw_end, at: int, cwd: string) -> (lo, hi: int, path: string, line: int, anchor: string, ok: bool) {
		end := raw_end
		for end > cand_lo {
			last := rs[end - 1]
			trim := false
			switch last {
			case '.', ',', ':', ';', '!', '?', '\'', '*':
				trim = true
			case ')', ']':
				open: rune = last == ')' ? '(' : '['
				opens, closes := 0, 0
				for r in rs[cand_lo:end] {
					if r == open do opens += 1
					else if r == last do closes += 1
				}
				trim = closes > opens
			}
			if !trim do break
			end -= 1
		}
		if end <= cand_lo || at < cand_lo || at >= end do return
		b := strings.builder_make(context.temp_allocator)
		for r in rs[cand_lo:end] do if r > 0 do strings.write_rune(&b, r)
		p, l, a, pok := resolve_file_candidate(strings.to_string(b), cwd)
		if !pok do return
		return cand_lo, end - 1, p, l, a, true
	}

	if lo, hi, path, line, anchor, ok = try_span(rs, raw_lo, raw_end, at, cwd); ok do return
	tries := 0
	for k in raw_lo ..= cur {
		switch rs[k] {
		case '(', '[', '\'', '*', ',', ';', '=', ':':
			if tries >= 16 do return
			tries += 1
			if lo, hi, path, line, anchor, ok = try_span(rs, k + 1, raw_end, at, cwd); ok do return
		}
	}
	return
}

// One cell of a line read for links: its first codepoint (0 empty, SPACER a
// wide character's second cell) and its OSC 8 target ("" none).
Link_Cell :: struct {
	r:   rune,
	uri: string,
}

// The link covering cells[at]: the cell's OSC 8 hyperlink (web URL or local
// file:// URI) if it has one, else a web URL in the text, else a local file
// path in the text. A hyperlink with a refused target is no link at all.
link_in_cells :: proc(cells: []Link_Cell, at: int, cwd := "", allow_files := true) -> (lo, hi: int, url: string, osc8: bool, is_file: bool, line: int, anchor: string, ok: bool) {
	if at < 0 || at >= len(cells) do return
	if u := cells[at].uri; u != "" {
		if core.term_url_allowed(u) {
			lo, hi = at, at
			for lo > 0 && cells[lo - 1].uri == u do lo -= 1
			for hi + 1 < len(cells) && cells[hi + 1].uri == u do hi += 1
			return lo, hi, u, true, false, 0, "", true
		}
		if allow_files && core.ascii_prefix(u, "file://") {
			p, l, a, pok := resolve_file_candidate(u, "")
			if !pok do return
			lo, hi = at, at
			for lo > 0 && cells[lo - 1].uri == u do lo -= 1
			for hi + 1 < len(cells) && cells[hi + 1].uri == u do hi += 1
			return lo, hi, p, true, true, l, a, true
		}
		return
	}
	rs := make([]rune, len(cells), context.temp_allocator)
	for c, i in cells do rs[i] = c.r
	if lo, hi, ok = find_url_at(rs, at); ok {
		b := strings.builder_make(context.temp_allocator)
		for r in rs[lo:hi + 1] do if r > 0 do strings.write_rune(&b, r)
		url = strings.to_string(b)
		ok = core.term_url_allowed(url)
		if ok do return lo, hi, url, false, false, 0, "", true
	}
	if allow_files {
		if flo, fhi, fpath, fline, fanchor, fok := find_file_at(rs, at, cwd); fok {
			return flo, fhi, fpath, false, true, fline, fanchor, true
		}
	}
	return 0, 0, "", false, false, 0, "", false
}

// ---- reading the grid ----

@(private = "file")
grid_ref_at :: proc(gt: gh.Terminal, x, y: int) -> (gh.Grid_Ref, bool) {
	p := gh.Point{tag = .Viewport}
	p.value.coordinate = {x = u16(x), y = u32(y)}
	ref := gh.Grid_Ref{size = size_of(gh.Grid_Ref)}
	ok := gh.terminal_grid_ref(gt, p, &ref) == .Success // before ref is returned (filled)
	return ref, ok
}

// Whether viewport row y soft-wraps into the next.
@(private = "file")
row_wraps :: proc(gt: gh.Terminal, y: int) -> bool {
	ref, ok := grid_ref_at(gt, 0, y)
	if !ok do return false
	row: gh.Grid_Row
	if gh.grid_ref_row(&ref, &row) != .Success do return false
	wrap: bool
	gh.row_get(row, .Wrap, &wrap)
	return wrap
}

// Viewport row y's cells into out (len cols; OSC 8 targets in the temp allocator).
@(private = "file")
link_row_read :: proc(gt: gh.Terminal, y: int, out: []Link_Cell) {
	last_uri := ""
	for x in 0 ..< len(out) {
		lc := &out[x]
		lc^ = {}
		ref, ok := grid_ref_at(gt, x, y)
		if !ok do continue
		raw: gh.Cell
		gh.grid_ref_cell(&ref, &raw)
		wide: gh.Cell_Wide
		gh.cell_get(raw, .Wide, &wide)
		if wide == .Spacer_Tail || wide == .Spacer_Head do lc.r = SPACER
		else {
			buf: [16]u32
			got: c.size_t
			res := gh.grid_ref_graphemes(&ref, &buf[0], len(buf), &got)
			if res == .Success && got > 0 do lc.r = rune(buf[0])
			else if res == .Out_Of_Space do lc.r = 0xFFFD
		}
		has: bool
		gh.cell_get(raw, .Has_Hyperlink, &has)
		if !has do continue
		ubuf: [512]u8
		ulen: c.size_t
		uri := ""
		res := gh.grid_ref_hyperlink_uri(&ref, &ubuf[0], len(ubuf), &ulen)
		if res == .Success {
			uri = string(ubuf[:ulen])
		} else if res == .Out_Of_Space && ulen <= 64 * 1024 {
			big := make([]u8, ulen, context.temp_allocator)
			if gh.grid_ref_hyperlink_uri(&ref, raw_data(big), len(big), &ulen) == .Success do uri = string(big[:ulen])
		}
		// neighbouring cells of one link share one copy
		if uri != last_uri do last_uri = strings.clone(uri, context.temp_allocator)
		lc.uri = last_uri
	}
}

// l's segments: the runs of cells whose OSC 8 target is uri on row y and the rows above and
// below it (at most LINK_MAX_ROWS each way), up to the first row without one. A program that breaks
// a long hyperlink over rows itself (pi, in a table cell too) re-opens it on each: every row of it
// is underlined, and only its cells (a table's other columns are not).
@(private = "file")
link_segments :: proc(l: ^core.Term_Link, gt: gh.Terminal, cols, rows, y: int, uri: string) {
	row := make([]Link_Cell, cols, context.temp_allocator)
	runs :: proc(l: ^core.Term_Link, row: []Link_Cell, y: int, uri: string) -> bool {
		found := false
		for x := 0; x < len(row); x += 1 {
			if row[x].uri != uri do continue
			found = true
			x0 := x
			for x + 1 < len(row) && row[x + 1].uri == uri do x += 1
			if l.nsegs < len(l.segs) {
				l.segs[l.nsegs] = {y = y, x0 = x0, x1 = x}
				l.nsegs += 1
			}
		}
		return found
	}
	top := y
	up: for top > 0 && y - top < LINK_MAX_ROWS {
		link_row_read(gt, top - 1, row)
		for c in row do if c.uri == uri {
			top -= 1
			continue up
		}
		break
	}
	for r := top; r < rows && r - y <= LINK_MAX_ROWS; r += 1 {
		link_row_read(gt, r, row)
		if !runs(l, row, r, uri) do break
	}
}

// The link under viewport cell vc of a terminal of cols x rows (URL in the
// temp allocator). The pointer's row is read with the rows it soft-wraps
// with, so a long URL or file path counts as one; an OSC 8 web link's
// segments cover its rows hard-wrapped too (link_segments).
term_link_at_cell :: proc(gt: gh.Terminal, cols, rows: int, vc: [2]int, cwd := "", allow_files := true) -> (core.Term_Link, bool) {
	if vc.x < 0 || vc.y < 0 || vc.x >= cols || vc.y >= rows do return {}, false
	top, bottom := vc.y, vc.y
	for top > 0 && vc.y - top < LINK_MAX_ROWS && row_wraps(gt, top - 1) do top -= 1
	for bottom < rows - 1 && bottom - vc.y < LINK_MAX_ROWS && row_wraps(gt, bottom) do bottom += 1
	n := (bottom - top + 1) * cols
	cells := make([]Link_Cell, n, context.temp_allocator)
	for y in top ..= bottom do link_row_read(gt, y, cells[(y - top) * cols:][:cols])
	at := (vc.y - top) * cols + vc.x
	lo, hi, url, osc8, is_file, line, anchor, ok := link_in_cells(cells, at, cwd, allow_files)
	if !ok do return {}, false
	l := core.Term_Link{
		url     = url,
		a       = {lo % cols, top + lo / cols},
		b       = {hi % cols, top + hi / cols},
		osc8    = osc8,
		is_file = is_file,
		line    = line,
		anchor  = anchor,
	}
	if osc8 && !is_file do link_segments(&l, gt, cols, rows, vc.y, cells[at].uri)
	return l, true
}

@(private = "file")
term_tab_cwd :: proc(gt: gh.Terminal, tab_id: u64) -> string {
	if tab_id == 0 || core.id_machine(tab_id) != 0 do return ""
	// Prefer live OSC 7 working directory reported by the shell (tracks `cd` inside a shell tab).
	if gt != nil {
		if pwd := core.gt_string(gt, .Pwd); pwd != "" {
			if core.ascii_prefix(pwd, "file://") {
				if p, _, _, pok := core.file_url_parse(pwd, context.temp_allocator); pok && p != "" && !core.term_file_precheck_refused(p) do return p
			} else if filepath.is_abs(pwd) && !core.term_file_precheck_refused(pwd) {
				return pwd
			}
		}
	}
	s, tab, _ := find_tab(tab_id) // the replica (state_view.odin)
	if tab != nil && tab.cwd != "" do return tab.cwd
	if s != nil && s.cwd != "" do return s.cwd
	return ""
}

// The link under the pointer (framebuffer px) in t's grid; none in the padding.
term_link_at :: proc(t: ^Term_View, mx, my: f32) -> (core.Term_Link, bool) {
	if t == nil || t.gt == nil || t.cols == 0 || !in_pane(t, mx, my) do return {}, false
	fx := (mx - t.x - term_pad()) / font.cell_w
	fy := (my - t.y - term_pad()) / font.cell_h
	if fx < 0 || fy < 0 do return {}, false
	tab_id := term_tab_id(t)
	allow_files := core.id_machine(tab_id) == 0
	cwd := allow_files ? term_tab_cwd(t.gt, tab_id) : ""
	return term_link_at_cell(t.gt, int(t.cols), int(t.rows), {int(fx), int(fy)}, cwd, allow_files)
}

// ---- hover: ⌘ held over a link ----

link_cmd_held: bool // ⌘ is down now (term_links_event); the underline and tip show only then
@(private = "file")
link_cursor: bool // the hand is ours (a link under the pointer)

// Every input event, first (before fields, menus and sheets take keys): ⌘
// going down or up, and the modifiers mouse events carry. The window losing
// focus lets ⌘ go (its release goes to another app).
term_links_event :: proc(e: ^sapp.Event) {
	held := link_cmd_held
	#partial switch e.type {
	case .KEY_DOWN, .KEY_UP:
		if e.key_code == .LEFT_SUPER || e.key_code == .RIGHT_SUPER do held = e.type == .KEY_DOWN
		else do held = e.modifiers & sapp.MODIFIER_SUPER != 0
	case .MOUSE_MOVE, .MOUSE_DOWN, .MOUSE_UP, .MOUSE_SCROLL:
		held = e.modifiers & sapp.MODIFIER_SUPER != 0
	case .UNFOCUSED, .MOUSE_LEAVE:
		held = false
	}
	if held == link_cmd_held do return
	link_cmd_held = held
	term_links_frame()
}

// Looks up the link under pt (framebuffer px; outside the pane: none) if
// anything it depends on changed. Called before the layout and from input
// events, never while drawing: the tip and the underline only read t.link.
// True if a link is under the pointer.
term_link_tick :: proc(t: ^Term_View, pt: [2]f32) -> bool {
	if t == nil do return false
	sb: gh.Scrollbar
	if t.gt != nil do gh.terminal_get(t.gt, .Scrollbar, &sb)
	key := core.Link_Key{at = pt, pane = {t.x, t.y}, bytes = int(t.offset), offset = sb.offset, cols = t.cols, rows = t.rows, cmd = link_cmd_held}
	if t.link_scanned && key == t.link_key do return t.link_on
	t.link_key = key
	t.link_scanned = true
	t.link_at = pt
	l, ok := core.Term_Link{}, false
	if link_cmd_held {
		t.link_scans += 1
		l, ok = term_link_at(t, pt.x, pt.y)
	}
	if !ok {
		if t.link_on {
			term_link_clear(t)
			t.link_scanned = true // cleared for this key
			app.redraw = true
		}
		return false
	}
	if !t.link_on || t.link.url != l.url || t.link.a != l.a || t.link.b != l.b || t.link.is_file != l.is_file || t.link.line != l.line || t.link.anchor != l.anchor || t.link.nsegs != l.nsegs || t.link.segs != l.segs {
		delete(t.link.url)
		delete(t.link.anchor)
		t.link = l
		t.link.url = strings.clone(l.url)
		t.link.anchor = l.anchor != "" ? strings.clone(l.anchor) : ""
		t.link_on = true
		t.changed = true
		app.redraw = true
	}
	return true
}

term_link_clear :: proc(t: ^Term_View) {
	t.link_scanned = false
	if !t.link_on do return
	delete(t.link.url)
	delete(t.link.anchor)
	t.link = {}
	t.link_on = false
	t.changed = true
}

// Before each layout and after pointer or ⌘ changes: the terminal on screen
// looks up the link under the pointer (only while the pointer is over it);
// every other terminal has none. The pointer becomes a hand over one.
term_links_frame :: proc() {
	hp := pane_at(app.pointer.x, app.pointer.y)
	if hp == nil do hp = core.focused_pane()
	t := pane_view(hp) // the terminal of the pane under the pointer (pane_geometry.odin)
	p := app.pointer
	none := [2]f32{-1e9, -1e9}
	on := false
	if t != nil && term_link_tick(t, over_overlay() ? none : p) do on = true
	for _, x in term_views do if x != t && x.link_on do term_link_clear(x)
	if on {
		link_cursor = true
		if sapp.get_mouse_cursor() != .POINTING_HAND do sapp.set_mouse_cursor(.POINTING_HAND)
	} else if link_cursor {
		link_cursor = false
		// back to the text cursor only over a terminal's text (elsewhere the chrome sets it)
		over := t != nil && in_pane(t, p.x, p.y)
		if over && !over_overlay() && sapp.get_mouse_cursor() == .POINTING_HAND do sapp.set_mouse_cursor(.IBEAM)
	}
}

// The tab a terminal belongs to (0: none).
term_tab_id :: proc(t: ^Term_View) -> u64 {return t.tab_id}

// Opens a file link from tab_id's terminal inside Deckhand via Show_File in that session.
term_link_open_file :: proc(tab_id: u64, path: string, line: int, anchor: string) {
	if core.term_file_precheck_refused(path) || core.term_file_refused(path) do return
	s, _, _ := find_tab(tab_id) // the replica (state_view.odin)
	sid := s != nil ? s.id : 0
	ui_do(core.Show_File{path = path, line = line, anchor = anchor, session = sid})
}

// A press in a terminal pane on a link: ⌘-click opens web links in the default
// browser (⇧⌘: in a browser tab of the session) and local file links inside
// Deckhand; right-click or ⌃-click (without ⌘) opens its menu. True if taken
// (the program and the selection never see it).
term_link_mouse_down :: proc(t: ^Term_View, e: ^sapp.Event) -> bool {
	// taken only as ⌘-click (open) or right-click / ⌃-click (the menu, as a
	// right click everywhere on macOS); ⌃⌘-click and anything else stay the
	// program's (or the selection's)
	cmd := e.modifiers & sapp.MODIFIER_SUPER != 0
	ctrl := e.modifiers & sapp.MODIFIER_CTRL != 0
	open_click := e.mouse_button == .LEFT && cmd && !ctrl
	menu_click := !cmd && (e.mouse_button == .RIGHT || (e.mouse_button == .LEFT && ctrl))
	if !open_click && !menu_click do return false
	l, ok := term_link_at(t, e.mouse_x, e.mouse_y)
	if !ok do return false
	tab_id := term_tab_id(t)
	if tab_id == 0 do return false
	if menu_click {
		menu_open(Menu_Term_Link{tab_id = tab_id, url = l.url, is_file = l.is_file, line = l.line, anchor = l.anchor}, {e.mouse_x, e.mouse_y})
		return true
	}
	if l.is_file {
		term_link_open_file(tab_id, l.url, l.line, l.anchor)
		app.redraw = true
		return true
	}
	ui_do(core.Terminal_Link{tab_id = tab_id, url = l.url, external = e.modifiers & sapp.MODIFIER_SHIFT == 0})
	app.redraw = true
	return true
}

// Draws the hovered link's underline (inside term_draw).
term_link_draw :: proc(t: ^Term_View, ox, oy: f32, col: core.Rgba) {
	// only reads: term_link_tick looked it up before the layout
	if !t.link_on || !link_cmd_held do return
	l := &t.link
	lt := max(font.line_thick, 1)
	if l.nsegs > 0 {
		for sg in l.segs[:l.nsegs] do draw_rect(ox + f32(sg.x0) * font.cell_w, oy + f32(sg.y) * font.cell_h + font.underline_y, f32(sg.x1 - sg.x0 + 1) * font.cell_w, lt, col)
		return
	}
	for y in l.a.y ..= l.b.y {
		x0 := y == l.a.y ? l.a.x : 0
		x1 := y == l.b.y ? l.b.x : int(t.cols) - 1
		draw_rect(ox + f32(x0) * font.cell_w, oy + f32(y) * font.cell_h + font.underline_y, f32(x1 - x0 + 1) * font.cell_w, lt, col)
	}
}

@(private = "file")
file_link_display :: proc(path: string, line: int, anchor: string) -> string {
	shown := core.fs_display(path)
	if line > 0 do return fmt.tprintf("%s:%d", shown, line)
	if anchor != "" do return fmt.tprintf("%s#%s", shown, anchor)
	return shown
}

@(private = "file")
term_file_revealable :: proc(path: string) -> bool {
	if path == "" do return false
	rp := core.fs_real(path)
	for p in state.projects {
		if p.machine != 0 || p.cwd == "" do continue
		root := core.fs_real(p.cwd)
		if root == "" do continue
		if core.within(rp, root) && !core.fs_in_git(rp[len(root):]) do return true
	}
	return core.settings_revealable(path)
}

// The tip with the hovered link's URL or file path, at the pane's bottom left
// (top left when the pointer is down there). In the overlay layer (main.odin
// draws "linktip" above the terminals).
term_link_tip_layout :: proc() {
	t: ^Term_View
	for x in views_on_screen() do if x != nil && x.link_on {
		t = x
		break
	}
	if t == nil || menu.open || !link_cmd_held do return
	th := theme()
	// a copy for this frame: the layout's text outlives any change to t.link
	raw := t.link.is_file ? file_link_display(t.link.url, t.link.line, t.link.anchor) : t.link.url
	pad := term_pad()
	max_tip_w := max(t.w - 2 * pad, px(40))
	text := strings.clone(clip(link_label(raw, LINK_TIP_MAX), max(max_tip_w - px(2 * SP_2), px(24)), FONT_UI_SMALL), context.temp_allocator)
	x := t.x + pad
	y := t.y + t.h - pad - px(TIP_H)
	if t.link_at.y > y - font.cell_h do y = t.y + pad
	if clay.UI(clay.ID("linktip"))({
		layout = {sizing = {clay.SizingFit({max = max_tip_w}), clay.SizingFixed(px(TIP_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		floating = {attachTo = .Root, offset = {x, y}, zIndex = Z_TOOLTIP},
	}) {
		clay.TextDynamic(text, txt_single(th.text, FONT_UI_SMALL))
	}
}

// ---- the right-click menu ----

Menu_Term_Link :: struct {
	tab_id:  u64,
	url:     string, // owned by the menu
	is_file: bool,
	line:    int,
	anchor:  string, // owned by the menu
}

term_link_menu_items :: proc(m: Menu_Term_Link, items: ^[dynamic]core.Menu_Item) {
	if m.is_file {
		shown := strings.clone(link_label(file_link_display(m.url, m.line, m.anchor), 80), context.temp_allocator)
		append(items, core.Menu_Item{label = shown, note = true})
		append(items, core.Menu_Item{sep = true})
		s, _, _ := find_tab(m.tab_id) // the replica (state_view.odin)
		sid := s != nil ? s.id : 0
		append(items, core.Menu_Item{label = "Open in Deckhand", keys = "⌘-click", cmd = core.Show_File{path = m.url, line = m.line, anchor = m.anchor, session = sid}})
		if term_file_revealable(m.url) {
			append(items, core.Menu_Item{label = "Reveal in Finder", cmd = core.Reveal_In_Finder{path = m.url}})
		}
		append(items, core.Menu_Item{label = "Copy path", copy = m.url})
		return
	}
	shown := strings.clone(link_label(m.url, 80), context.temp_allocator)
	append(items, core.Menu_Item{label = shown, note = true})
	append(items, core.Menu_Item{sep = true})
	mail := core.ascii_prefix(m.url, "mailto:")
	append(items, core.Menu_Item{label = "Open link", keys = "⌘-click", cmd = core.Terminal_Link{tab_id = m.tab_id, url = m.url, external = true}})
	if !mail && term_link_tab_possible(m.tab_id) do append(items, core.Menu_Item{label = "Open in browser tab", keys = "⇧⌘-click", cmd = core.Terminal_Link{tab_id = m.tab_id, url = m.url}})
	append(items, core.Menu_Item{label = "Copy link", copy = m.url})
}

// ---- the command ----

// Whether http(s) links can open in Deckhand's own browser.
@(private = "file")
browser_usable :: proc() -> bool {return CEF_BUILT_IN && cef_state != .Failed}

// Whether a link from tab_id's terminal can open in a browser tab (the menu's Open in browser
// tab): Deckhand's browser works, and the terminal is neither Home's (Atlas's: no browser tabs)
// nor another machine's (its browser tabs run in that machine's own window). Where it cannot,
// ⇧⌘-click is the command without external all the same: the core falls back as it decides.
term_link_tab_possible :: proc(tab_id: u64) -> bool {
	if !browser_usable() || core.id_machine(tab_id) != 0 do return false
	s, _, _ := find_tab(tab_id) // the replica (state_view.odin)
	return s != nil
}

// The window's part of terminal_link (the core checked the tab and the URL: tabhost_route.odin): an
// http(s) link opens in a browser tab of the terminal's session when Deckhand's browser works,
// under tab_id (the core adds its record). Refused: the core opens it in the default browser.
term_link_apply :: proc(c: core.Terminal_Link, caller: core.Caller, tab_id: u64) -> (core.Result, bool) {
	if tab_id == 0 || !browser_usable() do return {error = "no browser here", data = `{"code":"no_browser"}`}, false
	browser_attach(tab_id, c.url)
	return {ok = true, created_id = tab_id}, true
}
