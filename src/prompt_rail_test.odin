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
pr_write :: proc(p: ^Pr, s: string) {core.term_vt_write(p.tm, transmute([]u8)s)}

// The core's pump at the test's clock: marks confirmed and anchored, and the windows sent the list
// when it changed (prompt_pump's work without its throttle).
@(private = "file")
pr_pump :: proc(t: ^testing.T, p: ^Pr, d: time.Duration = 0, loc := #caller_location) {
	p.now = time.tick_add(p.now, d)
	core.prompt_marks_step(&p.tm.prompts, p.tm.gt, p.tm.offset, p.now)
	if why := core.prompt_marks_check(&p.tm.prompts, p.tm.gt); why != "" do testing.expectf(t, false, "prompt_marks_check: %s", why, loc = loc)
	if p.tm.prompts.dirty {
		p.tm.prompts.dirty = false
		core.term_stream_prompts(p.tm)
	}
}

// A prompt, as a TUI shows it: the harness's hook, its echo (a pump finds it), some output.
@(private = "file")
pr_prompt :: proc(t: ^testing.T, p: ^Pr, out := 3, echo := true) -> string {
	p.n += 1
	text := fmt.tprintf("prompt number %d please", p.n)
	core.run_command(core.Claude_Turn_Report{tab_id = PR_TAB, state = "submitted", title = text}, {kind = .Panel, tab_id = PR_TAB, claude = true}) // its hook
	pr_write(p, echo ? fmt.tprintf("> %s\r\n", text) : "> (an echo that does not match)\r\n")
	pr_pump(t, p, 10 * time.Millisecond) // its echo found
	for i in 0 ..< out do pr_write(p, fmt.tprintf("  answer %d.%d\r\n", p.n, i))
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
			case 0, 1: // sometimes no echo found: placed on the hook's row after PROMPT_SETTLE
				pr_prompt(t, &p, rand.int_max(6, gen), echo = rand.int_max(4, gen) != 0)
			case 2, 3, 4:
				b := strings.builder_make(context.temp_allocator)
				for i in 0 ..< 1 + rand.int_max(trims ? 2000 : 30, gen) do fmt.sbprintf(&b, "\x1b[3%dmout %d %d\x1b[0m %s\r\n", i % 8, step, i, strings.repeat("w", rand.int_max(70, gen), context.temp_allocator))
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
			pr_pump(t, &p, rand.int_max(8, gen) == 0 ? core.PROMPT_SETTLE : 50 * time.Millisecond)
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

// Three prompts with 20 lines of answer each, the view laid out at dpi 1: the rail's middle line
// (in the pad right of the 60-column grid) and its first dot's y.
@(private = "file")
pr_rail :: proc(t: ^testing.T, p: ^Pr) -> (v: ^Term_View, texts: [3]string, cx, y0, gap: f32) {
	v = term_view_of(PR_TAB)
	for &x in texts do x = strings.clone(pr_prompt(t, p, 20), context.temp_allocator)
	pr_pump(t, p, core.PROMPT_SETTLE)
	core.term_streams_flush()
	v.x, v.y, v.w, v.h = 0, 0, 60 * 8 + 2 * TERM_PAD, 10 * 16 + 2 * TERM_PAD
	cx = v.x + v.w - f32(TERM_PAD) / 2
	gap = RAIL_GAP
	y0 = v.y + v.h / 2 - gap
	return
}

@(private = "file")
pr_ev :: proc(kind: sapp.Event_Type, x, y: f32, button: sapp.Mousebutton = .LEFT, mods: u32 = 0) -> sapp.Event {
	return {type = kind, mouse_x = x, mouse_y = y, mouse_button = button, modifiers = mods}
}

@(private = "file")
pr_press :: proc(v: ^Term_View, x, y: f32, mods: u32 = 0) -> bool {
	d, u := pr_ev(.MOUSE_DOWN, x, y, mods = mods), pr_ev(.MOUSE_UP, x, y, mods = mods)
	a := prompt_rail_event(v, &d)
	b := prompt_rail_event(v, &u)
	return a && b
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
	v, texts, cx, y0, gap := pr_rail(t, &p)
	testing.expect(t, prompt_rail_shown(v), "shown: an agent tab with three prompts")
	testing.expect(t, pr_press(v, cx, y0), "a press on the first dot is the rail's")
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	testing.expectf(t, sb.offset == 0 && strings.has_prefix(core.gt_row_text(v.gt, 0), fmt.tprintf("> %s", texts[0])), "the click jumped to prompt 0 (on row 0: the top)")
	testing.expect(t, !pr_press(v, cx - RAIL_HIT, y0), "beside the strip: the terminal's")
	testing.expect(t, !pr_press(v, cx, y0 - 3 * gap), "above the dots: the terminal's")
	mv := pr_ev(.MOUSE_MOVE, cx, y0 + gap)
	testing.expect(t, prompt_rail_event(v, &mv) && v.rail.hover == 1, "hover on the second dot")
	wheel := pr_ev(.MOUSE_SCROLL, cx, y0 + gap)
	wheel.scroll_y = -1
	testing.expect(t, prompt_rail_event(v, &wheel), "the wheel over the rail")
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	testing.expectf(t, strings.has_prefix(core.gt_row_text(v.gt, int(sb.offset) + core.PROMPT_TOP_MARGIN), fmt.tprintf("> %s", texts[1])), "a notch down: the next prompt")

	state.settings.prompt_rail_off = true
	taken := 0
	for x := v.x; x < v.x + v.w; x += 2 do for y := v.y; y < v.y + v.h; y += 4 {
		for kind in ([]sapp.Event_Type{.MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL}) {
			e := pr_ev(kind, x, y)
			if prompt_rail_event(v, &e) do taken += 1
		}
	}
	testing.expect_value(t, taken, 0)
}

// The strip never covers a cell: a press anywhere on the grid (its last column too) is the
// terminal's. On a dot it is the rail's, unless the program tracks the mouse or a modifier is
// held (⇧-click extends a selection, ⌘-click opens a link, ⌥ and ⌃ are the program's).
@(test)
prompt_rail_yields_to_terminal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, y0, _ := pr_rail(t, &p)
	grid_right := v.x + term_pad() + 60 * font.cell_w
	taken := 0
	for x := v.x; x < grid_right; x += 1 do for y := v.y; y < v.y + v.h; y += 2 do if pr_press(v, x, y) do taken += 1
	testing.expectf(t, taken == 0, "presses on the grid the rail took: %d", taken)
	testing.expect(t, pr_press(v, cx, y0), "on a dot: the rail's")
	for mod in ([]u32{sapp.MODIFIER_SHIFT, sapp.MODIFIER_SUPER, sapp.MODIFIER_ALT, sapp.MODIFIER_CTRL}) {
		testing.expectf(t, !pr_press(v, cx, y0, mod), "modifier %x held: the terminal's", mod)
		w := pr_ev(.MOUSE_SCROLL, cx, y0, mods = mod)
		w.scroll_y = 1
		testing.expectf(t, !prompt_rail_event(v, &w), "modifier %x: the wheel is the terminal's", mod)
	}
	pr_write(&p, "\x1b[?1000h") // the program tracks the mouse
	core.term_streams_flush()
	testing.expect(t, app_tracks_mouse(v), "tracking")
	testing.expect(t, !pr_press(v, cx, y0), "tracking: the press is the program's")
	w := pr_ev(.MOUSE_SCROLL, cx, y0)
	w.scroll_y = 1
	testing.expect(t, !prompt_rail_event(v, &w), "tracking: the wheel is the program's")
	mv := pr_ev(.MOUSE_MOVE, cx, y0)
	testing.expect(t, !prompt_rail_event(v, &mv) && v.rail.hover == -1, "tracking: motion is the program's")
}

// A press on a dot whose release never comes to the rail (the window lost focus, a menu or the
// palette opened) leaves no press behind: the terminal's next release is its own. Only the left
// button's release is the rail's.
@(test)
prompt_rail_press_released :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, y0, _ := pr_rail(t, &p)
	cell_x, cell_y := v.x + term_pad() + 4, v.y + term_pad() + 4
	d := pr_ev(.MOUSE_DOWN, cx, y0)
	testing.expect(t, prompt_rail_event(v, &d) && v.rail.press == 0, "pressed on a dot")
	prompt_rails_reset() // UNFOCUSED, MOUSE_LEAVE (main.odin)
	u := pr_ev(.MOUSE_UP, cell_x, cell_y)
	testing.expect(t, !prompt_rail_event(v, &u), "after losing focus the next release is the terminal's")
	d = pr_ev(.MOUSE_DOWN, cx, y0)
	prompt_rail_event(v, &d)
	ed_outline.open = true // something covers the panes
	mv := pr_ev(.MOUSE_MOVE, cell_x, cell_y)
	testing.expect(t, !prompt_rail_event(v, &mv) && v.rail.press == -1, "an overlay: the press is let go")
	ed_outline.open = false
	u = pr_ev(.MOUSE_UP, cell_x, cell_y)
	testing.expect(t, !prompt_rail_event(v, &u), "and the release is the terminal's")
	d = pr_ev(.MOUSE_DOWN, cx, y0)
	prompt_rail_event(v, &d)
	r := pr_ev(.MOUSE_UP, cx, y0, button = .RIGHT)
	testing.expect(t, !prompt_rail_event(v, &r) && v.rail.press == 0, "a right release is not the press's")
	u = pr_ev(.MOUSE_UP, cx, y0)
	testing.expect(t, prompt_rail_event(v, &u) && v.rail.press == -1, "the left one is")
}

// At rest a rail asks for no frames: a pointer move near the edge wakes it (its fade in asks for
// frames while it moves), RAIL_AWAKE_FOR later one frame starts the fade back, which asks for
// frames until it is at rest; then none for the rest of 5 s. Leaving the window while awake
// starts the fade back at once. With motion on and under Reduce motion (no fades: one frame).
@(test)
prompt_rail_idle_asks_no_frames :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi, rm := app.dpi, state.settings.reduce_motion
	defer {app.dpi = dpi; state.settings.reduce_motion = rm}
	app.dpi = 1
	v, _, _, _, _ := pr_rail(t, &p)
	pointer := app.pointer
	defer app.pointer = pointer
	FRAME :: 16 * time.Millisecond
	most := int((DUR_HOVER + DUR_SWITCH) / FRAME) + 4 // the fades' frames, and the one at the awake period's end
	for reduce in ([]bool{true, false}) {
		for leave in ([]bool{false, true}) {
			state.settings.reduce_motion = reduce
			now := time.tick_now()
			mv := pr_ev(.MOUSE_MOVE, v.x + v.w - 30, v.y + 10) // near the edge, on no dot
			app.pointer = {mv.mouse_x, mv.mouse_y}
			v.rail.awake, v.rail.sleep = {}, {}
			prompt_rail_event(v, &mv)
			testing.expect(t, v.rail.sleep != {}, "the move woke it")
			asked, awake_frames, late, unasked := 0, 0, 0, 0
			alpha: f32
			for f in 0 ..< 300 {
				now = time.tick_add(now, FRAME)
				ui_frame_requests_reset()
				app.redraw = false
				if leave && f == 20 do prompt_rails_reset() // the pointer left the window, the rail lit
				due := prompt_rails_tick(now)
				alpha = prompt_rail_update(v, now) // what a draw reads
				if alpha > RAIL_REST_ALPHA do awake_frames += 1
				if due || app.redraw || ui_wants_frame() {
					asked += 1
					if f >= 200 do late += 1
				} else if alpha > RAIL_REST_ALPHA && alpha < 1 do unasked += 1 // mid-fade, no next frame
			}
			what := fmt.tprintf("reduce motion %v, leave %v", reduce, leave)
			testing.expectf(t, alpha == RAIL_REST_ALPHA && late == 0 && unasked == 0, "%s: at rest at the end (%v), no late frames (%d), none missing mid-fade (%d)", what, alpha, late, unasked)
			testing.expectf(t, awake_frames > 0 && awake_frames < (leave ? 40 : 150), "%s: lit for %d frames, then at rest", what, awake_frames)
			if reduce && !leave do testing.expectf(t, asked == 1, "%s: frames asked for: %d (one: the fade back)", what, asked)
			else do testing.expectf(t, asked >= 1 && asked <= most, "%s: frames asked for: %d (1..%d)", what, asked, most)
		}
	}
}

// The dot under the pointer is the nearest one within half the gap, whatever the gap (many marks
// close together): a sweep down the rail against that definition.
@(test)
prompt_rail_hit_nearest :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, _, _ := pr_rail(t, &p)
	keep := v.prompts
	defer v.prompts = keep
	checked, wrong := 0, 0
	for n in ([]int{2, 3, 7, 40, 120}) {
		fake := make([dynamic]View_Prompt, n, context.temp_allocator)
		v.prompts = fake
		for h in ([]f32{120, 200, 400, 900}) {
			v.h = h
			_, y0, gap := rail_geom(v)
			half := max(gap / 2, f32(RAIL_DOT_HOVER) / 2)
			for y := v.y; y < v.y + v.h; y += 0.25 {
				want := -1
				best := max(f32)
				for i in 0 ..< n do if d := abs(y - (y0 + f32(i) * gap)); d < best {
					best, want = d, i
				}
				if best > half do want = -1
				got := rail_hit(v, cx, y)
				checked += 1
				// a point halfway between two dots may go either way
				if got != want && !(want >= 0 && got >= 0 && abs(abs(y - (y0 + f32(got) * gap)) - best) < 0.01) {
					if wrong < 5 do testing.expectf(t, false, "%d marks, %v pt: y %v hits %d, the nearest is %d (gap %v)", n, h, y, got, want, gap)
					wrong += 1
				}
			}
		}
	}
	testing.expectf(t, wrong == 0 && checked > 1000, "%d of %d points hit another dot", wrong, checked)
}

// A hovered dot lets go when the pointer moves anywhere off it (another pane, the sidebar's tree),
// at the move, so the next layout draws no card; a draw is asked for.
@(test)
prompt_rail_hover_lets_go :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, y0, gap := pr_rail(t, &p)
	mv := pr_ev(.MOUSE_MOVE, cx, y0 + gap)
	prompt_rail_event(v, &mv)
	testing.expect(t, v.rail.hover == 1 && prompt_rail_card_view([]^Term_View{v}) == v, "hovered: its card")
	prompt_rails_pointer(cx, y0 + gap) // still on it
	testing.expect(t, v.rail.hover == 1, "on the dot: kept")
	app.redraw = false
	prompt_rails_pointer(v.x + v.w + 200, y0) // into another pane, or the tree: no event reaches v
	testing.expect(t, v.rail.hover == -1 && app.redraw && prompt_rail_card_view([]^Term_View{v}) == nil, "left: no card, a draw asked for")
}

// A draw resolves each mark's row from its tracked reference once.
@(test)
prompt_rail_rows_once_a_draw :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	v, _, _, _, _ := pr_rail(t, &p)
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	n0 := rail_rows_resolved
	rows, cur := rail_rows(v, sb)
	testing.expectf(t, rail_rows_resolved - n0 == len(v.prompts) && len(rows) == 3 && cur == 2, "%d resolved for %d marks (current %d)", rail_rows_resolved - n0, len(v.prompts), cur)
}

// A reattach's list comes while the snapshot's history is still decoding: applying it decodes
// nothing more (no freeze on a tab switch); the mark in what is decoded is placed at once, the one
// above it waits and lands on its row when the decoder ends.
@(test)
prompt_view_waits_for_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	v := term_view_of(PR_TAB)
	pr_prompt(t, &p, 2)
	for i in 0 ..< 20000 do pr_write(&p, fmt.tprintf("filler line %d of the long answer\r\n", i))
	pr_prompt(t, &p, 2)
	pr_pump(t, &p, core.PROMPT_SETTLE)
	testing.expect(t, pr_agree(t, &p, "attached") == 2, "both placed")
	term_view_detach(v)
	v = term_view_of(PR_TAB) // a snapshot, then the list
	testing.expect(t, v.rail.applied == 1, "the list came with the snapshot")
	testing.expect(t, v.dec != nil, "applying it did not decode the whole history")
	waiting := 0
	for m in v.prompts do if m.wait > 0 do waiting += 1
	testing.expectf(t, len(v.prompts) == 2 && waiting == 1 && v.prompts[1].ref != nil, "the newer placed, the older waits (%d waiting)", waiting)
	term_view_history_finish(v) // the decoder's steps (term_views_tick, a page a frame)
	testing.expect(t, pr_agree(t, &p, "decoded") == 2, "both on their rows once decoded")
}

// The hover card does not show over what covers the panes (a menu, the palette, Settings, a
// dialog), as the rail's events do not reach it then.
@(test)
prompt_rail_card_hidden_over_overlay :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, y0, gap := pr_rail(t, &p)
	mv := pr_ev(.MOUSE_MOVE, cx, y0 + gap)
	prompt_rail_event(v, &mv)
	views := []^Term_View{v}
	testing.expect(t, prompt_rail_card_view(views) == v, "hovered: its card")
	ed_outline.open = true
	testing.expect(t, prompt_rail_card_view(views) == nil, "covered: no card")
	ed_outline.open = false
}

// The wheel over the rail: one prompt per wheel notch (however far each says it went), one per
// trackpad gesture (its momentum coasts on nothing), and a sideways scroll is the terminal's.
@(test)
prompt_rail_wheel_steps :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v, _, cx, y0, _ := pr_rail(t, &p)
	e := pr_ev(.MOUSE_SCROLL, cx, y0)
	// a trackpad gesture up: began, 20 changes, ended, 30 momentum events
	j0 := v.rail.jumps
	g := Native_Scroll_Info{valid = true, precise = true, delta_y = 4, phase = NATIVE_SCROLL_PHASE_BEGAN}
	testing.expect(t, prompt_rail_scroll(v, &e, g), "the gesture is the rail's")
	g.phase = NATIVE_SCROLL_PHASE_CHANGED
	for _ in 0 ..< 20 do prompt_rail_scroll(v, &e, g)
	g.phase = NATIVE_SCROLL_PHASE_ENDED
	prompt_rail_scroll(v, &e, g)
	g.phase = NATIVE_SCROLL_PHASE_NONE
	g.momentum_phase = NATIVE_SCROLL_PHASE_CHANGED
	for _ in 0 ..< 30 do testing.expect(t, prompt_rail_scroll(v, &e, g), "momentum: taken, no step")
	testing.expectf(t, v.rail.jumps - j0 == 1, "one gesture, one prompt: %d", v.rail.jumps - j0)
	// a gesture ending with a zero delta, the next one beginning with one: it steps again
	g = Native_Scroll_Info{valid = true, precise = true, delta_y = 4, phase = NATIVE_SCROLL_PHASE_CHANGED}
	j0 = v.rail.jumps
	for _ in 0 ..< 5 do prompt_rail_scroll(v, &e, g)
	prompt_rail_scroll(v, &e, {valid = true, precise = true, phase = NATIVE_SCROLL_PHASE_ENDED})
	prompt_rail_scroll(v, &e, {valid = true, precise = true, phase = NATIVE_SCROLL_PHASE_MAY_BEGIN})
	g.delta_y = -4 // back down
	for _ in 0 ..< 5 do prompt_rail_scroll(v, &e, g)
	prompt_rail_scroll(v, &e, {valid = true, precise = true, phase = NATIVE_SCROLL_PHASE_ENDED})
	testing.expectf(t, v.rail.jumps - j0 == 2, "two gestures, zero-delta phases between: %d prompts", v.rail.jumps - j0)
	// a wheel: one prompt per notch, even a fast one
	j0 = v.rail.jumps
	e.scroll_y = 3
	testing.expect(t, prompt_rail_scroll(v, &e, {}), "a notch up")
	testing.expectf(t, v.rail.jumps - j0 == 1, "a fast notch is one prompt: %d", v.rail.jumps - j0)
	// sideways: the terminal's
	side := pr_ev(.MOUSE_SCROLL, cx, y0)
	side.scroll_x = 3
	testing.expect(t, !prompt_rail_scroll(v, &side, {}), "a sideways wheel")
	testing.expect(t, !prompt_rail_scroll(v, &side, {valid = true, precise = true, delta_x = 6, phase = NATIVE_SCROLL_PHASE_CHANGED}), "a sideways swipe")
}

// One prompt is a dot (the rail shows from the first), and marks the core placed from the
// history (prompt_backfill) reach the window's copy as live ones do: on the same rows, clickable.
@(test)
prompt_rail_one_and_history :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	p := pr_begin(60, 10)
	defer pr_end(&p)
	dpi := app.dpi
	defer app.dpi = dpi
	app.dpi = 1
	v := term_view_of(PR_TAB)
	v.x, v.y, v.w, v.h = 0, 0, 60 * 8 + 2 * TERM_PAD, 10 * 16 + 2 * TERM_PAD
	text := pr_prompt(t, &p, 20)
	pr_pump(t, &p, core.PROMPT_SETTLE)
	core.term_streams_flush()
	testing.expectf(t, len(v.prompts) == 1 && prompt_rail_shown(v), "one prompt: shown (%d)", len(v.prompts))
	d := prompt_rail_dot(v, 0)
	testing.expect(t, pr_press(v, d.x, d.y), "its dot is the rail's")
	sb: gh.Scrollbar
	gh.terminal_get(v.gt, .Scrollbar, &sb)
	testing.expectf(t, strings.has_prefix(core.gt_row_text(v.gt, int(sb.offset) + core.PROMPT_TOP_MARGIN), fmt.tprintf("> %s", text)) || sb.offset == 0, "the click jumped to it")
	// two prompts drawn before (a resumed conversation), placed from the history
	pr_write(&p, "> an earlier prompt from the history\r\n  its answer\r\n> another one from before\r\n  answer\r\n")
	hist := []core.Prompt_History{{text = "an earlier prompt from the history", counted = true}, {text = "another one from before", counted = true}}
	got, _ := core.prompt_backfill(&p.tm.prompts, p.tm.gt, hist, echo = true)
	pr_pump(t, &p)
	testing.expectf(t, got == 2 && len(p.tm.prompts.list) == 3, "placed: %d", got)
	testing.expectf(t, pr_agree(t, &p, "after the backfill") == 3, "the window's copy has all three, on the core's rows")
	testing.expectf(t, len(v.prompts) == 3 && v.prompts[1].text == "an earlier prompt from the history", "in order: %v", len(v.prompts))
}
