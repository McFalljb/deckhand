package core

// Prompt marks (prompt_marks.odin), on a real libghostty terminal with no process: a fake TUI's
// screen is written with term_vt_write, the harness's prompt-submitted reports go through the real
// commands (claude.turn state=submitted, pi.status prompt_title), and time is the test's
// (prompt_marks_step's now). prompt_marks_check runs after every step.

import "base:runtime"
import "core:fmt"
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
	return {tm = tm, now = time.tick_now()}
}

@(private = "file")
pm_end :: proc(p: ^Pm) {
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
	prompt_marks_step(&p.tm.prompts, p.tm.gt, p.tm.offset, p.now)
	if why := prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "prompt_marks_check: %s", why, loc = loc)
}

// After a clear: past the quiet the re-anchor waits for.
@(private = "file")
pm_quiet :: proc(t: ^testing.T, p: ^Pm, loc := #caller_location) {
	p.now = time.tick_now()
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
	p.now = time.tick_now() // the settle counts from the hook (the clock's own now)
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
	// Claude's redraw: clear, the same conversation again
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
	testing.expect(t, p.tm.prompts.stale, "a clear: stale")
	for r in prompt_rows(&p.tm.prompts, p.tm.gt) do testing.expect(t, r.from_bottom < 0, "stale: no live mark shown")
	pm_write(&p, pm_transcript(N, 5))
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
	p.tm.prompts.stale_at = time.tick_add(time.tick_now(), -PROMPT_STALE_MAX) // (the clear, that long ago)
	pm_write(&p, "  still printing\r\n")
	p.now = time.tick_now()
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
		r0, f0 := p.tm.prompts.reanchors, p.tm.prompts.formatted_rows
		p.now = time.tick_now()
		pm_step(t, &p, PROMPT_PUMP_EVERY) // before the quiet: nothing
		testing.expectf(t, p.tm.prompts.reanchors == r0 && p.tm.prompts.formatted_rows == f0, "cycle %d: nothing read before the quiet", cycle)
		pm_quiet(t, &p)
		pm_step(t, &p, PROMPT_PUMP_EVERY) // and nothing after
		read := p.tm.prompts.formatted_rows - f0
		testing.expectf(t, p.tm.prompts.reanchors == r0 + 1, "cycle %d: one re-anchor (%d)", cycle, p.tm.prompts.reanchors - r0)
		testing.expectf(t, read <= PROMPT_REANCHOR_ROWS && read <= gt_total_rows(p.tm.gt), "cycle %d: %d rows read", cycle, read)
		if skip >= 0 do drops_seen = p.tm.prompts.dropped
	}
	testing.expectf(t, drops_seen == 1 && len(p.tm.prompts.list) == N - 1, "the one not printed again dropped (%d), the rest found (%d)", drops_seen, len(p.tm.prompts.list))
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

// Every sequence of up to four steps over {hook, echo, noise, clear, reprint, trim} with up to
// three prompts: the marks equal a reference twin's (text, gone) and prompt_marks_check holds
// after each step. Twin: a hook adds a live mark; echo prints the oldest live un-echoed one's
// echo; a clear drops the live ones (and the gone ones with them when none is left); a reprint
// prints everything again after a clear, dropping the live ones never echoed; a trim makes every
// mark so far gone. Each step ran, and marks were confirmed, dropped and made gone (sometimes).
@(test)
prompt_marks_exhaustive :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	Op :: enum {Hook, Echo, Noise, Clear, Reprint, Trim}
	Twin :: struct {
		text:   string,
		echoed: bool,
		gone:   bool,
	}
	DEPTH :: 4
	texts := [3]string{"first prompt here", "second one there", "third and last"}
	n_ops := len(Op)
	total := 1
	for _ in 0 ..< DEPTH do total *= n_ops
	hits: [Op]int
	anchored, dropped, gone := 0, 0, 0
	for code in 0 ..< total {
		p := pm_begin(40, 6)
		twin := make([dynamic]Twin, context.temp_allocator)
		transcript := strings.builder_make(context.temp_allocator)
		hooks := 0
		c := code
		seq := make([dynamic]Op, context.temp_allocator)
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
				append(&twin, Twin{text = text})
			case .Echo:
				for &m in twin do if !m.gone && !m.echoed {
					m.echoed = true
					line := fmt.tprintf("> %s\r\n", m.text)
					pm_write(&p, line)
					strings.write_string(&transcript, line)
					break
				}
			case .Noise:
				for i in 0 ..< 3 {
					line := fmt.tprintf("noise %d\r\n", i)
					pm_write(&p, line)
					strings.write_string(&transcript, line)
				}
			case .Clear, .Reprint:
				pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
				if op == .Reprint do pm_write(&p, strings.to_string(transcript))
				else do strings.builder_reset(&transcript)
				live := false
				#reverse for m, i in twin do if !m.gone {
					if op == .Clear || !m.echoed do ordered_remove(&twin, i)
					else do live = true
				}
				if !live do clear(&twin)
				p.now = time.tick_now()
				d = PROMPT_STALE_MAX + time.Millisecond
			case .Trim:
				for i in 0 ..< 8 do pm_write(&p, fmt.tprintf("push %d\r\n", i)) // every row so far into the history
				zero, keep := uint(0), uint(TERM_SCROLLBACK_MAX)
				gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &zero)
				gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &keep)
				for &m in twin do m.gone = true
				strings.builder_reset(&transcript)
			}
			hits[op] += 1
			pm_step(t, &p, d)
			want := make([dynamic]string, context.temp_allocator)
			for m in twin do append(&want, m.gone ? fmt.tprintf("%s(gone)", m.text) : m.text)
			w := strings.join(want[:], "|", context.temp_allocator)
			if w != pm_texts(&p) {
				testing.expectf(t, false, "%v: marks %q, the twin %q", seq[:], pm_texts(&p), w)
				break
			}
		}
		anchored += p.tm.prompts.anchored
		dropped += p.tm.prompts.dropped
		for m in p.tm.prompts.list do if m.ref == nil do gone += 1
		pm_end(&p)
	}
	for op in Op do testing.expectf(t, hits[op] > 0, "%v never ran", op)
	testing.expectf(t, anchored > 0 && dropped > 0 && gone > 0, "anchored %d, dropped %d, gone %d", anchored, dropped, gone)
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
