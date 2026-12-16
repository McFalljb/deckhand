package main

// Editor tabs: one Editor per open file, keyed by tab id (runtime, like
// terminals; State holds the tab and its path). This file is the editing
// model: cursor and selection, edits through one primitive (ed_replace) that
// feeds undo, the syntax tree and the git gutter, and the moves the keys
// and mouse use. No window calls: editor_view.odin turns input into these
// and draws; editor_file.odin loads, saves and follows the file on disk.
//
// Positions are byte offsets on UTF-8 boundaries. A '\r\n' line end is one
// step for the cursor. Agents see lines and columns 1-based, columns in
// characters (code points).

import "core:slice"
import "core:strings"
import "core:time"
import "core:unicode"
import "core:unicode/utf8"
import "core"

EDITOR_CURSORS_MAX :: 500 // primary + secondary cursors cap

Ed_Cursor :: struct {
	pos:      int,
	anchor:   int,
	goal_col: int, // display column kept by up/down (-1 = none)
}

Edit_Kind :: enum u8 {
	Other, // paste, cut, indent, reload: never merged
	Typing,
	Delete_Back,
	Delete_Fwd,
}

Edit_Op :: struct {
	at:       int,
	removed:  string, // owned
	inserted: string, // owned
}

Undo_Group :: struct {
	id:           u64,
	kind:         Edit_Kind,
	ops:          [dynamic]Edit_Op,
	before:       [2]int, // anchor, cursor
	after:        [2]int,
	before_extra: []Ed_Cursor, // owned; nil for single-cursor edits
	after_extra:  []Ed_Cursor, // owned; nil for single-cursor edits
	last:         time.Tick,
}

UNDO_MAX :: 1000 // groups kept

Editor :: struct {
	tab_id:      u64,
	doc:         core.Doc_Id, // the core's document it is a view of (doc_client.odin; 0: none)
	path:        string, // absolute (owned)
	view:        core.Editor_View,
	buf:         Text_Buffer,
	cursor:        int,
	anchor:        int, // == cursor: no selection
	goal_col:      int, // display column kept by up/down (-1 = none)
	extra_cursors: [dynamic]Ed_Cursor, // secondary cursors, sorted & non-overlapping
	mc_search_pos: int, // next byte offset for ⌘D wrap-around search (-1 = from primary)
	// mouse: unit of the press (1 char, 2 word, 3 line) and what it selected
	unit:        int,
	unit_lo:     int,
	unit_hi:     int,
	dragging:    bool,
	// undo
	undo:        [dynamic]Undo_Group,
	redo:        [dynamic]Undo_Group,
	next_group:  u64,
	saved_group: u64, // top undo group id when the buffer matched the file
	break_group: bool, // the next edit starts a new undo group
	gen:         u64, // bumped by every change of the text
	// file format, detected at load and kept on save
	eol:         string, // "\n" or "\r\n" for new lines
	indent_tabs: bool,
	indent_w:    int, // spaces per indent level (tab files: EDITOR_TAB_WIDTH)
	readonly:    bool,
	always_readonly: bool, // never editable (a Markdown tab's source): editor_reopen keeps readonly
	codex_view_only: bool, // Codex's hooks (core.codex_view_only): shown, never written
	refused:     string, // not shown: why (binary, too large, unreadable)
	image_tab:   bool, // an image's tab (image_view.odin): shown as a picture, or why not; never text
	img:         ^Image_View, // the picture, when it could be read
	img_stale:   bool, // the file is read and decoded at the next draw (image_ensure)
	// the file on disk (editor_file.odin)
	disk:        core.Disk_Stamp,
	disk_hash:   u64, // hash of the text on disk, as last read or written
	disk_text:   string, // the disk version while the banner shows (Compare)
	disk_refused: string, // the changed file cannot be shown (binary, huge, not a file): Reload says why
	disk_changed: bool, // changed on disk while the buffer was dirty: the banner shows
	missing:     bool, // deleted on disk (the buffer is kept)
	sx:          Syntax,
	sym_cache:   Symbol_Cache,
	git:         Git_Gutter,
	// view (editor_view.odin)
	top:         int, // first shown line
	top_sub:     int, // its first shown row (soft wrap)
	frac:        f32, // px of that row scrolled off the top
	scroll_x:    f32, // px (no wrap)
	wrap:        bool,
	modal_node:  u64, // bundled modal surface or code field, never a pane id
	modal_focus: string, // bar field; the window's focus still belongs to the dialog
	modal_preview: ^Md_View,
	wrap_initialized: bool,
	follow:      bool, // scroll so the cursor is visible at the next draw
	view_rows:   int, // text rows that fit (last draw)
	area:        Layout_Metrics, // where it was last drawn (mouse hits; editor_view.odin)
	area_drawn:  bool, // area is set
	find:        Find,
	bar:         Editor_Bar,
	last_edit:   time.Tick,
	notice:           string, // shown in the status line (a failed save); owned
	comment_file:     string, // cached relative path for code comments (owned)
	comment_file_of:  string, // e.path when comment_file was computed (owned)
	comment_file_tab: u64, // e.tab_id when comment_file was computed
	comment_file_ok:  bool,
	scratch:          [dynamic]u8,
	scratch_draw: [dynamic]u8,
	breaks:      [dynamic]int, // soft-wrap row starts of one line (drawing)
	scratch2:    [dynamic]u8,
}

editors: map[u64]^Editor

editor_of :: proc(tab_id: u64) -> ^Editor {return editors[tab_id] or_else nil}

// The current tab's editor (nil for other tabs).
tab_editor :: proc() -> ^Editor {
	if tab := core.active_tab(); tab != nil do return editor_of(tab.id)
	return nil
}

// The editor on screen (the focused pane's active tab).
active_editor :: proc() -> ^Editor {
	return tab_editor()
}

editor_dirty :: proc(e: ^Editor) -> bool {
	if e == nil || e.view != .File do return false
	// the views of one core document share it: its first view's history says (doc_client.odin)
	if p := doc_win_primary(e); p != nil && p != e do return top_group(p) != p.saved_group
	return top_group(e) != e.saved_group
}

@(private = "file")
top_group :: proc(e: ^Editor) -> u64 {return len(e.undo) > 0 ? e.undo[len(e.undo) - 1].id : 0}

editor_free :: proc(e: ^Editor) {
	md_view_free(e.modal_preview)
	doc_win_view_gone(e, close = false) // the core's document stays (its view goes with the tab: editor_drop)
	ed_outline_close_for(e)
	tb_destroy(&e.buf)
	syntax_close(&e.sx)
	editor_symbols_free(&e.sym_cache)
	clear_groups(&e.undo)
	clear_groups(&e.redo)
	delete(e.undo)
	delete(e.redo)
	delete(e.extra_cursors)
	delete(e.path)
	delete(e.refused)
	delete(e.disk_text)
	delete(e.disk_refused)
	delete(e.scratch)
	delete(e.scratch2)
	delete(e.scratch_draw)
	delete(e.breaks)
	delete(e.notice)
	delete(e.comment_file)
	delete(e.comment_file_of)
	git_gutter_free(&e.git)
	find_free(&e.find)
	image_free(e)
	free(e)
}

@(private = "file")
group_free :: proc(g: ^Undo_Group) {
	for op in g.ops {
		delete(op.removed)
		delete(op.inserted)
	}
	delete(g.ops)
	delete(g.before_extra)
	delete(g.after_extra)
}

@(private = "file")
clear_groups :: proc(list: ^[dynamic]Undo_Group) {
	for &g in list do group_free(&g)
	clear(list)
}

// ---- positions ----

ed_line_of :: proc(e: ^Editor, off: int) -> int {return tb_line_of(&e.buf, off)}

// (line, byte column) of off, 0-based: tree-sitter points.
ed_point :: proc(e: ^Editor, off: int) -> [2]int {
	l := tb_line_of(&e.buf, off)
	return {l, off - tb_line_start(&e.buf, l)}
}

// 1-based line and character column of off (agents, the status line).
ed_line_col :: proc(e: ^Editor, off: int) -> (line, col: int) {
	l := tb_line_of(&e.buf, off)
	s := tb_line_start(&e.buf, l)
	return l + 1, strings.rune_count(tb_slice(&e.buf, s, off - s, &e.scratch)) + 1
}

// The offset of a 1-based line and character column (clamped).
ed_offset_of :: proc(e: ^Editor, line, col: int) -> int {
	l := clamp(line - 1, 0, tb_line_count(&e.buf) - 1)
	s := tb_line_start(&e.buf, l)
	text := tb_line(&e.buf, l, &e.scratch)
	n := 0
	for _, i in text {
		if n >= col - 1 do return s + i
		n += 1
	}
	return s + len(text)
}

ed_selection :: proc(e: ^Editor) -> (lo, hi: int) {return min(e.cursor, e.anchor), max(e.cursor, e.anchor)}

ed_selected_text :: proc(e: ^Editor, allocator := context.temp_allocator) -> string {
	lo, hi := ed_selection(e)
	return tb_copy(&e.buf, lo, hi - lo, allocator)
}

// Display columns of a character: tabs are handled by the caller; wide
// (East Asian, emoji) 2, combining marks and joiners 0.
rune_cols :: proc(r: rune) -> int {
	switch {
	case r < 0x300:                                        return 1
	case r >= 0x300 && r <= 0x36f, r >= 0x1ab0 && r <= 0x1aff, r >= 0x1dc0 && r <= 0x1dff, r >= 0x20d0 && r <= 0x20ff, r >= 0xfe20 && r <= 0xfe2f, r == 0x200d, r >= 0xfe00 && r <= 0xfe0f, r >= 0xe0100 && r <= 0xe01ef:
		return 0
	case r >= 0x1100 && r <= 0x115f, r >= 0x2e80 && r <= 0xa4cf, r >= 0xac00 && r <= 0xd7a3, r >= 0xf900 && r <= 0xfaff, r >= 0xfe30 && r <= 0xfe4f, r >= 0xff00 && r <= 0xff60, r >= 0xffe0 && r <= 0xffe6, r >= 0x1f300 && r <= 0x1f64f, r >= 0x1f900 && r <= 0x1f9ff, r >= 0x20000 && r <= 0x3fffd:
		return 2
	}
	return 1
}

// Display column of byte offset `at` in a line's text (tabs to the next stop).
disp_col :: proc(line: string, at: int) -> int {
	col := 0
	for r, i in line {
		if i >= at do break
		col = r == '\t' ? (col / EDITOR_TAB_WIDTH + 1) * EDITOR_TAB_WIDTH : col + rune_cols(r)
	}
	return col
}

// Byte offset in a line's text nearest to display column `want` (a click,
// up/down): the boundary whose column is closest, left on ties.
byte_at_col :: proc(line: string, want: int) -> int {
	col := 0
	for r, i in line {
		next := r == '\t' ? (col / EDITOR_TAB_WIDTH + 1) * EDITOR_TAB_WIDTH : col + rune_cols(r)
		if next > want do return want - col <= next - want ? i : i + utf8.rune_size(r)
		col = next
	}
	return len(line)
}

// The next cursor stop after off: one character with its combining marks;
// '\r\n' is one step.
ed_next :: proc(e: ^Editor, off: int) -> int {
	if off >= tb_len(&e.buf) do return tb_len(&e.buf)
	if tb_byte(&e.buf, off) == '\r' && tb_byte(&e.buf, off + 1) == '\n' do return off + 2
	i := off
	for {
		s := tb_slice(&e.buf, i, 4, &e.scratch2)
		r, n := utf8.decode_rune(s)
		if n == 0 do return i
		if i > off && rune_cols(r) != 0 do return i
		i += n
		if i >= tb_len(&e.buf) do return i
		if r == '\n' do return i
	}
}

ed_prev :: proc(e: ^Editor, off: int) -> int {
	if off <= 0 do return 0
	if tb_byte(&e.buf, off - 1) == '\n' && off >= 2 && tb_byte(&e.buf, off - 2) == '\r' do return off - 2
	i := off
	for i > 0 {
		lo := max(0, i - 4)
		s := tb_slice(&e.buf, lo, i - lo, &e.scratch2)
		r, n := utf8.decode_last_rune(s)
		if n == 0 do n = 1
		i -= n
		if rune_cols(r) != 0 || r == '\n' do break
	}
	return i
}

// ---- multi-cursor helpers ----

Cursor_Entry :: struct {
	pos:      int,
	anchor:   int,
	goal_col: int,
	primary:  bool,
}

ed_has_extra_cursors :: proc(e: ^Editor) -> bool {
	return e != nil && len(e.extra_cursors) > 0
}

ed_cursor_count :: proc(e: ^Editor) -> int {
	if e == nil do return 0
	return 1 + len(e.extra_cursors)
}

ed_clear_extra_cursors :: proc(e: ^Editor) {
	if e == nil do return
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	e.break_group = true
	app.redraw = true
}

// All cursors (primary + secondary) sorted by ascending byte range (lo, hi).
ed_all_cursors_sorted :: proc(e: ^Editor, allocator := context.temp_allocator) -> []Cursor_Entry {
	n := 1 + len(e.extra_cursors)
	out := make([]Cursor_Entry, n, allocator)
	out[0] = {pos = e.cursor, anchor = e.anchor, goal_col = e.goal_col, primary = true}
	for c, i in e.extra_cursors {
		out[i + 1] = {pos = c.pos, anchor = c.anchor, goal_col = c.goal_col, primary = false}
	}
	slice.sort_by(out, proc(a, b: Cursor_Entry) -> bool {
		alo, ahi := min(a.pos, a.anchor), max(a.pos, a.anchor)
		blo, bhi := min(b.pos, b.anchor), max(b.pos, b.anchor)
		if alo != blo do return alo < blo
		if ahi != bhi do return ahi < bhi
		return a.primary && !b.primary
	})
	return out
}

// Sorts, clamps, deduplicates and merges overlapping cursors, writing them back
// to (e.cursor, e.anchor, e.goal_col) and e.extra_cursors (capped at EDITOR_CURSORS_MAX).
ed_normalize_cursors :: proc(e: ^Editor) {
	limit := tb_len(&e.buf)
	e.cursor = clamp(e.cursor, 0, limit)
	e.anchor = clamp(e.anchor, 0, limit)
	if len(e.extra_cursors) == 0 do return

	for &c in e.extra_cursors {
		c.pos = clamp(c.pos, 0, limit)
		c.anchor = clamp(c.anchor, 0, limit)
	}
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	merged := make([dynamic]Cursor_Entry, 0, len(all), context.temp_allocator)
	for cur in all {
		if len(merged) == 0 {
			append(&merged, cur)
			continue
		}
		prev := &merged[len(merged) - 1]
		plo, phi := min(prev.pos, prev.anchor), max(prev.pos, prev.anchor)
		clo, chi := min(cur.pos, cur.anchor), max(cur.pos, cur.anchor)
		p_empty := plo == phi
		c_empty := clo == chi
		// Two adjacent non-empty selections [0,3] and [3,6] stay distinct;
		// overlapping selections, identical carets, or a caret touching/inside a selection merge.
		overlaps := clo < phi || (clo == phi && (p_empty || c_empty))
		if overlaps {
			nlo, nhi := min(plo, clo), max(phi, chi)
			keep_rev := cur.primary ? (cur.pos < cur.anchor) : (prev.pos < prev.anchor)
			if keep_rev {
				prev.anchor, prev.pos = nhi, nlo
			} else {
				prev.anchor, prev.pos = nlo, nhi
			}
			if cur.primary {
				prev.primary = true
				prev.goal_col = cur.goal_col
			} else if !prev.primary {
				prev.goal_col = -1
			}
		} else {
			append(&merged, cur)
		}
	}

	clear(&e.extra_cursors)
	found_primary := false
	for m in merged {
		if m.primary && !found_primary {
			e.cursor, e.anchor, e.goal_col = m.pos, m.anchor, m.goal_col
			found_primary = true
		} else if len(e.extra_cursors) < EDITOR_CURSORS_MAX - 1 {
			append(&e.extra_cursors, Ed_Cursor{pos = m.pos, anchor = m.anchor, goal_col = m.goal_col})
		}
	}
	if !found_primary && len(merged) > 0 {
		e.cursor, e.anchor, e.goal_col = merged[0].pos, merged[0].anchor, merged[0].goal_col
		if len(e.extra_cursors) > 0 do ordered_remove(&e.extra_cursors, 0)
	}
}

// Identifier/word around off for ⌘D / ⇧⌘L: prefers word runes at or immediately before off.
@(private = "file")
ed_ident_word_at :: proc(e: ^Editor, off: int) -> (lo, hi: int) {
	l := tb_line_of(&e.buf, off)
	s := tb_line_start(&e.buf, l)
	text := tb_line(&e.buf, l, &e.scratch)
	if len(text) == 0 do return off, off
	at := clamp(off - s, 0, len(text))
	hit := -1
	if at < len(text) {
		r, _ := utf8.decode_rune(text[at:])
		if core.is_word_rune(r) do hit = at
	}
	if hit < 0 && at > 0 {
		r, n := utf8.decode_last_rune(text[:at])
		if core.is_word_rune(r) do hit = at - n
	}
	if hit < 0 do return off, off
	a, b := hit, hit
	for a > 0 {
		r, n := utf8.decode_last_rune(text[:a])
		if !core.is_word_rune(r) do break
		a -= n
	}
	for b < len(text) {
		r, n := utf8.decode_rune(text[b:])
		if !core.is_word_rune(r) do break
		b += n
	}
	return s + a, s + b
}

// ⌘D: select the word under cursor if no selection, or add the next case-sensitive
// occurrence in the buffer (wrapping around and skipping already-selected matches).
ed_select_next_occurrence :: proc(e: ^Editor) -> bool {
	if e == nil || e.refused != "" || e.image_tab do return false
	lo, hi := ed_selection(e)
	if lo == hi && len(e.extra_cursors) == 0 {
		wlo, whi := ed_ident_word_at(e, e.cursor)
		if wlo == whi do return false
		e.anchor, e.cursor = wlo, whi
		e.goal_col = -1
		e.mc_search_pos = whi
		e.break_group = true
		e.follow = true
		app.redraw = true
		return true
	}
	// If multiple carets exist with no selection, select the word at each caret.
	if lo == hi {
		changed := false
		wlo, whi := ed_ident_word_at(e, e.cursor)
		if wlo != whi {
			e.anchor, e.cursor = wlo, whi
			changed = true
		}
		for &c in e.extra_cursors {
			if c.pos == c.anchor {
				clo, chi := ed_ident_word_at(e, c.pos)
				if clo != chi {
					c.anchor, c.pos = clo, chi
					changed = true
				}
			}
		}
		if changed {
			ed_normalize_cursors(e)
			e.goal_col = -1
			e.mc_search_pos = -1
			e.break_group = true
			e.follow = true
			app.redraw = true
		}
		return changed
	}
	if 1 + len(e.extra_cursors) >= EDITOR_CURSORS_MAX do return false
	needle := tb_copy(&e.buf, lo, hi - lo, context.temp_allocator)
	if len(needle) == 0 do return false

	already_selected :: proc(e: ^Editor, mlo, mhi: int) -> bool {
		plo, phi := ed_selection(e)
		if mlo < phi && mhi > plo do return true
		for c in e.extra_cursors {
			clo, chi := min(c.pos, c.anchor), max(c.pos, c.anchor)
			if mlo < chi && mhi > clo do return true
		}
		return false
	}

	buf_len := tb_len(&e.buf)
	start := hi
	if len(e.extra_cursors) > 0 && e.mc_search_pos >= 0 && e.mc_search_pos <= buf_len {
		start = e.mc_search_pos
	}
	// Search [start, buf_len), then wrap around to [0, start).
	at := start
	wrapped := false
	for {
		m := tb_find(&e.buf, needle, at, &e.scratch)
		if m < 0 {
			if wrapped || start == 0 do return false
			wrapped = true
			at = 0
			continue
		}
		if wrapped && m >= start do return false
		mhi := m + len(needle)
		if !already_selected(e, m, mhi) {
			append(&e.extra_cursors, Ed_Cursor{anchor = m, pos = mhi, goal_col = -1})
			ed_normalize_cursors(e)
			e.mc_search_pos = mhi
			e.break_group = true
			e.follow = true
			app.redraw = true
			return true
		}
		at = mhi
		if wrapped && at >= start do return false
	}
}

// ⇧⌘L: select all case-sensitive occurrences of the current selection (or word under cursor).
ed_select_all_occurrences :: proc(e: ^Editor) -> int {
	if e == nil || e.refused != "" || e.image_tab do return 0
	lo, hi := ed_selection(e)
	if lo == hi {
		wlo, whi := ed_ident_word_at(e, e.cursor)
		if wlo == whi do return 0
		e.anchor, e.cursor = wlo, whi
		lo, hi = wlo, whi
	}
	needle := tb_copy(&e.buf, lo, hi - lo, context.temp_allocator)
	if len(needle) == 0 do return 0
	clear(&e.extra_cursors)
	at := 0
	for 1 + len(e.extra_cursors) < EDITOR_CURSORS_MAX {
		m := tb_find(&e.buf, needle, at, &e.scratch)
		if m < 0 do break
		mhi := m + len(needle)
		if !(m < hi && mhi > lo) {
			append(&e.extra_cursors, Ed_Cursor{anchor = m, pos = mhi, goal_col = -1})
		}
		at = mhi
	}
	ed_normalize_cursors(e)
	e.goal_col = -1
	e.mc_search_pos = -1
	e.break_group = true
	e.follow = true
	app.redraw = true
	return 1 + len(e.extra_cursors)
}

// ⌥Click: add a cursor at off, or remove an existing cursor if clicking directly on one
// (always keeping at least 1 cursor).
ed_toggle_cursor_at :: proc(e: ^Editor, off: int) {
	if e == nil || e.refused != "" || e.image_tab do return
	o := clamp(off, 0, tb_len(&e.buf))
	// Check secondary cursors first.
	for c, i in e.extra_cursors {
		clo, chi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if o >= clo && o <= chi {
			ordered_remove(&e.extra_cursors, i)
			e.mc_search_pos = -1
			e.break_group = true
			app.redraw = true
			return
		}
	}
	// Check primary cursor (only remove if at least one secondary exists to take over).
	plo, phi := ed_selection(e)
	if o >= plo && o <= phi {
		if len(e.extra_cursors) > 0 {
			c := e.extra_cursors[0]
			e.cursor, e.anchor, e.goal_col = c.pos, c.anchor, c.goal_col
			ordered_remove(&e.extra_cursors, 0)
			e.mc_search_pos = -1
			e.break_group = true
			app.redraw = true
		}
		return
	}
	if 1 + len(e.extra_cursors) >= EDITOR_CURSORS_MAX do return
	append(&e.extra_cursors, Ed_Cursor{pos = o, anchor = o, goal_col = -1})
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.break_group = true
	app.redraw = true
}

// ⌥⌘↑ (dir = -1) / ⌥⌘↓ (dir = +1): add a cursor on the line above the topmost
// or below the bottommost cursor, preserving display column.
ed_add_cursor_vertical :: proc(e: ^Editor, dir: int) -> bool {
	if e == nil || e.refused != "" || e.image_tab do return false
	if dir == 0 || 1 + len(e.extra_cursors) >= EDITOR_CURSORS_MAX do return false
	// Find extreme cursor (topmost for dir < 0, bottommost for dir > 0).
	ext_idx := -1 // -1 = primary, >= 0 = index into extra_cursors
	ext_pos := e.cursor
	ext_line := tb_line_of(&e.buf, ext_pos)
	ext_col := e.goal_col
	for c, i in e.extra_cursors {
		cl := tb_line_of(&e.buf, c.pos)
		if (dir < 0 && cl < ext_line) || (dir > 0 && cl > ext_line) {
			ext_idx = i
			ext_pos = c.pos
			ext_line = cl
			ext_col = c.goal_col
		}
	}
	target := ext_line + dir
	if target < 0 || target >= tb_line_count(&e.buf) do return false
	if ext_col < 0 {
		ext_col = disp_col(tb_line(&e.buf, ext_line, &e.scratch), ext_pos - tb_line_start(&e.buf, ext_line))
		if ext_idx < 0 do e.goal_col = ext_col
		else do e.extra_cursors[ext_idx].goal_col = ext_col
	}
	ttext := tb_line(&e.buf, target, &e.scratch)
	new_off := tb_line_start(&e.buf, target) + byte_at_col(ttext, ext_col)
	append(&e.extra_cursors, Ed_Cursor{pos = new_off, anchor = new_off, goal_col = ext_col})
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.break_group = true
	app.redraw = true
	return true
}

// ---- edits ----

@(private = "file")
Batch_Edit :: struct {
	lo:       int,
	hi:       int,
	text:     string,
	new_pos:  int, // relative to lo
	new_anch: int, // relative to lo
	primary:  bool,
	goal_col: int,
}

// Applies non-overlapping edits (sorted in ascending byte order) back-to-front in ONE atomic undo group.
@(private = "file")
ed_apply_batch :: proc(e: ^Editor, edits: []Batch_Edit, kind: Edit_Kind) {
	if e.readonly || len(edits) == 0 do return
	before := [2]int{e.anchor, e.cursor}
	before_extra := len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil

	ops := make([dynamic]Edit_Op, 0, len(edits), context.temp_allocator)
	#reverse for ed in edits {
		lo, hi := clamp(ed.lo, 0, tb_len(&e.buf)), clamp(ed.hi, 0, tb_len(&e.buf))
		if lo > hi do lo, hi = hi, lo
		if lo == hi && ed.text == "" do continue
		removed := tb_copy(&e.buf, lo, hi - lo)
		apply_raw(e, lo, hi, ed.text)
		append(&ops, Edit_Op{at = lo, removed = removed, inserted = strings.clone(ed.text)})
	}
	if len(ops) == 0 {
		delete(before_extra)
		return
	}

	clear(&e.extra_cursors)
	delta := 0
	found_primary := false
	for ed in edits {
		base := ed.lo + delta
		npos := base + ed.new_pos
		nanch := base + ed.new_anch
		delta += len(ed.text) - (ed.hi - ed.lo)
		if ed.primary && !found_primary {
			e.cursor, e.anchor, e.goal_col = npos, nanch, ed.goal_col
			found_primary = true
		} else {
			append(&e.extra_cursors, Ed_Cursor{pos = npos, anchor = nanch, goal_col = ed.goal_col})
		}
	}
	if !found_primary && len(e.extra_cursors) > 0 {
		c := e.extra_cursors[0]
		e.cursor, e.anchor, e.goal_col = c.pos, c.anchor, c.goal_col
		ordered_remove(&e.extra_cursors, 0)
	}
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	record_multi(e, ops[:], kind, before, before_extra)
}

// The one way the text changes: replaces [lo, hi) with text, records undo,
// tells the syntax tree. kind decides undo merging.
ed_replace :: proc(e: ^Editor, lo, hi: int, text: string, kind := Edit_Kind.Other) {
	if e.readonly do return
	lo, hi := clamp(lo, 0, tb_len(&e.buf)), clamp(hi, 0, tb_len(&e.buf))
	if lo > hi do lo, hi = hi, lo
	if lo == hi && text == "" do return
	before := [2]int{e.anchor, e.cursor}
	before_extra := len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil
	removed := tb_copy(&e.buf, lo, hi - lo)
	apply_raw(e, lo, hi, text)
	e.cursor = lo + len(text)
	e.anchor = e.cursor
	e.mc_search_pos = -1
	record(e, Edit_Op{at = lo, removed = removed, inserted = strings.clone(text)}, kind, before, before_extra)
}

// The text change itself, with the syntax edit; no undo, no cursor.
@(private = "file")
apply_raw :: proc(e: ^Editor, lo, hi: int, text: string) {
	sp, op := ed_point(e, lo), ed_point(e, hi)
	tb_delete(&e.buf, lo, hi - lo)
	tb_insert(&e.buf, lo, text)
	np := ed_point(e, lo + len(text))
	syntax_edit(&e.sx, lo, hi, lo + len(text), sp, op, np)
	e.gen += 1
	e.last_edit = time.tick_now()
	e.git.stale = true
	e.follow = true
	app.redraw = true
	doc_win_local_edit(e, lo, hi, text) // a core document's view: the core and its other views get it (doc_client.odin)
}

@(private = "file")
record :: proc(e: ^Editor, op: Edit_Op, kind: Edit_Kind, before: [2]int, before_extra: []Ed_Cursor = nil) {
	clear_groups(&e.redo)
	now := time.tick_now()
	if !e.break_group && len(e.undo) > 0 && kind != .Other && before_extra == nil && len(e.extra_cursors) == 0 {
		g := &e.undo[len(e.undo) - 1]
		if g.before_extra == nil && g.after_extra == nil && len(g.ops) > 0 {
			last := g.ops[len(g.ops) - 1]
			joins := g.kind == kind && time.tick_diff(g.last, now) < EDITOR_UNDO_BURST
			switch kind {
			case .Typing:      joins = joins && op.at == last.at + len(last.inserted) && len(op.removed) == 0 && !strings.contains(op.inserted, "\n")
			case .Delete_Back: joins = joins && op.at + len(op.removed) == last.at && op.inserted == ""
			case .Delete_Fwd:  joins = joins && op.at == last.at && op.inserted == ""
			case .Other:       joins = false
			}
			if joins {
				append(&g.ops, op)
				g.after = {e.anchor, e.cursor}
				g.last = now
				return
			}
		}
	}
	e.break_group = false
	e.next_group += 1
	after_extra := len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil
	g := Undo_Group{
		id           = e.next_group,
		kind         = kind,
		before       = before,
		after        = {e.anchor, e.cursor},
		before_extra = before_extra,
		after_extra  = after_extra,
		last         = now,
	}
	append(&g.ops, op)
	append(&e.undo, g)
	if len(e.undo) > UNDO_MAX {
		group_free(&e.undo[0])
		ordered_remove(&e.undo, 0)
	}
}

@(private = "file")
record_multi :: proc(e: ^Editor, ops: []Edit_Op, kind: Edit_Kind, before: [2]int, before_extra: []Ed_Cursor) {
	clear_groups(&e.redo)
	now := time.tick_now()
	if !e.break_group && len(e.undo) > 0 && kind != .Other {
		g := &e.undo[len(e.undo) - 1]
		joins := g.kind == kind && time.tick_diff(g.last, now) < EDITOR_UNDO_BURST && len(g.after_extra) == len(before_extra) && len(e.extra_cursors) == len(before_extra)
		if joins {
			switch kind {
			case .Typing:
				for op in ops {
					if len(op.removed) > 0 || strings.contains(op.inserted, "\n") {
						joins = false
						break
					}
				}
			case .Delete_Back, .Delete_Fwd:
				for op in ops {
					if op.inserted != "" {
						joins = false
						break
					}
				}
			case .Other:
				joins = false
			}
		}
		if joins {
			for op in ops do append(&g.ops, op)
			delete(before_extra)
			delete(g.after_extra)
			g.after = {e.anchor, e.cursor}
			g.after_extra = len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil
			g.last = now
			return
		}
	}
	e.break_group = false
	e.next_group += 1
	g := Undo_Group{
		id           = e.next_group,
		kind         = kind,
		before       = before,
		after        = {e.anchor, e.cursor},
		before_extra = before_extra,
		after_extra  = len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil,
		last         = now,
	}
	for op in ops do append(&g.ops, op)
	append(&e.undo, g)
	if len(e.undo) > UNDO_MAX {
		group_free(&e.undo[0])
		ordered_remove(&e.undo, 0)
	}
}

// Another client's batch (a core document's doc.patch, or the edit of another view of the same
// document: doc_client.odin): ops sorted and not overlapping, on the text now. Carets and
// selections move with the text (at an insert right at one, it stays before), the scroll stays,
// and it is one undo step, as a reload is; a read-only view takes it too (it is the file's text).
ed_apply_remote :: proc(e: ^Editor, ops: []core.Doc_Op) {
	if len(ops) == 0 do return
	mp :: proc(p: int, ops: []core.Doc_Op) -> int {return core.doc_pos_map(p, ops, false, true)}
	before := [2]int{e.anchor, e.cursor}
	before_extra := len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil
	a, c := mp(e.anchor, ops), mp(e.cursor, ops)
	for &x in e.extra_cursors do x.pos, x.anchor, x.goal_col = mp(x.pos, ops), mp(x.anchor, ops), -1
	follow := e.follow
	rec := make([dynamic]Edit_Op, 0, len(ops), context.temp_allocator)
	#reverse for o in ops {
		removed := tb_copy(&e.buf, o.at, o.del)
		apply_raw(e, o.at, o.at + o.del, o.ins)
		append(&rec, Edit_Op{at = o.at, removed = removed, inserted = strings.clone(o.ins)})
	}
	e.anchor, e.cursor = a, c
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.follow = follow
	e.mc_search_pos = -1
	e.break_group = true
	record_multi(e, rec[:], .Other, before, before_extra)
	e.break_group = true
}

ed_undo :: proc(e: ^Editor) -> bool {
	if len(e.undo) == 0 || e.readonly do return false
	g := pop(&e.undo)
	#reverse for op in g.ops do apply_raw(e, op.at, op.at + len(op.inserted), op.removed)
	e.anchor, e.cursor = g.before[0], g.before[1]
	e.goal_col = -1
	clear(&e.extra_cursors)
	for c in g.before_extra do append(&e.extra_cursors, c)
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	append(&e.redo, g)
	e.break_group = true
	return true
}

ed_redo :: proc(e: ^Editor) -> bool {
	if len(e.redo) == 0 || e.readonly do return false
	g := pop(&e.redo)
	for op in g.ops do apply_raw(e, op.at, op.at + len(op.removed), op.inserted)
	e.anchor, e.cursor = g.after[0], g.after[1]
	e.goal_col = -1
	clear(&e.extra_cursors)
	for c in g.after_extra do append(&e.extra_cursors, c)
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	append(&e.undo, g)
	e.break_group = true
	return true
}

// Forgets undo history (reload of a huge file, a fresh load).
ed_clear_history :: proc(e: ^Editor) {
	clear_groups(&e.undo)
	clear_groups(&e.redo)
	e.saved_group = 0
	e.break_group = true
}

// Line breaks in text become the file's own line ending.
ed_normalize_eol :: proc(e: ^Editor, text: string) -> string {
	if !strings.contains_any(text, "\r\n") do return text
	t, _ := strings.replace_all(text, "\r\n", "\n", context.temp_allocator)
	t, _ = strings.replace_all(t, "\r", "\n", context.temp_allocator)
	if e.eol != "\n" do t, _ = strings.replace_all(t, "\n", e.eol, context.temp_allocator)
	return t
}

// Typed or pasted text over the selection(s).
ed_insert :: proc(e: ^Editor, text: string, kind := Edit_Kind.Typing) {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_selection(e)
		k := kind
		if lo != hi do k = .Other
		ed_replace(e, lo, hi, ed_normalize_eol(e, text), k)
		e.goal_col = -1
		return
	}
	if e.readonly do return
	norm := ed_normalize_eol(e, text)
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	k := kind
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo != hi do k = .Other
		edits[i] = {lo = lo, hi = hi, text = norm, new_pos = len(norm), new_anch = len(norm), primary = c.primary, goal_col = -1}
	}
	ed_apply_batch(e, edits, k)
}

// Paste: when multiple cursors are active and pasted line count equals cursor count,
// distributes one line per cursor (preserving trailing line endings on whole-line pastes);
// otherwise pastes the full text at every cursor.
ed_paste :: proc(e: ^Editor, text: string) {
	if e.readonly do return
	if len(e.extra_cursors) == 0 {
		ed_insert(e, text, .Other)
		return
	}
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	// Normalize line endings to \n to count pasted lines.
	lf, _ := strings.replace_all(text, "\r\n", "\n", context.temp_allocator)
	lf, _ = strings.replace_all(lf, "\r", "\n", context.temp_allocator)
	has_eol := strings.has_suffix(lf, "\n")
	body := has_eol ? lf[:len(lf) - 1] : lf
	lines := strings.split(body, "\n", context.temp_allocator)
	distribute := len(lines) == len(all)
	full := distribute ? "" : ed_normalize_eol(e, text)
	eol := e.eol != "" ? e.eol : "\n"
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		ins: string
		if distribute {
			ins = has_eol ? strings.concatenate({lines[i], eol}, context.temp_allocator) : lines[i]
		} else {
			ins = full
		}
		edits[i] = {lo = lo, hi = hi, text = ins, new_pos = len(ins), new_anch = len(ins), primary = c.primary, goal_col = -1}
	}
	ed_apply_batch(e, edits, .Other)
}

// Copy text across all cursors (single cursor: selection or whole line;
// multi-cursor: joins each cursor's selection with "\n", or when none selected,
// copies each distinct cursor line with its trailing newline).
ed_copy_text :: proc(e: ^Editor, allocator := context.temp_allocator) -> string {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_copy_range(e)
		return tb_copy(&e.buf, lo, hi - lo, allocator)
	}
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	any_sel := false
	for c in all do if c.pos != c.anchor { any_sel = true; break }
	sb := strings.builder_make(allocator)
	if any_sel {
		for c, i in all {
			if i > 0 do strings.write_byte(&sb, '\n')
			lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
			if hi > lo do strings.write_string(&sb, tb_copy(&e.buf, lo, hi - lo, context.temp_allocator))
		}
		return strings.to_string(sb)
	}
	eol := e.eol != "" ? e.eol : "\n"
	prev_line := -1
	for c in all {
		l := tb_line_of(&e.buf, c.pos)
		if l == prev_line do continue
		prev_line = l
		strings.write_string(&sb, tb_line(&e.buf, l, &e.scratch))
		strings.write_string(&sb, eol)
	}
	return strings.to_string(sb)
}

// Cut across all cursors (one atomic undo group); returns the copied clipboard text.
ed_cut :: proc(e: ^Editor, allocator := context.temp_allocator) -> string {
	if e.readonly do return ""
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_copy_range(e)
		copied := tb_copy(&e.buf, lo, hi - lo, allocator)
		ed_replace(e, lo, hi, "", .Other)
		return copied
	}
	copied := ed_copy_text(e, allocator)
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	any_sel := false
	for c in all do if c.pos != c.anchor { any_sel = true; break }
	edits := make([dynamic]Batch_Edit, 0, len(all), context.temp_allocator)
	for c in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if !any_sel do lo, hi = ed_line_at(e, c.pos)
		if len(edits) > 0 && (lo < edits[len(edits) - 1].hi || (!any_sel && lo == edits[len(edits) - 1].lo && hi == edits[len(edits) - 1].hi)) {
			edits[len(edits) - 1].hi = max(edits[len(edits) - 1].hi, hi)
			if c.primary do edits[len(edits) - 1].primary = true
		} else {
			append(&edits, Batch_Edit{lo = lo, hi = hi, text = "", new_pos = 0, new_anch = 0, primary = c.primary, goal_col = -1})
		}
	}
	ed_apply_batch(e, edits[:], .Other)
	return copied
}

ed_backspace :: proc(e: ^Editor) {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_selection(e)
		if lo != hi {
			ed_replace(e, lo, hi, "", .Other)
			return
		}
		if lo == 0 do return
		from := ed_prev(e, lo)
		// soft tabs: inside leading spaces, back to the previous indent stop
		if !e.indent_tabs {
			l := tb_line_of(&e.buf, lo)
			s := tb_line_start(&e.buf, l)
			head := tb_slice(&e.buf, s, lo - s, &e.scratch)
			if len(head) > 0 && strings.trim_left(head, " ") == "" {
				n := (len(head) - 1) % e.indent_w + 1
				from = lo - n
			}
		}
		ed_replace(e, from, lo, "", .Delete_Back)
		e.goal_col = -1
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	k := Edit_Kind.Delete_Back
	prev_hi := 0
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo != hi {
			k = .Other
		} else if lo > 0 {
			from := ed_prev(e, lo)
			if !e.indent_tabs {
				l := tb_line_of(&e.buf, lo)
				s := tb_line_start(&e.buf, l)
				head := tb_slice(&e.buf, s, lo - s, &e.scratch)
				if len(head) > 0 && strings.trim_left(head, " ") == "" {
					n := (len(head) - 1) % e.indent_w + 1
					from = lo - n
				}
			}
			lo = max(from, prev_hi)
		}
		prev_hi = hi
		edits[i] = {lo = lo, hi = hi, text = "", new_pos = 0, new_anch = 0, primary = c.primary, goal_col = -1}
	}
	ed_apply_batch(e, edits, k)
}

ed_delete_forward :: proc(e: ^Editor) {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_selection(e)
		if lo != hi {
			ed_replace(e, lo, hi, "", .Other)
			return
		}
		ed_replace(e, lo, ed_next(e, lo), "", .Delete_Fwd)
		e.goal_col = -1
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	k := Edit_Kind.Delete_Fwd
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo != hi {
			k = .Other
		} else {
			hi = ed_next(e, lo)
			if i + 1 < len(all) {
				next_lo := min(all[i + 1].pos, all[i + 1].anchor)
				hi = min(hi, next_lo)
			}
		}
		edits[i] = {lo = lo, hi = hi, text = "", new_pos = 0, new_anch = 0, primary = c.primary, goal_col = -1}
	}
	ed_apply_batch(e, edits, k)
}

// Deletes from the cursor to `to` (word or line start/end), or the selection.
ed_delete_to :: proc(e: ^Editor, to: int) {
	lo, hi := ed_selection(e)
	if lo == hi do lo, hi = min(e.cursor, to), max(e.cursor, to)
	ed_replace(e, lo, hi, "", .Other)
	e.goal_col = -1
}

// Deletes word back (dir < 0) or forward (dir > 0) at every cursor (or each cursor's selection).
ed_delete_word :: proc(e: ^Editor, dir: int) {
	if len(e.extra_cursors) == 0 {
		ed_delete_to(e, ed_word_from(e, e.cursor, dir))
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([dynamic]Batch_Edit, 0, len(all), context.temp_allocator)
	for c in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo == hi {
			to := ed_word_from(e, c.pos, dir)
			lo, hi = min(c.pos, to), max(c.pos, to)
		}
		if len(edits) > 0 && lo < edits[len(edits) - 1].hi {
			edits[len(edits) - 1].hi = max(edits[len(edits) - 1].hi, hi)
			if c.primary do edits[len(edits) - 1].primary = true
		} else {
			append(&edits, Batch_Edit{lo = lo, hi = hi, text = "", new_pos = 0, new_anch = 0, primary = c.primary, goal_col = -1})
		}
	}
	ed_apply_batch(e, edits[:], .Other)
}

// Deletes to the start of the line at every cursor (⌘⌫), or each cursor's selection.
ed_delete_line_start :: proc(e: ^Editor) {
	if len(e.extra_cursors) == 0 {
		ed_delete_to(e, tb_line_start(&e.buf, tb_line_of(&e.buf, e.cursor)))
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([dynamic]Batch_Edit, 0, len(all), context.temp_allocator)
	for c in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo == hi {
			to := tb_line_start(&e.buf, tb_line_of(&e.buf, c.pos))
			lo, hi = min(c.pos, to), max(c.pos, to)
		}
		if len(edits) > 0 && lo < edits[len(edits) - 1].hi {
			edits[len(edits) - 1].hi = max(edits[len(edits) - 1].hi, hi)
			if c.primary do edits[len(edits) - 1].primary = true
		} else {
			append(&edits, Batch_Edit{lo = lo, hi = hi, text = "", new_pos = 0, new_anch = 0, primary = c.primary, goal_col = -1})
		}
	}
	ed_apply_batch(e, edits[:], .Other)
}

// Enter: a line break plus the current line's indentation, one level more
// after an opening bracket (or ':' in Python and YAML); between a bracket
// pair the closer moves to its own line.
ed_newline :: proc(e: ^Editor) {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_selection(e)
		l := tb_line_of(&e.buf, lo)
		s := tb_line_start(&e.buf, l)
		head := tb_slice(&e.buf, s, lo - s, &e.scratch)
		indent := head[:len(head) - len(strings.trim_left(head, " \t"))]
		indent = strings.clone(indent, context.temp_allocator)
		trimmed := strings.trim_right(head, " \t")
		last := len(trimmed) > 0 ? trimmed[len(trimmed) - 1] : 0
		opens := last == '{' || last == '(' || last == '['
		if last == ':' && e.sx.lang != nil && (e.sx.lang.name == "python" || e.sx.lang.name == "yaml") do opens = true
		next := tb_byte(&e.buf, hi)
		unit := ed_indent_unit(e)
		if opens && ((last == '{' && next == '}') || (last == '(' && next == ')') || (last == '[' && next == ']')) {
			inner := strings.concatenate({e.eol, indent, unit}, context.temp_allocator)
			text := strings.concatenate({inner, e.eol, indent}, context.temp_allocator)
			ed_replace(e, lo, hi, text, .Other)
			e.cursor = lo + len(inner)
			e.anchor = e.cursor
		} else {
			ed_replace(e, lo, hi, strings.concatenate({e.eol, indent, opens ? unit : ""}, context.temp_allocator), .Other)
		}
		e.goal_col = -1
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	unit := ed_indent_unit(e)
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		l := tb_line_of(&e.buf, lo)
		s := tb_line_start(&e.buf, l)
		head := tb_slice(&e.buf, s, lo - s, &e.scratch)
		indent := strings.clone(head[:len(head) - len(strings.trim_left(head, " \t"))], context.temp_allocator)
		trimmed := strings.trim_right(head, " \t")
		last := len(trimmed) > 0 ? trimmed[len(trimmed) - 1] : 0
		opens := last == '{' || last == '(' || last == '['
		if last == ':' && e.sx.lang != nil && (e.sx.lang.name == "python" || e.sx.lang.name == "yaml") do opens = true
		next := tb_byte(&e.buf, hi)
		if opens && ((last == '{' && next == '}') || (last == '(' && next == ')') || (last == '[' && next == ']')) {
			inner := strings.concatenate({e.eol, indent, unit}, context.temp_allocator)
			text := strings.concatenate({inner, e.eol, indent}, context.temp_allocator)
			edits[i] = {lo = lo, hi = hi, text = text, new_pos = len(inner), new_anch = len(inner), primary = c.primary, goal_col = -1}
		} else {
			text := strings.concatenate({e.eol, indent, opens ? unit : ""}, context.temp_allocator)
			edits[i] = {lo = lo, hi = hi, text = text, new_pos = len(text), new_anch = len(text), primary = c.primary, goal_col = -1}
		}
	}
	ed_apply_batch(e, edits, .Other)
}

ed_indent_unit :: proc(e: ^Editor) -> string {
	if e.indent_tabs do return "\t"
	return strings.repeat(" ", e.indent_w, context.temp_allocator)
}

// The lines a line-wise command (indent, comment) applies to: the
// selection's lines, not counting a last line the selection only touches at
// its start.
ed_selected_lines :: proc(e: ^Editor) -> (first, last: int) {
	return ed_range_lines(e, e.anchor, e.cursor)
}

@(private = "file")
ed_range_lines :: proc(e: ^Editor, a, b: int) -> (first, last: int) {
	lo, hi := min(a, b), max(a, b)
	first = tb_line_of(&e.buf, lo)
	last = tb_line_of(&e.buf, hi)
	if last > first && tb_line_start(&e.buf, last) == hi do last -= 1
	return
}

// Disjoint sorted line ranges covered by all cursors.
@(private = "file")
ed_all_line_ranges :: proc(e: ^Editor, allocator := context.temp_allocator) -> [][2]int {
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	out := make([dynamic][2]int, 0, len(all), allocator)
	for c in all {
		f, l := ed_range_lines(e, c.anchor, c.pos)
		if len(out) > 0 && f <= out[len(out) - 1][1] {
			out[len(out) - 1][1] = max(out[len(out) - 1][1], l)
		} else {
			append(&out, [2]int{f, l})
		}
	}
	return out[:]
}

// Replaces whole lines [first, last] with new text, keeping the selection
// on the same characters as far as it can (one undo step).
@(private = "file")
replace_lines :: proc(e: ^Editor, first, last: int, lines: []string) {
	s := tb_line_start(&e.buf, first)
	end := tb_line_end(&e.buf, last)
	// keep the old line ends: join with the file's ending, the last line's own stays
	text := strings.join(lines, e.eol, context.temp_allocator)
	a, c := e.anchor, e.cursor
	al, ac := ed_line_of(e, a), a - tb_line_start(&e.buf, ed_line_of(e, a))
	cl, ccol := ed_line_of(e, c), c - tb_line_start(&e.buf, ed_line_of(e, c))
	old_lens := make([]int, last - first + 1, context.temp_allocator)
	for i in first ..= last do old_lens[i - first] = tb_line_end(&e.buf, i) - tb_line_start(&e.buf, i)
	ed_replace(e, s, end, text, .Other)
	moved := len(text) - (end - s) // what a position after the lines moves by
	// map (line, col) through the change: the column shifts with the line's change at its start
	remap :: proc(e: ^Editor, line, col, first: int, old_lens: []int, lines: []string) -> int {
		if line < first || line - first >= len(lines) do return -1
		i := line - first
		delta := len(lines[i]) - old_lens[i]
		return tb_line_start(&e.buf, line) + clamp(col + delta, 0, len(lines[i]))
	}
	if na := remap(e, al, ac, first, old_lens, lines); na >= 0 do e.anchor = na
	else if a > end do e.anchor = a + moved // after the lines (Select all's end): moves with the text
	if nc := remap(e, cl, ccol, first, old_lens, lines); nc >= 0 do e.cursor = nc
	else if c > end do e.cursor = c + moved
	// a selection that started at a line start keeps starting there
	if ac == 0 && al >= first do e.anchor = tb_line_start(&e.buf, al)
	e.goal_col = -1
}

// Replaces multiple disjoint line ranges in one atomic undo group and remaps all cursors.
@(private = "file")
replace_line_ranges :: proc(e: ^Editor, ranges: [][2]int, new_lines: [][]string) {
	if e.readonly || len(ranges) == 0 do return
	before := [2]int{e.anchor, e.cursor}
	before_extra := len(e.extra_cursors) > 0 ? slice.clone(e.extra_cursors[:]) : nil

	all := ed_all_cursors_sorted(e, context.temp_allocator)
	Saved :: struct {
		al, ac, cl, cc: int,
		primary:        bool,
	}
	saved := make([]Saved, len(all), context.temp_allocator)
	for cur, i in all {
		al := ed_line_of(e, cur.anchor)
		cl := ed_line_of(e, cur.pos)
		saved[i] = {
			al      = al,
			ac      = cur.anchor - tb_line_start(&e.buf, al),
			cl      = cl,
			cc      = cur.pos - tb_line_start(&e.buf, cl),
			primary = cur.primary,
		}
	}

	line_deltas := make(map[int]int, len(ranges) * 2, context.temp_allocator)
	line_new_lens := make(map[int]int, len(ranges) * 2, context.temp_allocator)
	for rg, ri in ranges {
		for l in rg[0] ..= rg[1] {
			old_l := tb_line_end(&e.buf, l) - tb_line_start(&e.buf, l)
			new_l := len(new_lines[ri][l - rg[0]])
			line_deltas[l] = new_l - old_l
			line_new_lens[l] = new_l
		}
	}

	ops := make([dynamic]Edit_Op, 0, len(ranges), context.temp_allocator)
	#reverse for rg, ri in ranges {
		s := tb_line_start(&e.buf, rg[0])
		end := tb_line_end(&e.buf, rg[1])
		text := strings.join(new_lines[ri], e.eol, context.temp_allocator)
		removed := tb_copy(&e.buf, s, end - s)
		if removed == text {
			delete(removed)
			continue
		}
		apply_raw(e, s, end, text)
		append(&ops, Edit_Op{at = s, removed = removed, inserted = strings.clone(text)})
	}
	if len(ops) == 0 {
		delete(before_extra)
		return
	}

	remap_lc :: proc(e: ^Editor, line, col: int, deltas, new_lens: map[int]int, keep_zero: bool) -> int {
		if keep_zero && col == 0 do return tb_line_start(&e.buf, line)
		d, ok := deltas[line]
		if !ok do return tb_line_start(&e.buf, line) + col
		return tb_line_start(&e.buf, line) + clamp(col + d, 0, new_lens[line])
	}
	clear(&e.extra_cursors)
	found_primary := false
	for sv in saved {
		na := remap_lc(e, sv.al, sv.ac, line_deltas, line_new_lens, true)
		nc := remap_lc(e, sv.cl, sv.cc, line_deltas, line_new_lens, false)
		if sv.primary && !found_primary {
			e.anchor, e.cursor, e.goal_col = na, nc, -1
			found_primary = true
		} else {
			append(&e.extra_cursors, Ed_Cursor{anchor = na, pos = nc, goal_col = -1})
		}
	}
	ed_normalize_cursors(e)
	e.mc_search_pos = -1
	record_multi(e, ops[:], .Other, before, before_extra)
}

// Tab with a multi-line selection (or shift: always) indents/outdents lines.
ed_indent_lines :: proc(e: ^Editor, outdent: bool) {
	if len(e.extra_cursors) == 0 {
		first, last := ed_selected_lines(e)
		lines := make([]string, last - first + 1, context.temp_allocator)
		unit := ed_indent_unit(e)
		for i in first ..= last {
			t := strings.clone(tb_line(&e.buf, i, &e.scratch), context.temp_allocator)
			if outdent {
				switch {
				case strings.has_prefix(t, "\t"): t = t[1:]
				case:
					n := 0
					for n < len(t) && n < e.indent_w && t[n] == ' ' do n += 1
					t = t[n:]
				}
			} else if t != "" {
				t = strings.concatenate({unit, t}, context.temp_allocator)
			}
			lines[i - first] = t
		}
		replace_lines(e, first, last, lines)
		return
	}
	ranges := ed_all_line_ranges(e, context.temp_allocator)
	blocks := make([][]string, len(ranges), context.temp_allocator)
	unit := ed_indent_unit(e)
	for rg, ri in ranges {
		lines := make([]string, rg[1] - rg[0] + 1, context.temp_allocator)
		for l in rg[0] ..= rg[1] {
			t := strings.clone(tb_line(&e.buf, l, &e.scratch), context.temp_allocator)
			if outdent {
				switch {
				case strings.has_prefix(t, "\t"): t = t[1:]
				case:
					n := 0
					for n < len(t) && n < e.indent_w && t[n] == ' ' do n += 1
					t = t[n:]
				}
			} else if t != "" {
				t = strings.concatenate({unit, t}, context.temp_allocator)
			}
			lines[l - rg[0]] = t
		}
		blocks[ri] = lines
	}
	replace_line_ranges(e, ranges, blocks)
}

// Tab: indents the selected lines, or inserts one indent at the cursor(s)
// (spaces up to the next stop in space-indented files).
ed_tab :: proc(e: ^Editor) {
	if len(e.extra_cursors) == 0 {
		lo, hi := ed_selection(e)
		if lo != hi && tb_line_of(&e.buf, lo) != tb_line_of(&e.buf, hi) {
			ed_indent_lines(e, false)
			return
		}
		if e.indent_tabs {
			ed_insert(e, "\t", .Other)
			return
		}
		l := tb_line_of(&e.buf, lo)
		col := disp_col(tb_line(&e.buf, l, &e.scratch), lo - tb_line_start(&e.buf, l))
		n := e.indent_w - col % e.indent_w
		ed_insert(e, strings.repeat(" ", n, context.temp_allocator), .Other)
		return
	}
	if e.readonly do return
	all := ed_all_cursors_sorted(e, context.temp_allocator)
	for c in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		if lo != hi && tb_line_of(&e.buf, lo) != tb_line_of(&e.buf, hi) {
			ed_indent_lines(e, false)
			return
		}
	}
	if e.indent_tabs {
		ed_insert(e, "\t", .Other)
		return
	}
	edits := make([]Batch_Edit, len(all), context.temp_allocator)
	for c, i in all {
		lo, hi := min(c.pos, c.anchor), max(c.pos, c.anchor)
		l := tb_line_of(&e.buf, lo)
		col := disp_col(tb_line(&e.buf, l, &e.scratch), lo - tb_line_start(&e.buf, l))
		n := e.indent_w - col % e.indent_w
		sp := strings.repeat(" ", n, context.temp_allocator)
		edits[i] = {lo = lo, hi = hi, text = sp, new_pos = len(sp), new_anch = len(sp), primary = c.primary, goal_col = -1}
	}
	ed_apply_batch(e, edits, .Other)
}

// ⌘/: comments out the selected lines with the language's line comment, or
// uncomments them when every non-blank line already has it.
ed_toggle_comment :: proc(e: ^Editor) -> bool {
	lang := e.sx.lang
	if lang == nil do return false
	if len(e.extra_cursors) == 0 {
		first, last := ed_selected_lines(e)
		lines := make([]string, last - first + 1, context.temp_allocator)
		for i in first ..= last do lines[i - first] = strings.clone(tb_line(&e.buf, i, &e.scratch), context.temp_allocator)
		if lang.comment == "" {
			if lang.block[0] == "" || lang.block[1] == "" do return false
			// block comment around the lines (markdown, html, css)
			open, close := lang.block[0], lang.block[1]
			open_t, close_t := strings.trim_space(open), strings.trim_space(close)
			all := strings.has_prefix(strings.trim_left(lines[0], " \t"), open_t) && strings.has_suffix(strings.trim_right(lines[len(lines) - 1], " \t"), close_t)
			if all {
				l0 := lines[0]
				if i := strings.index(l0, open_t); i >= 0 {
					rest := l0[i + len(open_t):]
					lines[0] = strings.concatenate({l0[:i], strings.trim_prefix(rest, " ")}, context.temp_allocator)
				}
				ln := lines[len(lines) - 1]
				if j := strings.last_index(ln, close_t); j >= 0 {
					lines[len(lines) - 1] = strings.trim_right(ln[:j], " ")
				}
			} else {
				lines[0] = strings.concatenate({open, lines[0]}, context.temp_allocator)
				lines[len(lines) - 1] = strings.concatenate({lines[len(lines) - 1], close}, context.temp_allocator)
			}
			replace_lines(e, first, last, lines)
			return true
		}
		tok := lang.comment
		min_indent := max(int)
		all := true
		for t in lines {
			body := strings.trim_left(t, " \t")
			if body == "" do continue
			min_indent = min(min_indent, len(t) - len(body))
			if !strings.has_prefix(body, tok) do all = false
		}
		if min_indent == max(int) do return false // only blank lines
		for &t in lines {
			body := strings.trim_left(t, " \t")
			if body == "" do continue
			ind := len(t) - len(body)
			if all {
				rest := body[len(tok):]
				if strings.has_prefix(rest, " ") do rest = rest[1:]
				t = strings.concatenate({t[:ind], rest}, context.temp_allocator)
			} else {
				t = strings.concatenate({t[:min_indent], tok, " ", t[min_indent:]}, context.temp_allocator)
			}
		}
		replace_lines(e, first, last, lines)
		return true
	}
	ranges := ed_all_line_ranges(e, context.temp_allocator)
	blocks := make([][]string, len(ranges), context.temp_allocator)
	if lang.comment == "" {
		if lang.block[0] == "" || lang.block[1] == "" do return false
		open, close := lang.block[0], lang.block[1]
		open_t, close_t := strings.trim_space(open), strings.trim_space(close)
		all_commented := true
		for rg, ri in ranges {
			lines := make([]string, rg[1] - rg[0] + 1, context.temp_allocator)
			for l in rg[0] ..= rg[1] {
				lines[l - rg[0]] = strings.clone(tb_line(&e.buf, l, &e.scratch), context.temp_allocator)
			}
			if !(strings.has_prefix(strings.trim_left(lines[0], " \t"), open_t) && strings.has_suffix(strings.trim_right(lines[len(lines) - 1], " \t"), close_t)) {
				all_commented = false
			}
			blocks[ri] = lines
		}
		for &lines in blocks {
			if all_commented {
				l0 := lines[0]
				if i := strings.index(l0, open_t); i >= 0 {
					rest := l0[i + len(open_t):]
					lines[0] = strings.concatenate({l0[:i], strings.trim_prefix(rest, " ")}, context.temp_allocator)
				}
				ln := lines[len(lines) - 1]
				if j := strings.last_index(ln, close_t); j >= 0 {
					lines[len(lines) - 1] = strings.trim_right(ln[:j], " ")
				}
			} else {
				lines[0] = strings.concatenate({open, lines[0]}, context.temp_allocator)
				lines[len(lines) - 1] = strings.concatenate({lines[len(lines) - 1], close}, context.temp_allocator)
			}
		}
		replace_line_ranges(e, ranges, blocks)
		return true
	}
	tok := lang.comment
	all_commented := true
	any_nonblank := false
	for rg, ri in ranges {
		lines := make([]string, rg[1] - rg[0] + 1, context.temp_allocator)
		for l in rg[0] ..= rg[1] {
			t := strings.clone(tb_line(&e.buf, l, &e.scratch), context.temp_allocator)
			lines[l - rg[0]] = t
			body := strings.trim_left(t, " \t")
			if body != "" {
				any_nonblank = true
				if !strings.has_prefix(body, tok) do all_commented = false
			}
		}
		blocks[ri] = lines
	}
	if !any_nonblank do return false
	for &lines in blocks {
		min_indent := max(int)
		for t in lines {
			body := strings.trim_left(t, " \t")
			if body == "" do continue
			min_indent = min(min_indent, len(t) - len(body))
		}
		if min_indent == max(int) do continue
		for &t in lines {
			body := strings.trim_left(t, " \t")
			if body == "" do continue
			ind := len(t) - len(body)
			if all_commented {
				rest := body[len(tok):]
				if strings.has_prefix(rest, " ") do rest = rest[1:]
				t = strings.concatenate({t[:ind], rest}, context.temp_allocator)
			} else {
				t = strings.concatenate({t[:min_indent], tok, " ", t[min_indent:]}, context.temp_allocator)
			}
		}
	}
	replace_line_ranges(e, ranges, blocks)
	return true
}

// ---- moves ----

ed_set_cursor :: proc(e: ^Editor, off: int, extend: bool) {
	e.cursor = clamp(off, 0, tb_len(&e.buf))
	if !extend do e.anchor = e.cursor
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

// ← → (collapse a selection to its edge first, as text fields do).
ed_move_char :: proc(e: ^Editor, dir: int, extend: bool) {
	step_one :: proc(e: ^Editor, pos, anchor: ^int, goal_col: ^int, dir: int, extend: bool) {
		lo, hi := min(pos^, anchor^), max(pos^, anchor^)
		goal_col^ = -1
		if !extend && lo != hi {
			pos^ = dir < 0 ? lo : hi
			anchor^ = pos^
			return
		}
		pos^ = clamp(dir < 0 ? ed_prev(e, pos^) : ed_next(e, pos^), 0, tb_len(&e.buf))
		if !extend do anchor^ = pos^
	}
	step_one(e, &e.cursor, &e.anchor, &e.goal_col, dir, extend)
	for &c in e.extra_cursors do step_one(e, &c.pos, &c.anchor, &c.goal_col, dir, extend)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

// ⌥← ⌥→: word starts/ends within the line, then across line ends.
ed_move_word :: proc(e: ^Editor, dir: int, extend: bool) {
	step_one :: proc(e: ^Editor, pos, anchor: ^int, goal_col: ^int, dir: int, extend: bool) {
		goal_col^ = -1
		pos^ = clamp(ed_word_from(e, pos^, dir), 0, tb_len(&e.buf))
		if !extend do anchor^ = pos^
	}
	step_one(e, &e.cursor, &e.anchor, &e.goal_col, dir, extend)
	for &c in e.extra_cursors do step_one(e, &c.pos, &c.anchor, &c.goal_col, dir, extend)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

ed_word_from :: proc(e: ^Editor, off, dir: int) -> int {
	l := tb_line_of(&e.buf, off)
	s := tb_line_start(&e.buf, l)
	text := tb_line(&e.buf, l, &e.scratch)
	at := off - s
	if dir < 0 {
		if at == 0 do return l > 0 ? tb_line_end(&e.buf, l - 1) : 0
		return s + word_left(text, at)
	}
	if at >= len(text) do return l + 1 < tb_line_count(&e.buf) ? tb_line_start(&e.buf, l + 1) : tb_len(&e.buf)
	return s + word_right(text, at)
}

// ⌘← / Home: the first non-blank character, then the line start.
ed_line_home :: proc(e: ^Editor, extend: bool) {
	step_one :: proc(e: ^Editor, pos, anchor: ^int, goal_col: ^int, extend: bool) {
		l := tb_line_of(&e.buf, pos^)
		s := tb_line_start(&e.buf, l)
		text := tb_line(&e.buf, l, &e.scratch)
		first := s + len(text) - len(strings.trim_left(text, " \t"))
		goal_col^ = -1
		pos^ = pos^ == first ? s : first
		if !extend do anchor^ = pos^
	}
	step_one(e, &e.cursor, &e.anchor, &e.goal_col, extend)
	for &c in e.extra_cursors do step_one(e, &c.pos, &c.anchor, &c.goal_col, extend)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

ed_line_end_move :: proc(e: ^Editor, extend: bool) {
	step_one :: proc(e: ^Editor, pos, anchor: ^int, goal_col: ^int, extend: bool) {
		goal_col^ = -1
		pos^ = tb_line_end(&e.buf, tb_line_of(&e.buf, pos^))
		if !extend do anchor^ = pos^
	}
	step_one(e, &e.cursor, &e.anchor, &e.goal_col, extend)
	for &c in e.extra_cursors do step_one(e, &c.pos, &c.anchor, &c.goal_col, extend)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

// ↑ ↓ PgUp PgDn: by lines, keeping each cursor's display column.
ed_move_lines :: proc(e: ^Editor, n: int, extend: bool) {
	step_one :: proc(e: ^Editor, pos, anchor: ^int, goal_col: ^int, n: int, extend: bool) {
		lo, hi := min(pos^, anchor^), max(pos^, anchor^)
		from := pos^
		if !extend && lo != hi do from = n < 0 ? lo : hi
		l := tb_line_of(&e.buf, from)
		if goal_col^ < 0 do goal_col^ = disp_col(tb_line(&e.buf, l, &e.scratch), from - tb_line_start(&e.buf, l))
		target := l + n
		if target < 0 {
			pos^ = 0
		} else if target >= tb_line_count(&e.buf) {
			pos^ = tb_len(&e.buf)
		} else {
			text := tb_line(&e.buf, target, &e.scratch)
			pos^ = tb_line_start(&e.buf, target) + byte_at_col(text, goal_col^)
		}
		if !extend do anchor^ = pos^
	}
	step_one(e, &e.cursor, &e.anchor, &e.goal_col, n, extend)
	for &c in e.extra_cursors do step_one(e, &c.pos, &c.anchor, &c.goal_col, n, extend)
	if len(e.extra_cursors) > 0 do ed_normalize_cursors(e)
	e.mc_search_pos = -1
	e.follow = true
	e.break_group = true
	app.redraw = true
}

ed_select_all :: proc(e: ^Editor) {
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	e.anchor, e.cursor = 0, tb_len(&e.buf)
	e.break_group = true
	app.redraw = true
}

// The word (or run of separators) around off, within its line.
ed_word_at :: proc(e: ^Editor, off: int) -> (lo, hi: int) {
	l := tb_line_of(&e.buf, off)
	s := tb_line_start(&e.buf, l)
	a, b := word_at(tb_line(&e.buf, l, &e.scratch), off - s)
	return s + a, s + b
}

// The line around off, with its line ending.
ed_line_at :: proc(e: ^Editor, off: int) -> (lo, hi: int) {
	l := tb_line_of(&e.buf, off)
	return tb_line_start(&e.buf, l), l + 1 < tb_line_count(&e.buf) ? tb_line_start(&e.buf, l + 1) : tb_len(&e.buf)
}

// A press at off: 1 places the caret (extend: Shift), 2 selects the word, 3 the line.
// Plain click collapses any secondary cursors back to a single cursor.
ed_click :: proc(e: ^Editor, off, clicks: int, extend: bool) {
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	o := clamp(off, 0, tb_len(&e.buf))
	e.unit = clamp(clicks, 1, 3)
	e.goal_col = -1
	e.break_group = true
	switch e.unit {
	case 1:
		e.cursor = o
		if !extend do e.anchor = o
		e.unit_lo, e.unit_hi = e.anchor, e.anchor
	case 2:
		e.unit_lo, e.unit_hi = ed_word_at(e, o)
		e.anchor, e.cursor = e.unit_lo, e.unit_hi
	case 3:
		e.unit_lo, e.unit_hi = ed_line_at(e, o)
		e.anchor, e.cursor = e.unit_lo, e.unit_hi
	}
	app.redraw = true
}

// The pointer dragged to off: grow by the press's unit.
ed_drag :: proc(e: ^Editor, off: int) {
	o := clamp(off, 0, tb_len(&e.buf))
	switch e.unit {
	case 1:
		e.cursor = o
	case 2, 3:
		lo, hi: int
		if e.unit == 2 do lo, hi = ed_word_at(e, o)
		else do lo, hi = ed_line_at(e, o)
		if o < e.unit_lo do e.anchor, e.cursor = e.unit_hi, lo
		else do e.anchor, e.cursor = e.unit_lo, max(hi, e.unit_hi)
	}
	e.follow = true
	app.redraw = true
}

// Copy with no selection copies the whole line (with its ending).
ed_copy_range :: proc(e: ^Editor) -> (lo, hi: int) {
	lo, hi = ed_selection(e)
	if lo == hi do lo, hi = ed_line_at(e, e.cursor)
	return
}

// Goes to a 1-based line and column and shows it.
ed_goto :: proc(e: ^Editor, line, col: int) {
	clear(&e.extra_cursors)
	ed_set_cursor(e, ed_offset_of(e, line, max(col, 1)), false)
	e.goal_col = -1
}

is_space_rune :: proc(r: rune) -> bool {return unicode.is_space(r)}

// Open files with unsaved changes (quit asks).
editors_unsaved :: proc() -> int {
	n := 0
	for _, e in editors do if editor_dirty(e) do n += 1
	return n
}
