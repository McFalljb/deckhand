package core

// Prompt marks: one per prompt the user submitted in an agent tab, for the prompt rail
// (prompt_rail.odin, docs/GUIDE.md "Prompt rail") and ⇧⌘↑/↓ there.
//
//   - the signal: the harness's own prompt-submitted report, never keys. Claude Code, Codex and
//     Copilot tabs: their hooks' claude.turn state=submitted (claude.odin); pi: pi.status with a
//     prompt_title (commands.odin). Both emit prompt.submitted and call prompt_marks_submitted.
//     Antigravity has no prompt hook: no marks. A dialog's Return, a menu pick, a login's code or
//     a steering message the harness does not report as a prompt makes none; an empty title, a
//     slash command ("/"), another machine's tab and the alternate screen neither (no scrollback to
//     jump through). Deckhand starts Claude Code, Codex and pi inline (their Inline mode settings,
//     claude_inline_settings, codex_inline_args and pi_inline: --tui-mode regular). Run there:
//     Copilot; pi with it off or when the user chose its full screen (its default since 1.0); Codex
//     with it off (its own default is full screen); Claude Code with it off only when the user's own
//     settings choose "tui": "fullscreen" (its default renderer is inline).
//   - its text: prompt_preview(title) (redacted, one line, cut): the hover card's words. Its key
//     (what its echo is looked for by) is the text's start before any redaction.
//   - its anchor, once: a new mark is pending, on the cursor's row at the hook (a tracked
//     reference). On each pump where the terminal took output, for up to PROMPT_SETTLE, the
//     active area is read in one formatter pass and the topmost row below the mark before whose
//     text starts with the key is its echo: the mark moves there and never looks again. Not found
//     by then: it stays on the hook's row. The hook may come before or after the echo.
//   - then nothing per pump: libghostty moves the reference through scrolling, trims and reflow;
//     a reference with no value (trimmed out of the scrollback) is gone: a hollow dot, kept.
//   - clears, from the byte stream (prompt_bytes: ESC[2J, ESC[3J, ESC c): the marks are stale
//     until the output has been quiet PROMPT_SCAN_DELAY; then one formatter pass over the last
//     PROMPT_REANCHOR_ROWS rows re-anchors them oldest first, each on the first row after the mark
//     before that starts with its key (a TUI's redraw prints the conversation again). A mark not
//     found goes; if none is left live, the gone ones go too (a clear took the conversation).
//     Meanwhile they stay shown: a mark whose row the clear erased (ESC[3J takes the scrollback)
//     is put back on its last row counted from the top, where a redraw that prints the same
//     conversation again puts its line (no text read). A TUI that clears and redraws on every
//     frame while it streams (Ink) is never quiet: then a forced re-anchor runs PROMPT_STALE_MAX
//     after the clear and at most every PROMPT_REANCHOR_GAP, and moves only the marks it finds.
//   - history (prompt_history.odin): a new grid (the process started, restarted, reloaded or
//     resumed; a core that adopted the terminal) and a quiet re-anchor that dropped marks make a
//     backfill due. Once the new grid's program has drawn (else PROMPT_HISTORY_FORCE after) and
//     its output has been quiet PROMPT_HISTORY_QUIET (else PROMPT_HISTORY_FORCE after), the
//     harness's own history (pi's session file, Claude Code's transcript; read again only when it
//     changed) is read and its prompts are looked for in one formatter pass over the newest
//     PROMPT_REANCHOR_ROWS rows: the most of them in order, each on a row that starts with its key,
//     only rows drawn as a user message where the program marks them, a live mark's prompt kept on
//     its mark (prompt_backfill). Found: a mark there; not found: none (no hollow dot for history).
//     A pass that did not find every prompt the harness draws again runs again after more output,
//     PROMPT_HISTORY_PASSES at most; a source not known yet (the bridge reports pi's session file
//     after its start) is waited for PROMPT_HISTORY_WAIT. One pass a tick over every terminal
//     (prompt_history_tick).
//
// The marks live on the core's Term (not State: rows change as output scrolls); the tab's count
// is Tab.prompt_marks (get_state). A window's copy gets them as `term.prompts` at an exact
// stream offset (term_stream.odin), as a row counted from the bottom, and tracks them itself
// from there (prompt_rail.odin). prompt_marks_check holds the invariants; formatted_rows counts
// the rows read as text (the resource counter).

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"
import "core:unicode"
import gh "../ghostty"

PROMPT_MARKS_MAX :: 500 // per terminal; the oldest go first
PROMPT_TEXT_MAX :: 80 // bytes of a mark's text (prompt_preview's cut)
PROMPT_KEY_RUNES :: 24 // a mark's key: its text's first runes, looked for in the rows
PROMPT_KEY_MIN :: 3 // a shorter key is too common to look for: the mark stays on the hook's row
PROMPT_SETTLE :: 4 * time.Second // a new mark's echo is looked for this long
PROMPT_PUMP_EVERY :: 100 * time.Millisecond
PROMPT_SCAN_DELAY :: 300 * time.Millisecond // a clear's re-anchor waits for this much quiet
PROMPT_STALE_MAX :: 2 * time.Second // and at most this long after the clear
PROMPT_REANCHOR_ROWS :: 50_000 // the rows a re-anchor reads at most (the newest)
PROMPT_REANCHOR_GAP :: 5 * time.Second // a forced re-anchor (the output never quiet) at most this often
PROMPT_WRAP_MIN :: 8 // a wrapped row matches a key's start this long
PROMPT_HISTORY_QUIET :: 500 * time.Millisecond // a backfill waits for this much quiet
PROMPT_HISTORY_FORCE :: 5 * time.Second // or runs this long after it was due, quiet or not
PROMPT_HISTORY_PASSES :: 3 // a backfill that missed prompts tries again this often, after more output
PROMPT_HISTORY_WAIT :: 60 * time.Second // a backfill whose history is not known by then is given up
PROMPT_BACKFILL_CANDS :: 64 // the rows a history prompt may go on, at most (its first ones)

Prompt_Mark :: struct {
	ref:     gh.Tracked_Grid_Ref, // nil: gone (trimmed away)
	at:      time.Time, // submitted (the hook's time)
	text:    string, // one line (owned)
	key:     string, // what its echo starts with, normalized (owned; "": not looked for)
	pending: bool, // its echo not looked for to the end yet
	settle:  time.Tick, // looked for until then
	y:       int, // its row (screen, from the top) when last placed: where a clear's redraw puts it back
	restore: bool, // a clear took the scrollback: back on y when the screen reaches it again
}

Prompt_Marks :: struct {
	list:           [dynamic]Prompt_Mark, // oldest first; gone ones first of all
	stale:          bool, // a clear came: the re-anchor is due
	stale_at:       time.Tick, // the clear
	output_at:      time.Tick, // the last output while stale
	quiet_due:      time.Tick, // the re-anchor runs then (output pushes it back, to the cap)
	forced_at:      time.Tick, // the last forced re-anchor
	esc:            [3]u8, // an unfinished sequence the last write ended in (a clear split across writes)
	esc_n:          int,
	seen_offset:    u64, // the terminal's offset at the last anchor search
	pumped:         time.Tick,
	dirty:          bool, // changed since the windows were sent the list
	formatted_rows: int, // rows read as text (resource counter)
	normalized:     int, // rows normalized for matching (resource counter)
	restored:       int, // marks put back on their row after a clear (tests)
	fallbacks:      int, // marks left on the hook's row, no echo found (tests)
	anchored:       int, // marks found on their echo (tests)
	reanchors:      int, // re-anchor passes (tests)
	dropped:        int, // marks a re-anchor did not find (tests)
	refused:        int, // submissions that made no mark (tests)
	out_at:         time.Tick, // the last output (prompt_bytes)
	history_due:    bool, // a backfill pass is due (prompt_history_due)
	history_since:  time.Tick, // since then
	history_at:     time.Tick, // the last pass
	history_seen:   u64, // the terminal's offset at the last pass (another waits for more output)
	history_passes: int, // passes since it was due
	history_drawn:  bool, // output since the grid was new (prompt_marks_reset)
	zoned:          bool, // an OSC 133 prompt since the grid was new (on_semantic_prompt): its program zones them
	history_cache:  Prompt_History_Cache, // the history the passes read
	backfilled:     int, // marks placed from the history (tests)
}

// One mark as a window gets it (temp).
Prompt_Row :: struct {
	from_bottom: i64, // rows above the last row of the screen (history and active area); -1: gone
	at:          time.Time,
	text:        string,
}

prompt_mark_free :: proc(m: ^Prompt_Mark) {
	if m.ref != nil do gh.tracked_grid_ref_free(m.ref)
	delete(m.text)
	delete(m.key)
	m^ = {}
}

prompt_marks_free :: proc(p: ^Prompt_Marks) {
	for &m in p.list do prompt_mark_free(&m)
	delete(p.list)
	prompt_history_cache_free(&p.history_cache)
	p^ = {}
}

// The terminal's grid was replaced (a new process, an adopted snapshot): its rows are not ours.
prompt_marks_reset :: proc(p: ^Prompt_Marks) {
	had := len(p.list) > 0
	for &m in p.list do prompt_mark_free(&m)
	clear(&p.list)
	p.stale, p.stale_at, p.quiet_due, p.esc_n = false, {}, {}, 0
	if had do p.dirty = true
	prompt_history_again(p) // the new grid's program draws the conversation again
	p.history_drawn, p.zoned = false, false
}

// A backfill is due from now (prompt_history_due).
prompt_history_again :: proc(p: ^Prompt_Marks) {
	p.history_due, p.history_since, p.history_passes, p.history_seen = true, prompt_clock(), 0, max(u64)
}

// ---- the screen ----

// Row y of gt's screen (history and active area) as text, trimmed (temp; "" when out of range).
gt_row_text :: proc(gt: gh.Terminal, y: int) -> string {
	rows := gt_rows_text(gt, y, y)
	return len(rows) > 0 ? rows[0] : ""
}

// Rows lo..hi of gt's screen as text, one formatter pass (temp; rows[i] is row lo + i; trailing
// blank rows may be missing).
gt_rows_text :: proc(gt: gh.Terminal, lo, hi: int) -> []string {
	cols: u16
	gh.terminal_get(gt, .Cols, &cols)
	if cols == 0 || lo < 0 || hi < lo do return nil
	sel := gh.Selection{size = size_of(gh.Selection)}
	sel.start.size, sel.end.size = size_of(gh.Grid_Ref), size_of(gh.Grid_Ref)
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, u32(lo)}
	if gh.terminal_grid_ref(gt, pt, &sel.start) != .Success do return nil
	pt.value.coordinate = {cols - 1, u32(hi)}
	if gh.terminal_grid_ref(gt, pt, &sel.end) != .Success do return nil
	opts := gh.Selection_Format_Options{size = size_of(gh.Selection_Format_Options), emit = .Plain, unwrap = false, trim = true, selection = &sel}
	p: [^]u8
	n: uint
	if gh.terminal_selection_format_alloc(gt, nil, opts, &p, &n) != .Success do return nil
	s := strings.clone(string(p[:n]), context.temp_allocator)
	gh.free(nil, p, n)
	return strings.split(s, "\n", context.temp_allocator)
}

gt_total_rows :: proc(gt: gh.Terminal) -> int {
	total: uint
	gh.terminal_get(gt, .Total_Rows, &total)
	return int(total)
}

// Where a TUI draws around its input and echoed prompts: box sides, prompt glyphs, bullets, and
// what a Markdown line starts with (pi draws a user message as Markdown: `# ` of a heading, `- `
// or `* ` of a list).
@(private = "file")
prompt_deco :: proc(r: rune) -> bool {
	switch r {
	case ' ', '\t', 0xa0, '│', '┃', '║', '|', '▌', '▎', '▍', '▏', '>', '›', '❯', '»', '❱', '•', '●', '⏺', '◆', '▸', '▶', '─', '━', '#', '-', '*':
		return true
	}
	return false
}

// Markdown's inline marks: pi draws a user message's **bold**, _italic_, `code` and ~~struck~~
// without them, so neither the key nor the row keeps them.
@(private = "file")
prompt_md_mark :: proc(r: rune) -> bool {return r == '*' || r == '_' || r == '`' || r == '~'}

// s as one line, without the decoration a TUI puts around it and Markdown's inline marks, runs of
// spaces made one (temp).
prompt_norm :: proc(s: string) -> string {
	s := strings.trim_left_proc(s, prompt_deco)
	s = strings.trim_right_proc(s, proc(r: rune) -> bool {return r == ' ' || r == '\t' || r == 0xa0 || r == '│' || r == '┃' || r == '║'})
	b := strings.builder_make(0, len(s), context.temp_allocator)
	space := false
	for r in s {
		if unicode.is_space(r) || r < 0x20 || r == 0x7f {
			space = true
			continue
		}
		if prompt_md_mark(r) do continue
		if space && strings.builder_len(b) > 0 do strings.write_byte(&b, ' ')
		space = false
		strings.write_rune(&b, r)
	}
	return strings.to_string(b)
}

// A mark's key: its normalized text's first PROMPT_KEY_RUNES runes, before any redaction (the
// echo shows what was typed there); "" when shorter than PROMPT_KEY_MIN (temp).
prompt_key :: proc(text: string) -> string {
	n := prompt_norm(text)
	if i := strings.index(n, "<redacted>"); i >= 0 do n = strings.trim_right_space(n[:i])
	count := 0
	for _, i in n {
		if count == PROMPT_KEY_RUNES do return n[:i]
		count += 1
	}
	return count < PROMPT_KEY_MIN ? "" : n
}

// A row (normalized) that starts with key: the row says it, or a narrow terminal wrapped it and the
// row is key's start (at least PROMPT_WRAP_MIN bytes of it).
prompt_row_starts :: proc(row, key: string) -> bool {
	if key == "" do return false
	return strings.has_prefix(row, key) || (len(row) >= min(len(key), PROMPT_WRAP_MIN) && strings.has_prefix(key, row))
}

// A row's text starts as Claude Code's echo of a prompt: "> " (or "❯ ").
@(private = "file")
prompt_user_mark :: proc(raw: string) -> bool {
	t := strings.trim_left_space(raw)
	return strings.has_prefix(t, "> ") || strings.has_prefix(t, "❯ ")
}

// Whether row y of gt's screen (raw: its text) is a user message as the program drew it: in
// OSC 133's prompt zone (pi before 1.5 zoned each one) or, when the harness is Claude Code (echo), after "> ".
@(private = "file")
prompt_user_row :: proc(gt: gh.Terminal, y: int, raw: string, echo: bool) -> bool {
	if echo && prompt_user_mark(raw) do return true
	ref := gh.Grid_Ref{size = size_of(gh.Grid_Ref)}
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, u32(y)}
	if gh.terminal_grid_ref(gt, pt, &ref) != .Success do return false
	row: gh.Grid_Row
	if gh.grid_ref_row(&ref, &row) != .Success do return false
	zone: i32 // GhosttyRowSemanticPrompt: 0 none, 1 a prompt, 2 its continuation
	gh.row_get(row, .Semantic_Prompt, &zone)
	return zone != 0
}

// A mark's row now (screen); false: gone.
prompt_mark_row :: proc(m: ^Prompt_Mark) -> (y: int, ok: bool) {
	if m.ref == nil do return 0, false
	out: gh.Point_Coordinate
	if gh.tracked_grid_ref_point(m.ref, .Screen, &out) != .Success do return 0, false
	return int(out.y), true
}

@(private = "file")
prompt_mark_move :: proc(gt: gh.Terminal, m: ^Prompt_Mark, y: int) -> bool {
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, u32(y)}
	ref: gh.Tracked_Grid_Ref
	if gh.terminal_grid_ref_track(gt, pt, &ref) != .Success do return false
	if m.ref != nil do gh.tracked_grid_ref_free(m.ref)
	m.ref = ref
	return true
}

// ---- the signal ----

// An agent tab Deckhand places prompt marks in: pi or a Claude tab (Claude Code, Codex, Copilot;
// Antigravity reports no prompt), this Mac's.
prompt_tab :: proc(tab: ^Tab) -> bool {
	if tab == nil || tab.machine != 0 do return false
	#partial switch k in tab.kind {
	case Pi_Tab:
		return true
	case Claude_Tab:
		return k.harness != .Agy
	}
	return false
}

// The harness reported a submitted prompt in tab_id (beside prompt.submitted's emit: claude.odin,
// commands.odin): a pending mark on the cursor's row, its echo looked for at the next pumps.
prompt_marks_submitted :: proc(tab_id: u64, title: string, at: time.Time) {
	t := term_of(tab_id)
	_, tab, _ := find_tab(tab_id)
	if t == nil || t.gt == nil || !prompt_tab(tab) do return
	p := &t.prompts
	text := prompt_preview(title)
	screen: gh.Terminal_Screen
	gh.terminal_get(t.gt, .Active_Screen, &screen)
	if text == "" || text[0] == '/' || screen == .Alternate { // nothing, a slash command, a full-screen program
		p.refused += 1
		return
	}
	rows, cy: u16
	gh.terminal_get(t.gt, .Rows, &rows)
	gh.terminal_get(t.gt, .Cursor_Y, &cy)
	m := Prompt_Mark {
		at      = at,
		text    = strings.clone(cut_utf8(text, PROMPT_TEXT_MAX)),
		key     = strings.clone(prompt_key(text)),
		pending = true,
		settle  = time.tick_add(prompt_clock(), PROMPT_SETTLE),
		y       = gt_total_rows(t.gt) - int(rows) + int(cy),
	}
	if !prompt_mark_move(t.gt, &m, m.y) {
		prompt_mark_free(&m)
		return
	}
	append(&p.list, m)
	for len(p.list) > PROMPT_MARKS_MAX {
		prompt_mark_free(&p.list[0])
		ordered_remove(&p.list, 0)
	}
	p.seen_offset = max(u64) // the next pump looks (the echo may be there already)
	p.dirty = true
}

// Bytes on their way into t's terminal (term_vt_write): a clear (ESC[2J, ESC[3J, ESC c, also
// split across writes) makes the marks stale; output while stale pushes the re-anchor back, to
// PROMPT_STALE_MAX after the clear or PROMPT_REANCHOR_GAP after the last forced one.
prompt_bytes :: proc(p: ^Prompt_Marks, bytes: []u8) {
	if len(bytes) == 0 do return
	kind := 0
	if len(p.list) > 0 || p.stale {
		if p.esc_n > 0 { // the sequence the last write left unfinished, finished here?
			buf: [6]u8
			n := copy(buf[:], p.esc[:p.esc_n])
			n += copy(buf[n:], bytes[:min(len(bytes), 3)])
			kind = prompt_clear_kind(buf[:n])
		}
		kind = max(kind, prompt_clear_kind(bytes))
	}
	prompt_carry(p, bytes) // also with no marks: a stale tail would make a clear up later
	p.history_drawn = true
	if p.history_due do p.out_at = prompt_clock() // a backfill waits for quiet
	clear_seen := kind > 0
	if kind == 2 do for &m in p.list do if m.ref != nil do m.restore = true // its row went with the scrollback
	if !clear_seen && !p.stale do return
	now := prompt_clock()
	if clear_seen && !p.stale do p.stale_at = now
	p.stale = true // no list sent: the windows keep the marks where they are
	p.output_at = now
	cap_ := time.tick_add(p.stale_at, PROMPT_STALE_MAX)
	if p.forced_at != {} do if again := time.tick_add(p.forced_at, PROMPT_REANCHOR_GAP); time.tick_diff(cap_, again) > 0 do cap_ = again
	due := time.tick_add(now, PROMPT_SCAN_DELAY)
	p.quiet_due = time.tick_diff(cap_, due) > 0 ? cap_ : due
}

// What this write leaves unfinished: the bytes from its last ESC when they start a clear
// (ESC, ESC [, ESC [ 2, ESC [ 3), else nothing (a finished ESC c is never carried).
@(private = "file")
prompt_carry :: proc(p: ^Prompt_Marks, bytes: []u8) {
	buf: [6]u8
	tail: []u8
	if len(bytes) >= 3 {
		tail = bytes[len(bytes) - 3:]
	} else {
		n := copy(buf[:], p.esc[:p.esc_n])
		n += copy(buf[n:], bytes)
		tail = buf[max(0, n - 3):n]
	}
	p.esc_n = 0
	i := strings.last_index_byte(string(tail), 0x1b)
	if i < 0 do return
	switch string(tail[i:]) {
	case "\x1b", "\x1b[", "\x1b[2", "\x1b[3":
		p.esc_n = copy(p.esc[:], tail[i:])
	}
}

// The clears in b: 0 none, 1 the screen (ESC[2J), 2 the scrollback too (ESC[3J, ESC c).
@(private = "file")
prompt_clear_kind :: proc(b: []u8) -> int {
	kind := 0
	for i := 0; i < len(b); {
		j := strings.index_byte(string(b[i:]), 0x1b)
		if j < 0 do break
		r := string(b[i + j:])
		if strings.has_prefix(r, "\x1b[3J") || strings.has_prefix(r, "\x1bc") do return 2
		if strings.has_prefix(r, "\x1b[2J") do kind = 1
		i += j + 1
	}
	return kind
}

// A row normalized for matching, counted (the resource counter).
@(private = "file")
prompt_norm_row :: proc(p: ^Prompt_Marks, row: string) -> string {
	p.normalized += 1
	return prompt_norm(row)
}

// The clock the marks go by (tests set their own).
prompt_clock: proc "contextless" () -> time.Tick = time.tick_now

// ---- each tick ----

// Anchors new marks on their echo, re-anchors after a clear; then the windows get the list
// (term_stream_prompts) and the tab its count. pump_all, every tick (the work at most every
// PROMPT_PUMP_EVERY; the history's: prompt_history_tick).
prompt_pump :: proc(tab_id: u64, t: ^Term) {
	now := prompt_clock()
	p := &t.prompts
	if p.pumped != {} && time.tick_diff(p.pumped, now) < PROMPT_PUMP_EVERY && !p.dirty do return
	p.pumped = now
	_, tab, _ := find_tab(tab_id)
	if t.gt != nil do prompt_marks_step(p, t.gt, t.offset, now)
	if p.dirty {
		p.dirty = false
		term_stream_prompts(t)
	}
	if tab != nil && tab.prompt_marks != len(p.list) {
		tab.prompt_marks = len(p.list)
		window_state_changed()
	}
}

// The pump's work on p over gt at the terminal's byte offset (unit-tested).
prompt_marks_step :: proc(p: ^Prompt_Marks, gt: gh.Terminal, offset: u64, now: time.Tick) {
	if p.stale {
		prompt_restore(p, gt)
		if time.tick_diff(p.quiet_due, now) >= 0 do prompt_reanchor(p, gt, now)
		return
	}
	// gone: trimmed out of the scrollback (a reference without a value); a pending one's row too
	for &m in p.list do if m.ref != nil {
		if _, ok := prompt_mark_row(&m); !ok {
			gh.tracked_grid_ref_free(m.ref)
			m.ref = nil
			m.pending = false
			p.dirty = true
		}
	}
	prompt_marks_sort_gone(p)
	// new marks: their echo in the active area, while the terminal takes output; each between
	// the mark before and the next placed one
	pending := false
	for m in p.list do if m.pending do pending = true
	if !pending do return
	look := offset != p.seen_offset // new output: read the active area (once for all of them)
	p.seen_offset = offset
	rows: u16
	gh.terminal_get(gt, .Rows, &rows)
	total := gt_total_rows(gt)
	top := max(0, total - int(rows))
	lines: []string
	read := false
	for i := 0; i < len(p.list); {
		m := &p.list[i]
		if !m.pending {
			i += 1
			continue
		}
		prev, next := -1, max(int)
		for j := i - 1; j >= 0; j -= 1 do if y, ok := prompt_mark_row(&p.list[j]); ok {
			prev = y
			break
		}
		for j in i + 1 ..< len(p.list) do if !p.list[j].pending {
			if y, ok := prompt_mark_row(&p.list[j]); ok {
				next = y
				break
			}
		}
		if look && m.key != "" {
			if !read {
				lines = gt_rows_text(gt, top, total - 1)
				p.formatted_rows += len(lines)
				read = true
			}
			for line, k in lines {
				y := top + k
				if y <= prev || y >= next || !prompt_row_starts(prompt_norm_row(p, line), m.key) do continue
				if prompt_mark_move(gt, m, y) {
					m.pending, m.y = false, y
					p.anchored += 1
					p.dirty = true
				}
				break
			}
		}
		if m.pending && time.tick_diff(m.settle, now) >= 0 { // not found: the hook's row it stays on
			m.pending = false
			p.dirty = true
			if y, ok := prompt_mark_row(m); !ok || y <= prev { // out of order: no place for it (a later mark is never placed above its hook's row)
				prompt_mark_free(m)
				ordered_remove(&p.list, i)
				p.dropped += 1
				continue
			}
			p.fallbacks += 1
		}
		i += 1
	}
}

// While stale: a live mark whose rows a clear took with the scrollback goes back on its row
// counted from the top (a redraw of the same conversation prints its line there), once the
// screen reaches it again. No text read: the re-anchor checks it.
@(private = "file")
prompt_restore :: proc(p: ^Prompt_Marks, gt: gh.Terminal) {
	total := -1
	for &m in p.list do if m.restore && m.ref != nil {
		if total < 0 do total = gt_total_rows(gt)
		if m.y < total && prompt_mark_move(gt, &m, m.y) {
			m.restore = false
			p.restored += 1
			p.dirty = true
		}
	}
}

// After a clear: one formatter pass over the newest PROMPT_REANCHOR_ROWS rows, each normalized
// once; live marks oldest first, each on the first row after the mark before that starts with its
// key. Quiet (no output for PROMPT_SCAN_DELAY): a mark not found goes, and when none is left live
// the gone ones go too. Forced (the output goes on): only the ones found move; it stays stale
// until all are found or the output is quiet.
@(private = "file")
prompt_reanchor :: proc(p: ^Prompt_Marks, gt: gh.Terminal, now: time.Tick) {
	forced := time.tick_diff(p.output_at, now) < PROMPT_SCAN_DELAY
	p.reanchors += 1
	p.dirty = true
	p.stale = false
	screen: gh.Terminal_Screen
	gh.terminal_get(gt, .Active_Screen, &screen)
	if screen == .Alternate { // a full-screen program cleared its own screen: ours stands
		for &m in p.list do m.restore = false
		return
	}
	total := gt_total_rows(gt)
	lo := max(0, total - PROMPT_REANCHOR_ROWS)
	lines := gt_rows_text(gt, lo, total - 1)
	p.formatted_rows += len(lines)
	norm := make([]string, len(lines), context.temp_allocator)
	for l, k in lines do norm[k] = prompt_norm_row(p, l)
	start := 0 // the line after the mark before
	missed, dropped := false, false
	for i := 0; i < len(p.list); {
		m := &p.list[i]
		if m.ref == nil {
			i += 1
			continue
		}
		found := -1
		if m.key != "" do for k in start ..< len(norm) do if prompt_row_starts(norm[k], m.key) {
			found = k
			break
		}
		if found >= 0 && prompt_mark_move(gt, m, lo + found) {
			m.pending, m.y, m.restore = false, lo + found, false
			start = found + 1
			i += 1
			continue
		}
		if forced {
			missed = true
			i += 1
			continue
		}
		prompt_mark_free(m)
		ordered_remove(&p.list, i)
		p.dropped += 1
		dropped = true
	}
	if dropped do prompt_history_again(p) // the history may have them where the redraw put them
	if forced {
		p.forced_at = now
		if missed { // the rest when the output is quiet, or at the next forced one
			p.stale = true
			p.quiet_due = time.tick_add(p.output_at, PROMPT_SCAN_DELAY)
		}
		return
	}
	live := false
	for m in p.list do if m.ref != nil do live = true
	if !live {
		for &m in p.list do prompt_mark_free(&m)
		clear(&p.list)
	}
}

@(private = "file")
prompt_marks_sort_gone :: proc(p: ^Prompt_Marks) {
	// stable: gone (ref == nil) ones move to the front, in their order
	n := 0
	for i in 0 ..< len(p.list) do if p.list[i].ref == nil {
		if i != n {
			g := p.list[i]
			copy(p.list[n + 1:i + 1], p.list[n:i])
			p.list[n] = g
		}
		n += 1
	}
}

// The marks as rows from the bottom of gt's screen (temp): what a window's copy is sent. Pending
// marks are not shown yet.
prompt_rows :: proc(p: ^Prompt_Marks, gt: gh.Terminal) -> []Prompt_Row {
	out := make([dynamic]Prompt_Row, 0, len(p.list), context.temp_allocator)
	total := gt_total_rows(gt)
	for &m in p.list {
		r := Prompt_Row{from_bottom = -1, at = m.at, text = m.text}
		if m.ref != nil {
			if m.pending do continue
			if y, ok := prompt_mark_row(&m); ok do r.from_bottom = i64(total - 1 - y) // else trimmed since the last pump: gone
		}
		append(&out, r)
	}
	return out[:]
}

// `term.prompts` for a window's copy on channel at stream offset (temp).
prompt_rows_json :: proc(channel: u32, offset: u64, rows: []Prompt_Row) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"term.prompts","channel":%d,"offset":%d,"marks":[`, PROTOCOL_VERSION, channel, offset)
	for r, i in rows {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"from_bottom":%d,"at":%d,"text":`, r.from_bottom, time.to_unix_nanoseconds(r.at) / 1_000_000)
		json_quote(&b, r.text)
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// ---- the history ----

// Whether a backfill pass runs now: due, not waiting for a clear's re-anchor, PROMPT_HISTORY_QUIET
// since it was due, the grid drawn on since it was new (else PROMPT_HISTORY_FORCE since it was
// due), new output since the last pass (none for the first), quiet PROMPT_HISTORY_QUIET (or
// PROMPT_HISTORY_FORCE since it was due, a pass at most every PROMPT_HISTORY_QUIET). Given up
// PROMPT_HISTORY_WAIT after it was due.
prompt_history_due :: proc(p: ^Prompt_Marks, offset: u64, now: time.Tick) -> bool {
	if !p.history_due || p.stale do return false
	since := time.tick_diff(p.history_since, now)
	if since >= PROMPT_HISTORY_WAIT {
		p.history_due = false
		return false
	}
	if offset == p.history_seen || since < PROMPT_HISTORY_QUIET do return false
	if !p.history_drawn do return since >= PROMPT_HISTORY_FORCE // a new grid: the first pass waits for its program to draw (an adopted one may print nothing)
	if time.tick_diff(p.out_at, now) >= PROMPT_HISTORY_QUIET do return true
	return since >= PROMPT_HISTORY_FORCE && (p.history_at == {} || time.tick_diff(p.history_at, now) >= PROMPT_HISTORY_QUIET)
}

// One backfill pass with hist (the history, oldest first; echo: Claude Code's, prompt_backfill):
// done when it found every prompt that counts, or after PROMPT_HISTORY_PASSES.
prompt_history_pass :: proc(p: ^Prompt_Marks, gt: gh.Terminal, offset: u64, now: time.Tick, hist: []Prompt_History, echo := false) {
	p.history_seen, p.history_at = offset, now
	p.history_passes += 1
	if matched, needed := prompt_backfill(p, gt, hist, echo); matched >= needed || p.history_passes >= PROMPT_HISTORY_PASSES {
		p.history_due = false
		prompt_history_cache_free(&p.history_cache)
	}
}

// pump_all, each tick: at most one backfill pass over every terminal, the due one (with its
// history known) whose last pass is oldest (none yet first): with n due, each waits n ticks at
// most (one that passed is due again only after more output and quiet).
prompt_history_tick :: proc() {
	now := prompt_clock()
	pick: ^Term
	path: string
	kind: Prompt_History_Kind
	pick_id: u64
	for id, t in terms {
		if t.gt == nil || !prompt_history_due(&t.prompts, t.offset, now) do continue
		if pick != nil {
			a, b := t.prompts.history_at, pick.prompts.history_at
			older := a == b ? id < pick_id : a == {} || (b != {} && time.tick_diff(a, b) > 0)
			if !older do continue
		}
		f, k := prompt_history_source(id)
		if k == .None do continue
		pick, pick_id, path, kind = t, id, f, k
	}
	if pick == nil do return
	p := &pick.prompts
	prompt_history_pass(p, pick.gt, pick.offset, now, prompt_history_cached(&p.history_cache, path, kind), echo = kind == .Claude)
}

// hist's prompts on their rows: of the rows that start with a prompt's key (its candidates), the
// most prompts in order (each on a row below the one before); when two choices place as many, the
// one with the newer prompts (an answer quoting an older prompt that is not on the screen any
// more does not take the place of a newer one), each on its earliest row that keeps that (an
// answer quoting its prompt does not move it). Where the program marks its user messages (OSC 133's
// prompt zone: pi before 1.5; Claude Code, echo: "> "; for another harness, such as pi 1.5 and
// later, which zone none in regular mode, a "> " line is tool output), only such rows are candidates: an answer that quotes
// a prompt, above its echo or below, a bullet, never is. A prompt a live mark is (each live mark,
// newest first, is the newest prompt before the last one's with its key) is not placed again: its
// mark's row is its only candidate and the order keeps it (a pending mark's has none, it is the
// newest). Placed here where no mark is; returns how many of the prompts that count (counted,
// with a key: needed) are on the screen (placed here or a live mark's).
prompt_backfill :: proc(p: ^Prompt_Marks, gt: gh.Terminal, hist: []Prompt_History, echo := false) -> (matched, needed: int) {
	if len(hist) == 0 do return
	total := gt_total_rows(gt)
	lo := max(0, total - PROMPT_REANCHOR_ROWS)
	lines := gt_rows_text(gt, lo, total - 1)
	p.formatted_rows += len(lines)
	// the rows by their first bytes (a key and any row it matches share its first PROMPT_KEY_MIN)
	norm := make([]string, len(lines), context.temp_allocator)
	by_start := make(map[string][dynamic]int, 64, context.temp_allocator)
	for l, k in lines {
		norm[k] = prompt_norm_row(p, l)
		if len(norm[k]) < PROMPT_KEY_MIN do continue
		st := norm[k][:PROMPT_KEY_MIN]
		if st not_in by_start do by_start[st] = make([dynamic]int, context.temp_allocator)
		append(&by_start[st], k)
	}
	texts := make([]string, len(hist), context.temp_allocator)
	keys := make([]string, len(hist), context.temp_allocator)
	for h, i in hist {
		texts[i] = prompt_preview(strings.trim_space(h.text))
		keys[i] = prompt_key(texts[i])
		if texts[i] == "" || texts[i][0] == '/' do keys[i] = ""
		if h.counted && keys[i] != "" do needed += 1
	}
	// the live marks' prompts: their row (-2: pending, or above the rows read), -1: none
	live := make([]int, len(hist), context.temp_allocator)
	for &x in live do x = -1
	taken := make(map[int]bool, len(p.list), context.temp_allocator)
	j := len(hist) - 1
	for mi := len(p.list) - 1; mi >= 0 && p.list[mi].ref != nil; mi -= 1 { // the gone ones are first
		m := &p.list[mi]
		row := -2
		if !m.pending {
			y, ok := prompt_mark_row(m)
			if !ok do continue
			if y >= lo do row = y - lo
			taken[row] = true
		}
		if m.key == "" do continue
		for i := j; i >= 0; i -= 1 do if keys[i] == m.key {
			live[i], j = row, i - 1
			break
		}
	}
	// the rows the program drew as a user message (looked at only where a key matches); whether it
	// marks them: it zoned a prompt since the grid was new, a "> " line (Claude Code), or a
	// candidate is one
	user := make(map[int]bool, 64, context.temp_allocator)
	any_user := p.zoned
	if echo do for l in lines do if !any_user && prompt_user_mark(l) do any_user = true
	for i in 0 ..< len(hist) {
		if keys[i] == "" || live[i] != -1 do continue
		rows_like, has := by_start[keys[i][:PROMPT_KEY_MIN]]
		if !has do continue
		for k in rows_like do if k not_in user && prompt_row_starts(norm[k], keys[i]) {
			user[k] = prompt_user_row(gt, lo + k, lines[k], echo)
			any_user ||= user[k]
		}
	}
	// candidates: prompt i on row k; best[c] the most prompts in order ending with c, a live
	// mark's prompt worth more than all the others (always in the chain)
	Cand :: struct {
		i, k, best, worth: int,
	}
	LIVE :: 1 << 20
	cands := make([dynamic]Cand, context.temp_allocator)
	tree := make([]int, len(norm) + 1, context.temp_allocator) // a Fenwick tree of the best over rows (prefix max)
	query :: proc(tree: []int, k: int) -> int { // the best over rows < k
		b := 0
		for x := k; x > 0; x -= x & -x do b = max(b, tree[x])
		return b
	}
	update :: proc(tree: []int, k, v: int) { // row k's best is at least v
		for x := k + 1; x < len(tree); x += x & -x do tree[x] = max(tree[x], v)
	}
	found_i := make([]bool, len(hist), context.temp_allocator)
	for i in 0 ..< len(hist) {
		if keys[i] == "" do continue
		first := len(cands)
		if live[i] == -2 {
			found_i[i] = true
			continue
		} else if live[i] >= 0 {
			append(&cands, Cand{i = i, k = live[i], best = LIVE + query(tree, live[i]), worth = LIVE})
		} else {
			rows_like, has := by_start[keys[i][:PROMPT_KEY_MIN]]
			if !has do continue
			n := 0
			for k in rows_like {
				if taken[k] || !prompt_row_starts(norm[k], keys[i]) || (any_user && !user[k]) do continue
				append(&cands, Cand{i = i, k = k, best = 1 + query(tree, k), worth = 1})
				n += 1
				if n == PROMPT_BACKFILL_CANDS do break
			}
		}
		for c in cands[first:] do update(tree, c.k, c.best) // after all of prompt i's: never two of one prompt in a chain
	}
	// the choice, newest prompt first: its earliest row with as much in order before it as wanted.
	// That row is above the newer chosen one's: the newer one's best was counted from a row above
	// it, of this prompt (whose earliest such row is no lower) or an older one (which would give
	// this prompt's rows after it, or on it, a higher best: each is worth at least 1).
	want := 0
	for c in cands do want = max(want, c.best)
	chosen := make([dynamic]Cand, context.temp_allocator)
	for ci := len(cands) - 1; ci >= 0 && want > 0; {
		i := cands[ci].i
		start := ci
		for start > 0 && cands[start - 1].i == i do start -= 1
		pick := -1
		for c, x in cands[start:ci + 1] do if c.best == want && (pick < 0 || c.k < cands[start + pick].k) do pick = x
		if pick >= 0 {
			append(&chosen, cands[start + pick])
			want -= cands[start + pick].worth
		}
		ci = start - 1
	}
	for c in chosen do found_i[c.i] = true
	for f, i in found_i do if f && hist[i].counted do matched += 1
	found := make([dynamic]Prompt_Mark, context.temp_allocator)
	for c in chosen {
		if c.worth == LIVE do continue // its mark is there already
		m := Prompt_Mark{at = hist[c.i].at, text = strings.clone(cut_utf8(texts[c.i], PROMPT_TEXT_MAX)), key = strings.clone(keys[c.i]), y = lo + c.k}
		if !prompt_mark_move(gt, &m, m.y) {
			prompt_mark_free(&m)
			continue
		}
		append(&found, m)
	}
	if len(found) == 0 do return
	// the list again: gone ones, then the placed ones by row, then the pending ones
	Placed :: struct {
		y: int,
		m: Prompt_Mark,
	}
	gone := make([dynamic]Prompt_Mark, context.temp_allocator)
	placed := make([dynamic]Placed, context.temp_allocator)
	pend := make([dynamic]Prompt_Mark, context.temp_allocator)
	for m in p.list {
		m := m
		if m.ref == nil {
			append(&gone, m)
		} else if m.pending {
			append(&pend, m)
		} else if y, ok := prompt_mark_row(&m); ok {
			append(&placed, Placed{y, m})
		} else {
			append(&gone, m) // trimmed since the last pump: the next one says gone
		}
	}
	for m in found do append(&placed, Placed{m.y, m})
	slice.sort_by(placed[:], proc(a, b: Placed) -> bool {return a.y < b.y})
	clear(&p.list)
	append(&p.list, ..gone[:])
	for x in placed do append(&p.list, x.m)
	append(&p.list, ..pend[:])
	for len(p.list) > PROMPT_MARKS_MAX { // the oldest go
		prompt_mark_free(&p.list[0])
		ordered_remove(&p.list, 0)
	}
	p.backfilled += len(found)
	p.dirty = true
	return
}

// ---- invariants ----

// "" while p holds: placed live marks strictly ascending by row and inside gt's screen (no two on
// one row: one mark per prompt), gone ones before every live one (and never pending), at most
// PROMPT_MARKS_MAX, every text one non-empty line of at most PROMPT_TEXT_MAX bytes, no slash
// command.
prompt_marks_check :: proc(p: ^Prompt_Marks, gt: gh.Terminal) -> string {
	if len(p.list) > PROMPT_MARKS_MAX do return fmt.tprintf("%d marks, over %d", len(p.list), PROMPT_MARKS_MAX)
	total := gt != nil ? gt_total_rows(gt) : 0
	prev_y := -1
	seen_live := false
	for &m, i in p.list {
		if m.text == "" || strings.contains_any(m.text, "\r\n") || len(m.text) > PROMPT_TEXT_MAX do return fmt.tprintf("mark %d: text %q", i, m.text)
		if m.text[0] == '/' do return fmt.tprintf("mark %d: a slash command", i)
		if m.ref == nil {
			if seen_live do return fmt.tprintf("mark %d: gone after a live one", i)
			if m.pending do return fmt.tprintf("mark %d: gone and pending", i)
			continue
		}
		seen_live = true
		if m.pending || p.stale do continue // not placed yet, or waiting for the re-anchor
		y, ok := prompt_mark_row(&m)
		if !ok do continue // trimmed since the last pump: the next one says gone
		if y >= total do return fmt.tprintf("mark %d: row %d outside the screen (%d rows)", i, y, total)
		if y <= prev_y do return fmt.tprintf("mark %d: row %d not below the mark before (%d)", i, y, prev_y)
		prev_y = y
	}
	return ""
}

// ---- stepping (the window's ⇧⌘↑/↓ and the rail's wheel) ----

// The mark to jump to from a viewport whose top row is top: tops[i] is mark i's viewport top
// when jumped to (ascending). delta < 0: the last one above top; > 0: the first one below.
prompt_step :: proc(tops: []u64, top: u64, delta: int) -> (index: int, ok: bool) {
	if delta < 0 {
		#reverse for x, i in tops do if x < top do return i, true
	} else if delta > 0 {
		for x, i in tops do if x > top do return i, true
	}
	return -1, false
}

// The viewport top that puts row y PROMPT_TOP_MARGIN rows from the top, within [0, total - rows].
PROMPT_TOP_MARGIN :: 1
prompt_top_for :: proc(y, total, rows: u64) -> u64 {
	top := y > PROMPT_TOP_MARGIN ? y - PROMPT_TOP_MARGIN : 0
	last := total > rows ? total - rows : 0
	return min(top, last)
}
