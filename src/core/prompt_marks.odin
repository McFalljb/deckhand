package core

// Prompt marks: one per prompt the user submitted in an agent tab (pi, Claude Code, Codex,
// Antigravity, Copilot), for the prompt rail (prompt_rail.odin, docs/GUIDE.md "Prompt rail") and
// ⇧⌘↑/↓ there. Deckhand places them itself, from the input it writes to the program, so they do
// not depend on the harness:
//
//   - a submit: Return (or kitty's CSI 13 u) from the window or a browser (term_stream.odin's
//     DATA), Deckhand's own Enter after a held Claude prompt (claude.odin), or a pi_prompt. Only
//     while the agent is not working or asking (tab_status_view's dot is not Running or
//     Waiting): Return then answers a dialog or steers/queues into the running turn, and is no
//     new prompt. A slash command (text starting with "/") is no prompt either.
//   - its text: what was typed since the last submit (prompt_typed: printable text, paste,
//     backspace, Ctrl-U, Ctrl-W), else (history recall, a pasted held prompt) the input line on
//     the screen (prompt_screen_text). One line, cut: the rail's hover card shows it.
//   - pending until the agent's turn starts (the dot turns Running, or its status changed since the
//     submit: status_since) within PROMPT_CONFIRM; a tab
//     that reports no status at all is taken after PROMPT_QUIET. A Return that did not submit
//     (picking from a completion menu) never starts a turn: the next submit replaces it.
//   - its anchor: a libghostty tracked reference, so it follows scrolling, scrollback trims and
//     reflow. First the cursor's row at the submit; then, for PROMPT_SETTLE after the turn
//     started, the bottom-most row whose text starts with the prompt's first words (its key),
//     which is where TUIs echo it into history above their input area. The echo's row also
//     gives the card its words when found.
//   - gone: trimmed out of the scrollback (its reference has no value while a newer one has):
//     kept, hollow, oldest first. A clear (the newest one lost too: ED 3, Claude's /clear, a
//     redraw from the top) puts every mark into a refind for PROMPT_SETTLE: each is looked for
//     again by its key, newest first, each above the one after it; the ones not found go.
//
// The marks live on the core's Term (not State: rows change as output scrolls); the tab's count
// is Tab.prompt_marks (get_state). A window's copy gets them as `term.prompts` at an exact
// stream offset (term_stream.odin), as a row counted from the bottom, and tracks them itself
// from there (term_view_stream.odin). prompt_marks_check holds the invariants.

import "core:fmt"
import "core:strings"
import "core:time"
import "core:unicode"
import "core:unicode/utf8"
import gh "../ghostty"

PROMPT_MARKS_MAX :: 500 // per terminal; the oldest go first
PROMPT_TEXT_MAX :: 160 // bytes of a mark's text (the hover card cuts it further)
PROMPT_TYPED_MAX :: 8 * 1024 // what prompt_typed keeps of the input since the last submit
PROMPT_KEY_RUNES :: 24 // a mark's key: its text's first runes, looked for in the rows
PROMPT_KEY_MIN :: 3 // a shorter text has no key (too common to find): it stays on its submit row
PROMPT_CONFIRM :: 15 * time.Second // a submit whose turn has not started by then was no prompt
PROMPT_QUIET :: 800 * time.Millisecond // a tab that reports no status: its submit counts after this
PROMPT_SETTLE :: 4 * time.Second // its echo is looked for this long after its turn started
PROMPT_PUMP_EVERY :: 100 * time.Millisecond
PROMPT_SEARCH_SCREENS :: 3 // the echo is looked for this many screens up from the bottom

Prompt_Mark :: struct {
	ref:    gh.Tracked_Grid_Ref, // nil: gone (trimmed away)
	at:     time.Time, // submitted
	text:   string, // one line (owned)
	key:    string, // its first words, normalized (owned; "" when too short to look for)
	anchor: string, // its row's first words once settled (owned; prompt_key of the row): a row
	                // that no longer starts with them was drawn again (a clear, a redraw)
	settle: time.Tick, // its echo is looked for until then ({} = settled)
	found:  bool, // on its echo (else on its submit row)
	lost:   bool, // in a refind after a clear
}

Prompt_Marks :: struct {
	list:        [dynamic]Prompt_Mark, // oldest first; gone ones first of all
	pending:     Prompt_Mark, // a submit whose turn has not started yet (text == "": none)
	pending_at:  time.Tick,
	pending_quiet: bool, // its tab reports no status: it counts after PROMPT_QUIET
	typed:       [dynamic]u8, // input since the last submit (prompt_typed)
	in_paste:    bool, // between a bracketed paste's markers
	refind:      time.Tick, // a clear: lost marks are looked for until then
	pumped:      time.Tick,
	dirty:       bool, // changed since the windows were sent the list
	sent_count:  int, // what Tab.prompt_marks was last set to (-1: never)
	submits:     int, // submits taken (tests)
	dropped:     int, // submits that never started a turn (tests)
	refound:     int, // marks found again after a clear (tests)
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
	delete(m.anchor)
	m^ = {}
}

prompt_marks_free :: proc(p: ^Prompt_Marks) {
	for &m in p.list do prompt_mark_free(&m)
	delete(p.list)
	prompt_mark_free(&p.pending)
	delete(p.typed)
	p^ = {}
}

// The terminal's grid was replaced (a new process, an adopted snapshot): its rows are not ours.
prompt_marks_reset :: proc(p: ^Prompt_Marks) {
	had := len(p.list) > 0
	for &m in p.list do prompt_mark_free(&m)
	clear(&p.list)
	prompt_mark_free(&p.pending)
	clear(&p.typed)
	p.in_paste, p.refind = false, {}
	if had do p.dirty = true
}

// ---- what was typed ----

// Bytes on their way to the program (the user's keys, a paste), as far as they edit one line of
// input: text and pastes add, Backspace/Ctrl-H takes a character, Ctrl-W a word, Ctrl-U and
// Ctrl-C everything; Alt+Enter, Shift+Enter and Ctrl-J add a newline. Escape sequences (arrows,
// function keys) are skipped. submit is called at each Return outside a paste (CSI 13 u too);
// the text before it is in p.typed then, and cleared after.
prompt_typed :: proc(p: ^Prompt_Marks, bytes: []u8, submit: proc(p: ^Prompt_Marks, data: rawptr) = nil, data: rawptr = nil) {
	pop_rune :: proc(p: ^Prompt_Marks) {
		for len(p.typed) > 0 {
			c := pop(&p.typed)
			if c & 0xC0 != 0x80 do break
		}
	}
	put :: proc(p: ^Prompt_Marks, s: ..u8) {if len(p.typed) + len(s) <= PROMPT_TYPED_MAX do append(&p.typed, ..s)}
	i := 0
	for i < len(bytes) {
		c := bytes[i]
		rest := string(bytes[i:])
		switch {
		case strings.has_prefix(rest, "\x1b[200~"):
			p.in_paste = true
			i += 6
		case strings.has_prefix(rest, "\x1b[201~"):
			p.in_paste = false
			i += 6
		case c == 0x1b && i + 1 < len(bytes) && (bytes[i + 1] == '\r' || bytes[i + 1] == '\n'): // Alt+Enter
			put(p, '\n')
			i += 2
		case c == 0x1b && i + 1 < len(bytes) && bytes[i + 1] == '[':
			j := i + 2
			for j < len(bytes) && !(bytes[j] >= 0x40 && bytes[j] <= 0x7e) do j += 1
			if j < len(bytes) && bytes[j] == 'u' { // kitty: CSI code ; mods u
				code, mods := prompt_csi_u(string(bytes[i + 2:j]))
				switch {
				case code == 13 && mods <= 1:
					if submit != nil do submit(p, data)
					clear(&p.typed)
				case code == 13:
					put(p, '\n')
				case code == 127 || code == 8:
					pop_rune(p)
				case code >= 32 && mods <= 2: // a text key reported as a code (shifted too)
					buf, n := utf8.encode_rune(rune(code))
					put(p, ..buf[:n])
				}
			}
			i = j + 1
		case c == 0x1b && i + 1 < len(bytes) && bytes[i + 1] == 'O': // SS3: an arrow or F-key
			i += 3
		case c == 0x1b: // Alt+key, or Escape
			i += 2
		case p.in_paste:
			put(p, c == '\r' ? '\n' : c)
			i += 1
		case c == '\r':
			if submit != nil do submit(p, data)
			clear(&p.typed)
			i += 1
		case c == '\n':
			put(p, '\n')
			i += 1
		case c == 0x7f || c == 0x08:
			pop_rune(p)
			i += 1
		case c == 0x15 || c == 0x03:
			clear(&p.typed)
			i += 1
		case c == 0x17:
			for len(p.typed) > 0 && p.typed[len(p.typed) - 1] == ' ' do pop(&p.typed)
			for len(p.typed) > 0 && p.typed[len(p.typed) - 1] != ' ' && p.typed[len(p.typed) - 1] != '\n' do pop(&p.typed)
			i += 1
		case c < 0x20:
			i += 1
		case:
			put(p, c)
			i += 1
		}
	}
}

// "13;2" -> 13, 2: kitty's CSI code[:alternates] [; mods[:event] [; text]] u (no mods: 1).
@(private = "file")
prompt_csi_u :: proc(params: string) -> (code, mods: int) {
	num :: proc(s: string) -> (n: int, ok: bool) {
		for ch in transmute([]u8)s {
			if ch == ':' do break
			if ch < '0' || ch > '9' do return 0, false
			n, ok = n * 10 + int(ch - '0'), true
		}
		return
	}
	parts := strings.split_n(params, ";", 3, context.temp_allocator)
	code, _ = num(parts[0])
	mods = 1
	if len(parts) > 1 do if m, ok := num(parts[1]); ok do mods = m
	return
}

// ---- the screen ----

// Row y of gt's screen (history and active area) as text, trimmed (temp; "" when out of range).
gt_row_text :: proc(gt: gh.Terminal, y: int) -> string {
	cols: u16
	gh.terminal_get(gt, .Cols, &cols)
	if cols == 0 || y < 0 do return ""
	sel := gh.Selection{size = size_of(gh.Selection)}
	sel.start.size, sel.end.size = size_of(gh.Grid_Ref), size_of(gh.Grid_Ref)
	pt := gh.Point{tag = .Screen}
	pt.value.coordinate = {0, u32(y)}
	if gh.terminal_grid_ref(gt, pt, &sel.start) != .Success do return ""
	pt.value.coordinate = {cols - 1, u32(y)}
	if gh.terminal_grid_ref(gt, pt, &sel.end) != .Success do return ""
	opts := gh.Selection_Format_Options{size = size_of(gh.Selection_Format_Options), emit = .Plain, unwrap = false, trim = true, selection = &sel}
	p: [^]u8
	n: uint
	if gh.terminal_selection_format_alloc(gt, nil, opts, &p, &n) != .Success do return ""
	s := strings.clone(string(p[:n]), context.temp_allocator)
	gh.free(nil, p, n)
	return s
}

gt_total_rows :: proc(gt: gh.Terminal) -> int {
	total: uint
	gh.terminal_get(gt, .Total_Rows, &total)
	return int(total)
}

// Where a TUI draws around its input and echoed prompts: box sides, prompt glyphs, bullets.
@(private = "file")
prompt_deco :: proc(r: rune) -> bool {
	switch r {
	case ' ', '\t', 0xa0, '│', '┃', '║', '|', '▌', '▎', '▍', '▏', '>', '›', '❯', '»', '❱', '•', '●', '⏺', '◆', '▸', '▶', '─', '━':
		return true
	}
	return false
}

// s as one line, without the decoration a TUI puts around it, runs of spaces made one (temp).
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
		if space && strings.builder_len(b) > 0 do strings.write_byte(&b, ' ')
		space = false
		strings.write_rune(&b, r)
	}
	return strings.to_string(b)
}

// A mark's key: its normalized text's first PROMPT_KEY_RUNES runes; "" when shorter than
// PROMPT_KEY_MIN (temp).
prompt_key :: proc(text: string) -> string {
	n := prompt_norm(text)
	count := 0
	for _, i in n {
		if count == PROMPT_KEY_RUNES do return n[:i]
		count += 1
	}
	return count < PROMPT_KEY_MIN ? "" : n
}

// The bottom-most row in [lo, hi] (screen rows) whose normalized text starts with key.
prompt_find :: proc(gt: gh.Terminal, key: string, lo, hi: int) -> (y: int, ok: bool) {
	if key == "" do return 0, false
	for r := hi; r >= max(lo, 0); r -= 1 {
		if strings.has_prefix(prompt_norm(gt_row_text(gt, r)), key) do return r, true
	}
	return 0, false
}

// The input line on the screen when nothing was typed (a recalled or pasted prompt): the
// bottom-most row of the active area that starts with a prompt glyph (Claude Code's ">",
// Codex's "›"), else the cursor's row (temp).
prompt_screen_text :: proc(gt: gh.Terminal) -> string {
	rows: u16
	gh.terminal_get(gt, .Rows, &rows)
	total := gt_total_rows(gt)
	top := total - int(rows)
	for y := total - 1; y >= max(top, 0); y -= 1 {
		raw := strings.trim_left(gt_row_text(gt, y), " │┃|")
		for glyph in ([]string{"> ", "› ", "❯ "}) {
			if strings.has_prefix(raw, glyph) {
				if t := prompt_norm(raw); t != "" do return t
			}
		}
	}
	cy: u16
	gh.terminal_get(gt, .Cursor_Y, &cy)
	return prompt_norm(gt_row_text(gt, top + int(cy)))
}

// A mark's row now (screen); false: gone, or lost in a clear.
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

// ---- submits ----

// An agent tab Deckhand places prompt marks in: pi or a Claude tab (any harness), this Mac's.
prompt_tab :: proc(tab: ^Tab) -> bool {
	if tab == nil || tab.machine != 0 do return false
	#partial switch _ in tab.kind {
	case Pi_Tab, Claude_Tab:
		return true
	}
	return false
}

// The agent works or asks: a Return now steers, queues or answers, and is no new prompt.
prompt_tab_busy :: proc(tab: ^Tab) -> bool {
	dot := tab_status_view(tab^).dot
	return dot == .Running || dot == .Waiting
}

// The tab reports no status at all (no bridge, OSC 7501 or Claude hooks yet).
@(private = "file")
prompt_tab_quiet :: proc(tab: ^Tab) -> bool {
	if tab_status_view(tab^).source != .None do return false
	if ct, is := tab.kind.(Claude_Tab); is && ct.turn != .Unknown do return false
	return true
}

// Input from the window or a browser for tab_id's terminal t (term_stream.odin's DATA).
prompt_input :: proc(tab_id: u64, t: ^Term, bytes: []u8) {
	Ctx :: struct {
		tab_id: u64,
		t:      ^Term,
	}
	ctx := Ctx{tab_id, t}
	prompt_typed(&t.prompts, bytes, proc(p: ^Prompt_Marks, data: rawptr) {
		c := (^Ctx)(data)
		_, tab, _ := find_tab(c.tab_id)
		prompt_submit(tab, c.t, "")
	}, &ctx)
}

// A submit in tab's terminal t: text is what was sent ("" = what was typed, else the screen's
// input line). Pending until the agent's turn starts (prompt_pump). held: Deckhand's own Enter
// after a held Claude prompt, which went only once the tab was idle (claude_ready; its turn
// already says Working then).
prompt_submit :: proc(tab: ^Tab, t: ^Term, text: string, held := false) {
	p := &t.prompts
	typed := strings.clone(string(p.typed[:]), context.temp_allocator)
	clear(&p.typed)
	if !prompt_tab(tab) || t.gt == nil || (!held && prompt_tab_busy(tab)) do return
	screen: gh.Terminal_Screen
	gh.terminal_get(t.gt, .Active_Screen, &screen)
	if screen == .Alternate do return // a full-screen program: no scrollback to mark
	line := text != "" ? text : typed
	line = prompt_norm(one_line(line, context.temp_allocator))
	if line == "" do line = prompt_screen_text(t.gt)
	if line == "" || line[0] == '/' do return // nothing, or a slash command
	rows: u16
	cy: u16
	gh.terminal_get(t.gt, .Rows, &rows)
	gh.terminal_get(t.gt, .Cursor_Y, &cy)
	prompt_mark_free(&p.pending)
	m := Prompt_Mark {
		at   = time.now(),
		text = strings.clone(cut_utf8(line, PROMPT_TEXT_MAX)),
		key  = strings.clone(prompt_key(line)),
	}
	if !prompt_mark_move(t.gt, &m, gt_total_rows(t.gt) - int(rows) + int(cy)) {
		prompt_mark_free(&m)
		return
	}
	p.pending = m
	p.pending_at = time.tick_now()
	p.pending_quiet = prompt_tab_quiet(tab)
	p.submits += 1
}

// ---- each tick ----

// Confirms a pending submit, anchors new marks on their echo, finds them again after a clear,
// marks trimmed ones gone; then the windows get the list (term_stream_prompts) and the tab its
// count. pump_all, every tick (the work at most every PROMPT_PUMP_EVERY).
prompt_pump :: proc(tab_id: u64, t: ^Term) {
	now := time.tick_now()
	p := &t.prompts
	if p.pumped != {} && time.tick_diff(p.pumped, now) < PROMPT_PUMP_EVERY && !p.dirty do return
	p.pumped = now
	_, tab, _ := find_tab(tab_id)
	if tab != nil && t.gt != nil do prompt_marks_step(p, t.gt, tab, now)
	if p.dirty {
		p.dirty = false
		term_stream_prompts(t)
	}
	if tab != nil && tab.prompt_marks != len(p.list) {
		tab.prompt_marks = len(p.list)
		window_state_changed()
	}
}

// The pump's work on p over gt (pure apart from tab's status: unit-tested).
prompt_marks_step :: proc(p: ^Prompt_Marks, gt: gh.Terminal, tab: ^Tab, now: time.Tick) {
	rows: u16
	gh.terminal_get(gt, .Rows, &rows)
	total := gt_total_rows(gt)
	lo := max(0, total - int(rows) * PROMPT_SEARCH_SCREENS)

	// the pending submit: its turn started (or a quiet tab's time came), or it never will
	if p.pending.text != "" {
		age := time.tick_diff(p.pending_at, now)
		// working now, or its status changed since (a short turn may start and end between pumps)
		started := tab != nil && (tab_status_view(tab^).dot == .Running || (tab.status_since != {} && time.diff(p.pending.at, tab.status_since) > 0))
		if started || (p.pending_quiet && age >= PROMPT_QUIET) {
			m := p.pending
			p.pending = {}
			m.settle = time.tick_add(now, PROMPT_SETTLE)
			prompt_marks_add(p, gt, m)
		} else if age >= PROMPT_CONFIRM {
			prompt_mark_free(&p.pending)
			p.dropped += 1
		}
	}

	// which marks still stand where they were. A reference loses its value when a trim takes its
	// row; a clear or a redraw can instead leave it on a row that now says something else (libghostty
	// moves some to the rows that remain), so the rows a TUI rewrites (the active area), the newest
	// mark's and those near the top of the history (where trims cut) must still start as they did:
	// a settled mark with its anchor, a settling one found on its echo with its key.
	bad := make([]bool, len(p.list), context.temp_allocator)
	for &m, i in p.list {
		if m.ref == nil || m.lost do continue
		y, ok := prompt_mark_row(&m)
		if !ok {
			bad[i] = true
			continue
		}
		want := m.settle != {} ? (m.found ? m.key : "") : m.anchor
		if want == "" do continue
		if i != len(p.list) - 1 && y < total - int(rows) && y >= int(rows) do continue
		if !strings.has_prefix(prompt_norm(gt_row_text(gt, y)), want) do bad[i] = true
	}
	// the newest that stands: an older one that does not was trimmed (gone, kept hollow); a newer
	// one, a clear or a redraw took it (the refind)
	newest_live := -1
	for m, i in p.list do if m.ref != nil && !m.lost && !bad[i] do newest_live = i
	for &m, i in p.list {
		if !bad[i] do continue
		if i < newest_live {
			gh.tracked_grid_ref_free(m.ref)
			m.ref = nil
		} else {
			m.lost = true
			p.refind = time.tick_add(now, PROMPT_SETTLE)
		}
		p.dirty = true
	}
	// gone ones first (the list's order is the rail's)
	prompt_marks_sort_gone(p)

	// the refind: newest first, each above the one after it
	if p.refind != {} {
		above := total - 1
		for i := len(p.list) - 1; i >= 0; i -= 1 {
			m := &p.list[i]
			if m.ref == nil do continue
			if !m.lost {
				if y, ok := prompt_mark_row(m); ok do above = y - 1
				continue
			}
			floor := 0 // below the live mark before it
			for j := i - 1; j >= 0; j -= 1 do if !p.list[j].lost {
				if y, ok := prompt_mark_row(&p.list[j]); ok {
					floor = y + 1
					break
				}
			}
			if y, ok := prompt_find(gt, m.key, floor, above); ok && prompt_mark_move(gt, m, y) {
				m.lost, m.found = false, true
				prompt_mark_anchor(gt, m, y)
				p.refound += 1
				p.dirty = true
				above = y - 1
			}
		}
		if time.tick_diff(p.refind, now) >= 0 {
			p.refind = {}
			#reverse for &m, i in p.list do if m.lost {
				prompt_mark_free(&m)
				ordered_remove(&p.list, i)
				p.dirty = true
			}
			// nothing live came back: a clear (/clear, `clear`) took the conversation, gone ones too
			live := false
			for m in p.list do if m.ref != nil do live = true
			if !live {
				for &m in p.list do prompt_mark_free(&m)
				clear(&p.list)
			}
		}
	}

	// settling marks: on the bottom-most row that starts with their key, below the mark before
	for &m, i in p.list {
		if m.settle == {} || m.ref == nil || m.lost do continue
		if time.tick_diff(m.settle, now) >= 0 {
			m.settle = {}
			if y, ok := prompt_mark_row(&m); ok do prompt_mark_anchor(gt, &m, y)
			continue
		}
		floor := lo
		for j := i - 1; j >= 0; j -= 1 do if y, ok := prompt_mark_row(&p.list[j]); ok {
			floor = max(floor, y + 1)
			break
		}
		ceil := total - 1
		if i + 1 < len(p.list) do if y, ok := prompt_mark_row(&p.list[i + 1]); ok do ceil = y - 1
		cur, _ := prompt_mark_row(&m)
		if m.found && strings.has_prefix(prompt_norm(gt_row_text(gt, cur)), m.key) do continue
		if y, ok := prompt_find(gt, m.key, floor, ceil); ok && y != cur && prompt_mark_move(gt, &m, y) {
			m.found = true
			// the echo's words when they say more than the text had (a recalled prompt)
			if echo := prompt_norm(gt_row_text(gt, y)); len(echo) > len(m.text) {
				delete(m.text)
				m.text = strings.clone(cut_utf8(echo, PROMPT_TEXT_MAX))
			}
			p.dirty = true
		} else if ok && y == cur {
			m.found = true
		} else if !ok && m.found { // its echo went (a clear): looked for again
			m.lost = true
			p.refind = time.tick_add(now, PROMPT_SETTLE)
			p.dirty = true
		}
	}
}

// m's anchor: row y's first words now.
@(private = "file")
prompt_mark_anchor :: proc(gt: gh.Terminal, m: ^Prompt_Mark, y: int) {
	delete(m.anchor)
	m.anchor = strings.clone(prompt_key(gt_row_text(gt, y)))
}

// m (confirmed) joins the list: newest last. Marks at or below its row are stale (the screen was
// drawn again under them): they are looked for again (the refind); at most PROMPT_MARKS_MAX stay.
@(private = "file")
prompt_marks_add :: proc(p: ^Prompt_Marks, gt: gh.Terminal, m: Prompt_Mark) {
	m := m
	y, ok := prompt_mark_row(&m)
	if !ok { // its submit row was cleared before the turn started: its echo, else the cursor's row
		rows, cy: u16
		gh.terminal_get(gt, .Rows, &rows)
		gh.terminal_get(gt, .Cursor_Y, &cy)
		total := gt_total_rows(gt)
		y, ok = prompt_find(gt, m.key, 0, total - 1)
		if !ok do y = total - int(rows) + int(cy)
		if !prompt_mark_move(gt, &m, y) {
			prompt_mark_free(&m)
			return
		}
	}
	for &x in p.list {
		if x.ref == nil || x.lost do continue
		if xy, xok := prompt_mark_row(&x); xok && xy >= y {
			x.lost = true // the screen was drawn again under it: looked for again by its key
			p.refind = time.tick_add(time.tick_now(), PROMPT_SETTLE)
		}
	}
	append(&p.list, m)
	for len(p.list) > PROMPT_MARKS_MAX {
		prompt_mark_free(&p.list[0])
		ordered_remove(&p.list, 0)
	}
	p.dirty = true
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

// The marks as rows from the bottom of gt's screen (temp): what a window's copy is sent.
prompt_rows :: proc(p: ^Prompt_Marks, gt: gh.Terminal) -> []Prompt_Row {
	out := make([dynamic]Prompt_Row, 0, len(p.list), context.temp_allocator)
	total := gt_total_rows(gt)
	for &m in p.list {
		r := Prompt_Row{from_bottom = -1, at = m.at, text = m.text}
		if y, ok := prompt_mark_row(&m); ok && !m.lost do r.from_bottom = i64(total - 1 - y)
		else if m.ref != nil do continue // lost in a clear, not found yet: not shown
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

// ---- invariants ----

// "" while p holds: live marks strictly ascending by row and inside gt's screen (no two on one
// row: one mark per submit), gone ones before every live one, times never going back, at most
// PROMPT_MARKS_MAX, every text one non-empty line, a pending one only with a reference.
prompt_marks_check :: proc(p: ^Prompt_Marks, gt: gh.Terminal) -> string {
	if len(p.list) > PROMPT_MARKS_MAX do return fmt.tprintf("%d marks, over %d", len(p.list), PROMPT_MARKS_MAX)
	total := gt != nil ? gt_total_rows(gt) : 0
	prev_y := -1
	seen_live := false
	for &m, i in p.list {
		if m.text == "" || strings.contains_any(m.text, "\r\n") do return fmt.tprintf("mark %d: text %q", i, m.text)
		if i > 0 && time.diff(p.list[i - 1].at, m.at) < 0 && m.ref != nil && p.list[i - 1].ref != nil do return fmt.tprintf("mark %d: earlier than mark %d", i, i - 1)
		if m.ref == nil {
			if seen_live do return fmt.tprintf("mark %d: gone after a live one", i)
			continue
		}
		seen_live = true
		if m.lost do continue
		y, ok := prompt_mark_row(&m)
		if !ok do continue // lost since the last pump: the next one decides gone or a clear
		if y >= total do return fmt.tprintf("mark %d: row %d outside the screen (%d rows)", i, y, total)
		if y <= prev_y do return fmt.tprintf("mark %d: row %d not below the mark before (%d)", i, y, prev_y)
		prev_y = y
	}
	if p.pending.text != "" && p.pending.ref == nil do return "a pending mark without a reference"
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
