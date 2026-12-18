package main

// Editor tabs on screen: drawing (gutter with line numbers and git marks,
// syntax colours, selection, find matches, cursor, status line) and input
// (keys, mouse, wheel, input methods). Like the terminal, text sits on the
// mono font's cell grid and is drawn per character through the shared run
// cache; only visible lines are touched, and nothing is drawn unless
// something changed (app.redraw).
//
// The bars above the text (find / replace / go to line, and the
// changed-on-disk banner) are Clay elements (editor_bars_layout, called by
// ui.odin's centre column); their fields are ordinary Text_Fields focused
// through State.focus_widget ("editor_find", "editor_replace",
// "editor_goto").

import "core:fmt"
import "core:math"
import "core:path/filepath"
import "core:strconv"
import "core:text/regex"
import "core:strings"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import sgl "../vendor/sokol-odin/sokol/gl"

Editor_Bar :: enum u8 {
	None,
	Find,
	Replace,
	Goto,
}

editor_host := Tab_View {
	display = .Drawn,
	draw = proc(tab_id: u64, x, y, w, h: f32) {if e := editor_of(tab_id); e != nil do editor_draw(e, x, y, w, h)},
}

// ---- metrics ----

Layout_Metrics :: struct {
	x, y, w, h:   f32, // text area (without gutter and status line)
	gutter_x:     f32,
	lh:           f32, // line height
	cw:           f32,
	cols:         int, // text columns that fit (soft wrap width)
	rows:         int, // rows that fit
	digits:       int,
}

@(private = "file")
metrics :: proc(e: ^Editor, x, y, w, h: f32) -> (m: Layout_Metrics) {
	m.lh = math.round(font.cell_h + px(EDITOR_LINE_PAD))
	m.cw = font.cell_w
	m.digits = max(3, len(fmt.tprint(tb_line_count(&e.buf))))
	gutter := px(EDITOR_GUTTER_PAD) + f32(m.digits) * m.cw + px(EDITOR_GUTTER_PAD) + px(EDITOR_DIFF_W) + px(SP_2)
	if e.view != .File do gutter = px(EDITOR_GUTTER_PAD)
	m.gutter_x = x
	m.x = x + gutter
	m.y = y
	m.w = max(w - gutter - px(SP_2), m.cw)
	m.h = max(e.modal_node != 0 ? h : h - m.lh, m.lh) // embedded status is in Clay
	m.cols = max(int(m.w / m.cw), 8)
	m.rows = max(int(m.h / m.lh), 1)
	return
}

// Row starts (byte offsets into text) of a line when soft-wrapped at cols:
// at the last space before the edge, else at the edge. {0} without wrap.
row_breaks :: proc(e: ^Editor, text: string, cols: int, out: ^[dynamic]int) {
	clear(out)
	append(out, 0)
	if !e.wrap do return
	col := 0
	row_start := 0
	last_space := -1
	for r, i in text {
		next := r == '\t' ? (col / EDITOR_TAB_WIDTH + 1) * EDITOR_TAB_WIDTH : col + rune_cols(r)
		if next - disp_col(text, row_start) > cols && i > row_start {
			at := last_space > row_start ? last_space : i
			append(out, at)
			row_start = at
			last_space = -1
		}
		if r == ' ' do last_space = i + 1
		col = next
	}
}

@(private = "file")
rows_of :: proc(e: ^Editor, line, cols: int) -> int {
	if !e.wrap do return 1
	row_breaks(e, tb_line(&e.buf, line, &e.scratch_draw), cols, &e.breaks)
	return len(e.breaks)
}

// Scrolls by px (positive = down), row by row, clamped to the document.
editor_scroll_by :: proc(e: ^Editor, dpx: f32, m_lh: f32, cols: int) {
	lh := m_lh
	e.frac += dpx
	n := tb_line_count(&e.buf)
	for e.frac >= lh {
		if e.top_sub + 1 < rows_of(e, e.top, cols) {
			e.top_sub += 1
		} else if e.top + 1 < n {
			e.top += 1
			e.top_sub = 0
		} else {
			e.frac = 0
			break
		}
		e.frac -= lh
		if !e.wrap && e.frac >= lh { 	// big jumps without wrap: arithmetic
			k := min(int(e.frac / lh), n - 1 - e.top)
			e.top += k
			e.frac -= f32(k) * lh
		}
	}
	for e.frac < 0 {
		if e.top_sub > 0 {
			e.top_sub -= 1
		} else if e.top > 0 {
			e.top -= 1
			e.top_sub = rows_of(e, e.top, cols) - 1
		} else {
			e.frac = 0
			break
		}
		e.frac += lh
		if !e.wrap && e.frac < 0 {
			k := min(int(-e.frac / lh), e.top)
			e.top -= k
			e.frac += f32(k) * lh
		}
	}
	app.redraw = true
}

// Brings the cursor into view (with a margin of lines) after a move or edit.
@(private = "file")
follow_cursor :: proc(e: ^Editor, m: Layout_Metrics) {
	e.follow = false
	cl := tb_line_of(&e.buf, e.cursor)
	ls := tb_line_start(&e.buf, cl)
	text := tb_line(&e.buf, cl, &e.scratch_draw)
	row_breaks(e, text, m.cols, &e.breaks)
	sub := 0
	for b, i in e.breaks do if e.cursor - ls >= b do sub = i
	margin := min(EDITOR_SCROLL_MARGIN, m.rows / 3)
	// above the top: the cursor's row goes `margin` rows under the top
	if cl < e.top || (cl == e.top && sub < e.top_sub) || (cl == e.top && sub == e.top_sub && e.frac > 0) {
		e.top, e.top_sub, e.frac = cl, sub, 0
		editor_scroll_by(e, -f32(margin) * m.lh, m.lh, m.cols)
	} else {
		// rows from the top to the cursor's row
		rows := 0
		l, s := e.top, e.top_sub
		far := m.rows + 64
		for (l < cl || (l == cl && s < sub)) && rows <= far {
			n := rows_of(e, l, m.cols)
			if l < cl {
				rows += n - s
				l += 1
				s = 0
			} else {
				rows += sub - s
				s = sub
			}
		}
		limit := m.rows - 1 - margin
		if rows > limit {
			if rows > far {
				// far below: jump, the cursor's row `margin` rows above the bottom
				e.top, e.top_sub, e.frac = cl, sub, 0
				editor_scroll_by(e, -f32(limit) * m.lh, m.lh, m.cols)
			} else {
				editor_scroll_by(e, f32(rows - limit) * m.lh + e.frac, m.lh, m.cols)
				e.frac = 0
			}
		}
	}
	// horizontal (no wrap)
	if !e.wrap {
		x := f32(disp_col(text, e.cursor - ls)) * m.cw
		// On the return trip from far right, restore the line start as
		// soon as both it and the caret fit. Don't strand a left margin.
		if x + m.cw <= m.w {
			e.scroll_x = 0
		} else {
			edge := min(f32(4) * m.cw, m.w / 2)
			e.scroll_x = clamp(e.scroll_x, x - m.w + edge, x - edge)
		}
	}
}

// ---- drawing ----

editor_set_wrap :: proc(e: ^Editor, on: bool) {
	e.wrap = on
	e.scroll_x, e.top_sub = 0, 0
	e.follow = true
}

// An Atlas document may have been open before the dialog. Apply the prose
// default once, before its first toolbar layout (or a standalone draw).
@(private = "file")
editor_initial_wrap :: proc(e: ^Editor) {
	if e.wrap_initialized do return
	editor_set_wrap(e, true)
	e.wrap_initialized = true
}

editor_layout :: proc(e: ^Editor, m: Layout_Metrics, settings: bool) {
	if settings do editor_initial_wrap(e)
	e.area, e.area_drawn = m, true // its own: each pane draws its editor (panes.odin); cleared each draw pass (editors_frame_begin)
	e.view_rows = m.rows
	if e.follow do follow_cursor(e, m)
}

editor_draw :: proc(e: ^Editor, x, y, w, h: f32, settings := false) {
	th := theme()
	ec := editor_colors()
	draw_rect(x, y, w, h, th.bg_app)
	if e.image_tab do image_ensure(e) // an image's tab: read and decoded at its first draw (image_view.odin)
	if e.img != nil {
		image_draw(e, x, y, w, h)
		return
	}
	if e.refused != "" {
		msg := e.refused
		tw := text_width(msg, .UI)
		draw_text(x + (w - tw) / 2, y + h / 2 - text_line_height(.UI), msg, th.text_secondary)
		hint := core.fs_display(e.path)
		hw := text_width(hint, .UI_Small)
		draw_text(x + (w - hw) / 2, y + h / 2 + px(SP_1), hint, th.text_muted, .UI_Small)
		return
	}
	m := metrics(e, x, y, w, h)
	editor_layout(e, m, settings)
	if e.view == .File && e.tab_id != 0 do git_gutter_update(e)
	if e.bar == .Find || e.bar == .Replace do find_update(e)
	n := tb_line_count(&e.buf)
	e.top = clamp(e.top, 0, n - 1)

	// visible bytes, for the highlighter: from the top line to the last line that can show
	last_line := min(e.top + m.rows + 1, n - 1)
	vis_lo := tb_line_start(&e.buf, e.top)
	vis_hi := min(tb_line_end(&e.buf, last_line), vis_lo + (4 << 20))
	toks := syntax_tokens(&e.sx, &e.buf, vis_lo, vis_hi, &e.scratch2)

	sel_lo, sel_hi := ed_selection(e)
	cur_line := tb_line_of(&e.buf, e.cursor)
	has_extra := len(e.extra_cursors) > 0
	all_cur := has_extra ? ed_all_cursors_sorted(e, context.temp_allocator) : nil
	extra_placed := has_extra ? make([]bool, len(e.extra_cursors), context.temp_allocator) : nil
	extra_carets := has_extra ? make([dynamic][2]f32, 0, len(e.extra_cursors), context.temp_allocator) : nil
	baseline := math.round((m.lh - font.cell_h) / 2) + font.baseline
	first_col := int(e.scroll_x / m.cw)
	ox := m.x - (e.wrap ? 0 : e.scroll_x)
	fm := e.find.matches[:]
	fi := 0 // first find match that may be visible
	if len(fm) > 0 {
		lo_i, hi_i := 0, len(fm)
		for lo_i < hi_i {
			mid := (lo_i + hi_i) / 2
			if fm[mid][1] <= vis_lo do lo_i = mid + 1
			else do hi_i = mid
		}
		fi = lo_i
	}

	row_y := m.y - e.frac
	line := e.top
	sub := e.top_sub
	cursor_xy := [2]f32{-1, -1}
	Row :: struct {
		line, sub: int,
		y:         f32,
	}
	rows := make([dynamic]Row, 0, m.rows + 2, context.temp_allocator)
	// text, clipped to its area (scrolled text must not run into the gutter)
	sgl_scissor(m.x - px(SP_1), m.y, m.w + px(SP_2), m.h)
	for row_y < m.y + m.h && line < n {
		ls := tb_line_start(&e.buf, line)
		le := tb_line_end(&e.buf, line)
		text := tb_line(&e.buf, line, &e.scratch_draw)
		row_breaks(e, text, m.cols, &e.breaks)
		line_has_caret := false
		if !has_extra {
			line_has_caret = line == cur_line && sel_lo == sel_hi
		} else {
			for c in all_cur {
				if c.pos == c.anchor && c.pos >= ls && c.pos <= le {
					line_has_caret = true
					break
				}
			}
		}
		for ; sub < len(e.breaks) && row_y < m.y + m.h; sub += 1 {
			rs := e.breaks[sub]
			re := sub + 1 < len(e.breaks) ? e.breaks[sub + 1] : len(text)
			base_col := disp_col(text, rs)
			ry := row_y
			row_y += m.lh
			if ry + m.lh <= m.y do continue
			append(&rows, Row{line, sub, ry})
			// current line, find matches, selection(s)
			if line_has_caret do draw_rect(m.x - px(SP_1), ry, m.w + px(SP_2), m.lh, ec.current_line)
			span_rect :: proc(text: string, a, b, rs, re, base_col: int, ox, ry: f32, m: Layout_Metrics, col: core.Rgba, past_end: bool) {
				lo, hi := max(a, rs), min(b, re)
				if lo > hi || (lo == hi && !past_end) do return
				x0 := ox + f32(disp_col(text, lo) - base_col) * m.cw
				x1 := ox + f32(disp_col(text, hi) - base_col) * m.cw
				if past_end do x1 += m.cw * 0.6
				draw_rect(x0, ry, max(x1 - x0, 1), m.lh, col)
			}
			for k := fi; k < len(fm) && fm[k][0] <= ls + re; k += 1 {
				a, b := fm[k][0] - ls, fm[k][1] - ls
				if b < rs do continue
				col := ec.find_match
				if k == e.find.current do col = th.selection
				span_rect(text, a, b, rs, re, base_col, ox, ry, m, col, false)
			}
			if !has_extra {
				if sel_hi > sel_lo && sel_lo <= ls + re && sel_hi >= ls + rs {
					past := sel_hi > le && sub == len(e.breaks) - 1
					span_rect(text, sel_lo - ls, sel_hi - ls, rs, re, base_col, ox, ry, m, th.selection, past)
				}
			} else {
				for c in all_cur {
					clo, chi := min(c.pos, c.anchor), max(c.pos, c.anchor)
					if chi > clo && clo <= ls + re && chi >= ls + rs {
						past := chi > le && sub == len(e.breaks) - 1
						span_rect(text, clo - ls, chi - ls, rs, re, base_col, ox, ry, m, th.selection, past)
					}
				}
			}
			// glyphs
			dcol := base_col
			i := rs
			diff_col := core.Rgba{}
			if e.view != .File && len(text) > 0 {
				switch text[0] {
				case '+': diff_col = ec.diff_added
				case '-': diff_col = ec.diff_removed
				case '@': diff_col = th.accent
				}
			}
			for i < re {
				r, sz := utf8.decode_rune(text[i:])
				cps: [8]rune
				cps[0] = r
				nc := 1
				j := i + sz
				for j < re && nc < len(cps) { 	// combining marks join the character before
					r2, s2 := utf8.decode_rune(text[j:])
					if rune_cols(r2) != 0 do break
					cps[nc] = r2
					nc += 1
					j += s2
				}
				span := r == '\t' ? (dcol / EDITOR_TAB_WIDTH + 1) * EDITOR_TAB_WIDTH - dcol : max(rune_cols(r), 1)
				visible := e.wrap || (dcol + span > first_col && f32(dcol - first_col) * m.cw < m.w + m.cw)
				if visible && r != '\t' && r != ' ' {
					col := ec.syntax[.Plain]
					if toks != nil && ls + i >= vis_lo && ls + i < vis_hi do col = ec.syntax[toks[ls + i - vis_lo]]
					if diff_col.a != 0 do col = diff_col
					if r < 0x20 || r == 0x7f do cps[0] = 0x2400 + (r == 0x7f ? 0x21 : r) // control pictures
					run := text_cell_run(cps[:nc], false, false, span == 2 ? 2 : 1)
					draw_run(run, ox + f32(dcol - base_col) * m.cw, ry + baseline, col)
				}
				if ls + i == e.cursor do cursor_xy = {ox + f32(dcol - base_col) * m.cw, ry}
				if has_extra {
					gx := ox + f32(dcol - base_col) * m.cw
					for ec_cur, ei in e.extra_cursors {
						if !extra_placed[ei] && ls + i == ec_cur.pos {
							extra_placed[ei] = true
							append(&extra_carets, [2]f32{gx, ry})
						}
					}
				}
				dcol += span
				i = j
			}
			end_x := ox + f32(dcol - base_col) * m.cw
			if cursor_xy.x < 0 && e.cursor == ls + re && (sub == len(e.breaks) - 1 || e.cursor < ls + le) do cursor_xy = {end_x, ry}
			if has_extra {
				for ec_cur, ei in e.extra_cursors {
					if !extra_placed[ei] && ec_cur.pos == ls + re && (sub == len(e.breaks) - 1 || ec_cur.pos < ls + le) {
						extra_placed[ei] = true
						append(&extra_carets, [2]f32{end_x, ry})
					}
				}
			}
		}
		line += 1
		sub = 0
	}
	// cursor(s) (and an input method's composition at primary)
	focused := settings ? e.modal_focus == "" && editor_modal_active(e) : state.focus_widget == "" && core.tab_focused(e.tab_id)
	caret_col := focused ? core.term_colors().cursor : th.text_muted
	caret_w := max(px(CARET_W), 1)
	if !e.readonly {
		for xy in extra_carets {
			draw_rect(xy.x, xy.y, caret_w, m.lh, caret_col)
		}
	}
	if cursor_xy.x >= 0 && !e.readonly {
		cx, cy := cursor_xy.x, cursor_xy.y
		if focused && ime.marked != "" {
			mw := text_width(ime.marked, .Mono)
			draw_rect(cx, cy, mw, m.lh, th.bg_app)
			draw_text(cx, cy + math.round((m.lh - font.cell_h) / 2), ime.marked, ec.syntax[.Plain], .Mono)
			draw_rect(cx, cy + m.lh - font.line_thick, mw, font.line_thick, th.text)
			cx += text_width(ime.marked[:clamp(ime.caret, 0, len(ime.marked))], .Mono)
		}
		draw_rect(cx, cy, caret_w, m.lh, caret_col)
		ime.caret_rect = {cx, cy, font.cell_w, m.lh}
	}
	sgl_scissor(0, 0, 1 << 15, 1 << 15)
	// gutter: line numbers on each line's first row, git marks, code comment indicators
	if e.view == .File {
		for r in rows {
			if r.line == cur_line && sel_lo == sel_hi do draw_rect(m.gutter_x, r.y, m.x - px(SP_1) - m.gutter_x, m.lh, ec.current_line)
			if r.sub == 0 {
				num := fmt.tprint(r.line + 1)
				nx := m.gutter_x + px(EDITOR_GUTTER_PAD) + f32(m.digits - len(num)) * m.cw
				ncol := r.line == cur_line ? th.text_secondary : ec.line_number
				for ch, i in num do draw_cell(ch, nx + f32(i) * m.cw, r.y + baseline, ncol)
			}
			if e.git.in_repo && r.line < len(e.git.marks) {
				bx := m.x - px(SP_2) - px(EDITOR_DIFF_W)
				switch e.git.marks[r.line] {
				case .Added:    draw_rect(bx, r.y, px(EDITOR_DIFF_W), m.lh, ec.diff_added)
				case .Modified: draw_rect(bx, r.y, px(EDITOR_DIFF_W), m.lh, ec.diff_modified)
				case .None:
				}
				if r.sub == 0 && r.line < len(e.git.removed) && e.git.removed[r.line] do draw_rect(bx - px(1), r.y - px(1), px(EDITOR_DIFF_W + 3), px(2), ec.diff_removed)
			}
		}
	}
	if !settings do draw_status_line(e, x, y + h - m.lh, w, m.lh)
}

// Clips the quads that follow to a rectangle (framebuffer px).
sgl_scissor :: proc(x, y, w, h: f32) {
	sgl.end()
	sgl.scissor_rect(i32(x), i32(y), i32(w), i32(h), true)
	sgl.begin_quads()
}

@(private = "file")
draw_cell :: proc(r: rune, x, baseline: f32, col: core.Rgba) {
	cps := [1]rune{r}
	draw_run(text_cell_run(cps[:], false, false, 1), x, baseline, col)
}

// The bottom line: notice or state on the left; position, line ending,
// indentation and language on the right.
@(private = "file")
draw_status_line :: proc(e: ^Editor, x, y, w, h: f32) {
	th := theme()
	draw_rect(x, y, w, h, th.bg_app)
	draw_rect(x, y, w, px(core.BORDER_W), th.border)
	ty := y + (h - text_line_height(.UI_Small)) / 2
	left := e.notice
	lcol := th.error
	if left == "" {
		lcol = th.text_muted
		switch {
		case e.view == .Diff_Head: left = "Diff with HEAD (read-only)"
		case e.view == .Diff_Disk: left = "Diff with the file on disk (read-only)"
		case e.view == .Changes:   left = "Changes"
		case e.view == .File && e.readonly && e.refused == "": left = e.codex_view_only ? "Read-only: Codex's hooks (edit them in Codex or your own editor)" : "Read-only copy"
		case e.missing:            left = "Deleted on disk: ⌘S saves it again"
		case editor_dirty(e):      left = "Unsaved changes"
		}
		if e.missing do lcol = th.waiting
	}
	draw_text(x + px(TERM_PAD), ty, left, lcol, .UI_Small)
	l, c := ed_line_col(e, e.cursor)
	lo, hi := ed_selection(e)
	pos := fmt.tprintf("Ln %d, Col %d", l, c)
	if len(e.extra_cursors) > 0 {
		total_sel := hi > lo ? strings.rune_count(tb_slice(&e.buf, lo, min(hi - lo, 1 << 20), &e.scratch2)) : 0
		for ec_cur in e.extra_cursors {
			elo, ehi := min(ec_cur.pos, ec_cur.anchor), max(ec_cur.pos, ec_cur.anchor)
			if ehi > elo do total_sel += strings.rune_count(tb_slice(&e.buf, elo, min(ehi - elo, 1 << 20), &e.scratch2))
		}
		cursors_lbl := fmt.tprintf("%d cursors", 1 + len(e.extra_cursors))
		if total_sel > 0 do pos = fmt.tprintf("%s · %s (%d selected)", cursors_lbl, pos, total_sel)
		else do pos = fmt.tprintf("%s · %s", cursors_lbl, pos)
	} else if hi > lo {
		pos = fmt.tprintf("%s (%d selected)", pos, strings.rune_count(tb_slice(&e.buf, lo, min(hi - lo, 1 << 20), &e.scratch2)))
	}
	parts := [?]string {
		pos,
		e.eol == "\r\n" ? "CRLF" : "LF",
		e.indent_tabs ? "Tabs" : fmt.tprintf("Spaces: %d", e.indent_w),
		e.sx.lang != nil ? e.sx.lang.name : "plain text",
		e.wrap ? "Wrap" : "",
	}
	s := strings.builder_make(context.temp_allocator)
	for p in parts {
		if p == "" do continue
		if strings.builder_len(s) > 0 do strings.write_string(&s, "   ")
		strings.write_string(&s, p)
	}
	rs := strings.to_string(s)
	draw_text(x + w - px(TERM_PAD) - text_width(rs, .UI_Small), ty, rs, th.text_muted, .UI_Small)
}

// ---- hits ----

// The byte offset under (mx, my) in the last drawn area (clamped to it).
@(private = "file")
offset_at :: proc(e: ^Editor, mx, my: f32) -> int {
	m := e.area
	n := tb_line_count(&e.buf)
	ry := m.y - e.frac
	line, sub := e.top, e.top_sub
	target := clamp(my, m.y - m.lh * 50, m.y + m.h + m.lh * 50)
	for {
		text := tb_line(&e.buf, line, &e.scratch_draw)
		row_breaks(e, text, m.cols, &e.breaks)
		for ; sub < len(e.breaks); sub += 1 {
			if target < ry + m.lh || (line == n - 1 && sub == len(e.breaks) - 1) || (target < m.y && line == e.top) {
				rs := e.breaks[sub]
				re := sub + 1 < len(e.breaks) ? e.breaks[sub + 1] : len(text)
				base := disp_col(text, rs)
				want := base + int(math.round((mx - m.x + (e.wrap ? 0 : e.scroll_x)) / m.cw))
				off := rs + byte_at_col(text[rs:re], want - base)
				if sub + 1 < len(e.breaks) && off == re && re > rs do off = re - 1 // the row's own end, not the next row's start
				return tb_line_start(&e.buf, line) + clamp(off, 0, len(text))
			}
			ry += m.lh
		}
		line += 1
		sub = 0
		if line >= n do return tb_len(&e.buf)
	}
}

// A draw pass starts (frame(), before the tabs are drawn): no editor counts as drawn until it is
// drawn again, so one not shown this frame (another tab, a Markdown preview over it) takes no hits.
editors_frame_begin :: proc() {
	for _, e in editors do e.area_drawn = false
}

// The point is over editor e's text, in its pane (panes.odin), not under the palette.
editor_text_hit :: proc(e: ^Editor, mx, my: f32) -> bool {
	if e == nil || !e.area_drawn do return false
	if over_overlay() do return false
	s := core.cur()
	p := core.pane_of_tab(s, e.tab_id)
	if p == nil do p = core.session_focused_pane(s) // a session with no panes yet: its implicit one
	return pane_inside(p, pid(p, "terminal"), mx, my)
}

ed_cid :: proc(e: ^Editor, name: string, i: u32 = 0) -> clay.ElementId {
	if e.modal_node != 0 do return clay.ID(fmt.tprintf("%s:modal:%d", name, e.modal_node), i)
	return cid(name, i)
}

editor_save_for :: proc(e: ^Editor) {
	if e == nil || e.tab_id == 0 do return
	ui_do(core.Save_File{e.tab_id}) // ui-do-ok: editor displays Save_File errors inline in e.notice and clears them on save
}

editor_reload_for :: proc(e: ^Editor) {
	if e == nil || e.tab_id == 0 do return
	ui_do_checked(core.Reload_File{tab_id = e.tab_id}, "Reload")
}

editor_keep_buffer_for :: proc(e: ^Editor) {
	if e == nil || e.tab_id == 0 do return
	ui_do(core.Keep_Buffer{e.tab_id})
}

// ---- input ----

// Input for the active editor tab: keys while it has the keyboard, mouse
// and wheel over it. True if consumed.
editor_event :: proc(e: ^Editor, ev: ^sapp.Event, settings := false) -> bool {
	if e == nil do return false
	#partial switch ev.type {
	case .KEY_DOWN, .CHAR, .KEY_UP, .CLIPBOARD_PASTED:
		if !settings && state.focus_widget != "" do return false
		return editor_key(e, ev)
	case .MOUSE_DOWN:
		if !settings {
			if over_overlay() do return false
			if ev.mouse_button == .LEFT && editor_bar_click(e, ev.mouse_x, ev.mouse_y) do return true
			if !editor_text_hit(e, ev.mouse_x, ev.mouse_y) do return false
		}
		right := ev.mouse_button == .RIGHT || (ev.mouse_button == .LEFT && ev.modifiers & sapp.MODIFIER_CTRL != 0)
		if right {
			if settings do return true // pane context menus act on the workspace, not this dialog
			// the menu acts on the selection, or where the click was
			if e.refused == "" {
				off := offset_at(e, ev.mouse_x, ev.mouse_y)
				lo, hi := ed_selection(e)
				if off < lo || off > hi || lo == hi do ed_click(e, off, 1, false)
			}
			menu_open(Menu_Editor{tab_id = e.tab_id}, {ev.mouse_x, ev.mouse_y})
			return true
		}
		if ev.mouse_button != .LEFT do return false
		if e.refused != "" do return true
		if !settings && state.focus_widget != "" do ui_do(core.Set_Focus{""})
		ime_cancel()
		if ev.modifiers & sapp.MODIFIER_ALT != 0 && !e.readonly {
			ed_toggle_cursor_at(e, offset_at(e, ev.mouse_x, ev.mouse_y))
			app.redraw = true
			return true
		}
		ed_click(e, offset_at(e, ev.mouse_x, ev.mouse_y), app.clicks, ev.modifiers & sapp.MODIFIER_SHIFT != 0)
		e.dragging = true
		app.redraw = true
		return true
	case .MOUSE_MOVE:
		if !e.dragging do return false
		if ev.modifiers & sapp.MODIFIER_LMB == 0 {
			e.dragging = false
			return false
		}
		m := e.area
		if ev.mouse_y < m.y do editor_scroll_by(e, -m.lh, m.lh, m.cols)
		if ev.mouse_y > m.y + m.h do editor_scroll_by(e, m.lh, m.lh, m.cols)
		ed_drag(e, offset_at(e, ev.mouse_x, ev.mouse_y))
		e.follow = false
		app.redraw = true
		return true
	case .MOUSE_UP:
		if !e.dragging do return false
		e.dragging = false
		return true
	case .MOUSE_SCROLL:
		if !settings && !editor_text_hit(e, ev.mouse_x, ev.mouse_y) do return false
		m := e.area
		dy, dx := ev.scroll_y, ev.scroll_x
		if ev.modifiers & sapp.MODIFIER_SHIFT != 0 && dx == 0 do dx, dy = dy, 0
		if dy != 0 do editor_scroll_by(e, -dy * m.lh, m.lh, m.cols)
		if dx != 0 && !e.wrap do e.scroll_x = max(e.scroll_x - dx * m.cw * 2, 0)
		app.redraw = true
		return true
	}
	return false
}

// The metrics keys move by: where e was last drawn; never drawn yet (a key before its first
// frame), its pane's rect now.
@(private = "file")
key_metrics :: proc(e: ^Editor) -> Layout_Metrics {
	if e.area.lh > 0 do return e.area
	r := tab_rect(e.tab_id)
	return metrics(e, r.x, r.y, r.z, r.w)
}

@(private = "file")
editor_key :: proc(e: ^Editor, ev: ^sapp.Event) -> bool {
	mods := ev.modifiers
	shift := mods & sapp.MODIFIER_SHIFT != 0
	cmd := mods & sapp.MODIFIER_SUPER != 0
	alt := mods & sapp.MODIFIER_ALT != 0
	ctrl := mods & sapp.MODIFIER_CTRL != 0
	m := key_metrics(e)
	#partial switch ev.type {
	case .CLIPBOARD_PASTED:
		if e.readonly do return true
		ed_paste(e, clipboard_text())
		return true
	case .CHAR:
		if cmd || ctrl do return true
		if ev.char_code < 0x20 || ev.char_code == 0x7f do return true // Enter, Tab, ⌫ come as keys
		if e.readonly do return true
		if r, ok := utf16_unit(&app_surrogate, ev.char_code); ok do ed_insert(e, utf8_string(r))
		return true
	case .KEY_UP:
		return true
	case .KEY_DOWN:
	case:
		return false
	}
	if e.notice != "" {
		delete(e.notice)
		e.notice = ""
	}
	app.redraw = true
	if cmd {
		#partial switch ev.key_code {
		case .A:
			if alt do return false // ⌥⌘A ⌥⇧⌘A: next, previous needing you (menubar.odin)
			ed_select_all(e)
		case .C:     if s := ed_copy_text(e); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
		case .X:
			if e.readonly do return true
			if s := ed_cut(e); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
		case .D:
			if alt || ctrl || shift || e.readonly || e.refused != "" do return false
			ed_select_next_occurrence(e)
		case .Z:      if shift do ed_redo(e); else do ed_undo(e)
		case .S:      editor_save_for(e)
		case .F:      open_bar(e, alt ? .Replace : .Find)
		case .G:      find_step(e, shift ? -1 : 1)
		case .L:
			if alt || ctrl || e.refused != "" do return false
			if shift {
				if e.readonly do return false
				ed_select_all_occurrences(e)
			} else {
				open_bar(e, .Goto)
			}
		case .SLASH:  if !e.readonly do ed_toggle_comment(e)
		case .LEFT:   ed_line_home(e, shift)
		case .RIGHT:  ed_line_end_move(e, shift)
		case .UP, .DOWN:
			if alt {
				if shift || ctrl || e.readonly || e.refused != "" do return false // ⌥⌘↑ ⌥⌘↓: previous, next session in read-only/other views
				ed_add_cursor_vertical(e, ev.key_code == .UP ? -1 : 1)
				return true
			}
			if ed_has_extra_cursors(e) do ed_clear_extra_cursors(e)
			ed_set_cursor(e, ev.key_code == .UP ? 0 : tb_len(&e.buf), shift)
		case .BACKSPACE:
			if !e.readonly do ed_delete_line_start(e)
		case .RIGHT_BRACKET, .LEFT_BRACKET:
			if shift do return false // ⇧⌘] ⇧⌘[: next, previous tab (menubar.odin)
			if !e.readonly do ed_indent_lines(e, ev.key_code == .LEFT_BRACKET)
		case:
			return false // ⌘W, ⌘T, ⌘1–9, ⌘Q…: the app's
		}
		return true
	}
	if ctrl {
		#partial switch ev.key_code {
		case .G: open_bar(e, .Goto)
		case .A: ed_line_home(e, shift)
		case .E: ed_line_end_move(e, shift)
		case:    return true
		}
		return true
	}
	#partial switch ev.key_code {
	case .LEFT:      if alt do ed_move_word(e, -1, shift); else do ed_move_char(e, -1, shift)
	case .RIGHT:     if alt do ed_move_word(e, 1, shift); else do ed_move_char(e, 1, shift)
	case .UP:        ed_move_lines(e, -1, shift)
	case .DOWN:      ed_move_lines(e, 1, shift)
	case .PAGE_UP:
		ed_move_lines(e, -max(m.rows - 1, 1), shift)
		editor_scroll_by(e, -f32(max(m.rows - 1, 1)) * m.lh, m.lh, m.cols)
	case .PAGE_DOWN:
		ed_move_lines(e, max(m.rows - 1, 1), shift)
		editor_scroll_by(e, f32(max(m.rows - 1, 1)) * m.lh, m.lh, m.cols)
	case .HOME:      ed_line_home(e, shift)
	case .END:       ed_line_end_move(e, shift)
	case .ESCAPE:
		if ed_has_extra_cursors(e) do ed_clear_extra_cursors(e)
		else if e.bar != .None do close_bar(e)
		else do ed_set_cursor(e, e.cursor, false)
	case:
		if e.readonly do return true
		#partial switch ev.key_code {
		case .ENTER, .KP_ENTER: ed_newline(e)
		case .TAB:       if shift do ed_indent_lines(e, true); else do ed_tab(e)
		case .BACKSPACE: if alt do ed_delete_word(e, -1); else do ed_backspace(e)
		case .DELETE:    if alt do ed_delete_word(e, 1); else do ed_delete_forward(e)
		}
	}
	return true
}

// An input method committed text / is composing (main.odin's ime_* hooks).
editor_ime_commit :: proc(e: ^Editor, text: string) {
	if e.readonly do return
	ed_insert(e, text)
}

// ---- bars: find, replace, go to line, changed on disk ----

Find :: struct {
	query:          Text_Field,
	replace:        Text_Field,
	goto_line:      Text_Field,
	case_sensitive: bool,
	regex:          bool,
	matches:        [dynamic][2]int,
	current:        int, // index into matches (-1 = none)
	key:            string, // query + flags the matches are for (owned)
	gen:            u64, // buffer generation they are for
	error:          string, // bad regex (owned)
	capped:         bool, // stopped at FIND_MAX
}

FIND_MAX :: 10_000

find_free :: proc(f: ^Find) {
	delete(f.query.buf)
	delete(f.replace.buf)
	delete(f.goto_line.buf)
	delete(f.matches)
	delete(f.key)
	delete(f.error)
}

editor_focus :: proc(e: ^Editor) -> string {
	return e.modal_node != 0 ? e.modal_focus : state.focus_widget
}

editor_focus_set :: proc(e: ^Editor, field: string) {
	if e.modal_node != 0 do e.modal_focus = field
	else do ui_do(core.Set_Focus{field})
}

open_bar :: proc(e: ^Editor, bar: Editor_Bar) {
	ime_cancel()
	switch bar {
	case .Find, .Replace:
		lo, hi := ed_selection(e)
		if hi > lo && hi - lo < 200 && tb_line_of(&e.buf, lo) == tb_line_of(&e.buf, hi) do tf_set(&e.find.query, ed_selected_text(e))
		else do tf_select_all(&e.find.query)
		e.bar = e.modal_node != 0 && (e.readonly || md_preview_for(e) != nil) ? .Find : bar
		e.find.current = -1
		editor_focus_set(e, "editor_find")
	case .Goto:
		tf_set(&e.find.goto_line, "")
		e.bar = .Goto
		editor_focus_set(e, "editor_goto")
	case .None:
	}
	app.redraw = true
}

close_bar :: proc(e: ^Editor) {
	e.bar = .None
	clear(&e.find.matches)
	delete(e.find.key)
	e.find.key = ""
	if strings.has_prefix(editor_focus(e), "editor_") do editor_focus_set(e, "")
	app.redraw = true
}

// Recomputes the matches when the query, its flags or the text changed.
// A Markdown preview searches the text as shown instead (markdown_view.odin).
find_update :: proc(e: ^Editor) {
	if v := md_preview_for(e); v != nil {
		md_find_update(v, e)
		return
	}
	f := &e.find
	q := tf_text(&f.query)
	key := fmt.tprintf("%v%v%s", f.case_sensitive, f.regex, q)
	if key == f.key && f.gen == e.gen do return
	delete(f.key)
	f.key = strings.clone(key)
	f.gen = e.gen
	clear(&f.matches)
	delete(f.error)
	f.error = ""
	f.capped = false
	f.current = -1
	if q == "" do return
	find_matches(f, tb_text(&e.buf, context.temp_allocator), q)
	// the current match: the first at or after the cursor
	lo, _ := ed_selection(e)
	for mm, i in f.matches do if mm[0] >= lo {
		f.current = i
		break
	}
	if f.current < 0 && len(f.matches) > 0 do f.current = 0
}

// The matches of q in text (byte ranges), by f's case and regex flags.
find_matches :: proc(f: ^Find, text, q: string) {
	clear(&f.matches)
	delete(f.error)
	f.error = ""
	f.capped = false
	if q == "" do return
	if f.regex {
		find_regex(f, text, q)
	} else {
		hay, needle := text, q
		if !f.case_sensitive {
			hay = strings.to_lower(text, context.temp_allocator)
			needle = strings.to_lower(q, context.temp_allocator)
		}
		at := 0
		for len(f.matches) < FIND_MAX {
			i := strings.index(hay[at:], needle)
			if i < 0 do break
			append(&f.matches, [2]int{at + i, at + i + len(needle)})
			at += i + max(len(needle), 1)
		}
	}
	f.capped = len(f.matches) >= FIND_MAX
}

// Selects the next (dir > 0) or previous match after the cursor.
find_step :: proc(e: ^Editor, dir: int) {
	if v := md_preview_for(e); v != nil {
		md_find_step(v, e, dir)
		return
	}
	if tf_text(&e.find.query) == "" do return
	find_update(e)
	f := &e.find
	if len(f.matches) == 0 do return
	lo, hi := ed_selection(e)
	pick := -1
	if dir > 0 {
		for mm, i in f.matches do if mm[0] >= hi && !(mm[0] == lo && mm[1] == hi) {
			pick = i
			break
		}
		if pick < 0 do pick = 0
	} else {
		#reverse for mm, i in f.matches do if mm[1] <= lo && !(mm[0] == lo && mm[1] == hi) {
			pick = i
			break
		}
		if pick < 0 do pick = len(f.matches) - 1
	}
	f.current = pick
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	e.anchor, e.cursor = f.matches[pick][0], f.matches[pick][1]
	e.follow = true
	e.break_group = true
	app.redraw = true
}

// Replaces the current match (when it is selected) and moves to the next.
replace_one :: proc(e: ^Editor) {
	if e.readonly do return
	find_update(e)
	f := &e.find
	lo, hi := ed_selection(e)
	for mm in f.matches do if mm[0] == lo && mm[1] == hi {
		ed_replace(e, lo, hi, tf_text(&f.replace), .Other)
		break
	}
	find_step(e, 1)
}

// Replaces every match as one undo step.
replace_all :: proc(e: ^Editor) -> int {
	if e.readonly do return 0
	find_update(e)
	f := &e.find
	if len(f.matches) == 0 do return 0
	first, last := f.matches[0][0], f.matches[len(f.matches) - 1][1]
	rep := tf_text(&f.replace)
	sb := strings.builder_make(context.temp_allocator)
	at := first
	for mm in f.matches {
		strings.write_string(&sb, tb_slice(&e.buf, at, mm[0] - at, &e.scratch))
		strings.write_string(&sb, rep)
		at = mm[1]
	}
	n := len(f.matches)
	clear(&e.extra_cursors)
	e.mc_search_pos = -1
	ed_replace(e, first, last, strings.to_string(sb), .Other)
	return n
}

goto_run :: proc(e: ^Editor) {
	s := strings.trim_space(tf_text(&e.find.goto_line))
	ls, _, cs := strings.partition(s, ":")
	line, ok := strconv.parse_int(strings.trim_space(ls))
	col, _ := strconv.parse_int(strings.trim_space(cs))
	if ok do ed_goto(e, line, max(col, 1))
	close_bar(e)
}

// The focused bar field (ui.odin's focused_field asks), with its Clay ids.
editor_focused_field :: proc(e: ^Editor) -> (f: ^Text_Field, text_id, box_id: clay.ElementId) {
	if e == nil do return
	switch editor_focus(e) {
	case "editor_find":    return &e.find.query, ed_cid(e, "ed_find_text"), ed_cid(e, "ed_find_box")
	case "editor_replace": return &e.find.replace, ed_cid(e, "ed_replace_text"), ed_cid(e, "ed_replace_box")
	case "editor_goto":    return &e.find.goto_line, ed_cid(e, "ed_goto_text"), ed_cid(e, "ed_goto_box")
	}
	return
}

editor_bar_focused :: proc() -> bool {return strings.has_prefix(state.focus_widget, "editor_")}

// Keys of a bar field before the generic text-field handling (main.odin):
// Enter, Esc, Tab between fields, ⌘G, ⌥⌘F, ⌘L, ⌘S. True if consumed.
editor_bar_key :: proc(e: ^Editor, ev: ^sapp.Event) -> bool {
	if ev.type != .KEY_DOWN do return false // keys only: the pointer over another pane keeps the field
	if e == nil {
		if editor_bar_focused() do ui_do(core.Set_Focus{""})
		return false
	}
	shift := ev.modifiers & sapp.MODIFIER_SHIFT != 0
	alt := ev.modifiers & sapp.MODIFIER_ALT != 0
	cmd := ev.modifiers & sapp.MODIFIER_SUPER != 0
	app.redraw = true
	if cmd {
		#partial switch ev.key_code {
		case .G: find_step(e, shift ? -1 : 1)
		case .F:
			if e.modal_node != 0 do open_bar(e, alt ? .Replace : .Find)
			else if alt && !e.readonly && md_preview_for(e) == nil do e.bar = .Replace
		case .L: if !alt && !shift && md_preview_for(e) == nil do open_bar(e, .Goto)
		case .S: editor_save_for(e)
		case .Z: if shift do ed_redo(e); else do ed_undo(e)
		case:    return false
		}
		return true
	}
	#partial switch ev.key_code {
	case .ESCAPE:
		close_bar(e)
		app.key_taken = true
		return true
	case .ENTER, .KP_ENTER:
		switch editor_focus(e) {
		case "editor_find":    find_step(e, shift ? -1 : 1)
		case "editor_replace": if alt do replace_all(e); else do replace_one(e)
		case "editor_goto":    goto_run(e)
		}
		app.key_taken = true // its CHAR must not reach the text
		return true
	case .TAB:
		if e.bar == .Replace {
			editor_focus_set(e, editor_focus(e) == "editor_find" ? "editor_replace" : "editor_find")
			return true
		}
	}
	return false
}

editor_bar_event :: proc(p: ^core.Pane, ev: ^sapp.Event) -> bool {
	return editor_bar_key(pane_editor(p), ev)
}

// The owning dialog already supplies the path and its own Save action.
editor_embedded_layout :: proc(e: ^Editor, node: u64, width: f32) {
	e.modal_node = node
	editor_initial_wrap(e)
	if clay.UI()({layout = {sizing = {clay.SizingPercent(1), clay.SizingPercent(1)}, layoutDirection = .TopToBottom}}) {
		editor_bars_layout_for(e, width, true)
		if clay.UI(ed_cid(e, "ed_body"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}}}) {}
		th := theme()
		if clay.UI()({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(26))}, padding = {pu(16), pu(16), 0, 0}, childAlignment = {y = .Center}},
			backgroundColor = cc(th.bg_app), border = {color = cc(th.border), width = {top = pu(core.BORDER_W)}},
		}) {
			line, col := ed_line_col(e, e.cursor)
			clay.TextDynamic(fmt.tprintf("Ln %d, Col %d", line, col), txt_single(th.text_muted, FONT_UI_SMALL))
			grow()
			lang := e.sx.lang != nil ? e.sx.lang.name : "plain text"
			clay.TextDynamic(fmt.tprintf("%s · UTF-8", lang == "markdown" ? "Markdown" : lang), txt_single(th.text_muted, FONT_UI_SMALL))
		}
	}
}

// Clay: the bars above the editor text for any Editor (pane or embedded Atlas tab).
editor_bars_layout_for :: proc(e: ^Editor, avail_w: f32, has_keys: bool) {
	if e == nil do return
	th := theme()
	bw := clay.SizingGrow({max = avail_w})
	if e.view != .Changes do toolbar_layout(e, avail_w) // a Changes tab has its own bars (ui_changes.odin)
	if e.modal_node == 0 && e.view == .File && !e.image_tab && e.refused == "" do breadcrumbs_layout(e, avail_w)
	if e.disk_changed && e.modal_node == 0 {
		{
			if clay.UI(ed_cid(e, "ed_banner"))({
				clip = {horizontal = true}, // its host's width at most
				layout = {sizing = {bw, clay.SizingFixed(px(EDITOR_BAR_H))}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
				backgroundColor = cc(th.bg_elevated),
				border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(px(DOT)), clay.SizingFixed(px(DOT))}}, backgroundColor = cc(th.waiting), cornerRadius = clay.CornerRadiusAll(px(DOT / 2))}) {}
				// cut to the room left of the buttons: a long file name never pushes them out of the window
				has_compare := e.tab_id != 0
				used := px(2 * TERM_PAD + DOT + (has_compare ? 5 : 4) * SP_2 + (has_compare ? 6 : 4) * SP_3) + (has_compare ? text_w("Compare") : 0) + text_w("Keep mine") + text_w("Reload", WEIGHT_BOLD)
				clay.TextDynamic(clip(fmt.tprintf("%s changed on disk. You have unsaved changes.", filepath.base(e.path)), max(avail_w - used, 0)), txt(th.text)) // a narrow pane: the buttons first
				grow()
				if has_compare do ui_button(ed_cid(e, "ed_compare"), "Compare", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_compare")))
				ui_button(ed_cid(e, "ed_keep"), "Keep mine", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_keep")))
				ui_button(ed_cid(e, "ed_reload"), "Reload", .Primary, hovered = clay.PointerOver(ed_cid(e, "ed_reload")))
			}
		}
	}
	if e.bar == .None do return
	if (e.bar == .Find || e.bar == .Replace) && md_preview_for(e) == nil do find_update(e)
	if clay.UI(ed_cid(e, "ed_bar"))({
		clip = {horizontal = true}, // its host's width at most
		layout = {sizing = {bw, clay.SizingFit()}, padding = {pu(TERM_PAD), pu(TERM_PAD), pu(SP_1), pu(SP_1)}, childGap = pu(SP_1), layoutDirection = .TopToBottom},
		backgroundColor = cc(th.bg_elevated),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		if e.bar == .Goto {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(EDITOR_BAR_H - 2 * SP_1))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				clay.Text("Go to line", txt(th.text_secondary))
				bar_field(ed_cid(e, "ed_goto_box"), ed_cid(e, "ed_goto_text"), &e.find.goto_line, "line or line:column", editor_focus(e) == "editor_goto" && has_keys)
				clay.TextDynamic(fmt.tprintf("1–%d", tb_line_count(&e.buf)), txt_single(th.text_muted))
			}
			return
		}
		f := &e.find
		in_preview := md_preview_for(e) != nil
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(EDITOR_BAR_H - 2 * SP_1))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
			bar_field(ed_cid(e, "ed_find_box"), ed_cid(e, "ed_find_text"), &f.query, "Find", editor_focus(e) == "editor_find" && has_keys)
			bar_toggle(ed_cid(e, "ed_case"), "Aa", f.case_sensitive)
			bar_toggle(ed_cid(e, "ed_regex"), ".*", f.regex)
			count := "No results"
			if f.error != "" do count = f.error
			else if len(f.matches) > 0 do count = fmt.tprintf("%d of %d%s", f.current + 1, len(f.matches), f.capped ? "+" : "")
			else if tf_text(&f.query) == "" do count = ""
			clay.TextDynamic(count, txt_single(f.error != "" ? th.error : th.text_muted))
			grow()
			ui_button(ed_cid(e, "ed_prev"), "↑", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_prev")))
			ui_button(ed_cid(e, "ed_next"), "↓", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_next")))
			if !in_preview && (e.modal_node == 0 || !e.readonly) do ui_button(ed_cid(e, "ed_replace_toggle"), e.bar == .Replace ? "Hide replace" : "Replace", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_replace_toggle")))
			ui_button(ed_cid(e, "ed_close"), "×", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_close")))
		}
		if e.bar == .Replace && !in_preview {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(EDITOR_BAR_H - 2 * SP_1))}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				bar_field(ed_cid(e, "ed_replace_box"), ed_cid(e, "ed_replace_text"), &f.replace, "Replace", editor_focus(e) == "editor_replace" && has_keys)
				ui_button(ed_cid(e, "ed_replace_one"), "Replace", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_replace_one")))
				ui_button(ed_cid(e, "ed_replace_all"), "All", .Secondary, hovered = clay.PointerOver(ed_cid(e, "ed_replace_all")))
			}
		}
	}
}

// Clay: the bars above the editor text (called inside ui.odin's centre
// column, before the "terminal" element that becomes the text area).
editor_bars_layout :: proc(p: ^core.Pane) {
	e := pane_editor(p)
	if e == nil do return
	editor_bars_layout_for(e, pane_width(), core.pane_keys(p))
}

@(private = "file")
grow :: proc() {
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {}
}

@(private = "file")
bar_field :: proc(box, text_id: clay.ElementId, f: ^Text_Field, placeholder: string, focused: bool) {
	th := theme()
	if clay.UI(box)({
		layout = {sizing = {clay.SizingFixed(px(EDITOR_FIELD_W)), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		border = {color = cc(focused ? th.accent : th.border), width = {pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), pu(FOCUS_RING_W), 0}},
	}) {
		ui_text_input_inner(text_id, f, placeholder, focused, px(EDITOR_FIELD_W - 2 * SP_2))
	}
}

@(private = "file")
bar_toggle :: proc(id: clay.ElementId, label: string, on: bool) {
	th := theme()
	if clay.UI(id)({
		layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
		backgroundColor = cc(on ? with_alpha(th.accent, 0.35) : th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
	}) {
		clay.TextDynamic(label, txt_single(on ? th.text : th.text_muted, WEIGHT_BOLD))
	}
}

// A click on a bar's buttons. True if it hit one.
editor_bar_click :: proc(e: ^Editor, mx, my: f32) -> bool {
	if e == nil do return false
	clay.SetPointerState({mx, my}, false)
	if toolbar_click(e) {
		app.redraw = true
		return true
	}
	if breadcrumbs_click(e) {
		app.redraw = true
		return true
	}
	hit :: proc(e: ^Editor, name: string) -> bool {return clay.PointerOver(ed_cid(e, name))}
	switch {
	case hit(e, "ed_reload"):  editor_reload_for(e)
	case hit(e, "ed_keep"):    editor_keep_buffer_for(e)
	case hit(e, "ed_compare"): if e.tab_id != 0 do ui_do(core.Diff_File{e.tab_id, .Diff_Disk})
	case hit(e, "ed_prev"):    find_step(e, -1)
	case hit(e, "ed_next"):    find_step(e, 1)
	case hit(e, "ed_close"):   close_bar(e)
	case hit(e, "ed_case"):    e.find.case_sensitive = !e.find.case_sensitive
	case hit(e, "ed_regex"):   e.find.regex = !e.find.regex
	case hit(e, "ed_replace_toggle"):
		if md_preview_for(e) == nil && (e.modal_node == 0 || !e.readonly) {
			e.bar = e.bar == .Replace ? .Find : .Replace
			if e.modal_node != 0 do editor_focus_set(e, "editor_find")
		}
	case hit(e, "ed_replace_one"): replace_one(e)
	case hit(e, "ed_replace_all"): replace_all(e)
	case hit(e, "ed_find_box"):    if editor_focus(e) != "editor_find" do editor_focus_set(e, "editor_find")
	case hit(e, "ed_replace_box"): if editor_focus(e) != "editor_replace" do editor_focus_set(e, "editor_replace")
	case hit(e, "ed_goto_box"):    if editor_focus(e) != "editor_goto" do editor_focus_set(e, "editor_goto")
	case hit(e, "ed_bar"), hit(e, "ed_banner"):
	case:
		return false
	}
	app.redraw = true
	return true
}

@(private = "file")
find_regex :: proc(f: ^Find, text, q: string) {
	flags := regex.Flags{.Multiline, .Unicode}
	if !f.case_sensitive do flags += {.Case_Insensitive}
	re, err := regex.create(q, flags, context.temp_allocator, context.temp_allocator)
	if err != nil {
		f.error = fmt.aprintf("bad pattern")
		return
	}
	at := 0
	for at <= len(text) && len(f.matches) < FIND_MAX {
		c, ok := regex.match_and_allocate_capture(re, text[at:], context.temp_allocator)
		if !ok || len(c.pos) == 0 do break
		s, t := at + c.pos[0][0], at + c.pos[0][1]
		if t > s do append(&f.matches, [2]int{s, t})
		at = max(t, s + 1)
	}
}

// Whether ⌘/ toggles a comment in the shown editor (else it opens the
// shortcuts sheet).
editor_takes_cmd_slash :: proc() -> bool {
	e := active_editor()
	// read-only views (diffs, refused files, Markdown previews) have nothing to comment: the sheet
	return e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab && state.focus_widget == "" && !menu.open && !ed_outline.open
}

// Whether ⌘D selects the next occurrence in the shown editor (else it splits the pane
// or duplicates in Files). False on Markdown preview, read-only, refused, image, or non-editor tabs.
editor_takes_cmd_d :: proc() -> bool {
	e := active_editor()
	return e != nil && md_preview_for(e) == nil && !e.readonly && e.refused == "" && !e.image_tab && state.focus_widget == "" && !menu.open && !ed_outline.open
}

// ---- buttons: the toolbar and the right-click menu ----
// Every editor action has a button or a menu row as well as its shortcut;
// the toolbar's tooltips name the shortcut.

Menu_Editor :: struct {
	tab_id: u64,
	embedded: ^Editor, // valid only while its modal owns the input
	overflow: int, // 0: right-click, otherwise the first hidden toolbar button plus one
}

@(private = "file")
editor_for_menu :: proc(tab_id: u64) -> ^Editor {
	if tab_id != 0 do return editor_of(tab_id)
	return nil
}

// Runs an editor step on e from a button or menu row.
editor_run_action_for :: proc(e: ^Editor, a: core.Editor_Action) {
	if e == nil do return
	ro := e.readonly
	switch a {
	case .None:
	case .Undo:           ed_undo(e)
	case .Redo:           ed_redo(e)
	case .Copy:           if s := ed_copy_text(e); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
	case .Cut:
		if ro do break
		if s := ed_cut(e); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
	case .Paste:          if !ro do ed_paste(e, clipboard_text())
	case .Select_All:     ed_select_all(e)
	case .Toggle_Comment: if !ro do ed_toggle_comment(e)
	case .Indent:         if !ro do ed_indent_lines(e, false)
	case .Outdent:        if !ro do ed_indent_lines(e, true)
	case .Find:           open_bar(e, .Find)
	case .Replace:        if !ro do open_bar(e, .Replace)
	case .Goto:           open_bar(e, .Goto)
	}
	app.redraw = true
}

// Runs an editor step from a button or menu row.
editor_run_action :: proc(tab_id: u64, a: core.Editor_Action) {
	editor_run_action_for(editor_for_menu(tab_id), a)
}

// The right-click menu's rows for e (ui_sidebar.odin's menu draws and runs them).
editor_menu_items_for :: proc(e: ^Editor, items: ^[dynamic]core.Menu_Item) {
	if e == nil do return
	ro := e.readonly || e.refused != ""
	if e.refused == "" {
		if !ro do append(items, core.Menu_Item{label = "Cut", keys = "⌘X", editor = .Cut})
		append(items, core.Menu_Item{label = "Copy", keys = "⌘C", editor = .Copy})
		if !ro do append(items, core.Menu_Item{label = "Paste", keys = "⌘V", editor = .Paste})
		append(items, core.Menu_Item{label = "Select all", keys = "⌘A", editor = .Select_All})
		append(items, core.Menu_Item{sep = true})
		if !ro && e.sx.lang != nil do append(items, core.Menu_Item{label = "Toggle comment", keys = "⌘/", editor = .Toggle_Comment})
		if !ro do append(items, core.Menu_Item{label = "Indent", keys = "⌘]", editor = .Indent})
		if !ro do append(items, core.Menu_Item{label = "Outdent", keys = "⌘[", editor = .Outdent})
		append(items, core.Menu_Item{label = "Find…", keys = "⌘F", editor = .Find})
		append(items, core.Menu_Item{label = "Go to line…", keys = "⌘L", editor = .Goto})
	}
	if e.view == .File {
		append(items, core.Menu_Item{sep = true})
		if e.tab_id != 0 && e.git.in_repo && e.refused == "" do append(items, core.Menu_Item{label = "Diff with HEAD", cmd = core.Diff_File{e.tab_id, .Diff_Head}})
		append(items, core.Menu_Item{label = "Reveal in Finder", cmd = core.Reveal_In_Finder{path = e.path}})
	}
}

// The right-click menu's rows (ui_sidebar.odin's menu draws and runs them).
editor_menu_items :: proc(tab_id: u64, items: ^[dynamic]core.Menu_Item, overflow := 0, embedded: ^Editor = nil) {
	e := embedded != nil ? embedded : editor_for_menu(tab_id)
	if overflow == 0 {
		editor_menu_items_for(e, items)
	} else if e != nil {
		for tool, i in editor_tools(e) do if i + 1 >= overflow {
			append(items, core.Menu_Item{label = tool.label, action = tool.act, editor = tool.step, keys = tool.keys, check = tool.on, note = !tool.enabled})
		}
	}
}

@(private = "file")
Tool :: struct {
	label:   string,
	act:     string, // the action it runs (actions.odin): its label and shortcut are the tooltip
	tip:     string, // or, for an editor step with no action, the tooltip
	keys:    string,
	enabled: bool,
	on:      bool, // a toggle that is on
	step:    core.Editor_Action,
	gap:     bool, // a small gap before it (groups)
}

// The toolbar's buttons for e (temp allocator).
@(private = "file")
editor_tools :: proc(e: ^Editor) -> []Tool {
	out := make([dynamic]Tool, context.temp_allocator)
	file := e.view == .File && e.refused == ""
	text := e.refused == ""
	if e.modal_node == 0 && e.tab_id != 0 && md_view_of(e.tab_id) != nil {
		// A Markdown tab already has the IDE document bar’s Source switch.
		preview := md_preview(e.tab_id) != nil
		if text do append(&out, Tool{label = "Find", act = "find_in_file", enabled = true, on = e.bar == .Find, step = .Find, gap = true})
		if text && !preview {
			append(&out, Tool{label = "Go to line", act = "goto_line", enabled = true, on = e.bar == .Goto, step = .Goto})
			append(&out, Tool{label = "Wrap", act = "toggle_wrap", enabled = true, on = e.wrap})
		}
		append(&out, Tool{label = "Open in editor", act = "markdown_edit", enabled = true, gap = true})
		append(&out, Tool{label = "Reveal", act = "reveal_file", enabled = true})
		return out[:]
	}
	preview := md_preview_for(e) != nil
	if file && e.modal_node == 0 do append(&out, Tool{label = "Save", act = "save_file", enabled = editor_dirty(e) || e.missing})
	if text && !e.readonly && !preview {
		append(&out, Tool{label = "Undo", tip = "Undo", keys = "⌘Z", enabled = len(e.undo) > 0, step = .Undo, gap = true})
		append(&out, Tool{label = "Redo", tip = "Redo", keys = "⇧⌘Z", enabled = len(e.redo) > 0, step = .Redo})
	}
	if text {
		append(&out, Tool{label = "Find", act = "find_in_file", enabled = true, on = e.bar == .Find, step = .Find, gap = true})
		if !e.readonly && !preview do append(&out, Tool{label = "Replace", tip = "Find and replace", keys = "⌥⌘F", enabled = true, on = e.bar == .Replace, step = .Replace})
		if !preview {
			append(&out, Tool{label = "Go to line", act = "goto_line", enabled = true, on = e.bar == .Goto, step = .Goto})
			append(&out, Tool{label = "Wrap", act = "toggle_wrap", enabled = true, on = e.wrap, gap = true})
		}
	}
	if e.modal_node != 0 {
		if file && (core.md_is_markdown_path(e.path) || e.sx.lang != nil && e.sx.lang.name == "markdown") do append(&out, Tool{label = preview ? "Source" : "Preview", act = "markdown_preview", enabled = true, on = preview})
		if len(editor_symbols(e)) > 0 do append(&out, Tool{label = "Go to symbol", act = "goto_symbol", enabled = true, gap = true})
		return out[:]
	}
	if file && e.tab_id != 0 && e.git.in_repo do append(&out, Tool{label = "Diff", act = "diff_head", enabled = true})
	if file && core.md_is_markdown_path(e.path) do append(&out, Tool{label = preview ? "Source" : "Preview", act = "markdown_preview", enabled = true, on = preview, gap = preview})
	if e.view == .File do append(&out, Tool{label = "Reveal", act = "reveal_file", enabled = true})
	return out[:]
}



// Clay: the toolbar row (first of the editor's bars): button groups split by
// a thin separator, then the file's path on the right. Cut the path first,
// then move whole groups into More… so every action remains reachable.
@(private = "file")
toolbar_layout :: proc(e: ^Editor, host_w: f32) {
	th := theme()
	tools := editor_tools(e)
	avail := host_w - px(2 * TERM_PAD)
	shown := len(tools)
	if toolbar_width(tools) > avail do avail -= text_w("More…") + px(2 * SP_3 + GAP_BUTTONS)
	for shown > 0 && toolbar_width(tools[:shown]) > avail do shown -= 1
	for shown > 0 && shown < len(tools) && !tools[shown].gap do shown -= 1 // whole groups
	show_path := e.tab_id != 0 && e.modal_node == 0 // Atlas file header already displays the file path
	path := show_path ? core.fs_display(e.path) : ""
	path_room := show_path ? avail - toolbar_width(tools[:shown]) - px(GAP_GROUP) : 0
	if clay.UI(ed_cid(e, "ed_tools"))({
		clip = {horizontal = true}, // its host's width at most
		layout = {sizing = {clay.SizingGrow({max = host_w}), clay.SizingFixed(px(EDITOR_TOOLBAR_H))}, padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0}, childGap = pu(GAP_BUTTONS), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_app),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		for t, i in tools[:shown] {
			if t.gap && i > 0 {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(px(GAP_GROUP)), clay.SizingFixed(px(SEPARATOR_H))}, childAlignment = {x = .Center}}}) {
					if clay.UI()({layout = {sizing = {clay.SizingFixed(px(core.BORDER_W)), clay.SizingGrow()}}, backgroundColor = cc(th.border)}) {}
				}
			}
			id := ed_cid(e, "ed_tool", u32(i))
			hovered := clay.PointerOver(id) && t.enabled
			bg := t.on ? with_alpha(th.accent, 0.3) : (hovered ? mix(th.bg_app, th.text, TINT_BUTTON_HOVER) : core.Rgba{})
			col := !t.enabled ? th.text_muted : (hovered || t.on ? th.text : th.text_secondary)
			if clay.UI(id)({
				layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(TAB_H - SP_1))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
				backgroundColor = cc(bg),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic(t.label, txt_single(col))
			}
		}
		if shown < len(tools) {
			id := ed_cid(e, "ed_more", u32(shown))
			ui_button(id, "More…", .Secondary, hovered = clay.PointerOver(id))
		}
		grow()
		if show_path && path_room > px(SP_6) do clay.TextDynamic(clip(path, path_room), txt(th.text_muted))
	}
}

// The toolbar's buttons' width: labels, their padding, the gaps and separators.
@(private = "file")
toolbar_width :: proc(tools: []Tool) -> f32 {
	w: f32 = 0
	for t, i in tools {
		w += text_w(t.label) + px(2 * SP_2)
		if i > 0 do w += px(GAP_BUTTONS)
		if t.gap && i > 0 do w += px(GAP_GROUP + GAP_BUTTONS)
	}
	return w
}

// An embedded toolbar and its overflow menu must never run a workspace action.
editor_modal_tool :: proc(e: ^Editor, act: string, step: core.Editor_Action, at: [2]f32) {
	switch act {
	case "toggle_wrap": editor_set_wrap(e, !e.wrap)
	case "markdown_preview":
		close_bar(e)
		if e.modal_preview == nil do e.modal_preview = md_view_alloc()
		else {
			md_view_free(e.modal_preview)
			e.modal_preview = nil
		}
	case "goto_symbol": ed_outline_toggle(e, at, true)
	case: editor_run_action_for(e, step)
	}
	app.redraw = true
}

// A click on the toolbar. True if it hit a button.
@(private = "file")
toolbar_click :: proc(e: ^Editor) -> bool {
	for t, i in editor_tools(e) {
		if id := ed_cid(e, "ed_more", u32(i)); clay.PointerOver(id) {
			b := clay.GetElementData(id).boundingBox
			menu_open(Menu_Editor{tab_id = e.tab_id, embedded = e.modal_node != 0 ? e : nil, overflow = i + 1}, {b.x, b.y + b.height})
			return true
		}
		if !clay.PointerOver(ed_cid(e, "ed_tool", u32(i))) do continue
		if !t.enabled do return true
		if e.modal_node != 0 do editor_modal_tool(e, t.act, t.step, app.pointer)
		else if t.act != "" do action_run(t.act) // as from the palette (prepare included)
		else if t.step != .None do editor_run_action_for(e, t.step)
		return true
	}
	return clay.PointerOver(ed_cid(e, "ed_tools"))
}

// ---- breadcrumbs bar & interactive document outline popover ----

ED_OUTLINE_W :: 340
ED_OUTLINE_W_MAX :: 460
ED_OUTLINE_ROW_H :: 26
ED_OUTLINE_HEAD_H :: 26
ED_OUTLINE_MAX_ROWS :: 14

Ed_Outline :: struct {
	open:     bool,
	editor:   ^Editor,
	selected: int, // keyboard-selected symbol index (-1 = none)
	hovered:  int, // pointer-hovered symbol index (-1 = none)
	scroll:   int, // first visible symbol row index
	visible:  int, // rows drawn in the last layout
	at:       [2]f32, // framebuffer px anchor below breadcrumbs bar
	align_r:  bool, // anchor right-aligned to the Outline button when opened from it
}

ed_outline: Ed_Outline

ed_outline_close :: proc() {
	if !ed_outline.open do return
	ed_outline = {selected = -1, hovered = -1}
	app.redraw = true
}

ed_outline_close_for :: proc(e: ^Editor) {
	if ed_outline.open && ed_outline.editor == e do ed_outline_close()
}

@(private = "file")
editor_current_line :: proc(e: ^Editor) -> int {
	if e == nil do return 1
	if v := md_preview_for(e); v != nil && v.laid {
		return max(md_line_at(v, v.scroll + px(SP_2)), 1)
	}
	return ed_line_of(e, e.cursor) + 1
}

ed_outline_toggle :: proc(e: ^Editor, at: [2]f32, align_r: bool) {
	if e == nil || e.view != .File || e.image_tab || e.refused != "" do return
	if ed_outline.open && ed_outline.editor == e {
		ed_outline_close()
		return
	}
	syms := editor_symbols(e)
	cur_line := editor_current_line(e)
	enc := symbols_enclosing_index(syms, cur_line)
	if enc < 0 && len(syms) > 0 do enc = 0
	vis := min(len(syms), ED_OUTLINE_MAX_ROWS)
	scroll := 0
	if enc >= vis && vis > 0 do scroll = clamp(enc - vis / 2, 0, max(len(syms) - vis, 0))
	ed_outline = Ed_Outline{
		open     = true,
		editor   = e,
		selected = enc,
		hovered  = -1,
		scroll   = scroll,
		visible  = vis,
		at       = at,
		align_r  = align_r,
	}
	app.redraw = true
}

@(private = "file")
ed_outline_jump :: proc(e: ^Editor, sym: Document_Symbol) {
	if e == nil do return
	ed_goto(e, sym.line, 1)
	if v := md_preview_for(e); v != nil {
		v.want_line = sym.line
	}
	ed_outline_close()
	app.redraw = true
}

@(private = "file")
symbol_kind_badge :: proc(s: Document_Symbol) -> string {
	if s.kind == .Heading && s.detail != "" do return s.detail
	return SYMBOL_KIND_LABELS[s.kind]
}

@(private = "file")
symbol_kind_color :: proc(k: Symbol_Kind) -> core.Rgba {
	ec := editor_colors()
	switch k {
	case .Fn, .Method:                            return ec.syntax[.Function]
	case .Struct, .Type, .Class, .Interface, .Enum: return ec.syntax[.Type]
	case .Const:                                  return ec.syntax[.Constant]
	case .Module:                                 return ec.syntax[.Keyword]
	case .Heading:                                return ec.syntax[.Heading]
	case .Key:                                    return ec.syntax[.Property]
	}
	return theme().text_muted
}

@(private = "file")
breadcrumbs_display_path :: proc(e: ^Editor) -> string {
	if e == nil || e.path == "" do return ""
	base_dir := ""
	if cs := core.cur(); cs != nil && cs.cwd != "" do base_dir = cs.cwd
	if base_dir == "" do base_dir = core.fs_base_dir()
	if base_dir != "" {
		clean_base := strings.trim_right(base_dir, "/")
		if strings.has_prefix(e.path, clean_base) && len(e.path) > len(clean_base) && e.path[len(clean_base)] == '/' {
			return e.path[len(clean_base) + 1:]
		}
	}
	return filepath.base(e.path)
}

// Clay: slim document breadcrumbs & Outline toggle bar below the editor toolbar.
@(private = "file")
breadcrumbs_layout :: proc(e: ^Editor, host_w: f32) {
	th := theme()
	syms := editor_symbols(e)
	cur_line := editor_current_line(e)
	crumb_buf: [BREADCRUMBS_MAX]Document_Symbol
	crumbs := symbols_breadcrumbs_into(syms, cur_line, crumb_buf[:])

	outline_open := ed_outline.open && ed_outline.editor == e
	out_label := len(syms) > 0 ? fmt.tprintf("Outline (%d) %s", len(syms), outline_open ? "▴" : "▾") : fmt.tprintf("Outline %s", outline_open ? "▴" : "▾")
	out_w := text_w(out_label, FONT_UI_SMALL) + px(2 * SP_2)
	avail := max(host_w - px(2 * TERM_PAD) - out_w - px(SP_2), f32(0))

	path_lbl := breadcrumbs_display_path(e)
	sep_w := text_w("›", FONT_UI_SMALL) + px(2 * SP_1)

	if clay.UI(ed_cid(e, "ed_crumbs"))({
		clip = {horizontal = true},
		layout = {
			sizing = {clay.SizingGrow({max = host_w}), clay.SizingFixed(px(EDITOR_BREADCRUMBS_H))},
			padding = {pu(TERM_PAD), pu(TERM_PAD), 0, 0},
			childGap = pu(SP_1),
			childAlignment = {y = .Center},
		},
		backgroundColor = cc(th.bg_app),
		border = {color = cc(th.border), width = {bottom = pu(core.BORDER_W)}},
	}) {
		used: f32 = 0
		if path_lbl != "" && avail > px(SP_6) {
			max_path_w := len(crumbs) > 0 ? min(avail * 0.42, text_w(path_lbl, FONT_UI_SMALL) + px(2)) : avail
			shown_path := strings.clone(clip(path_lbl, max_path_w, FONT_UI_SMALL), context.temp_allocator)
			clay.TextDynamic(shown_path, txt_single(th.text_muted, FONT_UI_SMALL))
			used += text_w(shown_path, FONT_UI_SMALL) + px(SP_1)
		}
		for c, i in crumbs {
			room_left := avail - used - sep_w
			if room_left < px(48) do break
			clay.Text("›", txt(th.text_muted, FONT_UI_SMALL))
			used += sep_w

			badge := strings.clone(symbol_kind_badge(c), context.temp_allocator)
			badge_w := text_w(badge, FONT_UI_SMALL) + px(SP_1)
			rem := max(room_left - badge_w - px(SP_2), px(24))
			per_crumb := i < len(crumbs) - 1 ? min(rem, px(180)) : rem
			shown_name := strings.clone(clip(c.name, per_crumb, FONT_UI_SMALL), context.temp_allocator)

			cid_crumb := ed_cid(e, "ed_crumb", u32(i))
			hov := clay.PointerOver(cid_crumb)
			bg := hov ? mix(th.bg_app, th.text, TINT_BUTTON_HOVER) : core.Rgba{}
			name_col := (i == len(crumbs) - 1 || hov) ? th.text : th.text_secondary
			if clay.UI(cid_crumb)({
				layout = {
					sizing = {clay.SizingFit(), clay.SizingFixed(px(EDITOR_BREADCRUMBS_H - 6))},
					padding = {pu(SP_1), pu(SP_1), 0, 0},
					childGap = pu(SP_1),
					childAlignment = {y = .Center},
				},
				backgroundColor = cc(bg),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				clay.TextDynamic(badge, txt_single(with_alpha(symbol_kind_color(c.kind), 0.85), FONT_UI_SMALL))
				clay.TextDynamic(shown_name, txt_single(name_col, FONT_UI_SMALL))
			}
			used += badge_w + text_w(shown_name, FONT_UI_SMALL) + px(2 * SP_1 + SP_1)
		}
		grow()
		oid := ed_cid(e, "ed_outline_btn")
		ohov := clay.PointerOver(oid)
		obg := outline_open ? with_alpha(th.accent, 0.28) : (ohov ? mix(th.bg_app, th.text, TINT_BUTTON_HOVER) : core.Rgba{})
		ocol := (outline_open || ohov) ? th.text : (len(syms) > 0 ? th.text_secondary : th.text_muted)
		if clay.UI(oid)({
			layout = {
				sizing = {clay.SizingFit(), clay.SizingFixed(px(EDITOR_BREADCRUMBS_H - 6))},
				padding = {pu(SP_2), pu(SP_2), 0, 0},
				childAlignment = {y = .Center},
			},
			backgroundColor = cc(obg),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
		}) {
			clay.TextDynamic(out_label, txt_single(ocol, FONT_UI_SMALL))
		}
	}
}

// Click on the breadcrumbs strip or its Outline button. True if consumed.
@(private = "file")
breadcrumbs_click :: proc(e: ^Editor) -> bool {
	if e == nil || e.view != .File || e.image_tab || e.refused != "" do return false
	oid := ed_cid(e, "ed_outline_btn")
	if clay.PointerOver(oid) {
		at := [2]f32{0, 0}
		if d := clay.GetElementData(oid); d.found {
			at = {d.boundingBox.x + d.boundingBox.width, d.boundingBox.y + d.boundingBox.height + px(SP_1)}
		}
		ed_outline_toggle(e, at, align_r = true)
		return true
	}
	for i in 0 ..< BREADCRUMBS_MAX {
		cid_crumb := ed_cid(e, "ed_crumb", u32(i))
		if clay.PointerOver(cid_crumb) {
			at := [2]f32{0, 0}
			if d := clay.GetElementData(cid_crumb); d.found {
				at = {d.boundingBox.x, d.boundingBox.y + d.boundingBox.height + px(SP_1)}
			}
			ed_outline_toggle(e, at, align_r = false)
			return true
		}
	}
	return clay.PointerOver(ed_cid(e, "ed_crumbs"))
}

// Floating interactive Document Outline dropdown/popover (drawn in ui.odin above editors), in the
// window below top (the confirmation bar's: pane_chrome_overlays).
ed_outline_layout :: proc(w, h, top: f32) {
	if !ed_outline.open do return
	e := ed_outline.editor
	if e == nil || (e != active_editor() && !editor_modal_active(e)) || e.view != .File || e.image_tab || e.refused != "" {
		ed_outline_close()
		return
	}
	th := theme()
	syms := editor_symbols(e)
	cur_line := editor_current_line(e)
	enclosing := symbols_enclosing_index(syms, cur_line)

	max_w := max(min(px(ED_OUTLINE_W_MAX), w - px(2 * SP_2)), px(120))
	box_w := clamp(px(ED_OUTLINE_W), min(px(260), max_w), max_w)
	x := ed_outline.align_r ? ed_outline.at.x - box_w : ed_outline.at.x
	x = clamp(x, px(SP_2), max(w - box_w - px(SP_2), px(SP_2)))
	y := clamp(ed_outline.at.y, top + px(SP_2), max(h - px(120), top + px(SP_2)))

	avail_h := max(h - y - px(SP_3 + 2 * PAD_OVERLAY + ED_OUTLINE_HEAD_H + SP_1), px(ED_OUTLINE_ROW_H))
	max_rows := min(ED_OUTLINE_MAX_ROWS, max(int(avail_h / px(ED_OUTLINE_ROW_H)), 1))
	vis := min(len(syms), max_rows)
	ed_outline.visible = vis
	max_scroll := max(len(syms) - vis, 0)
	ed_outline.scroll = clamp(ed_outline.scroll, 0, max_scroll)
	if len(syms) == 0 {
		ed_outline.selected = -1
	} else {
		ed_outline.selected = clamp(ed_outline.selected, 0, len(syms) - 1)
	}

	inner_w := box_w - px(2 * PAD_OVERLAY)
	if clay.UI(clay.ID("ed_outline"))({
		layout = {
			sizing = {clay.SizingFixed(box_w), clay.SizingFit()},
			layoutDirection = .TopToBottom,
			padding = clay.PaddingAll(pu(PAD_OVERLAY)),
			childGap = pu(2),
		},
		backgroundColor = cc(th.bg_elevated),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
		border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		floating = {attachTo = .Root, offset = {x, y}, zIndex = z_for_popover()},
	}) {
		overlay_shadow("ed_outline_shadow", z_for_popover())
		// Header row
		if clay.UI()({
			layout = {
				sizing = {clay.SizingGrow(), clay.SizingFixed(px(ED_OUTLINE_HEAD_H))},
				padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
				childAlignment = {y = .Center},
			},
		}) {
			clay.Text("Outline", txt(th.text_secondary, FONT_UI_SMALL | FONT_BOLD))
			grow()
			count_lbl := len(syms) == 1 ? "1 symbol" : fmt.tprintf("%d symbols", len(syms))
			clay.TextDynamic(count_lbl, txt_single(th.text_muted, FONT_UI_SMALL))
		}
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(core.BORDER_W))}}, backgroundColor = cc(th.border)}) {}
		if len(syms) == 0 {
			if clay.UI()({
				layout = {
					sizing = {clay.SizingGrow(), clay.SizingFixed(px(ED_OUTLINE_ROW_H + SP_2))},
					padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
					childAlignment = {y = .Center},
				},
			}) {
				clay.Text("No symbols in this file", txt(th.text_muted, FONT_UI_SMALL))
			}
			return
		}
		for r in 0 ..< vis {
			idx := ed_outline.scroll + r
			sym := syms[idx]
			rid := clay.ID("ed_out_row", u32(idx))
			is_sel := idx == ed_outline.selected
			is_hov := idx == ed_outline.hovered
			is_cur := idx == enclosing
			bg := core.Rgba{}
			if is_sel || is_hov {
				bg = with_alpha(th.selected, is_sel ? 0.9 : 0.55)
			} else if is_cur {
				bg = with_alpha(th.accent, 0.16)
			}
			indent_px := f32(min(sym.depth, 5)) * px(12)
			badge := strings.clone(symbol_kind_badge(sym), context.temp_allocator)
			line_lbl := fmt.tprintf(":%d", sym.line)
			line_w := text_w(line_lbl, FONT_UI_SMALL)
			badge_w := px(42)
			name_room := max(inner_w - px(2 * PAD_ROW) - indent_px - badge_w - line_w - px(2 * SP_2), px(40))
			shown_name := strings.clone(clip(sym.name, name_room, FONT_UI_SMALL), context.temp_allocator)
			if clay.UI(rid)({
				layout = {
					sizing = {clay.SizingGrow(), clay.SizingFixed(px(ED_OUTLINE_ROW_H))},
					padding = {u16(math.round(px(PAD_ROW) + indent_px)), pu(PAD_ROW), 0, 0},
					childGap = pu(SP_1),
					childAlignment = {y = .Center},
				},
				backgroundColor = cc(bg),
				cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			}) {
				if clay.UI()({layout = {sizing = {clay.SizingFixed(badge_w), clay.SizingFit()}}}) {
					clay.TextDynamic(badge, txt_single(with_alpha(symbol_kind_color(sym.kind), 0.9), FONT_UI_SMALL))
				}
				clay.TextDynamic(shown_name, txt_single(is_cur || is_sel ? th.text : th.text_secondary, FONT_UI_SMALL))
				grow()
				clay.TextDynamic(line_lbl, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
		if max_scroll > 0 {
			if clay.UI()({
				layout = {
					sizing = {clay.SizingGrow(), clay.SizingFixed(px(20))},
					padding = {pu(PAD_ROW), pu(PAD_ROW), 0, 0},
					childAlignment = {y = .Center},
				},
			}) {
				hint := fmt.tprintf("%d–%d of %d", ed_outline.scroll + 1, ed_outline.scroll + vis, len(syms))
				clay.TextDynamic(hint, txt_single(th.text_muted, FONT_UI_SMALL))
			}
		}
	}
}

@(private = "file")
ed_outline_step :: proc(d: int) {
	e := ed_outline.editor
	if e == nil do return
	syms := editor_symbols(e)
	if len(syms) == 0 do return
	n := len(syms)
	if ed_outline.selected < 0 do ed_outline.selected = 0
	else do ed_outline.selected = (ed_outline.selected + d + n) %% n
	vis := max(ed_outline.visible, 1)
	if ed_outline.selected < ed_outline.scroll {
		ed_outline.scroll = ed_outline.selected
	} else if ed_outline.selected >= ed_outline.scroll + vis {
		ed_outline.scroll = ed_outline.selected - vis + 1
	}
	app.redraw = true
}

// Input while the Document Outline popover is open: consumes clicks, wheel, and navigation keys.
ed_outline_event :: proc(ev: ^sapp.Event) -> bool {
	if !ed_outline.open do return false
	e := ed_outline.editor
	if e == nil || (e != active_editor() && !editor_modal_active(e)) {
		ed_outline_close()
		return false
	}
	syms := editor_symbols(e)
	#partial switch ev.type {
	case .KEY_DOWN:
		app.redraw = true
		#partial switch ev.key_code {
		case .ESCAPE:
			ed_outline_close()
		case .UP:
			ed_outline_step(-1)
		case .DOWN, .TAB:
			ed_outline_step(1)
		case .PAGE_UP:
			ed_outline_step(-max(ed_outline.visible - 1, 1))
		case .PAGE_DOWN:
			ed_outline_step(max(ed_outline.visible - 1, 1))
		case .HOME:
			if len(syms) > 0 {
				ed_outline.selected = 0
				ed_outline.scroll = 0
			}
		case .END:
			if len(syms) > 0 {
				ed_outline.selected = len(syms) - 1
				ed_outline.scroll = max(len(syms) - max(ed_outline.visible, 1), 0)
			}
		case .ENTER, .KP_ENTER:
			if ed_outline.selected >= 0 && ed_outline.selected < len(syms) {
				ed_outline_jump(e, syms[ed_outline.selected])
			} else {
				ed_outline_close()
			}
		}
		return true
	case .MOUSE_MOVE:
		app.pointer = {ev.mouse_x, ev.mouse_y}
		clay.SetPointerState({ev.mouse_x, ev.mouse_y}, false)
		hov := -1
		end_i := min(len(syms), ed_outline.scroll + ed_outline.visible)
		for idx in ed_outline.scroll ..< end_i {
			if clay.PointerOver(clay.ID("ed_out_row", u32(idx))) {
				hov = idx
				break
			}
		}
		if hov != ed_outline.hovered {
			ed_outline.hovered = hov
			app.redraw = true
		}
		return true
	case .MOUSE_SCROLL:
		clay.SetPointerState({ev.mouse_x, ev.mouse_y}, false)
		if clay.PointerOver(clay.ID("ed_outline")) && len(syms) > ed_outline.visible {
			step := int(math.round(-ev.scroll_y))
			if step == 0 && ev.scroll_y != 0 do step = ev.scroll_y > 0 ? -1 : 1
			max_scroll := max(len(syms) - max(ed_outline.visible, 1), 0)
			ns := clamp(ed_outline.scroll + step, 0, max_scroll)
			if ns != ed_outline.scroll {
				ed_outline.scroll = ns
				app.redraw = true
			}
		}
		return true
	case .MOUSE_DOWN:
		clay.SetPointerState({ev.mouse_x, ev.mouse_y}, false)
		end_i := min(len(syms), ed_outline.scroll + ed_outline.visible)
		for idx in ed_outline.scroll ..< end_i {
			if clay.PointerOver(clay.ID("ed_out_row", u32(idx))) {
				ed_outline_jump(e, syms[idx])
				return true
			}
		}
		if clay.PointerOver(clay.ID("ed_outline")) do return true
		ed_outline_close()
		return true
	case .KEY_UP, .CHAR, .CLIPBOARD_PASTED, .MOUSE_UP:
		return true
	}
	return false
}
