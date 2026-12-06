package main

// Rich Diff View for the Changes tab (src/ui_changes.odin, src/core/changes.odin):
// - Theme-aware full-width line bands for added (+) and removed (-) lines (dark & light)
// - Bounded Tree-sitter syntax highlighting on context, added and removed code lines
// - Bounded O(1)-capped word/token-level intra-line diff highlights on paired -/+ runs
// - Per-hunk "Stage hunk" / "Unstage hunk" buttons reconstructing minimal single-hunk patches
// - Unified vs Side-by-side (Split) mode with synchronized vertical scroll and filler cells
// - Gutter line numbers with hover "+" click-to-comment and open/resolved comment indicators

import "base:runtime"
import "core:fmt"
import "core:hash"
import "core:math"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"
import sgl "../vendor/sokol-odin/sokol/gl"

DIFF_WORD_MAX_BYTES :: 1024 // skip word diff on very long (e.g. minified) lines
DIFF_WORD_MAX_TOKENS :: 192 // cap DP table size for O(1) bounded work per pair
DIFF_SYNTAX_BUDGET :: 200 * time.Millisecond

Diff_Line_Kind :: enum u8 {
	Hunk,
	Context,
	Added,
	Removed,
	Meta, // e.g. "\ No newline at end of file"
}

Diff_Span :: struct {
	lo, hi: int, // byte offsets within Diff_Line.code
}

Diff_Line :: struct {
	kind:       Diff_Line_Kind,
	buf_line:   int, // 0-based line index in Editor.buf
	old_line:   int, // 1-based line in old file (0 = none)
	new_line:   int, // 1-based line in new file (0 = none)
	hunk_idx:   int, // index into Diff_Doc.hunks (-1 = none)
	text:       string, // slice into Diff_Doc.raw
	code:       string, // text without leading +, -, or space (slice into Diff_Doc.raw)
	span_start: int, // index into Diff_Doc.word_spans
	span_count: int,
	tok_start:  int, // index into Diff_Doc.tokens
	tok_len:    int,
}

Diff_View_Hunk :: struct {
	header_line: int, // index into Diff_Doc.lines
	end_line:    int, // exclusive index into Diff_Doc.lines
	old_start:   int,
	old_count:   int,
	new_start:   int,
	new_count:   int,
	header:      string, // slice into Diff_Doc.raw
	raw_start:   int, // byte offset in Diff_Doc.raw
	raw_end:     int,
	complete:    bool, // true iff actual old/new line counts match @@ -os,oc +ns,nc @@ (false if truncated)
}

Split_Row :: struct {
	is_hunk:    bool,
	left_line:  int, // index into Diff_Doc.lines (-1 = empty filler)
	right_line: int, // index into Diff_Doc.lines (-1 = empty filler)
	hunk_idx:   int,
}

Diff_View_Hunk_Btn :: struct {
	x, y, w, h: f32,
	hunk_idx:   int,
	reverse:    bool,
}

Diff_Gutter_Hit :: struct {
	x, y, w, h: f32,
	line:       int, // 1-based line to anchor comment to
	line_idx:   int, // index into Diff_Doc.lines
}

Diff_Doc :: struct {
	allocator:    runtime.Allocator,
	gen:          u64,
	text_hash:    u64,
	buf_len:      int,
	path:         string, // owned
	raw:          string, // owned copy of the diff text
	lines:        [dynamic]Diff_Line,
	hunks:        [dynamic]Diff_View_Hunk,
	word_spans:   [dynamic]Diff_Span,
	tokens:       [dynamic]Syntax_Token,
	split_rows:   [dynamic]Split_Row,
	lang_name:    string,
	syntax_ok:    bool,
	// Split mode scroll state (synchronized vertical scroll for left & right panes)
	split_top:    int,
	split_frac:   f32,
	// Per-frame interactive hit rects (rebuilt on each draw)
	hunk_btns:    [dynamic]Diff_View_Hunk_Btn,
	gutter_hits:  [dynamic]Diff_Gutter_Hit,
	hover_hunk:   int, // -1 = none
	hover_gutter: int, // line_idx, -1 = none
	last_area:    [4]f32, // x, y, w, h of last draw
	drawn:        bool,
}

diff_docs: map[u64]^Diff_Doc

diff_view_drop :: proc(tab_id: u64) {
	if doc, ok := diff_docs[tab_id]; ok {
		diff_doc_destroy(doc)
		free(doc, doc.allocator)
		delete_key(&diff_docs, tab_id)
	}
}

diff_doc_destroy :: proc(doc: ^Diff_Doc) {
	if doc == nil do return
	a := doc.allocator
	if a.procedure == nil do a = context.allocator
	delete(doc.path, a)
	delete(doc.raw, a)
	delete(doc.lines)
	delete(doc.hunks)
	delete(doc.word_spans)
	delete(doc.tokens)
	delete(doc.split_rows)
	delete(doc.hunk_btns)
	delete(doc.gutter_hits)
	doc^ = {}
}

// ---- hunk header & patch reconstruction ----

// Parses "@@ -old_start[,old_count] +new_start[,new_count] @@..." cleanly.
diff_parse_hunk_header :: proc(head: string) -> (old_start, old_count, new_start, new_count: int, ok: bool) {
	if !strings.has_prefix(head, "@@ ") do return
	rest := head[3:]
	end := strings.index(rest, " @@")
	if end < 0 do return
	ranges := strings.trim_space(rest[:end])
	parse_pair :: proc(s: string) -> (start, count: int, valid: bool) {
		if len(s) < 2 do return
		body := s[1:]
		if comma := strings.index_byte(body, ','); comma >= 0 {
			a, ok1 := strconv.parse_int(body[:comma])
			b, ok2 := strconv.parse_int(body[comma + 1:])
			if !ok1 || !ok2 || a < 0 || b < 0 do return
			return a, b, true
		}
		a, ok1 := strconv.parse_int(body)
		if !ok1 || a < 0 do return
		return a, 1, true
	}
	parts := strings.fields(ranges, context.temp_allocator)
	if len(parts) < 2 do return
	if !strings.has_prefix(parts[0], "-") || !strings.has_prefix(parts[1], "+") do return
	os_v, oc_v, ok1 := parse_pair(parts[0])
	ns_v, nc_v, ok2 := parse_pair(parts[1])
	if !ok1 || !ok2 do return
	return os_v, oc_v, ns_v, nc_v, true
}

// Reconstructs a minimal valid single-hunk unified patch suitable for `git apply --cached`.
// When git's authentic file `header` is provided (from changes_diff_read), it is preserved verbatim
// so modes (`new file mode 100755`, `deleted file mode 100755`, renames, empty-file edits) stay exact.
// Without `header`, standard modify headers (`--- a/...` / `+++ b/...`) are emitted — never guessing
// new/deleted file mode from `-0,0` / `+0,0` hunk ranges.
diff_build_hunk_patch :: proc(path, old_path, hunk_text: string, header := "", allocator := context.temp_allocator) -> string {
	if (path == "" && header == "") || hunk_text == "" do return ""
	first_nl := strings.index_byte(hunk_text, '\n')
	head := first_nl >= 0 ? hunk_text[:first_nl] : hunk_text
	if _, _, _, _, ok := diff_parse_hunk_header(head); !ok do return ""
	b := strings.builder_make(allocator)
	if header != "" {
		strings.write_string(&b, header)
		if !strings.has_suffix(header, "\n") do strings.write_byte(&b, '\n')
	} else {
		a_path := old_path != "" ? old_path : path
		fmt.sbprintf(&b, "diff --git a/%s b/%s\n--- a/%s\n+++ b/%s\n", a_path, path, a_path, path)
	}
	strings.write_string(&b, hunk_text)
	if !strings.has_suffix(hunk_text, "\n") do strings.write_byte(&b, '\n')
	return strings.to_string(b)
}

// Strict new-file line anchor for diff comments: only Added and Context lines (new_line > 0)
// accept code comments so Removed lines never attach to unrelated new-file line numbers.
diff_comment_anchor_line :: proc(dl: Diff_Line) -> int {
	return dl.new_line > 0 ? dl.new_line : 0
}

// ---- word-level / intra-line diff ----

@(private = "file")
Word_Tok :: struct {
	lo, hi: int,
}

@(private = "file")
is_word_byte :: proc(b: u8) -> bool {
	return (b >= 'a' && b <= 'z') || (b >= 'A' && b <= 'Z') || (b >= '0' && b <= '9') || b == '_' || b >= 0x80
}

@(private = "file")
tokenize_words :: proc(s: string, out: ^[dynamic]Word_Tok) {
	clear(out)
	n := len(s)
	i := 0
	for i < n {
		c := s[i]
		start := i
		if c == ' ' || c == '\t' {
			for i < n && (s[i] == ' ' || s[i] == '\t') do i += 1
		} else if is_word_byte(c) {
			for i < n && is_word_byte(s[i]) do i += 1
		} else {
			i += 1
		}
		append(out, Word_Tok{start, i})
	}
}

@(private = "file")
append_merged_span :: proc(dst: ^[dynamic]Diff_Span, lo, hi: int) {
	if hi <= lo do return
	if len(dst) > 0 && dst[len(dst) - 1].hi == lo {
		dst[len(dst) - 1].hi = hi
	} else {
		append(dst, Diff_Span{lo, hi})
	}
}

// Computes word/token-level changed byte spans for a paired removed/added line.
// Strictly bounded: lines over DIFF_WORD_MAX_BYTES return empty spans in O(1),
// and diffs with > DIFF_WORD_MAX_TOKENS changed middle tokens highlight the changed middle in O(1).
diff_compute_word_spans :: proc(old_code, new_code: string, allocator := context.temp_allocator) -> (old_spans, new_spans: [dynamic]Diff_Span) {
	old_spans = make([dynamic]Diff_Span, allocator)
	new_spans = make([dynamic]Diff_Span, allocator)
	if old_code == new_code do return
	if len(old_code) > DIFF_WORD_MAX_BYTES || len(new_code) > DIFF_WORD_MAX_BYTES do return

	at := make([dynamic]Word_Tok, context.temp_allocator)
	bt := make([dynamic]Word_Tok, context.temp_allocator)
	tokenize_words(old_code, &at)
	tokenize_words(new_code, &bt)

	na, nb := len(at), len(bt)
	// Fast O(n) common prefix & suffix trim
	pref := 0
	for pref < na && pref < nb {
		sa := old_code[at[pref].lo:at[pref].hi]
		sb := new_code[bt[pref].lo:bt[pref].hi]
		if sa != sb do break
		pref += 1
	}
	suf := 0
	for pref + suf < na && pref + suf < nb {
		sa := old_code[at[na - 1 - suf].lo:at[na - 1 - suf].hi]
		sb := new_code[bt[nb - 1 - suf].lo:bt[nb - 1 - suf].hi]
		if sa != sb do break
		suf += 1
	}

	am := at[pref:na - suf]
	bm := bt[pref:nb - suf]
	ma, mb := len(am), len(bm)
	if ma == 0 && mb == 0 do return
	if ma == 0 {
		append_merged_span(&new_spans, bm[0].lo, bm[mb - 1].hi)
		return
	}
	if mb == 0 {
		append_merged_span(&old_spans, am[0].lo, am[ma - 1].hi)
		return
	}
	if ma > DIFF_WORD_MAX_TOKENS || mb > DIFF_WORD_MAX_TOKENS {
		append_merged_span(&old_spans, am[0].lo, am[ma - 1].hi)
		append_merged_span(&new_spans, bm[0].lo, bm[mb - 1].hi)
		return
	}

	// Compact LCS DP over middle tokens (bounded <= 192x192)
	cols := mb + 1
	dp := make([]u16, (ma + 1) * cols, context.temp_allocator)
	for i := ma - 1; i >= 0; i -= 1 {
		sa := old_code[am[i].lo:am[i].hi]
		for j := mb - 1; j >= 0; j -= 1 {
			sb := new_code[bm[j].lo:bm[j].hi]
			if sa == sb {
				dp[i * cols + j] = dp[(i + 1) * cols + (j + 1)] + 1
			} else {
				down := dp[(i + 1) * cols + j]
				right := dp[i * cols + (j + 1)]
				dp[i * cols + j] = max(down, right)
			}
		}
	}

	a_keep := make([]bool, ma, context.temp_allocator)
	b_keep := make([]bool, mb, context.temp_allocator)
	i, j := 0, 0
	for i < ma && j < mb {
		sa := old_code[am[i].lo:am[i].hi]
		sb := new_code[bm[j].lo:bm[j].hi]
		if sa == sb {
			a_keep[i] = true
			b_keep[j] = true
			i += 1
			j += 1
		} else if dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)] {
			i += 1
		} else {
			j += 1
		}
	}

	for k in 0 ..< ma do if !a_keep[k] do append_merged_span(&old_spans, am[k].lo, am[k].hi)
	for k in 0 ..< mb do if !b_keep[k] do append_merged_span(&new_spans, bm[k].lo, bm[k].hi)
	return
}

// ---- side-by-side row alignment ----

diff_build_split_rows :: proc(lines: []Diff_Line, allocator := context.allocator) -> [dynamic]Split_Row {
	rows := make([dynamic]Split_Row, 0, len(lines), allocator)
	n := len(lines)
	i := 0
	for i < n {
		l := lines[i]
		switch l.kind {
		case .Hunk:
			append(&rows, Split_Row{is_hunk = true, left_line = i, right_line = i, hunk_idx = l.hunk_idx})
			i += 1
		case .Context, .Meta:
			append(&rows, Split_Row{left_line = i, right_line = i, hunk_idx = l.hunk_idx})
			i += 1
		case .Removed:
			r0 := i
			for i < n && lines[i].kind == .Removed do i += 1
			r1 := i
			a0 := i
			for i < n && lines[i].kind == .Added do i += 1
			a1 := i
			rc, ac := r1 - r0, a1 - a0
			cnt := max(rc, ac)
			for k in 0 ..< cnt {
				li := k < rc ? r0 + k : -1
				ri := k < ac ? a0 + k : -1
				append(&rows, Split_Row{left_line = li, right_line = ri, hunk_idx = l.hunk_idx})
			}
		case .Added:
			append(&rows, Split_Row{left_line = -1, right_line = i, hunk_idx = l.hunk_idx})
			i += 1
		}
	}
	return rows
}

// ---- full diff parsing + word spans + bounded syntax highlighting ----

diff_parse :: proc(raw: string, file_path: string, syntax_budget_override := time.Duration(0), allocator := context.allocator) -> Diff_Doc {
	doc := Diff_Doc {
		allocator    = allocator,
		path         = strings.clone(file_path, allocator),
		raw          = strings.clone(raw, allocator),
		lines        = make([dynamic]Diff_Line, allocator),
		hunks        = make([dynamic]Diff_View_Hunk, allocator),
		word_spans   = make([dynamic]Diff_Span, allocator),
		tokens       = make([dynamic]Syntax_Token, allocator),
		hunk_btns    = make([dynamic]Diff_View_Hunk_Btn, allocator),
		gutter_hits  = make([dynamic]Diff_Gutter_Hit, allocator),
		hover_hunk   = -1,
		hover_gutter = -1,
	}

	// 1. Parse lines and hunks directly as slices into doc.raw
	s := doc.raw
	pos := 0
	buf_line := 0
	cur_hunk := -1
	cur_hunk_ok := false
	seen_old, seen_new := 0, 0
	old_ln, new_ln := 0, 0
	for pos < len(s) {
		nl := strings.index_byte(s[pos:], '\n')
		line_end := nl >= 0 ? pos + nl : len(s)
		next_pos := nl >= 0 ? line_end + 1 : len(s)
		text := s[pos:line_end]
		if len(text) > 0 && text[len(text) - 1] == '\r' do text = text[:len(text) - 1]

		dl := Diff_Line{buf_line = buf_line, hunk_idx = cur_hunk, text = text, code = text}
		switch {
		case strings.has_prefix(text, "@@ "):
			os_v, oc_v, ns_v, nc_v, ok := diff_parse_hunk_header(text)
			if cur_hunk >= 0 {
				doc.hunks[cur_hunk].end_line = len(doc.lines)
				doc.hunks[cur_hunk].raw_end = pos
				doc.hunks[cur_hunk].complete = cur_hunk_ok && seen_old == doc.hunks[cur_hunk].old_count && seen_new == doc.hunks[cur_hunk].new_count
			}
			cur_hunk = len(doc.hunks)
			cur_hunk_ok = ok
			seen_old, seen_new = 0, 0
			append(&doc.hunks, Diff_View_Hunk {
				header_line = len(doc.lines),
				end_line    = len(doc.lines) + 1,
				old_start   = ok ? os_v : 1,
				old_count   = ok ? oc_v : 0,
				new_start   = ok ? ns_v : 1,
				new_count   = ok ? nc_v : 0,
				header      = text,
				raw_start   = pos,
				raw_end     = next_pos,
			})
			old_ln = ok ? os_v : 1
			new_ln = ok ? ns_v : 1
			dl.kind = .Hunk
			dl.hunk_idx = cur_hunk
		case cur_hunk >= 0 && len(text) > 0 && text[0] == '+':
			dl.kind = .Added
			dl.code = text[1:]
			dl.new_line = new_ln
			new_ln += 1
			seen_new += 1
		case cur_hunk >= 0 && len(text) > 0 && text[0] == '-':
			dl.kind = .Removed
			dl.code = text[1:]
			dl.old_line = old_ln
			old_ln += 1
			seen_old += 1
		case cur_hunk >= 0 && len(text) > 0 && text[0] == ' ':
			dl.kind = .Context
			dl.code = text[1:]
			dl.old_line = old_ln
			dl.new_line = new_ln
			old_ln += 1
			new_ln += 1
			seen_old += 1
			seen_new += 1
		case cur_hunk >= 0 && len(text) == 0:
			dl.kind = .Context
			dl.code = ""
			dl.old_line = old_ln
			dl.new_line = new_ln
			old_ln += 1
			new_ln += 1
			seen_old += 1
			seen_new += 1
		case:
			dl.kind = .Meta
		}
		append(&doc.lines, dl)
		buf_line += 1
		pos = next_pos
	}
	if cur_hunk >= 0 {
		doc.hunks[cur_hunk].end_line = len(doc.lines)
		doc.hunks[cur_hunk].raw_end = len(s)
		doc.hunks[cur_hunk].complete = cur_hunk_ok && seen_old == doc.hunks[cur_hunk].old_count && seen_new == doc.hunks[cur_hunk].new_count
	}

	// 2. Word-level diff spans for consecutive Removed -> Added runs
	i := 0
	for i < len(doc.lines) {
		if doc.lines[i].kind != .Removed {
			i += 1
			continue
		}
		r0 := i
		for i < len(doc.lines) && doc.lines[i].kind == .Removed do i += 1
		r1 := i
		a0 := i
		for i < len(doc.lines) && doc.lines[i].kind == .Added do i += 1
		a1 := i
		pairs := min(r1 - r0, a1 - a0)
		for k in 0 ..< pairs {
			osp, nsp := diff_compute_word_spans(doc.lines[r0 + k].code, doc.lines[a0 + k].code, context.temp_allocator)
			if len(osp) > 0 {
				doc.lines[r0 + k].span_start = len(doc.word_spans)
				doc.lines[r0 + k].span_count = len(osp)
				append(&doc.word_spans, ..osp[:])
			}
			if len(nsp) > 0 {
				doc.lines[a0 + k].span_start = len(doc.word_spans)
				doc.lines[a0 + k].span_count = len(nsp)
				append(&doc.word_spans, ..nsp[:])
			}
		}
	}

	// 3. Side-by-side row alignment
	doc.split_rows = diff_build_split_rows(doc.lines[:], allocator)

	// 4. Bounded Tree-sitter syntax highlighting on code lines (new stream + old stream)
	diff_highlight_syntax(&doc, file_path, syntax_budget_override)
	return doc
}

@(private = "file")
diff_highlight_syntax :: proc(doc: ^Diff_Doc, file_path: string, budget_override: time.Duration) {
	lang := language_for_path(file_path)
	if lang == nil do return
	doc.lang_name = lang.name
	if len(doc.raw) == 0 || len(doc.raw) > SYNTAX_MAX_BYTES do return
	budget := budget_override != 0 ? budget_override : DIFF_SYNTAX_BUDGET
	if budget < 0 do return

	Stream_Entry :: struct {
		line_idx: int,
		offset:   int,
		length:   int,
	}
	new_b := strings.builder_make(context.temp_allocator)
	old_b := strings.builder_make(context.temp_allocator)
	new_map := make([dynamic]Stream_Entry, context.temp_allocator)
	old_map := make([dynamic]Stream_Entry, context.temp_allocator)
	has_removed := false

	for l, idx in doc.lines {
		#partial switch l.kind {
		case .Context:
			off_n := strings.builder_len(new_b)
			strings.write_string(&new_b, l.code)
			strings.write_byte(&new_b, '\n')
			append(&new_map, Stream_Entry{idx, off_n, len(l.code)})
			off_o := strings.builder_len(old_b)
			strings.write_string(&old_b, l.code)
			strings.write_byte(&old_b, '\n')
			append(&old_map, Stream_Entry{idx, off_o, len(l.code)})
		case .Added:
			off_n := strings.builder_len(new_b)
			strings.write_string(&new_b, l.code)
			strings.write_byte(&new_b, '\n')
			append(&new_map, Stream_Entry{idx, off_n, len(l.code)})
		case .Removed:
			has_removed = true
			off_o := strings.builder_len(old_b)
			strings.write_string(&old_b, l.code)
			strings.write_byte(&old_b, '\n')
			append(&old_map, Stream_Entry{idx, off_o, len(l.code)})
		}
	}

	new_src := strings.to_string(new_b)
	if len(new_src) > 0 && len(new_src) <= SYNTAX_MAX_BYTES {
		if toks, ok := syntax_highlight_string(lang, new_src, budget, context.temp_allocator); ok {
			doc.syntax_ok = true
			for e in new_map {
				if e.length <= 0 || e.offset + e.length > len(toks) do continue
				doc.lines[e.line_idx].tok_start = len(doc.tokens)
				doc.lines[e.line_idx].tok_len = e.length
				append(&doc.tokens, ..toks[e.offset:e.offset + e.length])
			}
		}
	}
	old_src := strings.to_string(old_b)
	if has_removed && len(old_src) > 0 && len(old_src) <= SYNTAX_MAX_BYTES {
		if toks, ok := syntax_highlight_string(lang, old_src, budget, context.temp_allocator); ok {
			doc.syntax_ok = true
			for e in old_map {
				if doc.lines[e.line_idx].kind != .Removed do continue
				if e.length <= 0 || e.offset + e.length > len(toks) do continue
				doc.lines[e.line_idx].tok_start = len(doc.tokens)
				doc.lines[e.line_idx].tok_len = e.length
				append(&doc.tokens, ..toks[e.offset:e.offset + e.length])
			}
		}
	}
}

// Fast zero-allocation FNV-1a 64-bit hash over a Text_Buffer's raw chunks.
@(private = "file")
diff_buf_hash :: proc(b: ^Text_Buffer) -> (h: u64, nbytes: int) {
	h = 0xcbf29ce484222325
	nbytes = tb_len(b)
	off := 0
	for off < nbytes {
		ch := tb_chunk(b, off)
		if len(ch) == 0 do break
		h = hash.fnv64a(ch, h)
		off += len(ch)
	}
	return h, nbytes
}

// Returns the cached Diff_Doc for a Changes tab, rebuilding only when path or content changed.
diff_doc_ensure :: proc(tab_id: u64, e: ^Editor) -> ^Diff_Doc {
	doc := diff_docs[tab_id] or_else nil
	if doc != nil && doc.gen == e.gen && doc.path == e.path do return doc
	h, nbytes := diff_buf_hash(&e.buf)
	if doc != nil && doc.path == e.path && doc.buf_len == nbytes && doc.text_hash == h {
		doc.gen = e.gen
		return doc
	}
	alloc := runtime.heap_allocator()
	old_split_top := doc != nil && doc.path == e.path ? doc.split_top : 0
	old_split_frac := doc != nil && doc.path == e.path ? doc.split_frac : 0
	if doc == nil {
		if diff_docs == nil do diff_docs = make(map[u64]^Diff_Doc, alloc)
		doc = new(Diff_Doc, alloc)
		diff_docs[tab_id] = doc
	} else {
		diff_doc_destroy(doc)
	}
	raw := tb_text(&e.buf, context.temp_allocator)
	doc^ = diff_parse(raw, e.path, DIFF_SYNTAX_BUDGET, alloc)
	doc.gen = e.gen
	doc.text_hash = h
	doc.buf_len = nbytes
	doc.split_top = clamp(old_split_top, 0, max(len(doc.split_rows) - 1, 0))
	doc.split_frac = old_split_frac
	return doc
}

// ---- theme colors for rich diff bands & word highlights ----

@(private = "file")
Diff_Palette :: struct {
	add_band:     core.Rgba,
	rem_band:     core.Rgba,
	add_word:     core.Rgba,
	rem_word:     core.Rgba,
	hunk_bg:      core.Rgba,
	hunk_text:    core.Rgba,
	filler_bg:    core.Rgba,
	filler_hatch: core.Rgba,
	btn_bg:       core.Rgba,
	btn_hover:    core.Rgba,
	btn_text:     core.Rgba,
	gutter_bg:    core.Rgba,
}

@(private = "file")
diff_palette :: proc() -> Diff_Palette {
	th := theme()
	ec := editor_colors()
	light := core.theme_is_light()
	return Diff_Palette {
		add_band     = with_alpha(ec.diff_added, light ? 0.13 : 0.15),
		rem_band     = with_alpha(ec.diff_removed, light ? 0.12 : 0.15),
		add_word     = with_alpha(ec.diff_added, light ? 0.28 : 0.34),
		rem_word     = with_alpha(ec.diff_removed, light ? 0.26 : 0.34),
		hunk_bg      = mix(th.bg_app, th.accent, light ? 0.08 : 0.12),
		hunk_text    = th.accent,
		filler_bg    = mix(th.bg_app, th.text, light ? 0.04 : 0.03),
		filler_hatch = with_alpha(th.border, light ? 0.65 : 0.55),
		btn_bg       = mix(th.bg_elevated, th.text, TINT_BUTTON),
		btn_hover    = mix(th.bg_elevated, th.text, TINT_BUTTON_HOVER * 1.3),
		btn_text     = th.text,
		gutter_bg    = mix(th.bg_app, th.text, light ? 0.02 : 0.015),
	}
}

@(private = "file")
diff_sgl_scissor :: proc(x, y, w, h: f32) {
	sgl.end()
	sgl.scissor_rect(i32(x), i32(y), max(i32(w), 0), max(i32(h), 0), true)
	sgl.begin_quads()
}

@(private = "file")
diff_draw_cell :: proc(r: rune, x, baseline: f32, col: core.Rgba) {
	cps := [1]rune{r}
	draw_run(text_cell_run(cps[:], false, false, 1), x, baseline, col)
}

@(private = "file")
diff_draw_code_line :: proc(
	doc: ^Diff_Doc,
	dl: ^Diff_Line,
	ox, ry, lh, baseline, cw, clip_x, clip_w: f32,
	first_col: int,
	word_col: core.Rgba,
	ec: ^Editor_Colors,
) {
	text := dl.code
	// Word-level diff highlight spans (drawn over the line band, under glyphs)
	if dl.span_count > 0 && word_col.a > 0 {
		spans := doc.word_spans[dl.span_start:dl.span_start + dl.span_count]
		for sp in spans {
			x0 := ox + f32(disp_col(text, sp.lo)) * cw
			x1 := ox + f32(disp_col(text, sp.hi)) * cw
			if x1 > clip_x && x0 < clip_x + clip_w {
				draw_rect(x0, ry, max(x1 - x0, cw * 0.4), lh, word_col)
			}
		}
	}
	// Syntax-colored code glyphs
	toks := dl.tok_len > 0 ? doc.tokens[dl.tok_start:dl.tok_start + dl.tok_len] : nil
	dcol := 0
	i := 0
	for i < len(text) {
		r, sz := utf8.decode_rune(text[i:])
		cps: [8]rune
		cps[0] = r
		nc := 1
		j := i + sz
		for j < len(text) && nc < len(cps) {
			r2, s2 := utf8.decode_rune(text[j:])
			if rune_cols(r2) != 0 do break
			cps[nc] = r2
			nc += 1
			j += s2
		}
		span := r == '\t' ? (dcol / EDITOR_TAB_WIDTH + 1) * EDITOR_TAB_WIDTH - dcol : max(rune_cols(r), 1)
		px_x := ox + f32(dcol) * cw
		visible := px_x + f32(span) * cw > clip_x && px_x < clip_x + clip_w
		if visible && r != '\t' && r != ' ' {
			col := ec.syntax[.Plain]
			if toks != nil && i < len(toks) do col = ec.syntax[toks[i]]
			if r < 0x20 || r == 0x7f do cps[0] = 0x2400 + (r == 0x7f ? 0x21 : r)
			run := text_cell_run(cps[:nc], false, false, span == 2 ? 2 : 1)
			draw_run(run, px_x, ry + baseline, col)
		}
		dcol += span
		i = j
	}
}

@(private = "file")
diff_draw_hunk_row :: proc(
	doc: ^Diff_Doc,
	dl: ^Diff_Line,
	x, ry, w, lh: f32,
	pal: Diff_Palette,
	can_stage_hunk: bool,
	showing_staged: bool,
	busy: bool,
) {
	th := theme()
	draw_rect(x, ry, w, lh, pal.hunk_bg)
	draw_rect(x, ry, w, px(core.BORDER_W), th.border)
	draw_rect(x, ry + lh - px(core.BORDER_W), w, px(core.BORDER_W), th.border)

	btn_w: f32 = 0
	hunk_complete := dl.hunk_idx >= 0 && dl.hunk_idx < len(doc.hunks) && doc.hunks[dl.hunk_idx].complete
	if can_stage_hunk && hunk_complete {
		label := showing_staged ? "Unstage hunk" : "Stage hunk"
		bw := text_width(label, .UI_Small) + px(2 * SP_2)
		bh := max(lh - px(4), text_line_height(.UI_Small) + px(2))
		bx := x + w - bw - px(SP_2)
		by := ry + (lh - bh) / 2
		hovered := !busy && app.pointer.x >= bx && app.pointer.x <= bx + bw && app.pointer.y >= by && app.pointer.y <= by + bh
		bg := hovered ? pal.btn_hover : pal.btn_bg
		col := busy ? with_alpha(th.text_muted, DISABLED_ALPHA + 0.2) : pal.btn_text
		draw_rect(bx, by, bw, bh, bg)
		draw_rect(bx, by, bw, px(core.BORDER_W), th.border)
		draw_rect(bx, by + bh - px(core.BORDER_W), bw, px(core.BORDER_W), th.border)
		draw_rect(bx, by, px(core.BORDER_W), bh, th.border)
		draw_rect(bx + bw - px(core.BORDER_W), by, px(core.BORDER_W), bh, th.border)
		draw_text(bx + px(SP_2), by + (bh - text_line_height(.UI_Small)) / 2, label, col, .UI_Small)
		if !busy {
			append(&doc.hunk_btns, Diff_View_Hunk_Btn{bx, by, bw, bh, dl.hunk_idx, showing_staged})
		}
		btn_w = bw + px(SP_3)
	}

	ty := ry + (lh - text_line_height(.UI_Small)) / 2
	room := max(w - btn_w - px(SP_4), px(40))
	draw_text(x + px(SP_3), ty, clip(dl.text, room, FONT_UI_SMALL), pal.hunk_text, .UI_Small)
}

@(private = "file")
diff_draw_gutter_badge :: proc(tab_id: u64, rel_file: string, anchor_line: int, gx, ry, gw, lh, baseline, cw: f32, hovered: bool, can_comment: bool) {
	th := theme()
	open_n, res_n := code_comments_on_line(tab_id, rel_file, anchor_line)
	if open_n > 0 || res_n > 0 {
		col := open_n > 0 ? th.accent : th.done
		dot_sz := px(DOT + 1)
		dx := gx + (gw - dot_sz) / 2
		dy := ry + (lh - dot_sz) / 2
		draw_rect(dx, dy, dot_sz, dot_sz, col)
	} else if hovered && can_comment {
		draw_rect(gx + px(1), ry + px(2), max(gw - px(2), cw), max(lh - px(4), cw), with_alpha(th.accent, 0.22))
		diff_draw_cell('+', gx + (gw - cw) / 2, ry + baseline, th.accent)
	}
}

@(private = "file")
diff_draw_status_line :: proc(e: ^Editor, doc: ^Diff_Doc, v: ^core.Changes_View, x, y, w, h: f32) {
	th := theme()
	draw_rect(x, y, w, h, th.bg_app)
	draw_rect(x, y, w, px(core.BORDER_W), th.border)
	ty := y + (h - text_line_height(.UI_Small)) / 2
	left := changes_status_text(e.tab_id)
	draw_text(x + px(TERM_PAD), ty, left, th.text_muted, .UI_Small)
	mode := v != nil && v.split_mode ? "Split" : "Unified"
	lang := doc.lang_name != "" ? doc.lang_name : "plain text"
	hunks := fmt.tprintf("%d %s", len(doc.hunks), len(doc.hunks) == 1 ? "hunk" : "hunks")
	rs := fmt.tprintf("%s   %s   %s", hunks, mode, lang)
	draw_text(x + w - px(TERM_PAD) - text_width(rs, .UI_Small), ty, rs, th.text_muted, .UI_Small)
}

// Draws the Changes tab's rich diff view (Unified or Split mode).
diff_view_draw :: proc(tab_id: u64, x, y, w, h: f32) {
	e := editor_of(tab_id)
	if e == nil do return
	if e.refused != "" {
		editor_draw(e, x, y, w, h)
		return
	}
	v := core.changes_view(tab_id)
	f: ^core.Change_File
	if v != nil do _, f = core.changes_selected(v)
	doc := diff_doc_ensure(tab_id, e)
	clear(&doc.hunk_btns)
	clear(&doc.gutter_hits)
	doc.last_area = {x, y, w, h}
	doc.drawn = true

	th := theme()
	ec := editor_colors()
	pal := diff_palette()
	draw_rect(x, y, w, h, th.bg_app)

	lh := math.round(font.cell_h + px(EDITOR_LINE_PAD))
	cw := font.cell_w
	body_h := max(h - lh, lh)
	rows_fit := max(int(body_h / lh), 1)
	baseline := math.round((lh - font.cell_h) / 2) + font.baseline

	// Update e.area so editor_text_hit, ⌘F find, and keyboard scrolling stay coherent
	digits := max(3, len(fmt.tprint(max(len(doc.lines), 1))))
	badge_w := px(16)
	sign_w := cw + px(SP_1)
	num_col_w := f32(digits) * cw + px(SP_2)
	u_gutter_w := badge_w + 2 * num_col_w + px(SP_1)
	e.area = Layout_Metrics {
		x        = x + u_gutter_w + sign_w,
		y        = y,
		w        = max(w - u_gutter_w - sign_w - px(SP_2), cw),
		h        = body_h,
		gutter_x = x,
		lh       = lh,
		cw       = cw,
		cols     = max(int((w - u_gutter_w - sign_w) / cw), 8),
		rows     = rows_fit,
		digits   = digits,
	}
	e.area_drawn = true
	e.view_rows = rows_fit
	if e.bar == .Find || e.bar == .Replace do find_update(e)

	vbusy := ""
	if v != nil do vbusy, _, _ = core.changes_status(v)
	busy := vbusy != ""
	showing_staged := core.changes_view_showing_staged(v, f)
	can_stage_hunk := f != nil && f.scope == .Uncommitted && f.status != '?' && f.status != 'U' && !f.credential
	rel_file, can_comment := "", false
	if v != nil && f != nil {
		abs := strings.concatenate({v.root, "/", f.path}, context.temp_allocator)
		rel_file, can_comment = code_comment_rel_path(tab_id, abs)
	}

	if v != nil && v.split_mode {
		diff_draw_split(tab_id, e, doc, x, y, w, body_h, lh, cw, baseline, digits, badge_w, pal, ec, th, can_stage_hunk, showing_staged, busy, rel_file, can_comment)
	} else {
		diff_draw_unified(tab_id, e, doc, x, y, w, body_h, lh, cw, baseline, digits, badge_w, num_col_w, u_gutter_w, sign_w, pal, ec, th, can_stage_hunk, showing_staged, busy, rel_file, can_comment)
	}

	diff_sgl_scissor(0, 0, 1 << 15, 1 << 15)
	diff_draw_status_line(e, doc, v, x, y + h - lh, w, lh)
}

@(private = "file")
diff_draw_unified :: proc(
	tab_id: u64,
	e: ^Editor,
	doc: ^Diff_Doc,
	x, y, w, body_h, lh, cw, baseline: f32,
	digits: int,
	badge_w, num_col_w, gutter_w, sign_w: f32,
	pal: Diff_Palette,
	ec: ^Editor_Colors,
	th: ^Theme,
	can_stage_hunk, showing_staged, busy: bool,
	rel_file: string,
	can_comment: bool,
) {
	n := len(doc.lines)
	if n == 0 do return
	e.top = clamp(e.top, 0, n - 1)
	sel_lo, sel_hi := ed_selection(e)
	fm := e.find.matches[:]
	code_x := x + gutter_w + sign_w
	code_w := max(w - gutter_w - sign_w, cw)
	ox := code_x - e.scroll_x
	first_col := int(e.scroll_x / cw)

	// Gutter background strip
	draw_rect(x, y, gutter_w, body_h, pal.gutter_bg)
	draw_rect(x + gutter_w, y, px(core.BORDER_W), body_h, th.border)

	row_y := y - e.frac
	for li := e.top; li < n && row_y < y + body_h; li += 1 {
		ry := row_y
		row_y += lh
		if ry + lh <= y do continue
		dl := &doc.lines[li]

		if dl.kind == .Hunk {
			diff_sgl_scissor(x, y, w, body_h)
			diff_draw_hunk_row(doc, dl, x, ry, w, lh, pal, can_stage_hunk, showing_staged, busy)
			continue
		}

		// Line band fill across entire width
		band := core.Rgba{}
		word_col := core.Rgba{}
		switch dl.kind {
		case .Added:   band, word_col = pal.add_band, pal.add_word
		case .Removed: band, word_col = pal.rem_band, pal.rem_word
		case .Context, .Meta, .Hunk:
		}
		if band.a > 0 {
			diff_sgl_scissor(x, y, w, body_h)
			draw_rect(x, ry, w, lh, band)
		}

		// Gutter: comment dot / hover "+" (strictly on new_line > 0) + old line + new line
		diff_sgl_scissor(x, y, gutter_w + sign_w, body_h)
		anchor_line := diff_comment_anchor_line(dl^)
		if anchor_line > 0 {
			hovered := app.pointer.x >= x && app.pointer.x < x + gutter_w && app.pointer.y >= ry && app.pointer.y < ry + lh
			diff_draw_gutter_badge(tab_id, rel_file, anchor_line, x + px(2), ry, badge_w - px(2), lh, baseline, cw, hovered, can_comment)
			if can_comment {
				append(&doc.gutter_hits, Diff_Gutter_Hit{x, ry, gutter_w, lh, anchor_line, li})
			}
		}
		if dl.old_line > 0 {
			num := fmt.tprint(dl.old_line)
			nx := x + badge_w + f32(digits - len(num)) * cw
			for ch, k in num do diff_draw_cell(ch, nx + f32(k) * cw, ry + baseline, ec.line_number)
		}
		if dl.new_line > 0 {
			num := fmt.tprint(dl.new_line)
			nx := x + badge_w + num_col_w + f32(digits - len(num)) * cw
			for ch, k in num do diff_draw_cell(ch, nx + f32(k) * cw, ry + baseline, ec.line_number)
		}
		// Sign column (+ / -)
		sign_x := x + gutter_w + px(SP_1)
		switch dl.kind {
		case .Added:   diff_draw_cell('+', sign_x, ry + baseline, ec.diff_added)
		case .Removed: diff_draw_cell('-', sign_x, ry + baseline, ec.diff_removed)
		case .Context, .Meta, .Hunk:
		}

		// Code area (clipped to code_x..x+w)
		diff_sgl_scissor(code_x, y, code_w, body_h)
		// Find match & selection highlights
		if dl.buf_line < tb_line_count(&e.buf) {
			ls := tb_line_start(&e.buf, dl.buf_line)
			le := tb_line_end(&e.buf, dl.buf_line)
			prefix_bytes := dl.kind == .Meta ? 0 : 1
			for mm, k in fm {
				if mm[1] <= ls || mm[0] > le do continue
				a := max(mm[0] - ls - prefix_bytes, 0)
				b := clamp(mm[1] - ls - prefix_bytes, a, len(dl.code))
				if b > a {
					col := k == e.find.current ? th.selection : ec.find_match
					x0 := ox + f32(disp_col(dl.code, a)) * cw
					x1 := ox + f32(disp_col(dl.code, b)) * cw
					draw_rect(x0, ry, max(x1 - x0, 1), lh, col)
				}
			}
			if sel_hi > sel_lo && sel_lo <= le && sel_hi >= ls {
				a := max(sel_lo - ls - prefix_bytes, 0)
				b := clamp(sel_hi - ls - prefix_bytes, a, len(dl.code))
				x0 := ox + f32(disp_col(dl.code, a)) * cw
				x1 := ox + f32(disp_col(dl.code, b)) * cw
				if sel_hi > le do x1 += cw * 0.6
				if x1 > x0 do draw_rect(x0, ry, x1 - x0, lh, th.selection)
			}
		}
		if dl.kind == .Meta {
			draw_text(ox, ry + (lh - text_line_height(.UI_Small)) / 2, dl.text, th.text_muted, .UI_Small)
		} else {
			diff_draw_code_line(doc, dl, ox, ry, lh, baseline, cw, code_x, code_w, first_col, word_col, ec)
		}
	}
}

@(private = "file")
diff_draw_split :: proc(
	tab_id: u64,
	e: ^Editor,
	doc: ^Diff_Doc,
	x, y, w, body_h, lh, cw, baseline: f32,
	digits: int,
	badge_w: f32,
	pal: Diff_Palette,
	ec: ^Editor_Colors,
	th: ^Theme,
	can_stage_hunk, showing_staged, busy: bool,
	rel_file: string,
	can_comment: bool,
) {
	n := len(doc.split_rows)
	if n == 0 do return
	doc.split_top = clamp(doc.split_top, 0, n - 1)

	half_w := math.floor(w / 2)
	left_x := x
	right_x := x + half_w
	right_w := w - half_w
	num_w := f32(digits) * cw + px(SP_2)
	side_gutter := badge_w + num_w
	sign_w := cw + px(SP_1)
	first_col := int(e.scroll_x / cw)

	// Column backgrounds & center divider
	draw_rect(left_x, y, side_gutter, body_h, pal.gutter_bg)
	draw_rect(right_x, y, side_gutter, body_h, pal.gutter_bg)
	draw_rect(left_x + side_gutter, y, px(core.BORDER_W), body_h, th.border)
	draw_rect(right_x + side_gutter, y, px(core.BORDER_W), body_h, th.border)

	draw_side :: proc(
		doc: ^Diff_Doc,
		tab_id: u64,
		line_idx: int,
		sx, sy, sw, body_h, ry, lh, cw, baseline, badge_w, side_gutter, sign_w, scroll_x: f32,
		digits, first_col: int,
		is_right: bool,
		pal: Diff_Palette,
		ec: ^Editor_Colors,
		th: ^Theme,
		rel_file: string,
		can_comment: bool,
	) {
		diff_sgl_scissor(sx, sy, sw, body_h)
		if line_idx < 0 || line_idx >= len(doc.lines) {
			// Empty filler cell with subtle hatch ticks
			draw_rect(sx, ry, sw, lh, pal.filler_bg)
			step := px(12)
			for hx := sx + px(4); hx < sx + sw; hx += step {
				draw_rect(hx, ry + lh * 0.45, px(4), px(1), pal.filler_hatch)
			}
			return
		}
		dl := &doc.lines[line_idx]
		band := core.Rgba{}
		word_col := core.Rgba{}
		switch dl.kind {
		case .Added:   band, word_col = pal.add_band, pal.add_word
		case .Removed: band, word_col = pal.rem_band, pal.rem_word
		case .Context, .Meta, .Hunk:
		}
		if band.a > 0 do draw_rect(sx, ry, sw, lh, band)

		anchor_line := diff_comment_anchor_line(dl^)
		if anchor_line > 0 {
			hovered := app.pointer.x >= sx && app.pointer.x < sx + side_gutter && app.pointer.y >= ry && app.pointer.y < ry + lh
			diff_draw_gutter_badge(tab_id, rel_file, anchor_line, sx + px(2), ry, badge_w - px(2), lh, baseline, cw, hovered, can_comment)
			if can_comment {
				append(&doc.gutter_hits, Diff_Gutter_Hit{sx, ry, side_gutter, lh, anchor_line, line_idx})
			}
		}
		disp_ln := is_right ? dl.new_line : dl.old_line
		if disp_ln > 0 {
			num := fmt.tprint(disp_ln)
			nx := sx + badge_w + f32(digits - len(num)) * cw
			for ch, k in num do diff_draw_cell(ch, nx + f32(k) * cw, ry + baseline, ec.line_number)
		}
		sign_x := sx + side_gutter + px(SP_1)
		switch dl.kind {
		case .Added:   diff_draw_cell('+', sign_x, ry + baseline, ec.diff_added)
		case .Removed: diff_draw_cell('-', sign_x, ry + baseline, ec.diff_removed)
		case .Context, .Meta, .Hunk:
		}
		code_x := sx + side_gutter + sign_w
		code_w := max(sw - side_gutter - sign_w, cw)
		diff_sgl_scissor(code_x, sy, code_w, body_h)
		if dl.kind == .Meta {
			draw_text(code_x - scroll_x, ry + (lh - text_line_height(.UI_Small)) / 2, dl.text, th.text_muted, .UI_Small)
		} else {
			diff_draw_code_line(doc, dl, code_x - scroll_x, ry, lh, baseline, cw, code_x, code_w, first_col, word_col, ec)
		}
	}

	row_y := y - doc.split_frac
	for ri := doc.split_top; ri < n && row_y < y + body_h; ri += 1 {
		ry := row_y
		row_y += lh
		if ry + lh <= y do continue
		sr := doc.split_rows[ri]
		if sr.is_hunk && sr.left_line >= 0 && sr.left_line < len(doc.lines) {
			diff_sgl_scissor(x, y, w, body_h)
			diff_draw_hunk_row(doc, &doc.lines[sr.left_line], x, ry, w, lh, pal, can_stage_hunk, showing_staged, busy)
			continue
		}
		draw_side(doc, tab_id, sr.left_line, left_x, y, half_w, body_h, ry, lh, cw, baseline, badge_w, side_gutter, sign_w, e.scroll_x, digits, first_col, false, pal, ec, th, rel_file, can_comment)
		draw_side(doc, tab_id, sr.right_line, right_x, y, right_w, body_h, ry, lh, cw, baseline, badge_w, side_gutter, sign_w, e.scroll_x, digits, first_col, true, pal, ec, th, rel_file, can_comment)
	}
	diff_sgl_scissor(x, y, w, body_h)
	draw_rect(right_x, y, px(core.BORDER_W), body_h, th.border)
}

// ---- interactive events for the rich diff view ----

@(private = "file")
diff_scroll_split :: proc(doc: ^Diff_Doc, dpx, lh: f32) {
	n := len(doc.split_rows)
	if n == 0 do return
	doc.split_frac += dpx
	for doc.split_frac >= lh {
		if doc.split_top + 1 < n {
			doc.split_top += 1
			doc.split_frac -= lh
		} else {
			doc.split_frac = 0
			break
		}
	}
	for doc.split_frac < 0 {
		if doc.split_top > 0 {
			doc.split_top -= 1
			doc.split_frac += lh
		} else {
			doc.split_frac = 0
			break
		}
	}
}

// Handles clicks on hunk stage/unstage buttons, gutter click-to-comment, hover redraws,
// and Split-mode scrolling. Called from changes_event before editor_event.
diff_view_event :: proc(p: ^core.Pane, ev: ^sapp.Event) -> bool {
	v := core.pane_changes(p)
	if v == nil do return false
	e := editor_of(v.tab_id)
	if e == nil || e.refused != "" do return false
	doc := diff_docs[v.tab_id] or_else nil
	if doc == nil || !doc.drawn do return false

	#partial switch ev.type {
	case .MOUSE_MOVE:
		mx, my := ev.mouse_x, ev.mouse_y
		hh := -1
		for b in doc.hunk_btns {
			if mx >= b.x && mx <= b.x + b.w && my >= b.y && my <= b.y + b.h {
				hh = b.hunk_idx
				break
			}
		}
		hg := -1
		for g in doc.gutter_hits {
			if mx >= g.x && mx < g.x + g.w && my >= g.y && my < g.y + g.h {
				hg = g.line_idx
				break
			}
		}
		if hh != doc.hover_hunk || hg != doc.hover_gutter {
			doc.hover_hunk = hh
			doc.hover_gutter = hg
			app.redraw = true
		}
		return false
	case .MOUSE_DOWN:
		if palette_is_open() || menu.open || ev.mouse_button != .LEFT do return false
		if !editor_text_hit(e, ev.mouse_x, ev.mouse_y) do return false
		mx, my := ev.mouse_x, ev.mouse_y
		// 1. Per-hunk Stage / Unstage button
		for b in doc.hunk_btns {
			if mx >= b.x && mx <= b.x + b.w && my >= b.y && my <= b.y + b.h {
				_, f := core.changes_selected(v)
				if f != nil && b.hunk_idx >= 0 && b.hunk_idx < len(doc.hunks) {
					hk := doc.hunks[b.hunk_idx]
					if hk.complete {
						patch := diff_build_hunk_patch(f.path, f.old_path, doc.raw[hk.raw_start:hk.raw_end], v.diff_header, context.temp_allocator)
						if patch != "" {
							ui_do(core.Changes_Stage_Hunk{tab_id = v.tab_id, path = f.path, status = core.change_status_wire(f.status), patch = patch, reverse = b.reverse})
						}
					}
				}
				app.redraw = true
				return true
			}
		}
		// 2. Gutter line number / "+" click-to-comment
		for g in doc.gutter_hits {
			if mx >= g.x && mx < g.x + g.w && my >= g.y && my < g.y + g.h {
				_, f := core.changes_selected(v)
				if f != nil && g.line > 0 {
					abs := strings.concatenate({v.root, "/", f.path}, context.temp_allocator)
					if rel, ok := code_comment_rel_path(v.tab_id, abs); ok {
						snippet := ""
						if g.line_idx >= 0 && g.line_idx < len(doc.lines) do snippet = doc.lines[g.line_idx].code
						comments_draft_code(v.tab_id, rel, g.line, 0, snippet)
					}
				}
				app.redraw = true
				return true
			}
		}
		return false
	case .MOUSE_SCROLL:
		if !v.split_mode do return false
		if !editor_text_hit(e, ev.mouse_x, ev.mouse_y) do return false
		lh := e.area.lh > 0 ? e.area.lh : math.round(font.cell_h + px(EDITOR_LINE_PAD))
		cw := e.area.cw > 0 ? e.area.cw : font.cell_w
		dy, dx := ev.scroll_y, ev.scroll_x
		if ev.modifiers & sapp.MODIFIER_SHIFT != 0 && dx == 0 do dx, dy = dy, 0
		if dy != 0 do diff_scroll_split(doc, -dy * lh, lh)
		if dx != 0 do e.scroll_x = max(e.scroll_x - dx * cw * 2, 0)
		app.redraw = true
		return true
	}
	return false
}
