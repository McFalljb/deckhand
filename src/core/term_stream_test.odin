package core

// Terminal streams (term_stream.odin): what a window's copy of a terminal is fed, against the
// core's own terminal. The window here is the least one that keeps a copy (Tv): it takes the
// snapshot, the DATA and the RESIZEs as the messages say, and is compared by screen hash (never by
// snapshot bytes). The terminals run no process: their "program output" is written with
// term_vt_write, as term_pump does.

import "base:runtime"
import "core:c"
import "core:encoding/endian"
import "core:encoding/json"
import "core:fmt"
import "core:math/rand"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import cw "../corewire"
import gh "../ghostty"

@(private = "file")
TV_TAB :: u64(77001)
@(private = "file")
TV_CHECK_ROWS :: 2000 // the newest rows (a 20 MiB scrollback would take seconds)

@(private = "file")
Tv :: struct {
	end:       cw.Mem_End,
	channel:   u32, // 0: not attached
	gt:        gh.Terminal, // nil until a snapshot came
	offset:    u64, // the stream offset gt has parsed up to
	cols:      u16,
	stale:     bool, // a RESIZE came at another offset than ours
	closed:    bool, // CLOSE: its terminal went
	scrolls:   int, // term.scroll messages
	error:     bool, // term.attached said there is no such terminal
	strays:    int, // term.attached for another tab, or while attached: not taken
	no_credit: bool, // it has stopped reading: takes DATA, never sends CREDIT
}
@(private = "file")
tv: Tv

@(private = "file")
tv_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(tv.end, context.temp_allocator)
		if err != .None do return
		if f.channel == cw.JSON_CHANNEL {
			v, _ := json.parse(f.payload, .JSON, true, context.temp_allocator)
			obj, _ := v.(json.Object)
			ch := u32(obj["channel"].(json.Integer) or_else 0)
			switch obj["type"].(json.String) or_else "" {
			case "term.attached": // as the window's (term_view_json): its own tab's, while it has no channel
				if u64(obj["tab_id"].(json.Integer) or_else 0) != TV_TAB || tv.channel != 0 do tv.strays += 1
				else do tv.channel, tv.error = ch, "error" in obj
			case "term.scroll":   if ch == tv.channel do tv.scrolls += 1
			}
			continue
		}
		if f.channel != tv.channel do continue // detached: what was still on its way
		switch cw.Kind(f.kind) {
		case .Snapshot:
			meta, _, uerr := snapshot_unpack(f.payload)
			gt, _, derr := snapshot_decode(f.payload)
			assert(uerr == .None && derr == .None, "a snapshot the window cannot read")
			if tv.gt != nil do gh.terminal_free(tv.gt)
			tv.gt, tv.offset, tv.stale = gt, meta.offset, false
			gh.terminal_get(tv.gt, .Cols, &tv.cols)
		case .Data:
			assert(len(f.payload) <= STREAM_DATA_MAX)
			gh.terminal_vt_write(tv.gt, raw_data(f.payload), len(f.payload))
			tv.offset += u64(len(f.payload))
			if !tv.no_credit do tv_credit(len(f.payload))
		case .Resize:
			r: struct {offset: u64, cols, rows: u16, xpixel, ypixel: u32}
			assert(json.unmarshal(f.payload, &r, .JSON, context.temp_allocator) == nil)
			if r.offset != tv.offset do tv.stale = true
			gh.terminal_resize(tv.gt, r.cols, r.rows, r.xpixel / u32(r.cols), r.ypixel / u32(r.rows))
			tv.cols = r.cols
		case .Close:
			tv.closed, tv.channel = true, 0
		case .Credit, .Focus: // the window's to send
		}
	}
}

@(private = "file")
tv_send :: proc(kind: cw.Kind, payload: []u8, channel := max(u32)) {
	cw.mem_send(tv.end, channel == max(u32) ? tv.channel : channel, kind, payload)
}
@(private = "file")
tv_credit :: proc(n: int) {
	credit: [4]u8
	endian.put_u32(credit[:], .Little, u32(n))
	tv_send(.Credit, credit[:])
}
@(private = "file")
tv_json :: proc(text: string) {
	tv_send(.Data, transmute([]u8)text, cw.JSON_CHANNEL)
	window_link_pump()
}
@(private = "file")
tv_attach :: proc(tab_id := TV_TAB) {tv_json(fmt.tprintf(`{{"v":1,"type":"term.attach","id":"t","tab_id":%d,"history_lines":0}}`, tab_id))}
@(private = "file")
tv_detach :: proc() {
	if tv.channel != 0 do tv_json(fmt.tprintf(`{{"v":1,"type":"term.detach","channel":%d}}`, tv.channel))
	if tv.gt != nil do gh.terminal_free(tv.gt)
	tv.channel, tv.gt = 0, nil
}

// The window attached, and a terminal for it to show.
@(private = "file")
tv_begin :: proc(cols: u16 = 80, rows: u16 = 24) -> ^Term {
	tk_reset()
	app_context = context
	tv = {}
	ok: bool
	tv.end, ok = core_attach_window(tv_on_frames)
	assert(ok, "attach")
	tm := new(Term)
	assert(term_init(tm, cols, rows))
	tm.cell = {8, 16}
	terms[TV_TAB] = tm
	return tm
}
@(private = "file")
tv_end :: proc(tm: ^Term) {
	tv_detach()
	core_detach_window()
	delete_key(&terms, TV_TAB)
	term_free(tm)
	free(tm)
	tv = {}
}

@(private = "file")
tv_write :: proc(tm: ^Term, s: string) {term_vt_write(tm, transmute([]u8)s)}

// The window's copy is at the core's offset and has its screen (the newest `rows` rows; 0: all of
// the scrollback), once what waits is sent.
@(private = "file")
tv_same :: proc(t: ^testing.T, tm: ^Term, what: string, rows := 0, loc := #caller_location) -> bool {
	term_streams_flush()
	if !testing.expectf(t, tv.gt != nil, "%s: no window copy", what, loc = loc) do return false
	if !testing.expectf(t, tv.offset == tm.offset && !tv.stale, "%s: window at offset %d (stale %v), core at %d", what, tv.offset, tv.stale, tm.offset, loc = loc) do return false
	a, _ := screen_hash(tm.gt, rows)
	b, _ := screen_hash(tv.gt, rows)
	return testing.expectf(t, a == b, "%s: another screen", what, loc = loc)
}

// Every corpus case streamed in random chunks, with resizes at random offsets, attaches and
// detaches at random points, the stream flushed at random points: the window's copy equals the
// core's terminal at the end and at every check.
@(test)
term_stream_determinism :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	resizes, reattaches, checks := 0, 0, 0
	for cs, ci in snap_corpus() do for seed in 0 ..< u64(4) {
		tm := tv_begin(cs.cols, cs.rows)
		st := rand.create(seed * 7919 + u64(ci))
		gen := rand.default_random_generator(&st)
		tv_attach()
		for ev in cs.events do switch e in ev {
		case Snap_Resize:
			term_resize(tm, e.cols, e.rows, 8, 16)
		case string:
			for i := 0; i < len(e); {
				n := min(1 + rand.int_max(rand.int_max(2, gen) == 0 ? 4 : 2048, gen), len(e) - i)
				tv_write(tm, e[i:i + n])
				i += n
				switch rand.int_max(40, gen) {
				case 0: // mid-stream, even mid-escape: the copy follows at this offset
					term_resize(tm, u16(20 + rand.int_max(100, gen)), u16(5 + rand.int_max(40, gen)), 8, 16)
					resizes += 1
				case 1:
					term_streams_flush()
				case 2: // hidden, then shown again: a fresh snapshot
					if tv.channel != 0 do tv_detach()
					else {
						tv_attach()
						reattaches += 1
					}
				case 3:
					if tv.channel != 0 {
						tv_same(t, tm, fmt.tprintf("%s seed %d mid-stream", cs.name, seed))
						checks += 1
					}
				}
			}
		}
		if tv.channel == 0 do tv_attach()
		tv_same(t, tm, fmt.tprintf("%s seed %d", cs.name, seed))
		tv_end(tm)
	}
	testing.expectf(t, resizes > 0 && reattaches > 0 && checks > 0, "sometimes: %d resizes, %d reattaches, %d checks", resizes, reattaches, checks)
}

// A window that stops taking DATA: the core sends STREAM_CREDIT, holds the rest, and past
// STREAM_BEHIND_MAX sends a fresh snapshot instead (exempt from credit). A resize while DATA
// waits is sent after exactly the bytes before it.
@(test)
term_stream_credit_exhausted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(80, 24)
	defer tv_end(tm)
	tv_attach()
	s := term_streams()[0]
	testing.expect_value(t, s.snapshots, 1)
	tv.no_credit = true
	line := strings.repeat("x", 99, context.temp_allocator)
	for i in 0 ..< 3000 do tv_write(tm, fmt.tprintf("%s %05d\r\n", line, i)) // ~315 KB
	term_streams_flush()
	testing.expect_value(t, int(s.sent), STREAM_CREDIT) // the credit, no more
	testing.expect_value(t, tv.offset, u64(STREAM_CREDIT))
	term_resize(tm, 60, 20, 8, 16) // waits behind the held DATA
	tv_write(tm, "after the resize\r\n")
	term_streams_flush()
	testing.expect_value(t, tv.cols, u16(80)) // not yet: its bytes are not there
	// the window takes it all again: the rest, then the resize at its offset
	tv.no_credit = false
	tv_credit(STREAM_CREDIT)
	window_link_pump()
	tv_same(t, tm, "after credit")
	testing.expect_value(t, tv.cols, u16(60))
	testing.expect_value(t, s.snapshots, 1)
	// stopped again, and over STREAM_BEHIND_MAX: a snapshot instead of the bytes
	tv.no_credit = true
	big := strings.repeat("y", 1023, context.temp_allocator)
	for i in 0 ..< 5000 do tv_write(tm, fmt.tprintf("%s\n", big)) // 5 MB
	term_streams_flush()
	testing.expectf(t, s.snapshots >= 2, "a fresh snapshot (%d)", s.snapshots)
	tv_same(t, tm, "from the snapshot", 200)
}

// Detached, nothing is streamed; attached again, a snapshot brings the copy up to date, as a new
// terminal under the stream does (term_start's). A terminal that goes closes its channel, and a
// tab without one refuses the attach.
@(test)
term_stream_detach_reattach :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(40, 10)
	defer tv_end(tm)
	tv_write(tm, "\x1b[31mred\x1b[0m before\r\n")
	tv_attach()
	tv_same(t, tm, "attached")
	tv_detach()
	testing.expect_value(t, len(term_streams()), 0)
	tv_write(tm, "while hidden \x1b[1mbold\x1b[0m\r\n")
	term_resize(tm, 50, 12, 8, 16)
	tv_attach()
	tv_same(t, tm, "reattached")
	gh.terminal_free(tm.gt)
	term_new_gt(tm)
	tv_write(tm, "a new process\r\n")
	tv_same(t, tm, "new terminal")
	term_stream_term_gone(tm)
	testing.expect(t, tv.closed && len(term_streams()) == 0, "CLOSE")
	delete_key(&terms, TV_TAB)
	tv_attach()
	testing.expect(t, tv.error && len(term_streams()) == 0, "no such terminal")
	terms[TV_TAB] = tm
}

// The answer to an attach names the tab asked for: one for another tab, its terminal there or not,
// is not this copy's, and neither are its frames.
@(test)
term_stream_attached_names_its_tab :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(40, 10)
	defer tv_end(tm)
	other := new(Term)
	testing.expect(t, term_init(other, 40, 10))
	terms[TV_TAB + 1] = other
	defer {
		term_free(other) // its stream goes with it
		delete_key(&terms, TV_TAB + 1)
		free(other)
	}
	tv_write(tm, "mine\r\n")
	tv_write(other, "another tab's\r\n")
	tv_attach(TV_TAB + 1)
	testing.expect_value(t, len(term_streams()), 1)
	testing.expect(t, tv.strays == 1 && tv.channel == 0 && tv.gt == nil, "another tab's channel is not taken")
	tv_attach(TV_TAB + 2)
	testing.expect(t, tv.strays == 2 && !tv.error, "nor another tab's error")
	tv_attach()
	testing.expect_value(t, tv.strays, 2)
	tv_write(other, "more of another tab's\r\n")
	tv_same(t, tm, "its own tab")
	for s in term_streams() do testing.expect_value(t, s.tab_id == TV_TAB, s.channel == tv.channel)
}

// The window goes while its terminal streams (its link is lost: no term.detach came), and another
// one attaches: the old stream ended with the link, and a new one brings the copy up to date.
@(test)
term_stream_window_lost_then_attach :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(60, 10)
	defer tv_end(tm)
	tv_write(tm, "before the loss\r\n")
	tv_attach()
	tv_same(t, tm, "attached")
	testing.expect_value(t, len(term_streams()), 1)
	old := tv.channel
	core_detach_window()
	testing.expect_value(t, len(term_streams()), 0)
	gh.terminal_free(tv.gt) // the copy goes with its window
	tv = {}
	tv_write(tm, "while no window is there\r\n")
	term_resize(tm, 50, 12, 8, 16)
	ok: bool
	tv.end, ok = core_attach_window(tv_on_frames)
	if !testing.expect(t, ok, "attached again") do return
	tv_attach()
	testing.expect(t, tv.channel != 0 && tv.channel != old, "a channel of its own")
	tv_same(t, tm, "reattached")
	tv_write(tm, "live after the attach\r\n") // streamed on the new channel, not frozen
	tv_same(t, tm, "live")
	testing.expect_value(t, len(term_streams()), 1)
	testing.expect_value(t, term_streams()[0].snapshots, 1) // the live output came as DATA
	testing.expect(t, strings.contains(tk_screen_text(tv.gt), "live after the attach"))
}

// Scrollback of 20,000 coloured rows.
@(private = "file")
tv_long :: proc(tm: ^Term) {
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 20_000 do fmt.sbprintf(&b, "\x1b[38;2;%d;%d;%dmrow %06d %s\x1b[0m\r\n", i % 256, (i * 7) % 256, (i * 13) % 256, i, strings.repeat("z", 100, context.temp_allocator))
	tv_write(tm, strings.to_string(b))
}

// A snapshot over the frame limit is cut, oldest scrollback first, until it fits; too large with
// even a little scrollback, it is the screen alone (never nothing).
@(test)
term_stream_snapshot_fits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(120, 30)
	defer tv_end(tm)
	tv_long(tm)
	size :: proc(t: ^testing.T, gt: gh.Terminal) -> int {
		blob, _, err := snapshot_encode(gt, {}, {SNAPSHOT_GHOSTSNP}, allocator = context.temp_allocator)
		testing.expect_value(t, err, Snapshot_Error.None)
		return len(blob)
	}
	clone, ok := gt_clone(tm.gt)
	if !testing.expect(t, ok) do return
	none: uint = 0
	gh.terminal_set(clone, .Scrollback_Max_Bytes, &none)
	screen := size(t, clone)
	gh.terminal_free(clone)
	for limit, i in ([]int{size(t, tm.gt) / 3, screen + 256}) {
		cut, err := snapshot_encode_fit(tm.gt, {}, limit)
		testing.expect_value(t, err, Snapshot_Error.None)
		testing.expectf(t, len(cut) <= limit, "%d bytes over the limit %d", len(cut), limit)
		gt, _, derr := snapshot_decode(cut)
		if !testing.expect_value(t, derr, Snapshot_Error.None) || gt == nil do return
		defer gh.terminal_free(gt)
		testing.expect_value(t, tk_screen_text(gt), tk_screen_text(tm.gt)) // the screen itself is whole
		h1, h2: c.size_t
		gh.terminal_get(tm.gt, .Scrollback_Rows, &h1)
		gh.terminal_get(gt, .Scrollback_Rows, &h2)
		if i == 0 do testing.expectf(t, h2 > 0 && h2 < h1, "history cut, not dropped: %d of %d rows", h2, h1)
	}
}

// A pipe in the program's PTY's place: what the core writes to the program.
@(private = "file")
tv_pty :: proc(tm: ^Term) -> (read_end: posix.FD) {
	fds: [2]posix.FD
	posix.pipe(&fds)
	posix.fcntl(fds[0], .SETFL, posix.O_NONBLOCK)
	tm.pty.fd, tm.running = i32(fds[1]), true // closed by term_free
	return fds[0]
}
@(private = "file")
tv_typed :: proc(fd: posix.FD) -> string {
	buf: [256]u8
	n := posix.read(fd, &buf[0], len(buf))
	return strings.clone(string(buf[:max(n, 0)]), context.temp_allocator)
}

// Input and focus go back on the stream: the core writes them to the program's PTY (focus only if
// the program asked). A paste the core typed tells the window to scroll down, after what came before.
@(test)
term_stream_input_focus_scroll :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(40, 5)
	defer tv_end(tm)
	fd := tv_pty(tm)
	defer posix.close(fd)
	tv_attach()
	focus :: proc(on: bool) {
		b := [1]u8{on ? 1 : 0}
		tv_send(.Focus, b[:])
		window_link_pump()
	}
	tv_send(.Data, transmute([]u8)string("\x1b[D"))
	focus(true)
	testing.expect_value(t, tv_typed(fd), "\x1b[D") // no focus report: not asked for
	tv_write(tm, "\x1b[?1004h")
	focus(false)
	focus(true)
	testing.expect_value(t, tv_typed(fd), "\x1b[O\x1b[I")
	tv_write(tm, "before the paste\r\n")
	term_paste(tm, "pasted")
	term_scroll_to_bottom(tm)
	testing.expect(t, tv.scrolls > 0 && tv.offset == tm.offset, "told to scroll, after the output before it")
	testing.expect_value(t, tv_typed(fd), "pasted")
}

// Attachment is read-only for a paired browser or hub observing Setup. Even focus reports must not
// write to its PTY. Ordinary tabs stay interactive.
@(test)
term_stream_setup_local_input :: proc(t: ^testing.T) {
	when TEST_HOOKS {
		context.allocator = runtime.heap_allocator()
		tm := tv_begin(40, 5)
		defer tv_end(tm)
		old := harness_run
		defer harness_run = old
		l := window_link_swap_for_test(nil)
		window_link_swap_for_test(l)
		defer {l.web, l.hub = false, false}
		fd := tv_pty(tm)
		defer posix.close(fd)
		tv_write(tm, "\x1b[?1004h")
		for client, i in ([]string{"web", "hub", "macos", "tab"}) {
			l.web, l.hub = client == "web" || client == "tab", client == "hub"
			harness_run = {term_id = client == "tab" ? 0 : TV_TAB, status = .Running}
			tv_attach()
			if !testing.expect(t, tv.gt != nil, "can observe the install") do return
			on := [1]u8{1}
			tv_send(.Data, transmute([]u8)string("x"))
			tv_send(.Focus, on[:])
			tv_json(fmt.tprintf(`{{"v":1,"type":"term.resize","tab_id":%d,"cols":%d,"rows":5,"cell_w":8,"cell_h":16}}`, TV_TAB, 50 + i))
			allowed := client == "macos" || client == "tab"
			testing.expect_value(t, tv_typed(fd), allowed ? "x\x1b[I" : "")
			testing.expect_value(t, tm.cols, allowed ? u16(50 + i) : u16(40))
			tv_detach()
		}
	}
}

// Past the scrollback limit (TERM_SCROLLBACK_MAX), both copies drop their oldest rows: the same
// rows (how many of the oldest each keeps may differ by a page: screen_hash).
@(test)
term_stream_scrollback_limit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(120, 40)
	defer tv_end(tm)
	tv_write(tm, "first\r\n")
	tv_attach()
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 400_000 do fmt.sbprintf(&b, "\x1b[3%dm%06d\x1b[0m \x1b[1mbold\x1b[22m text %s \x1b[38;5;%dmcolour\x1b[0m\r\n", i % 8, i, strings.repeat("w", i % 40, context.temp_allocator), i % 256)
	s := strings.to_string(b)
	for i := 0; i < len(s); i += 65536 do tv_write(tm, s[i:min(i + 65536, len(s))])
	tv_same(t, tm, "past the limit", TV_CHECK_ROWS)
	h1, h2: c.size_t
	gh.terminal_get(tm.gt, .Scrollback_Rows, &h1)
	gh.terminal_get(tv.gt, .Scrollback_Rows, &h2)
	testing.expectf(t, h1 < 400_000 && abs(int(h1) - int(h2)) <= 1000, "scrollback depths %d and %d", h1, h2)
}

// A snapshot that cannot be made backs off (not every tick), and comes once it can. A RESIZE the
// link refuses is never lost: a snapshot follows instead.
@(test)
term_stream_failures_recover :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tm := tv_begin(80, 24)
	defer tv_end(tm)
	defer stream_snap_limit = 0
	tv_write(tm, "hello\r\n")
	stream_snap_limit = 10 // nothing fits
	tv_attach()
	testing.expect(t, tv.channel != 0 && tv.gt == nil, "attached, no copy yet")
	s := term_streams()[0]
	for _ in 0 ..< 20 do term_streams_flush()
	testing.expectf(t, s.snap_retries <= 2, "backed off: %d tries", s.snap_retries)
	at, due := term_stream_retry_at()
	testing.expect(t, due && time.tick_diff(time.tick_now(), at) <= STREAM_SNAP_BACKOFF_MAX, "a loop knows when to try again")
	stream_snap_limit = 0
	term_streams_flush(retry_now = true)
	tv_same(t, tm, "after the back-off")
	cw.mem_close(tv.end)
	term_resize(tm, 60, 20, 8, 16)
	term_streams_flush()
	testing.expect(t, s.need_snap, "a snapshot replaces the lost RESIZE")
}
