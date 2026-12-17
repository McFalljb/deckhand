package core

// Prompt marks (prompt_marks.odin), on a real libghostty terminal with no process: a fake TUI's
// screen is written with term_vt_write, the user's keys go through prompt_input as the window's
// DATA would, and time is the test's (prompt_marks_step's now). prompt_marks_check runs after
// every step.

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
pm_begin :: proc(cols: u16 = 60, rows: u16 = 12, kind: Tab_Kind = nil) -> Pm {
	app_context = context
	tm := new(Term, runtime.heap_allocator())
	term_init(tm, cols, rows)
	tm.cell = {8, 16}
	terms[PM_TAB] = tm
	s := Open_Session{id = new_id()}
	k := kind
	if k == nil do k = Claude_Tab{harness = .Claude, turn = .Idle}
	append(&s.tabs, Tab{id = PM_TAB, kind = k, status = .Running})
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
pm_tab :: proc() -> ^Tab {
	_, tab, _ := find_tab(PM_TAB)
	return tab
}

@(private = "file")
pm_turn :: proc(turn: Claude_Turn) {
	if ct, is := &pm_tab().kind.(Claude_Tab); is do ct.turn = turn
}

@(private = "file")
pm_write :: proc(p: ^Pm, s: string) {term_vt_write(p.tm, transmute([]u8)s)}

@(private = "file")
pm_keys :: proc(p: ^Pm, s: string) {prompt_input(PM_TAB, p.tm, transmute([]u8)s)}

// The pump's work at the test's clock, advanced by d first; then the invariants.
@(private = "file")
pm_step :: proc(t: ^testing.T, p: ^Pm, d: time.Duration = 0, loc := #caller_location) {
	p.now = time.tick_add(p.now, d)
	prompt_marks_step(&p.tm.prompts, p.tm.gt, pm_tab(), p.now)
	if why := prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "prompt_marks_check: %s", why, loc = loc)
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

// A TUI's input area at the bottom: a rule, the prompt line with what is typed, a rule.
@(private = "file")
pm_box :: proc(p: ^Pm, typed: string) {
	pm_write(p, fmt.tprintf("\x1b[2K──────────\r\n\x1b[2K> %s\r\n\x1b[2K──────────\x1b[1A\r\x1b[%dC", typed, 2 + len(typed)))
}

// The TUI after a submit: the box's three rows become the echo, output under it, a fresh box.
@(private = "file")
pm_echo :: proc(p: ^Pm, text: string, out_lines := 2) {
	pm_write(p, "\x1b[1A\r\x1b[J") // back to the rule above the prompt line, erase below
	pm_write(p, fmt.tprintf("> %s\r\n", text))
	for i in 0 ..< out_lines do pm_write(p, fmt.tprintf("  answer line %d\r\n", i))
	pm_box(p, "")
}

// ---- what was typed ----

// Typing a line key by key and Return gives the line; k characters typed then k Backspaces
// change nothing (DEL and ^H); Ctrl-U empties; a bracketed paste goes in whole.
@(test)
prompt_typed_line_editing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	got: string
	submit :: proc(p: ^Prompt_Marks, data: rawptr) {(^string)(data)^ = strings.clone(string(p.typed[:]), context.temp_allocator)}
	words := []string{"", "a", "fix it", "héllo wörld", "日本語のテキスト", "x y  z"}
	extras := []string{"", "q", "zz", "ü", "語"}
	for w in words do for e in extras do for bs in ([]string{"\x7f", "\x08"}) {
		p: Prompt_Marks
		defer prompt_marks_free(&p)
		got = "<none>"
		keys := strings.builder_make(context.temp_allocator)
		for r in w do strings.write_rune(&keys, r)
		for r in e do strings.write_rune(&keys, r)
		for _ in e do strings.write_string(&keys, bs)
		strings.write_byte(&keys, '\r')
		for b in transmute([]u8)strings.to_string(keys) do prompt_typed(&p, {b}, submit, &got) // one key per frame
		testing.expectf(t, got == w, "typed %q + %q + backspaces: %q", w, e, got)
		testing.expect(t, len(p.typed) == 0, "cleared at the submit")
	}
	p: Prompt_Marks
	defer prompt_marks_free(&p)
	got = ""
	prompt_typed(&p, transmute([]u8)string("junk\x15\x1b[200~pasted\rtext\x1b[201~ ok\x1b[13u"), submit, &got)
	testing.expectf(t, got == "pasted\ntext ok", "Ctrl-U, paste, kitty Enter: %q", got)
	got = "<none>"
	prompt_typed(&p, transmute([]u8)string("a\x1b\rb\x1b[13;2uc\x1b[A\x1bOB"), submit, &got) // Alt+Enter, Shift+Enter, arrows
	testing.expectf(t, got == "<none>" && string(p.typed[:]) == "a\nb\nc", "newlines, no submit: %q", string(p.typed[:]))
	prompt_typed(&p, transmute([]u8)string("\x1b[13;1:1u"), submit, &got) // kitty with an event type
	testing.expectf(t, got == "a\nb\nc", "kitty Enter press: %q", got)
}

// ---- submits ----

// A Return while the agent waits for input makes a pending mark; it counts when the turn
// starts, on the row the TUI echoed the prompt to, with the typed words and its time.
@(test)
prompt_mark_on_submit_while_waiting :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin()
	defer pm_end(&p)
	pm_write(&p, "welcome\r\n")
	pm_box(&p, "")
	pm_keys(&p, "Fix the redirect bug when the cart is empty")
	pm_box(&p, "Fix the redirect bug when the cart is empty") // the TUI draws what was typed
	pm_keys(&p, "\r")
	testing.expect(t, p.tm.prompts.pending.text != "", "pending after Return")
	pm_step(t, &p)
	testing.expectf(t, len(p.tm.prompts.list) == 0, "not counted before the turn starts: %s", pm_texts(&p))
	pm_turn(.Working)
	pm_echo(&p, "Fix the redirect bug when the cart is empty")
	pm_step(t, &p, 10 * time.Millisecond)
	testing.expectf(t, len(p.tm.prompts.list) == 1, "one mark: %s", pm_texts(&p))
	if len(p.tm.prompts.list) == 1 {
		m := p.tm.prompts.list[0]
		testing.expectf(t, m.text == "Fix the redirect bug when the cart is empty", "its words: %q", m.text)
		testing.expect(t, m.found, "found on its echo")
		testing.expectf(t, strings.has_prefix(pm_row_text(&p, 0), "> Fix the redirect"), "on the echo row: %q", pm_row_text(&p, 0))
		testing.expect(t, time.diff(m.at, time.now()) < time.Minute, "its time")
	}
	testing.expect(t, p.tm.prompts.dirty, "the windows get it")
}

// A Return while the agent works (steering, queueing) or asks (a dialog) is no new prompt; nor
// is a slash command, an empty prompt, or a Return that starts no turn (a completion menu's).
@(test)
prompt_no_mark_while_busy :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin()
	defer pm_end(&p)
	pm_box(&p, "")
	for turn in ([]Claude_Turn{.Working, .Waiting}) {
		pm_turn(turn)
		pm_keys(&p, "also do this\r")
		testing.expectf(t, p.tm.prompts.pending.text == "", "%v: no pending", turn)
	}
	pm_turn(.Idle)
	pm_keys(&p, "/model\r")
	testing.expect(t, p.tm.prompts.pending.text == "", "a slash command")
	pm_keys(&p, "\r")
	testing.expect(t, p.tm.prompts.pending.text == "", "an empty prompt (the box is empty too)")
	pm_keys(&p, "look at @src/ma\r") // a completion menu took the Return
	testing.expect(t, p.tm.prompts.pending.text != "", "pending")
	pm_step(t, &p, PROMPT_CONFIRM + 100 * time.Millisecond)
	testing.expectf(t, p.tm.prompts.pending.text == "" && len(p.tm.prompts.list) == 0 && p.tm.prompts.dropped == 1, "never started: dropped (%s)", pm_texts(&p))
	// two Returns before the turn starts: one mark, the second's
	pm_keys(&p, "first try\r")
	pm_keys(&p, "second try\r")
	pm_turn(.Working)
	pm_step(t, &p)
	testing.expectf(t, pm_texts(&p) == "second try", "one per submit: %s", pm_texts(&p))
	// a shell tab: never
	pm_end(&p)
	p = pm_begin(kind = Shell_Tab{})
	pm_keys(&p, "ls\r")
	testing.expect(t, p.tm.prompts.pending.text == "", "a shell tab")
}

// A tab that reports no status (no hooks, no OSC 7501, no bridge): its submit counts after
// PROMPT_QUIET. A recalled prompt (nothing typed) takes the input line from the screen.
@(test)
prompt_mark_quiet_tab_and_recall :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(kind = Claude_Tab{harness = .Codex})
	defer pm_end(&p)
	pm_box(&p, "rerun the failing test")
	pm_keys(&p, "\x1b[A\r") // ↑ recalls it, Return
	pm_step(t, &p)
	testing.expect(t, len(p.tm.prompts.list) == 0, "not yet")
	pm_echo(&p, "rerun the failing test")
	pm_step(t, &p, PROMPT_QUIET + 100 * time.Millisecond) // the test's clock began before the submit
	testing.expectf(t, pm_texts(&p) == "rerun the failing test", "from the screen: %s", pm_texts(&p))
}

// Marks follow their rows through output, viewport scrolling and a reflowing resize; the order
// and one-row-per-mark invariants hold throughout (pm_step runs prompt_marks_check).
@(test)
prompt_marks_survive_scroll_and_resize :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(60, 12)
	defer pm_end(&p)
	pm_box(&p, "")
	texts := []string{"first prompt here", "second prompt there", "third prompt everywhere"}
	for text in texts {
		pm_turn(.Idle)
		pm_keys(&p, text)
		pm_keys(&p, "\r")
		pm_turn(.Working)
		pm_echo(&p, text, 15)
		pm_step(t, &p, 10 * time.Millisecond)
	}
	testing.expectf(t, len(p.tm.prompts.list) == 3, "three: %s", pm_texts(&p))
	for i in 0 ..< len(p.tm.prompts.list) do testing.expectf(t, strings.has_prefix(pm_row_text(&p, i), fmt.tprintf("> %s", texts[i])), "mark %d on %q", i, pm_row_text(&p, i))
	before := prompt_rows(&p.tm.prompts, p.tm.gt)
	keep := make([]i64, len(before))
	defer delete(keep)
	for r, i in before do keep[i] = r.from_bottom
	total0 := gt_total_rows(p.tm.gt)
	for i in 0 ..< 7 do pm_write(&p, fmt.tprintf("more %d\r\n", i))
	added := i64(gt_total_rows(p.tm.gt) - total0)
	sv := gh.Scroll_Viewport{tag = .Top}
	gh.terminal_scroll_viewport(p.tm.gt, sv) // a viewport scroll moves no row
	pm_step(t, &p, PROMPT_SETTLE)
	after := prompt_rows(&p.tm.prompts, p.tm.gt)
	testing.expect(t, added > 0, "the output added rows")
	for r, i in after do testing.expectf(t, r.from_bottom == keep[i] + added, "mark %d: %d rows from the bottom, was %d (+%d rows)", i, r.from_bottom, keep[i], added)
	term_resize(p.tm, 20, 12, 8, 16) // narrower: the long lines wrap
	pm_step(t, &p)
	for i in 0 ..< len(p.tm.prompts.list) do testing.expectf(t, strings.has_prefix(prompt_norm(pm_row_text(&p, i)), texts[i][:10]), "after the resize, mark %d on %q", i, pm_row_text(&p, i))
}

// Scrollback trims take the oldest marks' rows: they stay, gone (hollow), before the live ones;
// a clear (ED 2 + ED 3) loses every row: after PROMPT_SETTLE the marks not drawn again go, the
// ones the TUI drew again (a full redraw) are found again by their words.
@(test)
prompt_marks_trim_and_clear :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin(40, 8)
	defer pm_end(&p)
	small := uint(64 * 1024) // a short scrollback
	gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &small)
	pm_box(&p, "")
	submit :: proc(t: ^testing.T, p: ^Pm, text: string, out: int) {
		pm_turn(.Idle)
		pm_keys(p, text)
		pm_keys(p, "\r")
		pm_turn(.Working)
		pm_echo(p, text, out)
		pm_step(t, p, PROMPT_SETTLE)
	}
	submit(t, &p, "the oldest prompt", 2)
	submit(t, &p, "a middle prompt", 2)
	for i in 0 ..< 4000 do pm_write(&p, fmt.tprintf("filler line %d\r\n", i))
	submit(t, &p, "the newest prompt", 2)
	pm_step(t, &p)
	testing.expectf(t, pm_texts(&p) == "the oldest prompt(gone)|a middle prompt(gone)|the newest prompt", "trimmed: %s", pm_texts(&p))
	testing.expectf(t, strings.has_prefix(pm_row_text(&p, 2), "> the newest"), "the live one stays on its row: %q", pm_row_text(&p, 2))

	// a redraw from the top: clear everything, then the TUI prints the conversation again
	submit(t, &p, "one more prompt", 2)
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
	pm_step(t, &p)
	pm_write(&p, "> the newest prompt\r\n  answer\r\n> one more prompt\r\n  answer\r\n")
	pm_step(t, &p, PROMPT_SETTLE + time.Millisecond)
	pm_step(t, &p)
	testing.expectf(t, strings.contains(pm_texts(&p), "the newest prompt|one more prompt") && p.tm.prompts.refound == 2, "redrawn: found again (%s, %d)", pm_texts(&p), p.tm.prompts.refound)
	for m, i in p.tm.prompts.list do if m.ref != nil do testing.expectf(t, strings.has_prefix(pm_row_text(&p, i), "> "), "mark %d on %q", i, pm_row_text(&p, i))

	// Claude's /clear: everything goes and nothing comes back
	pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
	pm_box(&p, "")
	pm_step(t, &p)
	pm_step(t, &p, PROMPT_SETTLE + time.Millisecond)
	testing.expectf(t, len(p.tm.prompts.list) == 0, "after a clear no mark is left, gone ones neither: %s", pm_texts(&p))
}

// A new terminal (the process restarted, an adopted snapshot) has none of the old marks.
@(test)
prompt_marks_new_grid :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pm_begin()
	defer pm_end(&p)
	pm_box(&p, "")
	pm_keys(&p, "hello there\r")
	pm_turn(.Working)
	pm_echo(&p, "hello there")
	pm_step(t, &p)
	testing.expect(t, len(p.tm.prompts.list) == 1, "one")
	gh.terminal_free(p.tm.gt)
	term_new_gt(p.tm)
	testing.expect(t, len(p.tm.prompts.list) == 0 && p.tm.prompts.dirty, "gone with its grid")
}

// Every sequence of up to four steps over {submit while idle, submit while busy, turn starts,
// turn ends, output, clear, resize}: the marks equal a tiny reference twin's (the texts that
// started a turn, minus those a clear took) and prompt_marks_check holds after each step. The
// steps that should change something did (sometimes).
@(test)
prompt_marks_exhaustive :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	Op :: enum {Submit, Submit_Busy, Start, End, Output, Clear, Resize}
	DEPTH :: 4
	n_ops := len(Op)
	total := 1
	for _ in 0 ..< DEPTH do total *= n_ops
	hits: [Op]int
	confirmed := 0
	for code in 0 ..< total {
		p := pm_begin(50, 10)
		pm_box(&p, "")
		twin := make([dynamic]string, context.temp_allocator)
		pending := ""
		busy := false
		c := code
		seq := make([dynamic]Op, context.temp_allocator)
		serial := 0
		for _ in 0 ..< DEPTH {
			op := Op(c % n_ops)
			c /= n_ops
			append(&seq, op)
			serial += 1
			switch op {
			case .Submit, .Submit_Busy:
				text := fmt.tprintf("prompt number %d", serial)
				if op == .Submit_Busy && !busy do continue // a busy submit needs a running turn
				if op == .Submit && busy do continue
				pm_keys(&p, text)
				pm_keys(&p, "\r")
				if !busy do pending = text
			case .Start:
				pm_turn(.Working)
				if !busy && pending != "" {
					pm_echo(&p, pending)
					append(&twin, pending)
					confirmed += 1
				}
				busy, pending = true, ""
			case .End:
				pm_turn(.Idle)
				busy = false
			case .Output:
				for i in 0 ..< 6 do pm_write(&p, fmt.tprintf("output %d\r\n", i))
			case .Clear:
				pm_write(&p, "\x1b[H\x1b[2J\x1b[3J")
				pm_box(&p, "")
				pm_step(t, &p)
				pm_step(t, &p, PROMPT_SETTLE + time.Millisecond)
				clear(&twin)
			case .Resize:
				term_resize(p.tm, p.tm.cols == 50 ? 30 : 50, 10, 8, 16)
			}
			hits[op] += 1
			pm_step(t, &p, 10 * time.Millisecond)
			got := make([dynamic]string, context.temp_allocator)
			for m in p.tm.prompts.list do append(&got, m.text)
			want := strings.join(twin[:], "|", context.temp_allocator)
			have := strings.join(got[:], "|", context.temp_allocator)
			if want != have {
				testing.expectf(t, false, "%v: marks %q, the twin %q", seq[:], have, want)
				break
			}
		}
		pm_end(&p)
	}
	for op in Op do testing.expectf(t, hits[op] > 0, "%v never ran", op)
	testing.expectf(t, confirmed > 0, "no sequence confirmed a mark")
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
