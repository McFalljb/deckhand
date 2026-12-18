package core

// Prompt marks (prompt_marks.odin), on a real libghostty terminal with no process: a fake TUI's
// screen is written with term_vt_write, the harness's prompt-submitted reports go through the real
// commands (claude.turn state=submitted, pi.status prompt_title), and time is the test's
// (prompt_clock: prompt_marks_step's now and the bytes' too). prompt_marks_check runs after
// every step.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import gh "../ghostty"

@(private = "file")
PM_TAB :: u64(88001)

@(private = "file")
Pm :: struct {
	tm:  ^Term,
	now: time.Tick,
}

@(private = "file")
pm_now: time.Tick // the marks' clock in these tests

@(private = "file")
pm_clock :: proc "contextless" () -> time.Tick {return pm_now}

@(private = "file")
pm_begin :: proc(cols: u16 = 60, rows: u16 = 12, kind: Tab_Kind = nil, machine: u64 = 0) -> Pm {
	app_context = context
	tm := new(Term, runtime.heap_allocator())
	term_init(tm, cols, rows)
	tm.cell = {8, 16}
	terms[PM_TAB] = tm
	s := Open_Session{id = new_id()}
	k := kind
	if k == nil do k = Claude_Tab{harness = .Claude, turn = .Idle}
	append(&s.tabs, Tab{id = PM_TAB, kind = k, status = .Running, machine = machine})
	append(&state.open_sessions, s)
	pm_now = time.tick_now()
	prompt_clock = pm_clock
	return {tm = tm, now = pm_now}
}

@(private = "file")
pm_end :: proc(p: ^Pm) {
	prompt_clock = time.tick_now
	delete_key(&terms, PM_TAB)
	clear(&state.open_sessions)
	term_free(p.tm)
	free(p.tm, runtime.heap_allocator())
}

@(private = "file")
pm_write :: proc(p: ^Pm, s: string) {term_vt_write(p.tm, transmute([]u8)s)}

// The harness's report of a submitted prompt (its hook), through the real command.
@(private = "file")
pm_submit :: proc(p: ^Pm, title: string) {
	_, tab, _ := find_tab(PM_TAB)
	#partial switch _ in tab.kind {
	case Pi_Tab:
		run_command(Pi_Status_Update{tab_id = PM_TAB, agent = .Idle}, {kind = .Panel, tab_id = PM_TAB})
		run_command(Pi_Status_Update{tab_id = PM_TAB, agent = .Working, prompt_title = title}, {kind = .Panel, tab_id = PM_TAB})
	case:
		run_command(Claude_Turn_Report{tab_id = PM_TAB, state = "submitted", title = title}, {kind = .Panel, tab_id = PM_TAB, claude = true})
	}
}

// The pump's work at the test's clock, advanced by d first; then the invariants.
@(private = "file")
pm_step :: proc(t: ^testing.T, p: ^Pm, d: time.Duration = 0, loc := #caller_location) {
	p.now = time.tick_add(p.now, d)
	pm_now = p.now
	prompt_marks_step(&p.tm.prompts, p.tm.gt, p.tm.offset, p.now)
	if why := prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "prompt_marks_check: %s", why, loc = loc)
}

// After a clear: past the quiet the re-anchor waits for.
@(private = "file")
pm_quiet :: proc(t: ^testing.T, p: ^Pm, loc := #caller_location) {
	pm_step(t, p, PROMPT_STALE_MAX + time.Millisecond, loc)
}

@(private = "file")
pm_texts :: proc(p: ^Pm) -> string {
	b := strings.builder_make(context.temp_allocator)
	for m, i in p.tm.prompts.list {
		if i > 0 do strings.write_byte(&b, '|')
		strings.write_string(&b, m.text)
		if m.ref == nil do strings.write_string(&b, "(gone)")
	}
	return strings.to_string(b)
}

// The row text a mark sits on now.
@(private = "file")
pm_row_text :: proc(p: ^Pm, i: int) -> string {
	y, ok := prompt_mark_row(&p.tm.prompts.list[i])
	if !ok do return "<none>"
	return gt_row_text(p.tm.gt, y)
}

// A TUI's echo of a prompt (its first line after "> ", the rest indented) and its answer.
@(private = "file")
pm_echo :: proc(p: ^Pm, text: string, out_lines := 2) {
	for l, i in strings.split_lines(text, context.temp_allocator) do pm_write(p, fmt.tprintf("%s%s\r\n", i == 0 ? "> " : "  ", l))
	for i in 0 ..< out_lines do pm_write(p, fmt.tprintf("  answer line %d\r\n", i))
}

// ---- the signal ----

// Marks come from the harness's prompt-submitted report only: a dialog's Return, a menu pick or a
// login's code (bytes, no report) make none; an empty title, a slash command, Antigravity,
// another machine's tab and a full-screen program neither. Each report with a title makes one,
// its text the redacted first line (a token never reaches the hover card), on its echo.
@(test)
prompt_marks_from_the_harness_signal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	TOKEN :: "sk-ant-api03-a1b2c3d4e5f6g7h8i9j0k1l2m3n4"
	{
		p := pm_begin()
		defer pm_end(&p)
		// a trust dialog's Return, a numbered menu's pick, a token at a login: bytes only
		pm_write(&p, "Do you trust the files in this folder?\r\n❯ 1. Yes, proceed\r\n  2. No\r\n\r\n")
		pm_write(&p, "Paste code here if prompted > " + TOKEN + "\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		testing.expectf(t, len(p.tm.prompts.list) == 0, "no report, no mark: %s", pm_texts(&p))
		pm_submit(&p, "")
		pm_submit(&p, "/model")
		testing.expectf(t, len(p.tm.prompts.list) == 0 && p.tm.prompts.refused == 2, "an empty title, a slash command: none (%s)", pm_texts(&p))
		titles := []string{"Fix the redirect bug when the cart is empty", "Fix:\nthe cart bug too", "use " + TOKEN + " for the deploy"}
		for title in titles {
			pm_submit(&p, title)
			pm_echo(&p, title)
			pm_step(t, &p, 10 * time.Millisecond)
		}
		testing.expectf(t, pm_texts(&p) == "Fix the redirect bug when the cart is empty|Fix:|use <redacted> for the deploy", "one per report, the first line, redacted: %s", pm_texts(&p))
		testing.expect(t, !strings.contains(pm_texts(&p), "sk-ant"), "never the token")
		for m, i in p.tm.prompts.list {
			testing.expectf(t, !m.pending && strings.has_prefix(pm_row_text(&p, i), "> "), "mark %d on its echo: %q", i, pm_row_text(&p, i))
		}
		testing.expect(t, p.tm.prompts.anchored == 3, "all three found their echo")
	}
	refuse :: proc(t: ^testing.T, what: string, p: ^Pm) {
		pm_submit(p, "a real prompt")
		testing.expectf(t, len(p.tm.prompts.list) == 0, "%s: no mark (%s)", what, pm_texts(p))
	}
	{
		p := pm_begin(kind = Claude_Tab{harness = .Agy, turn = .Idle})
		refuse(t, "Antigravity", &p)
		pm_end(&p)
	}
	{
		p := pm_begin(machine = 1)
		refuse(t, "another machine's tab", &p)
		pm_end(&p)
	}
	{
		p := pm_begin()
		pm_write(&p, "\x1b[?1049h")
		refuse(t, "a full-screen program", &p)
		pm_end(&p)
	}
	{
		p := pm_begin(kind = Pi_Tab{})
		pm_submit(&p, "hello from pi")
		pm_echo(&p, "hello from pi")
		pm_step(t, &p, 10 * time.Millisecond)
		testing.expectf(t, pm_texts(&p) == "hello from pi", "pi's prompt_title: %s", pm_texts(&p))
		pm_end(&p)
	}
}

// The anchor is looked for once: the hook may come before the echo or after it; the topmost row
// below the mark before wins, so an answer quoting the prompt does not take it, then or later; no
// echo within PROMPT_SETTLE: the hook's row. With no output, no pump reads a row.
@(test)
prompt_marks_anchor_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin()
	defer pm_end(&p)
	pm_write(&p, "welcome\r\n")
	// the hook first, the echo after
	pm_submit(&p, "hook before the echo")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expect(t, p.tm.prompts.list[0].pending, "pending until the echo")
	pm_write(&p, "> hook before the echo\r\n  sure: > hook before the echo, as you said\r\n> hook before the echo (quoted)\r\n")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expectf(t, !p.tm.prompts.list[0].pending && pm_row_text(&p, 0) == "> hook before the echo", "the echo, not a quote: %q", pm_row_text(&p, 0))
	// the echo first, the hook after
	pm_write(&p, "> echo before the hook\r\n  answer\r\n")
	pm_submit(&p, "echo before the hook")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expectf(t, pm_row_text(&p, 1) == "> echo before the hook", "found already on screen: %q", pm_row_text(&p, 1))
	// frozen: a later quote at the top of a fresh screen never moves it
	y0, _ := prompt_mark_row(&p.tm.prompts.list[1])
	for i in 0 ..< 30 do pm_write(&p, fmt.tprintf("> echo before the hook, quoted %d\r\n", i))
	pm_step(t, &p, 10 * time.Millisecond)
	y1, _ := prompt_mark_row(&p.tm.prompts.list[1])
	testing.expectf(t, y1 == y0, "never looked for again (%d -> %d)", y0, y1)
	// no echo: on the hook's row after PROMPT_SETTLE; no output meanwhile, nothing read
	pm_submit(&p, "never echoed")
	pm_write(&p, "  some output\r\n")
	pm_step(t, &p, 10 * time.Millisecond)
	read0 := p.tm.prompts.formatted_rows
	for _ in 0 ..< 10 do pm_step(t, &p, PROMPT_PUMP_EVERY)
	testing.expectf(t, p.tm.prompts.list[2].pending && p.tm.prompts.formatted_rows == read0, "looked for until PROMPT_SETTLE, only when output came (%d rows read)", p.tm.prompts.formatted_rows - read0)
	pm_step(t, &p, PROMPT_SETTLE)
	testing.expectf(t, len(p.tm.prompts.list) == 3 && !p.tm.prompts.list[2].pending && pm_row_text(&p, 2) == "  some output", "the hook's row: %q", pm_row_text(&p, 2))
	// the same prompt again, its echo after the hook: not on the first one's row (still on screen)
	pm_write(&p, "> again and again\r\n")
	pm_submit(&p, "again and again")
	pm_step(t, &p, 10 * time.Millisecond)
	pm_submit(&p, "again and again")
	pm_write(&p, "> again and again\r\n")
	pm_step(t, &p, 10 * time.Millisecond)
	ya, _ := prompt_mark_row(&p.tm.prompts.list[3])
	yb, _ := prompt_mark_row(&p.tm.prompts.list[4])
	testing.expectf(t, yb == ya + 1, "each on its own echo (%d, %d)", ya, yb)
	// idle: 100 pumps read nothing
	before := p.tm.prompts.formatted_rows
	for _ in 0 ..< 100 do pm_step(t, &p, PROMPT_PUMP_EVERY)
	testing.expectf(t, p.tm.prompts.formatted_rows == before, "idle pumps read %d rows", p.tm.prompts.formatted_rows - before)
}

// Prompt i's text: from the fifth on, the first ones again (the same prompt sent twice).
@(private = "file")
pm_text :: proc(i: int) -> string {return fmt.tprintf("prompt %d of the conversation", i % 4)}

// A transcript of n prompts with their answers, as a TUI prints it (and prints it again).
@(private = "file")
pm_transcript :: proc(n: int, answer: int, skip := -1) -> string {
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< n {
		if i == skip do continue
		fmt.sbprintf(&b, "> %s\r\n", pm_text(i))
		for j in 0 ..< answer do fmt.sbprintf(&b, "  a%d.%d\r\n", i, j)
	}
	return strings.to_string(b)
}

// Round trip: a clear and the same bytes printed again leave every mark on a row with the same
// text (the windows see no live mark in between); a reprint missing one prompt drops that mark
// only; a clear split across writes counts; a clear with nothing printed again takes them all.
@(test)
prompt_marks_clear_reanchor :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(40, 10)
	defer pm_end(&p)
	N :: 6
	for i in 0 ..< N {
		pm_submit(&p, pm_text(i))
		pm_write(&p, fmt.tprintf("> %s\r\n", pm_text(i)))
		for j in 0 ..< 5 do pm_write(&p, fmt.tprintf("  a%d.%d\r\n", i, j))
		pm_step(t, &p, 10 * time.Millisecond)
	}
	before := make([]string, N, context.temp_allocator)
	for i in 0 ..< N do before[i] = strings.clone(pm_row_text(&p, i), context.temp_allocator)
	// Claude's redraw: clear, the same conversation again; till the re-anchor the marks stay shown,
	// put back on their rows (the clear took the scrollback they were in)
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
	testing.expect(t, p.tm.prompts.stale, "a clear: stale")
	pm_write(&p, pm_transcript(N, 5))
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expect(t, p.tm.prompts.stale && p.tm.prompts.restored == N, "stale, the marks put back")
	for r, i in prompt_rows(&p.tm.prompts, p.tm.gt) do testing.expectf(t, r.from_bottom >= 0 && pm_row_text(&p, i) == before[i], "stale: mark %d shown on its line (%q)", i, pm_row_text(&p, i))
	pm_quiet(t, &p)
	testing.expectf(t, !p.tm.prompts.stale && p.tm.prompts.reanchors == 1 && len(p.tm.prompts.list) == N, "re-anchored once: %s", pm_texts(&p))
	for i in 0 ..< len(p.tm.prompts.list) do testing.expectf(t, pm_row_text(&p, i) == before[i], "mark %d: %q, was %q", i, pm_row_text(&p, i), before[i])
	// a reprint without prompt 3: only its mark goes
	pm_write(&p, "\x1b[H\x1b[2J")
	pm_write(&p, "\x1b[3J")
	pm_write(&p, pm_transcript(N, 5, skip = 3))
	pm_quiet(t, &p)
	testing.expectf(t, pm_texts(&p) == "prompt 0 of the conversation|prompt 1 of the conversation|prompt 2 of the conversation|prompt 0 of the conversation|prompt 1 of the conversation" && p.tm.prompts.dropped == 1, "only the one not printed again dropped: %s", pm_texts(&p))
	// split across writes
	pm_write(&p, "\x1b[")
	pm_write(&p, "3J")
	testing.expect(t, p.tm.prompts.stale, "a clear split across writes")
	pm_write(&p, pm_transcript(N, 5, skip = 3))
	pm_quiet(t, &p)
	testing.expectf(t, len(p.tm.prompts.list) == N - 1, "found again: %s", pm_texts(&p))
	// output that never stops: the re-anchor runs PROMPT_STALE_MAX after the clear all the same
	pm_write(&p, "\x1b[2J")
	pm_write(&p, pm_transcript(N, 5, skip = 3))
	p.tm.prompts.stale_at = time.tick_add(p.now, -PROMPT_STALE_MAX) // (the clear, that long ago)
	pm_write(&p, "  still printing\r\n")
	pm_step(t, &p, time.Millisecond)
	testing.expectf(t, !p.tm.prompts.stale && len(p.tm.prompts.list) == N - 1, "re-anchored at the cap: %s", pm_texts(&p))
	// /clear: nothing comes back
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J> \r\n")
	pm_quiet(t, &p)
	testing.expectf(t, len(p.tm.prompts.list) == 0, "a clear with no redraw: none left (%s)", pm_texts(&p))
}

// 50 clear-and-reprint cycles over 20k rows: one re-anchor per quiet period (none before it,
// whatever the pumps), each reading the rows once and at most PROMPT_REANCHOR_ROWS; marks found
// again every time, one dropped when its prompt was not printed again (sometimes).
@(test)
prompt_marks_reanchor_bounded :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ROWS :: 10
	p := pm_begin(40, ROWS)
	defer pm_end(&p)
	N :: 20
	ANSWER :: 1000
	for i in 0 ..< N { // as it happened: each prompt's hook, its echo, its answer
		pm_submit(&p, pm_text(i))
		pm_write(&p, fmt.tprintf("> %s\r\n", pm_text(i)))
		pm_step(t, &p, 10 * time.Millisecond)
		for j in 0 ..< ANSWER do pm_write(&p, fmt.tprintf("  a%d.%d\r\n", i, j))
	}
	total0 := gt_total_rows(p.tm.gt)
	testing.expectf(t, total0 > 20000 && len(p.tm.prompts.list) == N, "%d rows, %d marks", total0, len(p.tm.prompts.list))
	drops_seen := 0
	for cycle in 0 ..< 50 {
		skip := cycle == 25 ? N - 1 : -1 // once: the newest prompt is not printed again
		pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
		pm_write(&p, pm_transcript(N, ANSWER, skip = skip))
		r0, f0, n0 := p.tm.prompts.reanchors, p.tm.prompts.formatted_rows, p.tm.prompts.normalized
		pm_step(t, &p, PROMPT_PUMP_EVERY) // before the quiet: nothing
		testing.expectf(t, p.tm.prompts.reanchors == r0 && p.tm.prompts.formatted_rows == f0, "cycle %d: nothing read before the quiet", cycle)
		pm_quiet(t, &p)
		pm_step(t, &p, PROMPT_PUMP_EVERY) // and nothing after
		read := p.tm.prompts.formatted_rows - f0
		testing.expectf(t, p.tm.prompts.reanchors == r0 + 1, "cycle %d: one re-anchor (%d)", cycle, p.tm.prompts.reanchors - r0)
		testing.expectf(t, read <= PROMPT_REANCHOR_ROWS && read <= gt_total_rows(p.tm.gt), "cycle %d: %d rows read", cycle, read)
		testing.expectf(t, p.tm.prompts.normalized - n0 == read, "cycle %d: each row normalized once (%d for %d)", cycle, p.tm.prompts.normalized - n0, read)
		if skip >= 0 do drops_seen = p.tm.prompts.dropped
	}
	testing.expectf(t, drops_seen == 1 && len(p.tm.prompts.list) == N - 1, "the one not printed again dropped (%d), the rest found (%d)", drops_seen, len(p.tm.prompts.list))
	// none printed again: every mark looks through all the rows, each still normalized once
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
	for j in 0 ..< N * ANSWER do pm_write(&p, fmt.tprintf("  other %d\r\n", j))
	f0, n0 := p.tm.prompts.formatted_rows, p.tm.prompts.normalized
	pm_quiet(t, &p)
	read := p.tm.prompts.formatted_rows - f0
	testing.expectf(t, len(p.tm.prompts.list) == 0 && read > 10000 && p.tm.prompts.normalized - n0 == read, "%d marks dropped: %d normalized for %d rows", N - 1, p.tm.prompts.normalized - n0, read)
}

// An Ink UI past the screen's height clears and redraws everything on every frame while it
// streams (ESC[2J ESC[3J ESC[H, the conversation, its live part): the marks stay shown, each on
// its prompt's line, at every pump; forced re-anchors at most every PROMPT_REANCHOR_GAP, after
// the first at PROMPT_STALE_MAX; quiet at the end, one more and nothing dropped.
@(test)
prompt_marks_redraw_every_frame :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(40, 10)
	defer pm_end(&p)
	N :: 8
	for i in 0 ..< N {
		pm_submit(&p, pm_text(i))
		pm_write(&p, fmt.tprintf("> %s\r\n", pm_text(i)))
		pm_step(t, &p, 10 * time.Millisecond)
		for j in 0 ..< 5 do pm_write(&p, fmt.tprintf("  a%d.%d\r\n", i, j))
	}
	r0, f0 := p.tm.prompts.reanchors, p.tm.prompts.formatted_rows
	FRAMES :: 250 // 20 s at 80 ms
	live := strings.builder_make(context.temp_allocator)
	for f in 0 ..< FRAMES {
		if f % 5 == 0 do fmt.sbprintf(&live, "  streaming %d\r\n", f)
		pm_write(&p, "\x1b[2J\x1b[3J\x1b[H")
		pm_write(&p, pm_transcript(N, 5))
		pm_write(&p, strings.to_string(live))
		pm_step(t, &p, 80 * time.Millisecond)
		rows := prompt_rows(&p.tm.prompts, p.tm.gt)
		ok := len(rows) == N
		for r, i in rows do if r.from_bottom < 0 || pm_row_text(&p, i) != fmt.tprintf("> %s", pm_text(i)) do ok = false
		if !ok {
			testing.expectf(t, false, "frame %d: the marks not all shown on their lines: %s", f, pm_texts(&p))
			break
		}
	}
	forced := p.tm.prompts.reanchors - r0
	most := 1 + int((FRAMES * 80 * time.Millisecond - PROMPT_STALE_MAX) / PROMPT_REANCHOR_GAP)
	testing.expectf(t, forced >= 1 && forced <= most, "forced re-anchors while streaming: %d (1..%d)", forced, most)
	testing.expectf(t, p.tm.prompts.formatted_rows - f0 <= forced * gt_total_rows(p.tm.gt), "rows read: %d", p.tm.prompts.formatted_rows - f0)
	pm_quiet(t, &p)
	testing.expectf(t, !p.tm.prompts.stale && len(p.tm.prompts.list) == N && p.tm.prompts.dropped == 0, "quiet: all found (%s)", pm_texts(&p))
}

// A clear split across writes counts; a finished ESC c is not carried into the next write (it
// would count twice), and the carry follows the output while there are no marks too (an old tail
// would make a clear up when a mark comes).
@(test)
prompt_marks_clear_carry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for split in ([]string{"\x1b|[2J", "\x1b[|3J", "\x1b[3|J", "\x1b|c"}) {
		p := pm_begin()
		pm_submit(&p, "a prompt here")
		pm_write(&p, "> a prompt here\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		parts := strings.split(split, "|", context.temp_allocator)
		pm_write(&p, parts[0])
		testing.expectf(t, !p.tm.prompts.stale, "%q: not yet", split)
		pm_write(&p, parts[1])
		testing.expectf(t, p.tm.prompts.stale, "%q: a clear split across writes", split)
		pm_end(&p)
	}
	{ // ESC c at a write's end, the marks gone with it, a new one, then plain output: no clear
		p := pm_begin()
		pm_submit(&p, "a prompt here")
		pm_write(&p, "> a prompt here\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		pm_write(&p, "\x1bc")
		pm_quiet(t, &p)
		testing.expect(t, len(p.tm.prompts.list) == 0, "reset, nothing printed again: none")
		pm_submit(&p, "another prompt")
		pm_write(&p, "> another prompt\r\n")
		testing.expect(t, !p.tm.prompts.stale, "a finished ESC c is not carried")
		pm_end(&p)
	}
	{ // an unfinished ESC [ at the end of the last write with marks; output while there are none
		p := pm_begin()
		pm_submit(&p, "a prompt here")
		pm_write(&p, "> a prompt here\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		pm_write(&p, "\x1b[2J\x1b[")
		pm_quiet(t, &p)
		testing.expect(t, len(p.tm.prompts.list) == 0, "cleared, nothing printed again: none")
		pm_write(&p, "Hello\r\n")
		pm_submit(&p, "another prompt")
		pm_write(&p, "3J is a fine name\r\n")
		testing.expect(t, !p.tm.prompts.stale, "the carry followed the output with no marks")
		pm_end(&p)
	}
}

// Pending marks are each looked for between the mark before and the next placed one (a queued
// prompt shown after a later one's echo is not taken out of order), and one pump handles them all
// (one dropped does not stop the next being found).
@(test)
prompt_marks_pending_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	{
		p := pm_begin()
		defer pm_end(&p)
		pm_write(&p, "start\r\n")
		pm_submit(&p, "queued follow up")
		pm_write(&p, "working\r\n")
		pm_submit(&p, "steering message")
		pm_write(&p, "> steering message\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		testing.expect(t, p.tm.prompts.list[0].pending && !p.tm.prompts.list[1].pending, "the later one found, the queued one not yet")
		pm_write(&p, "> queued follow up\r\n") // shown after the steering one
		pm_step(t, &p, 10 * time.Millisecond)
		pm_step(t, &p, PROMPT_SETTLE)
		testing.expectf(t, len(p.tm.prompts.list) == 2 && pm_row_text(&p, 0) == "working" && pm_row_text(&p, 1) == "> steering message", "in order: %q, %q", pm_row_text(&p, 0), pm_row_text(&p, 1))
	}
	{
		p := pm_begin()
		defer pm_end(&p)
		pm_submit(&p, "first prompt here")
		pm_submit(&p, "never echoed one") // on the same row: no place once the first is found there
		pm_write(&p, "> first prompt here\r\n")
		pm_step(t, &p, 10 * time.Millisecond)
		pm_submit(&p, "found in that pump")
		pm_write(&p, "noise\r\n> found in that pump\r\n")
		pm_step(t, &p, PROMPT_SETTLE) // the second's settle and the third's echo in one pump
		testing.expectf(t, pm_texts(&p) == "first prompt here|found in that pump" && !p.tm.prompts.list[1].pending && pm_row_text(&p, 1) == "> found in that pump", "%s: %q", pm_texts(&p), pm_row_text(&p, 1))
	}
}

// Scrollback trims take the oldest marks' rows: they stay, gone (hollow), before the live ones.
@(test)
prompt_marks_trim :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(40, 8)
	defer pm_end(&p)
	small := uint(64 * 1024)
	gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &small)
	for text in ([]string{"the oldest prompt", "a middle prompt"}) {
		pm_submit(&p, text)
		pm_echo(&p, text)
		pm_step(t, &p, 10 * time.Millisecond)
	}
	for i in 0 ..< 4000 do pm_write(&p, fmt.tprintf("filler line %d\r\n", i))
	pm_submit(&p, "the newest prompt")
	pm_echo(&p, "the newest prompt")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expectf(t, pm_texts(&p) == "the oldest prompt(gone)|a middle prompt(gone)|the newest prompt", "trimmed: %s", pm_texts(&p))
	testing.expectf(t, pm_row_text(&p, 2) == "> the newest prompt", "the live one on its row: %q", pm_row_text(&p, 2))
}

// A new terminal (the process restarted, an adopted snapshot) has none of the old marks.
@(test)
prompt_marks_new_grid :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin()
	defer pm_end(&p)
	pm_submit(&p, "hello there")
	pm_echo(&p, "hello there")
	pm_step(t, &p)
	testing.expect(t, len(p.tm.prompts.list) == 1, "one")
	gh.terminal_free(p.tm.gt)
	term_new_gt(p.tm)
	testing.expect(t, len(p.tm.prompts.list) == 0 && p.tm.prompts.dirty, "gone with its grid")
}

// Every sequence of four steps over {hook, echo, noise, wait, clear, reprint, trim} with up to
// three prompts: the marks equal a reference twin's (text, gone, pending, and the line each sits
// on) and prompt_marks_check holds after each step. The twin keeps the screen as the lines
// printed since the last clear or trim, a mark as the index of its line:
//   - hook: a pending mark on the next line (the cursor's);
//   - echo: prints the oldest live un-echoed mark's "> text"; a pending one moves there when that
//     line is below the mark before and above the next placed one;
//   - noise: three lines; wait: PROMPT_SETTLE, every pending mark placed where it is, or dropped
//     when that is not below the mark before and above the next placed one;
//   - clear: the screen and scrollback cleared (quiet re-anchor: every live mark dropped, and the
//     gone ones with them when none is left); reprint: cleared and the lines printed again, each
//     live mark on the first "> text" after the mark before, else dropped;
//   - trim: every mark so far gone (its row out of the scrollback).
// Sometimes: marks found on their echo, left on the hook's line, dropped at the settle and at a
// re-anchor, made gone.
@(test)
prompt_marks_exhaustive :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	Op :: enum {Hook, Echo, Noise, Wait, Clear, Reprint, Trim}
	Twin :: struct {
		text:    string,
		echoed:  bool,
		gone:    bool,
		pending: bool,
		row:     int, // index into lines
	}
	DEPTH :: 4
	texts := [3]string{"first prompt here", "second one there", "third and last"}
	n_ops := len(Op)
	total := 1
	for _ in 0 ..< DEPTH do total *= n_ops
	hits: [Op]int
	anchored, fallbacks, settle_drops, reanchor_drops, gone := 0, 0, 0, 0, 0
	for code in 0 ..< total {
		p := pm_begin(40, 6)
		twin := make([dynamic]Twin, context.temp_allocator)
		lines := make([dynamic]string, context.temp_allocator)
		hooks := 0
		c := code
		seq := make([dynamic]Op, context.temp_allocator)
		print :: proc(p: ^Pm, lines: ^[dynamic]string, line: string) {
			pm_write(p, fmt.tprintf("%s\r\n", line))
			append(lines, line)
		}
		prev_row :: proc(twin: []Twin, i: int) -> int {
			for j := i - 1; j >= 0; j -= 1 do if !twin[j].gone do return twin[j].row
			return -1
		}
		next_row :: proc(twin: []Twin, i: int) -> int {
			for j in i + 1 ..< len(twin) do if !twin[j].gone && !twin[j].pending do return twin[j].row
			return max(int)
		}
		failed := false
		for _ in 0 ..< DEPTH {
			op := Op(c % n_ops)
			c /= n_ops
			append(&seq, op)
			d := 10 * time.Millisecond
			switch op {
			case .Hook:
				if hooks == 3 do continue
				text := texts[hooks]
				hooks += 1
				pm_submit(&p, text)
				append(&twin, Twin{text = text, pending = true, row = len(lines)})
			case .Echo:
				for &m, i in twin do if !m.gone && !m.echoed {
					m.echoed = true
					y := len(lines)
					print(&p, &lines, fmt.tprintf("> %s", m.text))
					if m.pending && y > prev_row(twin[:], i) && y < next_row(twin[:], i) do m.row, m.pending = y, false
					break
				}
			case .Noise:
				for i in 0 ..< 3 do print(&p, &lines, fmt.tprintf("noise %d", i))
			case .Wait:
				d = PROMPT_SETTLE
				for i := 0; i < len(twin); {
					m := &twin[i]
					if m.pending {
						m.pending = false
						if m.row <= prev_row(twin[:], i) || m.row >= next_row(twin[:], i) {
							ordered_remove(&twin, i)
							settle_drops += 1
							continue
						}
					}
					i += 1
				}
			case .Clear, .Reprint:
				pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
				if op == .Reprint {
					for l in lines do pm_write(&p, fmt.tprintf("%s\r\n", l))
				} else do clear(&lines)
				start := 0
				live := false
				for i := 0; i < len(twin); {
					m := &twin[i]
					if m.gone {
						i += 1
						continue
					}
					found := -1
					for k in start ..< len(lines) do if lines[k] == fmt.tprintf("> %s", m.text) {
						found = k
						break
					}
					if found < 0 {
						ordered_remove(&twin, i)
						reanchor_drops += 1
						continue
					}
					m.row, m.pending, start, live = found, false, found + 1, true
					i += 1
				}
				if !live do clear(&twin)
				d = PROMPT_STALE_MAX + time.Millisecond
			case .Trim:
				for i in 0 ..< 8 do print(&p, &lines, fmt.tprintf("push %d", i)) // every row so far into the history
				zero, keep := uint(0), uint(TERM_SCROLLBACK_MAX)
				gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &zero)
				gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &keep)
				for &m in twin do m.gone, m.pending = true, false
			}
			hits[op] += 1
			pm_step(t, &p, d)
			want := make([dynamic]string, context.temp_allocator)
			for m in twin do append(&want, m.gone ? fmt.tprintf("%s(gone)", m.text) : m.text)
			w := strings.join(want[:], "|", context.temp_allocator)
			if w != pm_texts(&p) {
				testing.expectf(t, false, "%v: marks %q, the twin %q", seq[:], pm_texts(&p), w)
				failed = true
				break
			}
			for m, i in twin do if !m.gone {
				line := m.row < len(lines) ? lines[m.row] : ""
				got := pm_row_text(&p, i)
				if p.tm.prompts.list[i].pending != m.pending || got != line {
					testing.expectf(t, false, "%v: mark %d (%s) pending %v on %q, the twin: pending %v on %q", seq[:], i, m.text, p.tm.prompts.list[i].pending, got, m.pending, line)
					failed = true
				}
			}
			if failed do break
		}
		anchored += p.tm.prompts.anchored
		fallbacks += p.tm.prompts.fallbacks
		for m in p.tm.prompts.list do if m.ref == nil do gone += 1
		pm_end(&p)
		if failed do break
	}
	for op in Op do testing.expectf(t, hits[op] > 0, "%v never ran", op)
	testing.expectf(t, anchored > 0 && fallbacks > 0 && settle_drops > 0 && reanchor_drops > 0 && gone > 0, "anchored %d, left on the hook's line %d, dropped at the settle %d and at a re-anchor %d, gone %d", anchored, fallbacks, settle_drops, reanchor_drops, gone)
}

// ⇧⌘↑/↓'s choice against its definition, over every ascending list of up to four tops in 0..5
// and every viewport top in 0..6: up goes to the last top above, down to the first below.
@(test)
prompt_step_matches_definition :: proc(t: ^testing.T) {
	tops: [4]u64
	checked := 0
	var :: proc(tops: []u64, n: int, k: int, out: ^[dynamic][]u64) {
		if k == n {
			append(out, slice_clone(tops[:n]))
			return
		}
		lo := k > 0 ? tops[k - 1] : 0
		for x in lo ..= 5 {
			tops[k] = x
			var(tops, n, k + 1, out)
		}
	}
	lists := make([dynamic][]u64, context.temp_allocator)
	for n in 0 ..= 4 do var(tops[:], n, 0, &lists)
	for list in lists do for top in u64(0) ..= 6 do for delta in ([]int{-1, 1}) {
		want := -1
		if delta < 0 {
			for x, i in list do if x < top do want = i
		} else {
			for x, i in list do if x > top {
				want = i
				break
			}
		}
		got, ok := prompt_step(list, top, delta)
		testing.expectf(t, (want < 0 && !ok) || (ok && got == want), "%v top %d delta %d: got %d, want %d", list, top, delta, got, want)
		checked += 1
	}
	testing.expect(t, checked > 1000, "swept")
	// a jump's top keeps the prompt PROMPT_TOP_MARGIN rows down, inside the scrollback
	for y in u64(0) ..< 40 do for total in u64(10) ..< 40 do if y < total {
		top := prompt_top_for(y, total, 10)
		testing.expectf(t, top + 10 <= max(total, 10) && top <= y && (y - top == PROMPT_TOP_MARGIN || top == 0 || top == total - 10), "y %d total %d: top %d", y, total, top)
	}
}

@(private = "file")
slice_clone :: proc(s: []u64) -> []u64 {
	out := make([]u64, len(s), context.temp_allocator)
	copy(out, s)
	return out
}


// ---- the history (backfill) ----

// A user message as pi draws it (UserMessageComponent: Markdown with one column and one line of
// padding, on its own background; inline marks drawn without their * _ ` ~), then its answer.
// Zoned as pi before 1.5 did: OSC 133 A on its first line, B and C after its last (zone = false:
// pi 1.5 and later, whose regular mode writes no zones, prompt_marks_real_pi; a snapshot that lost
// them).
@(private = "file")
pm_pi_block :: proc(p: ^Pm, drawn: string, answer := 2, zone := true) {
	BG :: "\x1b[48;5;236m"
	pm_write(p, fmt.tprintf("%s%s\x1b[K\x1b[0m\r\n", zone ? "\x1b]133;A\x07" : "", BG))
	pm_write(p, fmt.tprintf("%s %s\x1b[K\x1b[0m\r\n", BG, drawn))
	pm_write(p, fmt.tprintf("%s%s\x1b[K\x1b[0m\r\n", zone ? "\x1b]133;B\x07\x1b]133;C\x07" : "", BG))
	for i in 0 ..< answer do pm_write(p, fmt.tprintf("answer %d to it\r\n", i))
}

@(private = "file")
pm_hist :: proc(texts: ..string) -> []Prompt_History {
	out := make([]Prompt_History, len(texts), context.temp_allocator)
	for s, i in texts do out[i] = {text = s, at = time.from_nanoseconds(i64(i + 1) * 1_000_000_000), counted = true}
	return out
}

// pi's own bytes (pi 1.10's TUI with no agent: tests/pi-tui/capture.mjs). In its regular mode
// (`--tui-mode regular`, pi_inline) a user message is drawn with no OSC 133 zone (pi 1.5 and
// later): a resumed session's two prompts from its history land on their message rows, not on the
// answer that quotes the first; a prompt sent from the editor lands on its message, whether the
// report comes before pi draws it or after (then the cursor is in the editor, below it), and stays
// there through the answer. Full screen, pi's default since 1.0 (the alternate screen, no
// scrollback): its prompt makes no mark, and the window shows no rail there.
@(test)
prompt_marks_real_pi :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	HIST :: [2]string{"explain the quick sort pivot choice", "now compare **merge sort** with it"}
	for hook_first in ([]bool{true, false}) {
		p := pm_begin(cols = 80, rows = 24, kind = Pi_Tab{})
		defer pm_end(&p)
		pm := &p.tm.prompts
		pm_write(&p, #load("../../tests/pi-tui/regular-resume.bin", string))
		hist := HIST
		got, needed := prompt_backfill(pm, p.tm.gt, pm_hist(..hist[:]))
		pm_step(t, &p)
		testing.expectf(t, got == 2 && needed == 2 && !pm.zoned, "both found, no zones: %d of %d (%s)", got, needed, pm_texts(&p))
		testing.expectf(t, len(pm.list) == 2 && strings.trim_space(pm_row_text(&p, 0)) == hist[0] && strings.trim_space(pm_row_text(&p, 1)) == "now compare merge sort with it", "on their messages: %q %q", pm_row_text(&p, 0), pm_row_text(&p, 1))
		if hook_first do pm_submit(&p, "write a haiku about rails")
		pm_write(&p, #load("../../tests/pi-tui/regular-submitted.bin", string))
		cy, rows: u16
		gh.terminal_get(p.tm.gt, .Cursor_Y, &cy)
		gh.terminal_get(p.tm.gt, .Rows, &rows)
		cursor := gt_total_rows(p.tm.gt) - int(rows) + int(cy)
		if !hook_first do pm_submit(&p, "write a haiku about rails")
		pm_step(t, &p, 10 * time.Millisecond) // the pump, as the output came
		pm_write(&p, #load("../../tests/pi-tui/regular-answered.bin", string))
		pm_step(t, &p, 10 * time.Millisecond)
		testing.expectf(t, len(pm.list) == 3 && pm.anchored == 1 && strings.trim_space(pm_row_text(&p, 2)) == "write a haiku about rails", "hook first %v: the live one on its message: %s, %q", hook_first, pm_texts(&p), pm_row_text(&p, 2))
		if !hook_first {
			y, _ := prompt_mark_row(&pm.list[2])
			testing.expectf(t, y < cursor, "drawn above the editor's row (%d, cursor %d)", y, cursor)
		}
	}
	{
		p := pm_begin(cols = 80, rows = 24, kind = Pi_Tab{})
		defer pm_end(&p)
		pm_write(&p, #load("../../tests/pi-tui/fullscreen-resume.bin", string))
		pm_write(&p, #load("../../tests/pi-tui/fullscreen-submitted.bin", string))
		pm_submit(&p, "write a haiku about rails")
		pm_write(&p, #load("../../tests/pi-tui/fullscreen-answered.bin", string))
		pm_step(t, &p, 10 * time.Millisecond)
		screen: gh.Terminal_Screen
		gh.terminal_get(p.tm.gt, .Active_Screen, &screen)
		testing.expectf(t, screen == .Alternate && len(p.tm.prompts.list) == 0 && p.tm.prompts.refused == 1, "full screen: no mark (%s, %v)", pm_texts(&p), screen)
	}
}

// The history's prompts go on the rows the program drew them on, newest first, each above the
// next newer one: a prompt not on the screen (trimmed, before a compaction) gets no mark, even
// when a later answer quotes it; Markdown's marks do not hide a prompt; a second pass changes
// nothing (one mark per prompt); a live mark (placed or pending) is never doubled; the newest
// PROMPT_MARKS_MAX at most.
@(test)
prompt_marks_backfill :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(cols = 80, rows = 40, kind = Pi_Tab{})
	defer pm_end(&p)
	pm := &p.tm.prompts
	pm_pi_block(&p, "Fix the redirect bug when the cart is empty")
	pm_pi_block(&p, "Rename foo_bar in the cart module") // typed: Rename `foo_bar` in the **cart** module
	pm_write(&p, "Old prompt that scrolled away, quoted by an answer\r\n")
	pm_pi_block(&p, "Add a test for the empty cart")
	hist := pm_hist("Old prompt that scrolled away", "Fix the redirect bug when the cart is empty", "/model", "Rename `foo_bar` in the **cart** module", "Add a test for the empty cart")
	got, needed := prompt_backfill(pm, p.tm.gt, hist)
	pm_step(t, &p)
	testing.expectf(t, pm_texts(&p) == "Fix the redirect bug when the cart is empty|Rename `foo_bar` in the **cart** module|Add a test for the empty cart", "the drawn ones, in order: %s", pm_texts(&p))
	testing.expectf(t, got == 3 && needed == 4 && pm.backfilled == 3, "three of four found: %d %d %d", got, needed, pm.backfilled)
	idx := [3]int{1, 3, 4}
	for m, i in pm.list do testing.expectf(t, strings.has_prefix(pm_row_text(&p, i), " ") && !m.pending && m.at == hist[idx[i]].at, "mark %d on its block, its history time: %q", i, pm_row_text(&p, i))
	rows := pm.formatted_rows
	again, _ := prompt_backfill(pm, p.tm.gt, hist)
	testing.expectf(t, again == 3 && len(pm.list) == 3 && pm.backfilled == 3 && pm.formatted_rows > rows, "a second pass: the same three, nothing new (%s)", pm_texts(&p))
	// a live prompt, then the history with it: one mark
	pm_submit(&p, "Then update its imports")
	pm_pi_block(&p, "Then update its imports")
	pm_step(t, &p, 10 * time.Millisecond)
	hist2 := pm_hist("Fix the redirect bug when the cart is empty", "Rename `foo_bar` in the **cart** module", "Add a test for the empty cart", "Then update its imports")
	prompt_backfill(pm, p.tm.gt, hist2)
	pm_step(t, &p)
	testing.expectf(t, len(pm.list) == 4 && pm.anchored == 1, "the live one not doubled: %s", pm_texts(&p))
	// a pending live mark (its echo not drawn yet) is the history's newest: not doubled either
	pm_submit(&p, "And the changelog too")
	testing.expect(t, pm.list[len(pm.list) - 1].pending, "pending")
	n, _ := prompt_backfill(pm, p.tm.gt, pm_hist("Add a test for the empty cart", "Then update its imports", "And the changelog too"))
	testing.expectf(t, n == 3 && len(pm.list) == 5, "the pending one is the live mark's: %s", pm_texts(&p))
	pm_pi_block(&p, "And the changelog too")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expectf(t, len(pm.list) == 5 && !pm.list[4].pending, "and it lands on its block: %s", pm_texts(&p))
}

// Against a reference: random screens of up to seven prompts (distinct ones, repeated ones: "yes",
// "continue"; one too short to look for: "ok"), each drawn or not, as pi draws a user message
// (zoned), as Claude Code does ("> ") or plainly (no mark of a user message), the newest few sent
// live (their marks where the live path placed them), with lines between that start like a prompt: an
// answer quoting it below its echo, a line suggesting it above, a bullet naming a newer prompt, a
// quote of an older one not drawn. A history of all of them: the marks are exactly the drawn ones
// with a key, in order, each on its echo, once (a live one is not placed again); needed counts
// the ones with a key, matched the drawn ones of them; prompt_marks_check holds. Plain screens
// carry only what plain text tells apart: quotes below (the earliest row is the echo); some
// hold a "> " line of tool output, which is no echo there (only Claude Code's are: echo).
@(test)
prompt_marks_backfill_matches_reference :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	WORDS := [?]string{"Fix the login page", "Add the cart tests", "Rename the cache module", "Update the changelog now", "Check the deploy logs"}
	Style :: enum {
		Pi,
		Claude,
		Plain,
	}
	seed: u64 = 0x9e3779b97f4a7c15
	next :: proc(s: ^u64) -> u64 {
		s^ ~= s^ << 13
		s^ ~= s^ >> 7
		s^ ~= s^ << 17
		return s^
	}
	seen: struct {
		live, early_live, above, below, newer, older, repeated, short, plain, tool: int,
	}
	for c in 0 ..< 600 {
		style := Style(c % 3)
		p := pm_begin(cols = 80, rows = 60, kind = Pi_Tab{})
		n := 1 + int(next(&seed) % 7)
		texts := make([dynamic]string, context.temp_allocator)
		w := 0
		for _ in 0 ..< n {
			switch next(&seed) % 6 {
			case 0: append(&texts, "yes")
			case 1: append(&texts, "continue")
			case 2: append(&texts, "ok")
			case:
				if w < len(WORDS) {append(&texts, WORDS[w]); w += 1} else do append(&texts, "yes")
			}
		}
		long_word :: proc(s: string) -> bool {return len(s) > 8}
		live_from := max(0, n - int(next(&seed) % 3))
		want := make([dynamic]string, context.temp_allocator) // the marks: drawn, with a key, in order
		echo := make([dynamic]int, context.temp_allocator) // each one's echo row
		undrawn := make([dynamic]string, context.temp_allocator)
		switch style { // a message from before the history: the program marks its user messages
		case .Pi: pm_pi_block(&p, "Something from before the history", 1)
		case .Claude: pm_write(&p, "> Something from before the history\r\n")
		case .Plain: // pi with no zones (1.5 and later): a "> " line in a tool's output is no echo
			if c % 2 == 0 {
				pm_write(&p, "> diff --git a/cart.ts b/cart.ts\r\n")
				seen.tool += 1
			}
		}
		// a live mark takes the first line after the mark before that starts like it (the live path):
		// lines that start like a live prompt are written before what the screen still shows (the
		// scrollback: a quote of it there is what the backfill must not mark again)
		live_text :: proc(texts: []string, from: int, s: string) -> bool {
			for x in texts[from:] do if x == s do return true
			return false
		}
		late := false
		quote :: proc(p: ^Pm, late: bool, texts: []string, from: int, s: string, format: string, early: ^int) -> bool {
			if live_text(texts, from, s) {
				if late do return false
				early^ += 1
			}
			pm_write(p, fmt.tprintf(format, s))
			return true
		}
		for text, i in texts {
			live := i >= live_from && text != "ok"
			if i == live_from {
				for _ in 0 ..< 60 do pm_write(&p, "~\r\n") // the screen's rows: what came before is scrollback
				late = true
			}
			if !live && next(&seed) % 3 == 0 {
				append(&undrawn, text) // trimmed away, or before a compaction
				continue
			}
			if style != .Plain && next(&seed) % 4 == 0 { // suggested above its echo
				if quote(&p, late, texts[:], live_from, text, next(&seed) % 2 == 0 ? "- %s\r\n" : "%s\r\n", &seen.early_live) do seen.above += 1
			}
			if live do pm_submit(&p, text)
			switch style {
			case .Pi: pm_pi_block(&p, text, 0)
			case .Plain: pm_pi_block(&p, text, 0, zone = false)
			case .Claude: pm_write(&p, fmt.tprintf("> %s\r\n", text))
			}
			cy, rows: u16
			gh.terminal_get(p.tm.gt, .Cursor_Y, &cy)
			gh.terminal_get(p.tm.gt, .Rows, &rows)
			if text != "ok" { // its echo's row: the block's second, or the "> " line
				append(&want, text)
				append(&echo, gt_total_rows(p.tm.gt) - int(rows) + int(cy) - (style == .Claude ? 1 : 2))
			} else do seen.short += 1
			if live {
				pm_step(t, &p, 10 * time.Millisecond)
				seen.live += 1
			}
			for _ in 0 ..< int(next(&seed) % 3) do pm_write(&p, "answer line\r\n")
			switch next(&seed) % 4 {
			case 0: // its answer quotes it, below its echo
				if (style != .Plain || long_word(text)) && quote(&p, late, texts[:], live_from, text, "%s: done\r\n", &seen.early_live) do seen.below += 1
			case 1: // an older prompt no longer on the screen
				if len(undrawn) > 0 {
					o := undrawn[int(next(&seed) % u64(len(undrawn)))]
					if (style != .Plain || (long_word(o) && text != "ok")) && quote(&p, late, texts[:], live_from, o, "%s, as asked before\r\n", &seen.early_live) do seen.older += 1
				}
			case 2: // a bullet naming a newer prompt
				if style != .Plain && i + 1 < n && quote(&p, late, texts[:], live_from, texts[i + 1 + int(next(&seed) % u64(n - i - 1))], "- %s\r\n", &seen.early_live) do seen.newer += 1
			}
		}
		for text in texts do if !long_word(text) && text != "ok" do seen.repeated += 1
		if style == .Plain do seen.plain += 1
		pm_step(t, &p)
		live_before := len(p.tm.prompts.list)
		matched, needed := prompt_backfill(&p.tm.prompts, p.tm.gt, pm_hist(..texts[:]), echo = style == .Claude)
		if why := prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "case %d: %s", c, why)
		got := make([dynamic]string, context.temp_allocator)
		for m, i in p.tm.prompts.list {
			append(&got, m.text)
			y, ok := prompt_mark_row(&p.tm.prompts.list[i])
			testing.expectf(t, ok && i < len(echo) && y == echo[i], "case %d (%v): mark %d %q on %q (row %d, want %v)", c, style, i, m.text, pm_row_text(&p, i), y, echo[:])
		}
		testing.expectf(t, strings.join(got[:], "|") == strings.join(want[:], "|"), "case %d (%v): %v, want %v", c, style, got[:], want[:])
		keyed := 0
		for text in texts do if text != "ok" do keyed += 1
		testing.expectf(t, needed == keyed && matched == len(want) && p.tm.prompts.backfilled == len(want) - live_before, "case %d: matched %d of %d, %d placed, %d live", c, matched, needed, p.tm.prompts.backfilled, live_before)
		pm_end(&p)
	}
	testing.expectf(t, seen.live > 50 && seen.early_live > 30 && seen.above > 50 && seen.below > 50 && seen.newer > 50 && seen.older > 20 && seen.repeated > 100 && seen.short > 50 && seen.plain == 200 && seen.tool > 50, "sometimes each: %v", seen)
}

// When a backfill runs: due on a new grid and after a re-anchor that dropped marks; only after
// the program drew something and its output was quiet PROMPT_HISTORY_QUIET (or PROMPT_HISTORY_FORCE
// after, no more often than the quiet); a pass that missed prompts runs again only after new
// output, PROMPT_HISTORY_PASSES at most; never while a clear's re-anchor waits; given up after
// PROMPT_HISTORY_WAIT. Through pump_all's tick: a pi tab's session file is its history.
@(test)
prompt_marks_history_schedule :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(cols = 80, rows = 30, kind = Pi_Tab{})
	defer pm_end(&p)
	pm := &p.tm.prompts
	at :: proc(p: ^Pm, d: time.Duration) -> time.Tick {
		p.now = time.tick_add(p.now, d)
		pm_now = p.now
		return p.now
	}
	testing.expect(t, pm.history_due, "a new grid: due")
	testing.expect(t, !prompt_history_due(pm, p.tm.offset, at(&p, 100 * time.Millisecond)), "just due: not yet")
	pm_pi_block(&p, "Fix the login page")
	testing.expect(t, !prompt_history_due(pm, p.tm.offset, at(&p, 100 * time.Millisecond)), "output not quiet: not now")
	testing.expect(t, prompt_history_due(pm, p.tm.offset, at(&p, PROMPT_HISTORY_QUIET)), "quiet: now")
	prompt_history_pass(pm, p.tm.gt, p.tm.offset, p.now, pm_hist("Fix the login page", "Add the cart tests"))
	testing.expect(t, pm.history_due && len(pm.list) == 1, "one of two found: due again")
	testing.expect(t, !prompt_history_due(pm, p.tm.offset, at(&p, time.Second)), "but only after new output")
	pm_pi_block(&p, "Add the cart tests")
	testing.expect(t, prompt_history_due(pm, p.tm.offset, at(&p, PROMPT_HISTORY_QUIET)), "new output, quiet: now")
	prompt_history_pass(pm, p.tm.gt, p.tm.offset, p.now, pm_hist("Fix the login page", "Add the cart tests"))
	testing.expect(t, !pm.history_due && len(pm.list) == 2, "both found: done")
	// a re-anchor that dropped a mark: due again; while a clear waits: not now
	pm_write(&p, "\x1b[2J\x1b[3J\x1b[H")
	pm_pi_block(&p, "Add the cart tests")
	testing.expect(t, !prompt_history_due(pm, p.tm.offset, at(&p, PROMPT_HISTORY_QUIET)), "stale: the re-anchor first")
	pm_quiet(t, &p)
	testing.expectf(t, pm.history_due && len(pm.list) == 1, "the re-anchor dropped one: due (%s)", pm_texts(&p))
	// never quiet: forced, at most every PROMPT_HISTORY_QUIET; PROMPT_HISTORY_PASSES at most
	passes := 0
	for i in 0 ..< 200 {
		pm_write(&p, fmt.tprintf("tick %d\r\n", i))
		if prompt_history_due(pm, p.tm.offset, at(&p, 100 * time.Millisecond)) {
			prompt_history_pass(pm, p.tm.gt, p.tm.offset, p.now, pm_hist("Not on the screen at all"))
			passes += 1
		}
	}
	testing.expectf(t, passes == PROMPT_HISTORY_PASSES && !pm.history_due, "forced passes: %d", passes)
	// given up when the source never comes
	prompt_history_again(pm)
	pm_write(&p, "more\r\n")
	at(&p, PROMPT_HISTORY_WAIT)
	testing.expect(t, !prompt_history_due(pm, p.tm.offset, p.now) && !pm.history_due, "given up")
	// a new grid's first pass waits for its program to draw: none on an empty grid (a slow start),
	// one on a grid a core adopted that prints nothing, PROMPT_HISTORY_FORCE after
	{
		adopted: Prompt_Marks
		prompt_marks_reset(&adopted) // as term_adopt_gt
		testing.expect(t, !prompt_history_due(&adopted, 0, time.tick_add(pm_now, 2 * time.Second)), "nothing drawn: no pass yet")
		testing.expect(t, prompt_history_due(&adopted, 0, time.tick_add(pm_now, PROMPT_HISTORY_FORCE)), "nothing drawn by the cap: the pass")
	}
	// through pump_all's tick: the pi session's file (as the bridge reported it, in the session's
	// folder) is read once the slow program drew it
	dir := fmt.tprintf("%s/dh-pm-history-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	_ = os.make_directory_all(dir)
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/s.jsonl", dir)
	_ = os.write_entire_file(path, transmute([]u8)string(`{"type":"session","id":"x"}
{"type":"message","timestamp":"2026-12-17T10:00:00.000Z","message":{"role":"user","content":[{"type":"text","text":"Fix the login page"}]}}
{"type":"message","timestamp":"2026-12-17T10:01:00.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}
{"type":"message","timestamp":"2026-12-17T10:02:00.000Z","message":{"role":"user","content":"Tidy the README links"}}
`))
	gh.terminal_free(p.tm.gt)
	term_new_gt(p.tm)
	s := &state.open_sessions[0]
	s.agent = .Pi
	s.session_file = strings.clone(path)
	s.session_dir = strings.clone(dir)
	defer {delete(s.session_file); delete(s.session_dir)}
	at(&p, PROMPT_HISTORY_QUIET)
	prompt_history_tick()
	testing.expectf(t, pm.history_passes == 0, "a slow start, nothing drawn: no pass (%d)", pm.history_passes)
	at(&p, 1500 * time.Millisecond)
	pm_pi_block(&p, "Fix the login page")
	pm_pi_block(&p, "Tidy the README links")
	at(&p, PROMPT_HISTORY_QUIET)
	prompt_history_tick()
	pm.pumped = {}
	prompt_pump(PM_TAB, p.tm)
	testing.expectf(t, pm_texts(&p) == "Fix the login page|Tidy the README links" && !pm.history_due && pm.history_passes == 1, "from the session file, one pass: %s (%d)", pm_texts(&p), pm.history_passes)
	testing.expect(t, time.to_unix_seconds(pm.list[0].at) == time.to_unix_seconds(time.Time{_nsec = 1797501600 * 1_000_000_000}), "its time from the file")
}

// At most one backfill pass a tick over every terminal (prompt_history_tick, pump_all's): six
// terminals a core adopted (drawn, then printing nothing), all due at once, pass one a tick, each
// once. Each is done after that one pass: its history's every prompt that counts is drawn, though
// it holds prompts no screen shows (one before the compaction, one on an abandoned branch) and one
// too short to look for, and one sent with a leading newline is found. A pass that missed one reads
// the file again only when it changed (the cache's reads).
@(test)
prompt_marks_history_one_a_tick :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	app_context = context
	pm_now = time.tick_now()
	prompt_clock = pm_clock
	defer prompt_clock = time.tick_now
	dir := fmt.tprintf("%s/dh-pm-tick-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	_ = os.make_directory_all(dir)
	defer os.remove_all(dir)
	FILE :: `{"type":"session","version":3,"id":"s"}
{"type":"message","id":"a1","parentId":null,"timestamp":"2026-12-17T10:00:00.000Z","message":{"role":"user","content":"Old prompt before the compaction"}}
{"type":"message","id":"a2","parentId":"a1","timestamp":"2026-12-17T10:00:01.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}
{"type":"compaction","id":"a3","parentId":"a2","timestamp":"2026-12-17T10:01:00.000Z","summary":"Old work","firstKeptEntryId":"a3"}
{"type":"message","id":"a4","parentId":"a3","timestamp":"2026-12-17T10:02:00.000Z","message":{"role":"user","content":"Fix the login page"}}
{"type":"message","id":"a5","parentId":"a4","timestamp":"2026-12-17T10:03:00.000Z","message":{"role":"user","content":"An abandoned branch's prompt"}}
{"type":"message","id":"a6","parentId":"a4","timestamp":"2026-12-17T10:04:00.000Z","message":{"role":"user","content":"ok"}}
{"type":"message","id":"a7","parentId":"a6","timestamp":"2026-12-17T10:05:00.000Z","message":{"role":"user","content":[{"type":"text","text":"\nTidy the README links"}]}}
{"type":"message","id":"a8","parentId":"a7","timestamp":"2026-12-17T10:05:01.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Tidied."}]}}
`
	N :: 6
	tms: [N]^Term
	clear(&state.open_sessions)
	for i in 0 ..< N {
		id := PM_TAB + 100 + u64(i)
		path := fmt.tprintf("%s/s%d.jsonl", dir, i)
		_ = os.write_entire_file(path, transmute([]u8)string(FILE))
		tm := new(Term, runtime.heap_allocator())
		term_init(tm, 80, 30)
		terms[id] = tm
		tms[i] = tm
		s := Open_Session{id = new_id(), agent = .Pi, session_file = strings.clone(path), session_dir = strings.clone(dir)}
		append(&s.tabs, Tab{id = id, kind = Pi_Tab{}, status = .Running})
		append(&state.open_sessions, s)
		for text in ([]string{"Fix the login page", "ok", "Tidy the README links"}) {
			term_vt_write(tm, transmute([]u8)fmt.tprintf("\x1b]133;A\x07\r\n %s\r\n\x1b]133;B\x07\x1b]133;C\x07\r\nanswer\r\n", text))
		}
		prompt_marks_reset(&tm.prompts) // adopted: the grid is a snapshot, the program prints nothing
	}
	defer {
		for i in 0 ..< N {
			delete_key(&terms, PM_TAB + 100 + u64(i))
			term_free(tms[i])
			free(tms[i], runtime.heap_allocator())
		}
		for &s in state.open_sessions {delete(s.session_file); delete(s.session_dir)}
		clear(&state.open_sessions)
	}
	pm_now = time.tick_add(pm_now, PROMPT_HISTORY_FORCE)
	func_passes :: proc(tms: []^Term) -> (n, ran: int) {
		for tm in tms {
			n += tm.prompts.history_passes
			if tm.prompts.history_passes > 0 do ran += 1
		}
		return
	}
	for tick in 1 ..= N + 1 {
		prompt_history_tick()
		n, ran := func_passes(tms[:])
		testing.expectf(t, n == min(tick, N) && ran == min(tick, N), "tick %d: %d passes over %d terminals", tick, n, ran)
	}
	for tm, i in tms {
		p := &tm.prompts
		b := strings.builder_make(context.temp_allocator)
		for m, j in p.list {
			if j > 0 do strings.write_byte(&b, '|')
			strings.write_string(&b, m.text)
		}
		testing.expectf(t, strings.to_string(b) == "Fix the login page|Tidy the README links" && !p.history_due && p.history_passes == 1 && p.history_cache.reads == 1, "terminal %d: %s, due %v, %d passes, %d reads", i, strings.to_string(b), p.history_due, p.history_passes, p.history_cache.reads)
	}
	// a prompt that counts and is not drawn: passes after more output, the file read again only
	// when it changed
	p := &tms[0].prompts
	_ = os.write_entire_file(fmt.tprintf("%s/s0.jsonl", dir), transmute([]u8)strings.concatenate({FILE, `{"type":"message","id":"a9","parentId":"a8","timestamp":"2026-12-17T10:06:00.000Z","message":{"role":"user","content":"Not on the screen yet"}}` + "\n"}, context.temp_allocator))
	prompt_history_again(p)
	reads := p.history_cache.reads
	for i in 0 ..< 2 {
		term_vt_write(tms[0], transmute([]u8)fmt.tprintf("more output %d\r\n", i))
		pm_now = time.tick_add(pm_now, PROMPT_HISTORY_QUIET)
		prompt_history_tick()
	}
	testing.expectf(t, p.history_passes == 2 && p.history_due && p.history_cache.reads == reads + 1, "two passes, one read: %d %d", p.history_passes, p.history_cache.reads - reads)
	_ = os.write_entire_file(fmt.tprintf("%s/s0.jsonl", dir), transmute([]u8)strings.concatenate({FILE, `{"type":"message","id":"a9","parentId":"a8","timestamp":"2026-12-17T10:06:00.000Z","message":{"role":"user","content":"Not on the screen yet, longer"}}` + "\n"}, context.temp_allocator))
	term_vt_write(tms[0], transmute([]u8)string("more output\r\n"))
	pm_now = time.tick_add(pm_now, PROMPT_HISTORY_QUIET)
	prompt_history_tick()
	testing.expectf(t, p.history_passes == 3 && !p.history_due && p.history_cache.reads == reads + 2, "the file changed: read again (%d), then given up", p.history_cache.reads - reads)
}
