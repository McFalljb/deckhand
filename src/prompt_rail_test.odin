package main

// The prompt rail in the window (prompt_rail.odin): the core's marks (core/prompt_marks.odin)
// reach the window's copy over the real in-memory link as term.prompts at a byte offset, and the
// copy's marks must be the core's (rows from the bottom) whatever happened since: output in
// chunks of any size, resizes, attaches and detaches, scrollback trims. Then ⇧⌘↑/↓ and the
// rail's pointer: the order they step in, where a jump lands, and that with the setting off
// nothing of it takes a key or a press.

import "base:runtime"
import "core:fmt"
import "core:math/rand"
import "core:slice"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import gh "ghostty"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
PR_TAB :: u64(77011)

@(private = "file")
Pr :: struct {
	tm:  ^core.Term,
	now: time.Tick,
	n:   int, // prompts submitted
}

@(private = "file")
pr_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(client.end, context.temp_allocator)
		if err != .None do return
		if f.channel != cw.JSON_CHANNEL {
			term_view_frame(f)
			continue
		}
		text := string(f.payload)
		if m, e := core.window_msg_parse(text); e == "" && m.kind == .Term do term_view_json(text) // as client_on_frames
	}
}

@(private = "file")
pr_begin :: proc(cols: u16 = 60, rows: u16 = 12) -> Pr {
	core.app_context = context
	font.cell_w, font.cell_h = 8, 16
	tl_host_off()
	ok: bool
	client.end, ok = core.core_attach_window(pr_on_frames)
	assert(ok, "attach")
	client.attached = true
	tm := new(core.Term, runtime.heap_allocator())
	core.term_init(tm, cols, rows)
	tm.cell = {8, 16}
	core.terms[PR_TAB] = tm
	s := core.Open_Session{id = core.new_id()}
	append(&s.tabs, core.Tab{id = PR_TAB, kind = core.Claude_Tab{harness = .Claude, turn = .Idle}, status = .Running})
	append(&core.state.open_sessions, s)
	core.tab_term_facts_tick(time.tick_now())
	core.window_link_flush()
	return {tm = tm, now = time.tick_now()}
}

@(private = "file")
pr_end :: proc(p: ^Pr) {
	term_views_drop_all()
	core.core_detach_window()
	client.attached = false
	client.end = {}
	tl_host_on()
	delete_key(&core.terms, PR_TAB)
	clear(&core.state.open_sessions)
	core.term_free(p.tm)
	free(p.tm, runtime.heap_allocator())
	state.settings.prompt_rail_off = false
	core.term_scrollback_max = core.TERM_SCROLLBACK_MAX
}

@(private = "file")
pr_turn :: proc(turn: core.Claude_Turn) {
	_, tab, _ := core.find_tab(PR_TAB)
	if ct, is := &tab.kind.(core.Claude_Tab); is do ct.turn = turn
}

@(private = "file")
pr_write :: proc(p: ^Pr, s: string) {core.term_vt_write(p.tm, transmute([]u8)s)}

// The core's pump at the test's clock: marks confirmed and anchored, and the windows sent the list
// when it changed (prompt_pump's work without its throttle).
@(private = "file")
pr_pump :: proc(t: ^testing.T, p: ^Pr, d: time.Duration = 0, loc := #caller_location) {
	p.now = time.tick_add(p.now, d)
	_, tab, _ := core.find_tab(PR_TAB)
	core.prompt_marks_step(&p.tm.prompts, p.tm.gt, tab, p.now)
	if why := core.prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "prompt_marks_check: %s", why, loc = loc)
	if p.tm.prompts.dirty {
		p.tm.prompts.dirty = false
		core.term_stream_prompts(p.tm)
	}
}

// A prompt, as a TUI shows it: typed, Return, the turn starts, its echo and some output.
@(private = "file")
pr_prompt :: proc(t: ^testing.T, p: ^Pr, out := 3) -> string {
	p.n += 1
	text := fmt.tprintf("prompt number %d please", p.n)
	pr_turn(.Idle)
	core.prompt_input(PR_TAB, p.tm, transmute([]u8)text)
	core.prompt_input(PR_TAB, p.tm, transmute([]u8)string("\r"))
	pr_turn(.Working)
	pr_write(p, fmt.tprintf("> %s\r\n", text))
	for i in 0 ..< out do pr_write(p, fmt.tprintf("  answer %d.%d\r\n", p.n, i))
	pr_pump(t, p, 10 * time.Millisecond)
	return text
}

// The core's marks and the window copy's, as rows from the bottom, once both are at one offset.
// Both live: equal. Gone in the core: gone here. Gone only here: the copy holds less history.
// Returns how many marks were live in both.
@(private = "file")
pr_agree :: proc(t: ^testing.T, p: ^Pr, what: string, loc := #caller_location) -> int {
	core.term_streams_flush()
	v := term_view_peek(PR_TAB)
	if v == nil || v.gt == nil do return 0
	term_view_history_finish(v)
	if v.offset != p.tm.offset {
		testing.expectf(t, false, "%s: window at %d, core at %d", what, v.offset, p.tm.offset, loc = loc)
		return 0
	}
	cr := core.prompt_rows(&p.tm.prompts, p.tm.gt)
	wr := prompt_view_from_bottom(v)
	if len(cr) != len(wr) {
		testing.expectf(t, false, "%s: core has %d marks, the window %d", what, len(cr), len(wr), loc = loc)
		return 0
	}
	both := 0
	wtotal := i64(core.gt_total_rows(v.gt))
	for r, i in cr {
		w := wr[i]
		switch {
		case r.from_bottom >= 0 && w >= 0:
			if r.from_bottom != w {
				ct, wt := core.gt_total_rows(p.tm.gt), int(wtotal)
				testing.expectf(t, false, "%s: mark %d is %d rows from the bottom in the core, %d in the window (totals %d, %d; core row %q, window row %q; window's at the core's place %q)", what, i, r.from_bottom, w, ct, wt,
					core.gt_row_text(p.tm.gt, ct - 1 - int(r.from_bottom)), core.gt_row_text(v.gt, wt - 1 - int(w)), core.gt_row_text(v.gt, wt - 1 - int(r.from_bottom)), loc = loc)
				return both
			}
			both += 1
		case r.from_bottom < 0 && w >= 0:
			testing.expectf(t, false, "%s: mark %d gone in the core, live in the window", what, i, loc = loc)
		case r.from_bottom >= 0 && w < 0:
			if r.from_bottom < wtotal do testing.expectf(t, false, "%s: mark %d gone in the window, its row %d is there (%d rows)", what, i, r.from_bottom, wtotal, loc = loc)
		}
		if r.text != v.prompts[i].text do testing.expectf(t, false, "%s: mark %d text %q vs %q", what, i, r.text, v.prompts[i].text, loc = loc)
	}
	return both
}

// The core's marks reach the copy at the exact byte offset they were made at: the DATA waiting
// in the stream is cut there (the bytes before, the list, the bytes after) and a RESIZE at that
// offset goes before the list (its rows were counted after it). Applied at a frame's end instead,
// every mark would be off by the lines written after it; a list at another offset than the copy's
// is dropped, the copy's marks unchanged.
@(test)
prompt_view_applies_at_offset :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin()
	defer pr_end(&p)
	v := term_view_of(PR_TAB)
	testing.expect(t, v != nil, "attached")
	pr_write(&p, "> \r\n")
	core.term_streams_flush()
	before := v.rail.applied
	pr_prompt(t, &p) // its bytes wait in the stream until the list goes
	for i in 0 ..< 5 do pr_write(&p, fmt.tprintf("after the list %d\r\n", i))
	core.term_resize(p.tm, 60, 12, 8, 16) // a RESIZE waiting at the next list's offset
	pr_prompt(t, &p)
	for i in 0 ..< 5 do pr_write(&p, fmt.tprintf("after the second list %d\r\n", i))
	core.term_streams_flush()
	testing.expectf(t, v.rail.applied == before + 2, "both lists applied (%d)", v.rail.applied - before)
	testing.expectf(t, pr_agree(t, &p, "cut frames") == 2, "both marks agree")
	// a list at another offset: dropped
	rows := slice.clone(prompt_view_from_bottom(v), context.temp_allocator)
	n := v.rail.applied
	term_view_json(fmt.tprintf(`{{"v":1,"type":"term.prompts","channel":%d,"offset":%d,"marks":[{{"from_bottom":0,"at":0,"text":"x"}}]}}`, v.channel, v.offset + 1))
	testing.expectf(t, v.rail.applied == n && slice.equal(prompt_view_from_bottom(v), rows), "a list ahead of the copy changed nothing")
	// a snapshot (attached again): the list comes after it
	term_view_detach(v)
	v = term_view_of(PR_TAB)
	testing.expectf(t, pr_agree(t, &p, "after a snapshot") == 2 && v.rail.applied == 1, "sent after the snapshot (%d)", v.rail.applied)
}

// The agreement property over random runs: output in random chunks (mid-escape too), prompts,
// resizes at random offsets, flushes, detach and attach, and a short scrollback that trims. At
// every check the copy's marks are the core's. Sometimes: marks live in both were compared,
// lists were applied, trims made marks gone, resizes ran.
@(test)
prompt_view_agrees_with_core :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	compared, gone, resized, applied := 0, 0, 0, 0
	for seed in 0 ..< u64(12) {
		p := pr_begin(50, 10)
		st := rand.create(seed * 104729 + 7)
		gen := rand.default_random_generator(&st)
		small := uint(96 * 1024)
		trims := seed % 3 == 0
		if trims { // both copies (gt_setup)
			core.term_scrollback_max = small
			gh.terminal_set(p.tm.gt, .Scrollback_Max_Bytes, &small)
			if v := term_view_peek(PR_TAB); v != nil && v.gt != nil do gh.terminal_set(v.gt, .Scrollback_Max_Bytes, &small)
		}
		testing.expect(t, term_view_of(PR_TAB) != nil, "attach")
		for step in 0 ..< 120 {
			switch rand.int_max(10, gen) {
			case 0, 1:
				pr_prompt(t, &p, rand.int_max(6, gen))
			case 2, 3, 4:
				b := strings.builder_make(context.temp_allocator)
				for i in 0 ..< 1 + rand.int_max(trims ? 400 : 30, gen) do fmt.sbprintf(&b, "\x1b[3%dmout %d %d\x1b[0m %s\r\n", i % 8, step, i, strings.repeat("w", rand.int_max(70, gen), context.temp_allocator))
				s := strings.to_string(b)
				for i := 0; i < len(s); {
					n := min(1 + rand.int_max(300, gen), len(s) - i)
					pr_write(&p, s[i:i + n])
					i += n
					if rand.int_max(20, gen) == 0 do core.term_streams_flush()
				}
			case 5:
				core.term_resize(p.tm, u16(20 + rand.int_max(60, gen)), u16(6 + rand.int_max(20, gen)), 8, 16)
				resized += 1
			case 6:
				core.term_streams_flush()
			case 7:
				if v := term_view_peek(PR_TAB); v != nil do term_view_detach(v)
				else do term_view_of(PR_TAB)
			case 8, 9:
				if term_view_peek(PR_TAB) != nil do compared += pr_agree(t, &p, fmt.tprintf("seed %d step %d", seed, step))
				for m in p.tm.prompts.list do if m.ref == nil do gone += 1
			}
			pr_pump(t, &p, 50 * time.Millisecond)
		}
		pr_pump(t, &p, core.PROMPT_SETTLE)
		if term_view_peek(PR_TAB) == nil do term_view_of(PR_TAB)
		compared += pr_agree(t, &p, fmt.tprintf("seed %d end", seed))
		for m in p.tm.prompts.list do if m.ref == nil do gone += 1
		if v := term_view_peek(PR_TAB); v != nil do applied += v.rail.applied
		pr_end(&p)
	}
	testing.expectf(t, compared > 50, "marks compared live in both: %d", compared)
	testing.expectf(t, gone > 0, "trims made marks gone: %d", gone)
	testing.expectf(t, resized > 0 && applied > 0, "resizes %d, lists applied %d", resized, applied)
}

// ⇧⌘↑ from the live end steps the prompts newest to oldest, each landing PROMPT_TOP_MARGIN rows
// under the top with its own line there; ⇧⌘↓ steps back and past the last one returns to the
// live end. With the setting off the keys are the OSC 133 jump's again (no marks here: no move).
@(test)
prompt_rail_jump_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	v := term_view_of(PR_TAB)
	texts: [3]string
	for &x in texts do x = strings.clone(pr_prompt(t, &p, 25), context.temp_allocator)
	pr_pump(t, &p, core.PROMPT_SETTLE)
	pr_agree(t, &p, "before the jumps")
	line_at_top :: proc(v: ^Term_View) -> string { // the top rows down to the margin's (a prompt on row 0 stays there)
		sb: gh.Scrollbar
		gh.terminal_get(v.gt, .Scrollbar, &sb)
		b := strings.builder_make(context.temp_allocator)
		for y in int(sb.offset) ..= int(sb.offset) + core.PROMPT_TOP_MARGIN do fmt.sbprintf(&b, "%s|", core.gt_row_text(v.gt, y))
		return strings.to_string(b)
	}
	at_bottom :: proc(v: ^Term_View) -> bool {
		sb: gh.Scrollbar
		gh.terminal_get(v.gt, .Scrollbar, &sb)
		return sb.offset + sb.len == sb.total
	}
	testing.expect(t, at_bottom(v), "starts at the live end")
	for i := 2; i >= 0; i -= 1 {
		testing.expect(t, term_jump_prompt(v, -1), "⇧⌘↑ taken")
		testing.expectf(t, strings.contains(line_at_top(v), fmt.tprintf("> %s", texts[i])), "⇧⌘↑ to prompt %d: %q", i, line_at_top(v))
	}
	sb0: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb0)
	term_jump_prompt(v, -1)
	sb1: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb1)
	testing.expect_value(t, sb1.offset, sb0.offset) // nothing above the first
	for i in 1 ..< 3 {
		term_jump_prompt(v, 1)
		testing.expectf(t, strings.contains(line_at_top(v), fmt.tprintf("> %s", texts[i])), "⇧⌘↓ to prompt %d: %q", i, line_at_top(v))
	}
	term_jump_prompt(v, 1)
	testing.expect(t, at_bottom(v), "past the last prompt: the live end")
	testing.expect(t, v.rail.jumps == 5, "each jump flashed its line")

	state.settings.prompt_rail_off = true
	testing.expect(t, !prompt_rail_jump(v, -1), "off: not the rail's")
	testing.expect(t, !term_jump_prompt(v, -1) && at_bottom(v), "off: the OSC 133 jump (none here)")
}

// The rail's pointer strip: a click on a dot jumps there; a press beside it, or with the setting
// off anywhere, is the terminal's (toggle-off identity: the rail takes no event at all).
@(test)
prompt_rail_pointer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v := term_view_of(PR_TAB)
	texts: [3]string
	for &x in texts do x = strings.clone(pr_prompt(t, &p, 20), context.temp_allocator)
	pr_pump(t, &p, core.PROMPT_SETTLE)
	core.term_streams_flush()
	v.x, v.y, v.w, v.h = 0, 0, 60 * 8 + 2 * TERM_PAD, 10 * 16 + 2 * TERM_PAD
	testing.expect(t, prompt_rail_shown(v), "shown: an agent tab with three prompts")
	cx := v.x + v.w - RAIL_INSET
	gap := f32(RAIL_GAP)
	y0 := v.y + v.h / 2 - gap
	ev :: proc(kind: sapp.Event_Type, x, y: f32) -> sapp.Event {return {type = kind, mouse_x = x, mouse_y = y, mouse_button = .LEFT}}
	press_at :: proc(v: ^Term_View, x, y: f32) -> bool {
		d, u := ev(.MOUSE_DOWN, x, y), ev(.MOUSE_UP, x, y)
		a := prompt_rail_event(v, &d)
		b := prompt_rail_event(v, &u)
		return a && b
	}
	testing.expect(t, press_at(v, cx, y0), "a press on the first dot is the rail's")
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset == 0 && strings.has_prefix(core.gt_row_text(v.gt, 0), fmt.tprintf("> %s", texts[0])), "the click jumped to prompt 0 (on row 0: the top)")
	testing.expect(t, !press_at(v, cx - RAIL_HIT, y0), "beside the strip: the terminal's")
	testing.expect(t, !press_at(v, cx, y0 - 3 * gap), "above the dots: the terminal's")
	mv := ev(.MOUSE_MOVE, cx, y0 + gap)
	testing.expect(t, prompt_rail_event(v, &mv) && v.rail.hover == 1, "hover on the second dot")
	wheel := ev(.MOUSE_SCROLL, cx, y0 + gap)
	wheel.scroll_y = -1
	testing.expect(t, prompt_rail_event(v, &wheel), "the wheel over the rail")
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	testing.expectf(t, strings.has_prefix(core.gt_row_text(v.gt, int(sb.offset) + core.PROMPT_TOP_MARGIN), fmt.tprintf("> %s", texts[1])), "a notch down: the next prompt")

	state.settings.prompt_rail_off = true
	taken := 0
	for x := v.x; x < v.x + v.w; x += 2 do for y := v.y; y < v.y + v.h; y += 4 {
		for kind in ([]sapp.Event_Type{.MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL}) {
			e := ev(kind, x, y)
			if prompt_rail_event(v, &e) do taken += 1
		}
	}
	testing.expect_value(t, taken, 0)
}
