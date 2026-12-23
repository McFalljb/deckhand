package core

// The session holder's app side (holder_client.odin, holder_adopt.odin, holder_recover.odin,
// holder_restart.odin): pure rules, handshake/trust refusals, socket liveness, adoption, recovery,
// rejoin/upgrade concurrency races, foreground busy checks, and INPUT_IF_IDLE guarding.
// No real holder runs here (holder_test_allowed stays false outside tests using Fake_Holder).

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import gh "../ghostty"
import hw "../holderwire"
import "../trust"

@(private = "file")
SEND_TIMEOUT_LOST :: 50 * time.Millisecond

@(private = "file")
RECHECKS_NOW :: [len(HOLDER_RECHECKS)]time.Duration{}

@(private = "file")
FG_UNKNOWN :: "this tab's state is not known yet (the session holder has not answered); try again in a moment"

@(private = "file")
FG_BUSY :: "a program is running in this tab; control callers type only at a shell prompt"

@(private = "file")
BRACKETED :: "\x1b[?2004h"

// ---- Structural invariant (Rule 1: pure read-only, zero disk I/O, temp scratch only) ----

@(private = "file")
hc_check :: proc(t: ^testing.T, check_tabs := false, loc := #caller_location) {
	sync.lock(&hc.wmu)
	defer sync.unlock(&hc.wmu)
	sync.lock(&hc.mu)
	defer sync.unlock(&hc.mu)

	upgrading := sync.atomic_load(&hc.upgrading)
	rejoining := sync.atomic_load(&hc.rejoining)
	lost := sync.atomic_load(&hc.lost)
	testing.expect(t, !(upgrading && rejoining), "hc.upgrading and hc.rejoining simultaneously set", loc = loc)
	testing.expect(t, !(hc.on && lost), "hc.on and hc.lost simultaneously set", loc = loc)
	testing.expectf(t, hc.successor_len >= 0 && hc.successor_len <= len(hc.successor), "bad successor_len %d", hc.successor_len, loc = loc)
	if !upgrading && !rejoining {
		testing.expectf(t, len(hc.pending) == 0, "pending frames (%d bytes) outside upgrade/rejoin", len(hc.pending), loc = loc)
	}
	if hc.on && hc.fd >= 0 {
		testing.expect(t, hc.instance != "" && hc.path != "" && hc.pid > 0 && hc.next_id >= 1, "attached hc missing identity", loc = loc)
		testing.expect(t, hc.rx.buf.allocator.procedure == runtime.heap_allocator_proc, "hc.rx not pinned to heap allocator", loc = loc)
	}
	for id, h in hc.held {
		testing.expectf(t, id != 0 && h != nil && h.id == id, "held map entry mismatch id=%d", id, loc = loc)
		if h == nil do continue
		testing.expectf(t, !(h.claimed && h.kept), "held %d both claimed and kept", id, loc = loc)
		if h.kept do testing.expectf(t, len(h.buf) == 0 && h.tail_len == 0, "kept held %d retained output buf=%d tail=%d", id, len(h.buf), h.tail_len, loc = loc)
		testing.expectf(t, h.tail_len >= 0 && h.tail_len <= len(h.buf), "held %d bad tail_len=%d buf=%d", id, h.tail_len, len(h.buf), loc = loc)
		testing.expectf(t, h.tail_start <= h.next, "held %d tail_start %d > next %d", id, h.tail_start, h.next, loc = loc)
		if lost && !hc.handed do testing.expectf(t, h.eof, "lost holder left held %d non-eof", id, loc = loc)
		if !upgrading && !rejoining do testing.expectf(t, !hc.released[id], "held %d also in hc.released", id, loc = loc)
	}
	if check_tabs {
		seen_held := make(map[u32]bool, len(terms), context.temp_allocator)
		for _, x in terms {
			if x == nil || x.pty.held == 0 do continue
			testing.expectf(t, !(x.pty.held in seen_held), "duplicate Term pty.held %d", x.pty.held, loc = loc)
			seen_held[x.pty.held] = true
			if x.running do testing.expectf(t, x.pty.fd == -1, "running held Term %d still has local fd %d", x.pty.held, x.pty.fd, loc = loc)
		}
		seen_away := make(map[u32]bool, 8, context.temp_allocator)
		for s in state.open_sessions do for tab in s.tabs {
			if tab.held_away == 0 do continue
			testing.expectf(t, !(tab.held_away in seen_away), "duplicate tab.held_away %d", tab.held_away, loc = loc)
			seen_away[tab.held_away] = true
		}
	}
}

// ---- Composable LIFO testing.cleanup fixtures ----

@(private = "file")
Hc_Globals :: struct {
	send_timeout:  time.Duration,
	rechecks:      [len(HOLDER_RECHECKS)]time.Duration,
	quit_wait:     time.Duration,
	pi_override:   string,
	keep_sessions: bool,
	orig_alloc:    runtime.Allocator,
}

@(private = "file")
Hc_Fake_Wrap :: struct {
	t:    ^testing.T,
	f:    Fake_Holder,
	home: string,
	live: bool,
}

@(private = "file")
Hc_Dir_Clean :: struct {
	path: string,
}

@(private = "file")
hc_clear_terms :: proc() {
	for _, x in terms {
		x.pty.held, x.running = 0, false // never send RELEASE or kill from test teardown
		term_free(x)
		free(x, runtime.heap_allocator())
	}
	clear(&terms)
}

@(private = "file")
hc_begin :: proc(t: ^testing.T, heap := true) -> runtime.Allocator {
	// Registered FIRST so temp_allocator outlives all later LIFO cleanups.
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	g := new(Hc_Globals, runtime.heap_allocator())
	g^ = {
		send_timeout  = holder_send_timeout,
		rechecks      = HOLDER_RECHECKS,
		quit_wait     = holder_quit_upgrade_wait,
		pi_override   = pi_integration_override,
		keep_sessions = state.settings.keep_sessions,
		orig_alloc    = context.allocator,
	}
	testing.cleanup(t, proc(p: rawptr) {
		g := (^Hc_Globals)(p)
		context.allocator = runtime.heap_allocator()
		hc_race_hooks_clear()
		when TEST_HOOKS do core_handover_quit_set(false)
		hc_clear_terms()
		holder_client_forget()
		delete(held_holder)
		held_holder = ""
		holder_send_timeout = g.send_timeout
		HOLDER_RECHECKS = g.rechecks
		holder_quit_upgrade_wait = g.quit_wait
		if pi_integration_override != g.pi_override {
			pi_integration_override = g.pi_override
			pi_integration_forget()
		}
		state.settings.keep_sessions = g.keep_sessions
		context.allocator = g.orig_alloc
		free(g, runtime.heap_allocator())
	}, g)
	return heap ? runtime.heap_allocator() : context.allocator
}

@(private = "file")
hc_fake_new :: proc(t: ^testing.T, cfg: Fake_Holder, keep := true) -> ^Hc_Fake_Wrap {
	w := new(Hc_Fake_Wrap, runtime.heap_allocator())
	w.t = t
	w.f = cfg
	fake_holder_start(t, &w.f, keep)
	w.home = home_root
	w.live = true
	testing.cleanup(t, proc(p: rawptr) {
		w := (^Hc_Fake_Wrap)(p)
		context.allocator = runtime.heap_allocator()
		hc_fake_done(w)
		free(w, runtime.heap_allocator())
	}, w)
	return w
}

@(private = "file")
hc_fake_done :: proc(w: ^Hc_Fake_Wrap, check := true) {
	if w == nil || !w.live do return
	w.live = false
	if check do hc_check(w.t)
	hc_clear_terms()
	dir, path, home := w.f.dir, w.f.path, w.home
	fake_holder_stop(&w.f)
	if dir != "" do _ = os.remove_all(dir)
	delete(home, runtime.heap_allocator())
	delete(path, runtime.heap_allocator())
	delete(dir, runtime.heap_allocator())
	w.f.dir, w.f.path, w.home = "", "", ""
	delete(held_holder, runtime.heap_allocator())
	held_holder = ""
}

@(private = "file")
hc_temp_dir :: proc(t: ^testing.T, prefix: string) -> string {
	dir, err := os.make_directory_temp("", prefix, runtime.heap_allocator())
	testing.expect(t, err == nil, "make_directory_temp")
	cl := new(Hc_Dir_Clean, runtime.heap_allocator())
	cl.path = dir
	testing.cleanup(t, proc(p: rawptr) {
		cl := (^Hc_Dir_Clean)(p)
		_ = os.remove_all(cl.path)
		delete(cl.path, runtime.heap_allocator())
		free(cl, runtime.heap_allocator())
	}, cl)
	return dir
}

@(private = "file")
hc_fake_term :: proc(id: i64, tail := "") -> hw.Welcome_Terminal {
	return {id = id, pid = i64(os.get_pid()), pgid = i64(os.get_pid()), cols = 80, rows = 24, offset = u64(len(tail))}
}

@(private = "file")
hc_adopt_run :: proc(t: ^testing.T, f: ^Fake_Holder, text: string, binds: map[u32]Held_Start, clean := true, tokens := true) {
	hc_clear_terms()
	context.allocator = tk_reset()
	state.settings = {keep_sessions = true}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	path := fmt.tprintf("%s/tokens.json", home_root)
	socket_tokens_enable(path, f.key[:])
	tab := u64(900)
	for term, st in binds {
		tab += 1
		socket_tokens_bind(tab, term, st)
	}
	socket_tokens_disable(false)
	if !tokens do os.remove(path)
	testing.expect_value(t, workspace_restore(text), "")
	persist.restored_clean = clean
	holder_adopt_all()
}

@(private = "file")
hc_term_shows :: proc(tab_id: u64, text: string) -> bool {
	tm := term_of(tab_id)
	return tm != nil && strings.contains(tk_screen_text(tm.gt), text)
}

@(private = "file")
hc_got_payload :: proc(f: ^Fake_Holder, kind: hw.Kind, term: u32) -> string {
	last := ""
	for g in fake_holder_got(f) do if g.kind == kind && g.terminal == term do last = g.payload
	return last
}

@(private = "file")
hc_wait_count :: proc(f: ^Fake_Holder, kind: hw.Kind, term: u32 = 0, want := 1) -> bool {
	for _ in 0 ..< 400 {
		if fake_holder_count(f, kind, term) >= want do return true
		time.sleep(5 * time.Millisecond)
	}
	return fake_holder_count(f, kind, term) >= want
}

// Sends a RESIZE fence and waits for the fake holder to record it, fencing earlier wire frames without blind sleeps.
@(private = "file")
hc_fence_ping :: proc(t: ^testing.T, f: ^Fake_Holder) {
	before := fake_holder_count(f, .Resize)
	holder_resize(0, 80, 24, 0, 0) // goes through holder_write; fake records every frame in order
	testing.expect(t, hc_wait_count(f, .Resize, 0, before + 1), "fence resize delivered")
}

@(private = "file")
hc_lost_alive_setup :: proc(t: ^testing.T, f: ^Fake_Holder, proj: string) -> (s: ^Open_Session, ok: bool) {
	binds := make(map[u32]Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"eeee-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj)
	hc_adopt_run(t, f, text, binds)
	s = &state.open_sessions[len(state.open_sessions) - 1]
	s.missing = false
	tab := &s.tabs[0]
	if !testing.expect_value(t, tab.status, Tab_Status.Running) do return
	big := make([]u8, 4 << 20)
	defer delete(big)
	holder_input(3, big) // fills socket buffer -> SO_SNDTIMEO -> lost
	if !testing.expect(t, wait_until(2000, proc() -> bool {return sync.atomic_load(&hc.lost)}), "lost") do return
	for _ in 0 ..< 50 {
		pump_all()
		if tab.status == .Exited do break
		time.sleep(10 * time.Millisecond)
	}
	if !testing.expect(t, tab.status == .Exited && tab_held_away(tab) == 3, "tab not waiting after loss") do return
	hc_check(t, check_tabs = true)
	return s, true
}

@(private = "file")
Hc_Backlog :: struct {
	path:   string,
	lfd:    posix.FD,
	filled: [dynamic]Sock_Fd,
}

// A connect to a full backlog is refused on macOS and blocks on Linux: there the socket does not
// listen yet instead (refused too), and the drain below starts with the listen.
@(private = "file")
HC_FULL_LISTENS :: ODIN_OS == .Darwin

// A live holder's socket that refuses every connect.
@(private = "file")
hc_backlog_full :: proc(t: ^testing.T, dir: string) -> (b: Hc_Backlog) {
	b.path = fmt.tprintf("%s/holder-0000b10c.sock", dir)
	b.lfd = posix.socket(.UNIX, .STREAM)
	addr := posix.sockaddr_un{sun_family = .UNIX}
	for i in 0 ..< len(b.path) do addr.sun_path[i] = c.char(b.path[i])
	testing.expect(t, posix.bind(b.lfd, (^posix.sockaddr)(&addr), size_of(addr)) == .OK)
	when HC_FULL_LISTENS do testing.expect(t, posix.listen(b.lfd, 1) == .OK)
	b.filled = make([dynamic]Sock_Fd, context.temp_allocator)
	for _ in 0 ..< 8 {
		fd, ok, refused := sock_connect_why(b.path)
		if !ok {testing.expect(t, refused, "not refused"); break}
		append(&b.filled, fd)
	}
	_, ok0, _ := sock_connect_why(b.path)
	testing.expect(t, !ok0, "backlog is not full")
	return
}

@(private = "file")
hc_backlog_done :: proc(b: ^Hc_Backlog) {
	for fd in b.filled do sock_close(fd)
	posix.close(b.lfd)
	posix.unlink(strings.clone_to_cstring(b.path, context.temp_allocator))
}

@(private = "file")
hc_expect_rejoined_terminal :: proc(t: ^testing.T, f: ^Fake_Holder, input: string, loc := #caller_location) {
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2, loc = loc)
	r: Reader
	holder_pull(3, &r)
	defer delete(r.inbox)
	testing.expect(t, !holder_term_lost(3) && !r.eof, "terminal 3 lost or ended", loc = loc)
	for _ in 0 ..< 200 {
		for g in fake_holder_got(f) {
			if g.kind == .Input && g.terminal == 3 && g.conn == 2 && g.payload == input do return
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, false, "%q never reached terminal 3 on conn 2", input, loc = loc)
}

// ---- Race synchronization helpers (for deterministic upgrade/rejoin concurrency tests) ----

@(private = "file")
Hc_Race_Sync :: struct {
	reader_at_drop:      sync.Sema,
	release_reader:      sync.Sema,
	upgrade_after_send:  sync.Sema,
	release_upgrade:     sync.Sema,
	rejoin_fd_closed:    sync.Sema,
	release_rejoin_conn: sync.Sema,
	pause_reader:        bool,
	pause_upgrade_fail:  bool,
	pause_connect_close: bool,
	connect_closed:      bool,
	both_seen:           bool,
	reattached:          bool,
	fake:                ^Fake_Holder,
}

@(private = "file")
hc_race: Hc_Race_Sync

@(private = "file")
hc_race_check_mutex :: proc() {
	if sync.atomic_load(&hc.upgrading) && sync.atomic_load(&hc.rejoining) {
		sync.atomic_store(&hc_race.both_seen, true)
	}
}

@(private = "file")
hc_race_unblock :: proc() {
	sync.atomic_store(&hc_race.pause_reader, false)
	sync.atomic_store(&hc_race.pause_upgrade_fail, false)
	sync.atomic_store(&hc_race.pause_connect_close, false)
	sync.sema_post(&hc_race.release_reader)
	sync.sema_post(&hc_race.release_upgrade)
	sync.sema_post(&hc_race.release_rejoin_conn)
}

@(private = "file")
hc_race_hooks_clear :: proc() {
	when ODIN_TEST {
		holder_test_after_reader_drop = nil
		holder_test_after_upgrade_send = nil
		holder_test_after_connect_close = nil
		holder_test_before_upgrade_release = nil
	}
}

@(private = "file")
hc_race_upgrade_worker :: proc(res: ^Holder_Upgrade_Result) {
	context.allocator = runtime.heap_allocator()
	res^ = holder_upgrade("/fake/deckhand-core")
}

// ---- Foreground synchronization helpers ----

@(private = "file")
hc_fg_unasked: bool

@(private = "file")
hc_fg_asked_locked :: proc() {
	sync.lock(&hc.mu)
	for i := 0; i < 5000 && !hc.held[3].fg_out; i += 1 {
		sync.unlock(&hc.mu)
		time.sleep(time.Millisecond)
		sync.lock(&hc.mu)
	}
	if !hc.held[3].fg_out do sync.atomic_store(&hc_fg_unasked, true)
}

@(private = "file")
hc_fg_reattach_soon :: proc() {
	hc_fg_asked_locked()
	hc.epoch += 1
	for _, h in hc.held do h.fg_out = false
	sync.cond_broadcast(&hc.cond)
	sync.unlock(&hc.mu)
}

@(private = "file")
hc_fg_answer_late :: proc() {
	hc_fg_asked_locked()
	h := hc.held[3]
	h.fg, h.fg_out = i32(os.get_pid()), false
	sync.cond_broadcast(&hc.cond)
	time.sleep(250 * time.Millisecond)
	sync.unlock(&hc.mu)
}

@(private = "file")
hc_fg_adopt :: proc(t: ^testing.T, f: ^Fake_Holder, proj: string) -> ^Open_Session {
	binds := make(map[u32]Held_Start, context.temp_allocator)
	binds[3] = {kind = .Shell}
	binds[4] = {kind = .Shell, command = true}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"ffff-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}},{{"kind":"shell","title":"Log in to x","cwd":"%s","held":4}}],"active_tab":1}}]}}`, f.instance, proj, proj, proj, proj, proj)
	hc_adopt_run(t, f, text, binds)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	testing.expect(t, len(s.tabs) == 3 && s.tabs[1].status == .Running && s.tabs[2].status == .Running, "fg_adopt")
	return s
}

// ---- 1. Pure rules, exhaustive truth tables, parsers, texts, dev-build path, and secret wipe ----

@(test)
holder_pure_rules_and_parsers :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t, heap = false)
	Hit :: enum {
		Sock_Names, Output_Offsets, Tail_Offsets, Handover_Parse, Unclaimed_Exhaustive,
		Rev_Order_Exhaustive, Upgrade_Due_Exhaustive, Exit_Wire, Restart_Texts, Bar_Texts,
		Dev_Build_Paths, Secret_Wiped,
	}
	hits: bit_set[Hit]

	// 1. Socket name grammar.
	testing.expect(t, holder_sock_name_ok("holder-0123abcd.sock"))
	for bad in ([]string{"holder-0123ABCD.sock", "holder-0123abc.sock", "holder-0123abcde.sock", "holder-0123abcd.sock.x", "core.sock", "holder-../ab.sock", "xholder-0123abcd.sock", ""}) {
		testing.expectf(t, !holder_sock_name_ok(bad), "%q accepted", bad)
	}
	hits += {.Sock_Names}

	// 2. OUTPUT offset arithmetic (table + overflow boundary).
	for c, i in ([]struct {next, start: u64, n, skip: int, gap: bool} {
		{100, 100, 10, 0, false}, {100, 95, 10, 5, false}, {100, 90, 10, 10, false},
		{100, 50, 10, 10, false}, {100, 101, 10, 0, true}, {0, 0, 0, 0, false},
		{max(u64), 0, 10, 10, false},
	}) {
		skip, gap := held_output_place(c.next, c.start, c.n)
		testing.expectf(t, skip == c.skip && gap == c.gap, "output case %d: skip=%d gap=%v", i, skip, gap)
	}
	hits += {.Output_Offsets}

	// 3. TAIL offset arithmetic.
	for c, i in ([]struct {snap, start, end: u64, skip: int, exact, ok: bool} {
		{100, 100, 150, 0, true, true}, {100, 60, 150, 40, true, true},
		{150, 60, 150, 90, true, true}, {100, 120, 150, 0, false, true},
		{200, 60, 150, 0, false, false}, {100, 160, 150, 0, false, false},
		{0, 0, 0, 0, true, true},
	}) {
		skip, exact, ok := held_tail_skip(c.snap, c.start, c.end)
		testing.expectf(t, skip == c.skip && exact == c.exact && ok == c.ok, "tail case %d: %d %v %v", i, skip, exact, ok)
	}
	hits += {.Tail_Offsets}

	// 4. handover.json parse rules (valid + malformed + depth bomb + bad ids/hashes/types/UTF-8).
	SHA :: "abababababababababababababababababababababababababababababababab"
	good := fmt.tprintf(`{{"v":1,"min_reader":1,"holder":"aa","written":9,"terminals":[{{"term":3,"offset":10,"sha256":"%s","format":"ghostsnp/1","inexact":false}}]}}`, SHA)
	hf, hok, why := handover_parse(good)
	testing.expect(t, hok && len(hf.terminals) == 1 && hf.terminals[0].term == 3 && hf.terminals[0].offset == 10 && hf.holder == "aa", why)
	for b, i in ([]string{
		"", "[1]", "{not json", strings.repeat("[", 10000, context.temp_allocator),
		`{"v":1,"terminals":[{"term":0,"offset":1,"sha256":"` + SHA + `"}]}`,
		`{"v":1,"terminals":[{"term":4294967296,"offset":1,"sha256":"` + SHA + `"}]}`,
		`{"v":1,"terminals":[{"term":-1,"offset":1,"sha256":"` + SHA + `"}]}`,
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"` + SHA + `"},{"term":3,"offset":1,"sha256":"` + SHA + `"}]}`,
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"abc"}]}`,
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"}]}`,
		`{"v":1,"terminals":[{"term":"3","offset":1,"sha256":"` + SHA + `"}]}`,
		"{\"v\":1,\"holder\":\"\xff\"}",
	}) {
		_, bok, _ := handover_parse(b)
		testing.expectf(t, !bok, "bad handover case %d accepted", i)
	}
	hits += {.Handover_Parse}

	// 5. Exhaustive 2^4 sweep of held_release_unclaimed.
	for mask in 0 ..< 16 {
		ended, clean, same, listed := (mask & 1) != 0, (mask & 2) != 0, (mask & 4) != 0, (mask & 8) != 0
		want := ended || (clean && same && listed)
		testing.expectf(t, held_release_unclaimed(ended, clean, same, listed) == want, "unclaimed mask %d", mask)
	}
	hits += {.Unclaimed_Exhaustive}

	// 6. Exhaustive sweep of holder_upgradable over running in -1..4, bundled in 1..4, keeper in {false, true}.
	for running in i64(-1) ..= 4 do for bundled in i64(1) ..= 4 do for keeper in ([]bool{false, true}) {
		want := running >= 2 && running < bundled && !keeper
		testing.expectf(t, holder_upgradable(running, bundled, keeper) == want, "upgradable %d %d %v", running, bundled, keeper)
	}
	hits += {.Rev_Order_Exhaustive}

	// 7. Exhaustive 2^4 sweep of holder_upgrade_due.
	for mask in 0 ..< 16 {
		tried, adopt_done, wanted, running := (mask & 1) != 0, (mask & 2) != 0, (mask & 4) != 0, (mask & 8) != 0
		want := !tried && adopt_done && wanted && !running
		testing.expectf(t, holder_upgrade_due(tried, adopt_done, wanted, running) == want, "upgrade_due mask %d", mask)
	}
	hits += {.Upgrade_Due_Exhaustive}

	// 8. Wire exit status mapping & clamping.
	testing.expect_value(t, exit_of_wire(3, 0), Exit_Info{known = true, code = 3})
	testing.expect_value(t, exit_of_wire(0, 15), Exit_Info{known = true, signal = 15})
	testing.expect_value(t, exit_of_wire(-1, 0), Exit_Info{})
	testing.expect_value(t, exit_of_wire(999, 0), Exit_Info{known = true, code = 255})
	hits += {.Exit_Wire}

	// 9. Restart outcome texts (freeing every returned string so Tracking_Allocator sees 0 leaks).
	for tc in ([]struct {r: Holder_Upgrade_Result, err: bool, want, forbid: string} {
		{{ok = true, holder_rev = 2}, false, "every session kept", ""},
		{{adopted = true, error = "x"}, true, "degraded", ""},
		{{timed_out = true, error = "slow"}, true, "still", "as before"},
		{{error = "refused"}, true, "as before", ""},
		{{lost = true, error = "gone"}, true, "lost", ""},
	}) {
		m, e := holder_restart_text(tc.r)
		testing.expectf(t, e == tc.err && strings.contains(m, tc.want) && (tc.forbid == "" || !strings.contains(m, tc.forbid)), "restart text: %q err=%v", m, e)
		delete(m)
	}
	hits += {.Restart_Texts}

	// 10. Holder recovery's command caller authority.
	spec := command_spec("holder_recover")
	testing.expect(t, spec != nil && spec.who == .User_Here, "holder_recover not User_Here")
	hits += {.Bar_Texts}

	// 11. Dev-build detection for palette Restart.
	d := hc_temp_dir(t, "hc-devbuild-*")
	os.make_directory_all(fmt.tprintf("%s/repo/build", d))
	_ = os.write_entire_file(fmt.tprintf("%s/repo/build.sh", d), transmute([]byte)string("#!/bin/sh\n"))
	for tc in ([]struct {rel: string, want: bool} {
		{"repo/build/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", true},
		{"Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", false},
		{"repo/build/Deckhand.app/Contents/Helpers/deckhand-core", true},
		{"repo/build/deckhand-core", true},
		{"Applications/Deckhand.app/Contents/Helpers/deckhand-core", false},
		{"other/build/deckhand-core", false},
	}) {
		testing.expectf(t, holder_bin_dev_build(fmt.tprintf("%s/%s", d, tc.rel)) == tc.want, "dev_build %s", tc.rel)
	}
	hits += {.Dev_Build_Paths}

	// 12. GOODBYE_ACK successor secret stored in fixed buffer and wire frame bytes wiped.
	{
		context.allocator = runtime.heap_allocator()
		holder_client_forget()
		secret := "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
		out := make([dynamic]u8, context.temp_allocator)
		hw.encode(&out, .Goodbye_Ack, 0, hw.Goodbye_Ack{terminals = {{id = 3, offset = 9}}, successor_secret = secret})
		rx: hw.Stream
		defer hw.stream_destroy(&rx)
		hw.stream_feed(&rx, out[:])
		fr, err := hw.stream_next(&rx)
		testing.expect(t, err == .None && goodbye_ack_take(fr))
		testing.expect(t, string(hc.successor[:hc.successor_len]) == secret && hc.ack[3] == 9)
		for b, i in fr.payload do if b != 0 {testing.expectf(t, false, "payload byte %d not wiped", i); break}
		hc_check(t)
	}
	hits += {.Secret_Wiped}
	for hit in Hit do testing.expectf(t, hit in hits, "pure rule witness %v never reached", hit)
}

// ---- 2. Replayed VT query suppression (§7.2 P4) & workspace.json held id persistence ----

@(test)
holder_replay_and_workspace_persistence :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Replayed_Muted, Live_Unmuted, Restored_Held_Ids, Saved_Only_On_Handover}
	hits: bit_set[Hit]

	// 1. Queries in replayed bytes dropped; live VT write not dropped.
	term := new(Term)
	defer free(term)
	testing.expect(t, term_init(term, 40, 4))
	defer term_free(term)
	term_feed_replayed(term, transmute([]u8)string("hi\x1b[c\x1b[6n\x1b]11;?\x07"))
	testing.expect(t, term.replies_dropped == 3 && !term.mute_replies)
	hits += {.Replayed_Muted}
	before := term.replies_dropped
	q := "\x1b[c"
	gh.terminal_vt_write(term.gt, raw_data(q), len(q))
	testing.expect_value(t, term.replies_dropped, before)
	hits += {.Live_Unmuted}

	// 2. Held ids in workspace.json: restored across tab kinds, out-of-range/0 rejected, saved only during handover.
	context.allocator = tk_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	proj := hc_temp_dir(t, "dh-held-*")
	text := fmt.tprintf(`{{"v":1,"projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"hhhh-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":7,"readonly":true}},{{"kind":"shell","title":"a","cwd":"%s","held":8}},{{"kind":"shell","title":"b","cwd":"%s","held":4294967296}},{{"kind":"shell","title":"c","cwd":"%s","held":0}}],"active_tab":1}}]}}`, proj, proj, proj, proj, proj, proj)
	testing.expect_value(t, workspace_restore(text), "")
	if !testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 4) do return
	s := &state.open_sessions[0]
	testing.expect(t, s.tabs[0].held == 7 && s.tabs[1].held == 8 && s.tabs[2].held == 0 && s.tabs[3].held == 0)
	testing.expect(t, !strings.contains(workspace_json(), `"readonly"`))
	hits += {.Restored_Held_Ids}

	x := new_term(s.tabs[1].id)
	x.running, x.pty.held = true, 8
	testing.expect(t, !strings.contains(workspace_json(), `"held"`))
	hc.handover = true
	saved := workspace_json()
	hc.handover = false
	testing.expect(t, strings.contains(saved, `"held":8`) && !strings.contains(saved, `"held":7`), saved)
	x.pty.held, x.running = 0, false
	hits += {.Saved_Only_On_Handover}
	for hit in Hit do testing.expectf(t, hit in hits, "replay/persist witness %v never reached", hit)
}

// ---- 3. Attach refusals, peer code trust, secret reservation retry, and heap-pinned rx ----

@(test)
holder_attach_refusals_and_peer_trust :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Refused_Wire, Other_Build_Asked, Replace_Stop_Refused, Replace_Decline_Ok, Other_Build_Attached, Refused_Secret, Secret_Retry_Attached, Rx_Heap_Pinned}
	hits: bit_set[Hit]

	no_second_sock :: proc(t: ^testing.T, dir: string) {
		files, _ := os.read_all_directory_by_path(dir, context.temp_allocator)
		for x in files do testing.expectf(t, !holder_sock_name_ok(x.name) || x.name == "holder-0000fa01.sock", "second holder sock: %s", x.name)
	}

	// A. Answering holder refusing wire: no second launch, socket kept, toast shown.
	w1 := hc_fake_new(t, {mode = .Refuse})
	toast_clear()
	testing.expect(t, !holder_client_start() && os.exists(w1.f.path) && strings.contains(toast.text, "session holder") && !holder_wanted())
	no_second_sock(t, w1.f.dir)
	hc_fake_done(w1)
	hits += {.Refused_Wire}

	// B. Holder from another build: no HELLO sent, holder_ask populated, stop=true refuses non-holder binary, stop=false declines cleanly.
	// Linux has no code signature to tell the builds apart: this user's holder is attached to, and nobody is asked (background-core.md §8.3).
	w2 := hc_fake_new(t, {mode = .Welcome})
	when TEST_HOOKS do holder_peer_ids = trust.CORE_IDS
	toast_clear()
	when ODIN_OS == .Darwin {
		testing.expect(t, !holder_client_start() && state.holder_ask.pid == i32(posix.getpid()) && len(fake_holder_got(&w2.f)) == 0 && !sync.atomic_load(&w2.f.helloed))
		no_second_sock(t, w2.f.dir)
		hits += {.Other_Build_Asked}
		r := run_command(Holder_Replace{stop = true}, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "gone"), r.error)
		hits += {.Replace_Stop_Refused}
		state.holder_ask = {pid = i32(posix.getpid())}
		r = run_command(Holder_Replace{stop = false}, {kind = .UI})
		testing.expect(t, r.ok && state.holder_ask == {} && strings.contains(toast.text, "without a session holder") && !holder_wanted())
		hits += {.Replace_Decline_Ok}
	} else {
		testing.expect(t, holder_client_start() && hc.on && state.holder_ask == {} && sync.atomic_load(&w2.f.helloed))
		no_second_sock(t, w2.f.dir)
		for stop in ([]bool{true, false}) {
			r := run_command(Holder_Replace{stop = stop}, {kind = .UI})
			testing.expect(t, !r.ok && strings.contains(r.error, "no session holder from another build"), r.error)
		}
		hits += {.Other_Build_Attached}
	}
	hc_fake_done(w2)

	// C. REFUSED{secret}: unreachable, update toast, premature tick is no-op, expired tick attaches & adopts.
	w3 := hc_fake_new(t, {mode = .Refuse, refuse_code = "secret"})
	toast_clear()
	testing.expect(t, !holder_client_start() && hc.refused_secret && hc.unreachable)
	testing.expect(t, strings.contains(toast.text, "update") && !strings.contains(toast.text, "another copy") && !holder_wanted())
	holder_successor_retry_tick()
	testing.expect(t, !hc.on && hc.successor_retry != {})
	hits += {.Refused_Secret}
	w3.f.mode = .Welcome
	hc.successor_retry = time.tick_now()
	holder_successor_retry_tick()
	testing.expect(t, hc.on && !hc.unreachable && hc.adopt_done)
	hc_fake_done(w3)
	hits += {.Secret_Retry_Attached}

	// D. hc.rx buffer stays on heap allocator even when holder_client_start is called with a different allocator.
	w4 := hc_fake_new(t, {mode = .Welcome})
	forward :: proc(data: rawptr, mode: runtime.Allocator_Mode, size, alignment: int, old_memory: rawptr, old_size: int, loc := #caller_location) -> ([]byte, runtime.Allocator_Error) {
		return runtime.heap_allocator_proc(data, mode, size, alignment, old_memory, old_size, loc)
	}
	context.allocator = runtime.Allocator{forward, nil}
	ok := holder_client_start()
	context.allocator = runtime.heap_allocator()
	testing.expect(t, ok && hc.rx.buf.allocator.procedure == runtime.heap_allocator_proc)
	hc_fake_done(w4)
	hits += {.Rx_Heap_Pinned}

	other_os: bit_set[Hit] : {.Other_Build_Attached} when ODIN_OS == .Darwin else {.Other_Build_Asked, .Replace_Stop_Refused, .Replace_Decline_Ok}
	for hit in Hit do testing.expectf(t, hit in (hits + other_os), "attach/refusal witness %v never reached", hit)
}

// ---- 4. Socket liveness: stale unlink, full backlog backoff vs unlink, and hangup rescan ----

@(test)
holder_socket_liveness_and_backlog :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Stale_Removed, Backlog_Drained_Kept, Backlog_Stuck_Unlinked, Hangup_Rescanned}
	hits: bit_set[Hit]

	// 1. Dead socket (listen + close) unlinked without burning hc.tried when keep_sessions=false.
	w1 := hc_fake_new(t, {no_listen = true}, keep = false)
	stale := fmt.tprintf("%s/holder-0000dead.sock", w1.f.dir)
	fd, ok := sock_listen(stale)
	testing.expect(t, ok)
	sock_close(fd)
	saved_rechecks := HOLDER_RECHECKS
	HOLDER_RECHECKS = RECHECKS_NOW
	testing.expect(t, !holder_client_start() && !os.exists(stale) && !hc.tried)
	HOLDER_RECHECKS = saved_rechecks
	hc_fake_done(w1)
	hits += {.Stale_Removed}

	// 2. Full backlog that begins draining inside real HOLDER_RECHECKS window is NOT unlinked.
	w2 := hc_fake_new(t, {no_listen = true}, keep = false)
	b2 := hc_backlog_full(t, w2.f.dir)
	Drain :: struct {lfd: posix.FD, done: bool}
	dr := Drain{lfd = b2.lfd}
	drain := thread.create_and_start_with_poly_data(&dr, proc(dr: ^Drain) {
		time.sleep(150 * time.Millisecond)
		posix.fcntl(dr.lfd, .SETFL, posix.O_Flags{.NONBLOCK})
		when !HC_FULL_LISTENS do posix.listen(dr.lfd, 8)
		for !sync.atomic_load(&dr.done) {
			for {
				cfd := posix.accept(dr.lfd, nil, nil)
				if cfd < 0 do break
				posix.close(cfd)
			}
			time.sleep(5 * time.Millisecond)
		}
	})
	testing.expect(t, !holder_client_start())
	sync.atomic_store(&dr.done, true)
	thread.join(drain)
	thread.destroy(drain)
	testing.expect(t, os.exists(b2.path), "live draining holder socket was removed")
	hc_backlog_done(&b2)
	hc_fake_done(w2)
	hits += {.Backlog_Drained_Kept}

	// 3. Full backlog that never drains is unlinked only after real HOLDER_RECHECKS (~750ms) expire.
	w3 := hc_fake_new(t, {no_listen = true}, keep = false)
	b3 := hc_backlog_full(t, w3.f.dir)
	start := time.tick_now()
	testing.expect(t, !holder_client_start())
	took := time.tick_since(start)
	testing.expectf(t, !os.exists(b3.path) && took >= 700 * time.Millisecond && took < 3 * time.Second, "exists=%v took=%v", os.exists(b3.path), took)
	hc_backlog_done(&b3)
	hc_fake_done(w3)
	hits += {.Backlog_Stuck_Unlinked}

	// 4. Shutting-down holder closing unanswered (.Hangup) is rescanned after HOLDER_RESCAN and not flagged unreachable.
	w4 := hc_fake_new(t, {mode = .Hangup}, keep = false)
	toast_clear()
	testing.expect(t, !holder_client_start() && !hc.unreachable && !strings.contains(toast.text, "isn't answering") && !hc.tried)
	hc_fake_done(w4)
	hits += {.Hangup_Rescanned}

	for hit in Hit do testing.expectf(t, hit in hits, "socket liveness witness %v never reached", hit)
}

// ---- 5. Mid-run attach: tokens.json MAC write & kept terminals marked before reader starts ----

@(test)
holder_midrun_tokens_and_kept_sessions :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Tokens_Mac_Written, Midrun_Kept_No_Buf, Midrun_Output_Offset_Tracked}
	hits: bit_set[Hit]

	w := hc_fake_new(t, {
		mode     = .Welcome,
		previous = "none",
		terms    = {hc_fake_term(3, "x")},
		tails    = {transmute([]u8)string("x")},
		output   = transmute([]u8)string("more output"),
	})
	hc.adopt_done = true
	testing.expect(t, holder_wanted(), "midrun attach")

	// tokens.json written and MAC-verified with the holder's key.
	socket_tokens_bind(101, 1, {kind = .Shell})
	_, tok_ok, why := macfile_read(fmt.tprintf("%s/tokens.json", home_root), TOKENS_KIND, w.f.key[:], context.temp_allocator)
	testing.expect(t, tok_ok, why)
	hits += {.Tokens_Mac_Written}

	// Terminal 3 marked kept before reader ran: output dropped (buf & tail_len == 0) while offset advances.
	testing.expect(t, wait_until(2000, proc() -> bool {
		sync.lock(&hc.mu)
		defer sync.unlock(&hc.mu)
		h := hc.held[3]
		return h != nil && h.next == u64(1 + len("more output"))
	}))
	sync.lock(&hc.mu)
	h := hc.held[3]
	testing.expect(t, h != nil && h.kept && len(h.buf) == 0 && h.tail_len == 0)
	if h != nil do testing.expect_value(t, h.next, u64(1 + len("more output")))
	sync.unlock(&hc.mu)
	hits += {.Midrun_Kept_No_Buf, .Midrun_Output_Offset_Tracked}
	hc_fake_done(w)
	for hit in Hit do testing.expectf(t, hit in hits, "midrun witness %v never reached", hit)
}

// ---- 6. Partial send loss, unwritable handover fallback, and clean-stop GOODBYE rules ----

@(test)
holder_quit_handover_and_clean_stop :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Partial_Send_Lost, Unwritable_Handover_Keeps, Clean_Stop_Once, Handover_Quit_Skips_Goodbye}
	hits: bit_set[Hit]

	// 1. Partial send timeout loses the holder.
	w1 := hc_fake_new(t, {mode = .Welcome, previous = "none", no_read = true})
	holder_send_timeout = SEND_TIMEOUT_LOST
	testing.expect(t, holder_wanted())
	big := make([]u8, 4 << 20)
	defer delete(big)
	holder_input(1, big)
	testing.expect(t, wait_until(2000, proc() -> bool {return sync.atomic_load(&hc.lost)}))
	hc_fake_done(w1)
	holder_send_timeout = HOLDER_WAIT
	hits += {.Partial_Send_Lost}

	// 2. Unwritable handover folder: aborts before GOODBYE, keeps sessions, close sends no RELEASE.
	w2 := hc_fake_new(t, {mode = .Welcome, previous = "none"})
	testing.expect(t, holder_wanted())
	h5 := new(Held)
	h5.id, h5.spawn, h5.pid = 5, .Spawned, i32(os.get_pid())
	hc.held[5] = h5
	x := new_term(9101)
	x.running, x.pty = true, Pty{fd = -1, held = 5}
	_ = os.write_entire_file(fmt.tprintf("%s/handover", home_root), transmute([]u8)string("x"))
	holder_handover()
	testing.expect(t, holder_keeps_sessions())
	pty_close(&x.pty)
	time.sleep(40 * time.Millisecond)
	testing.expect(t, fake_holder_count(&w2.f, .Goodbye) == 0 && fake_holder_count(&w2.f, .Release) == 0)
	hc_fake_done(w2)
	hits += {.Unwritable_Handover_Keeps}

	// 3. Clean stop with no held tabs sends GOODBYE{handover} exactly once.
	w3 := hc_fake_new(t, {mode = .Welcome, previous = "none"})
	testing.expect(t, holder_wanted() && !holder_handover())
	holder_stop_clean()
	holder_stop_clean()
	testing.expect(t, hc_wait_count(&w3.f, .Goodbye))
	time.sleep(30 * time.Millisecond)
	n := 0
	for g in fake_holder_got(&w3.f) do if g.kind == .Goodbye {
		n += 1
		testing.expect_value(t, g.mode, "handover")
	}
	testing.expect_value(t, n, 1)
	hc_fake_done(w3)
	hits += {.Clean_Stop_Once}

	// 4. Update handover quit with no held tabs sends NO GOODBYE (keeps crash-style relaunch safety).
	w4 := hc_fake_new(t, {mode = .Welcome, previous = "none"})
	testing.expect(t, holder_wanted())
	when TEST_HOOKS {
		core_handover_quit_set(true)
		testing.expect(t, !holder_handover())
		holder_stop_clean()
		hc_fence_ping(t, &w4.f)
		testing.expect_value(t, fake_holder_count(&w4.f, .Goodbye), 0)
		core_handover_quit_set(false)
		hits += {.Handover_Quit_Skips_Goodbye}
	}
	hc_fake_done(w4)
	for hit in Hit do testing.expectf(t, hit in hits, "quit/handover witness %v never reached", hit)
}

// ---- 7. Authenticated adoption matrix: kinds, Codex/plain, missing tokens, no_file, instance match ----

@(test)
holder_adopt_auth_and_harness_matrix :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {
		Pi_Extras_Kept, Atlas_Model_Kept, Kind_Mismatch_Blocked, Codex_Kind_Verified,
		Codex_Plain_Refused, Missing_Tokens_Agent_Blocked, Missing_Tokens_Shell_Ok,
		No_File_Session_Ok, Other_Instance_Blocked, Vanished_Pruned,
	}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-adopt-*")

	// Case 1: Authenticated tokens.json — Pi extras, Atlas model, Shell/Claude/Codex kind boundaries, plain Codex, pruning.
	w1 := hc_fake_new(t, {
		mode  = .Welcome,
		terms = {hc_fake_term(3, "pi\r\n"), hc_fake_term(4, "cl\r\n"), hc_fake_term(5, "at\r\n"), hc_fake_term(7, "cx\r\n"), hc_fake_term(8, "cx\r\n"), hc_fake_term(9, "cx\r\n"), hc_fake_term(10, "cl\r\n")},
		tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("cl\r\n"), transmute([]u8)string("at\r\n"), transmute([]u8)string("cx\r\n"), transmute([]u8)string("cx\r\n"), transmute([]u8)string("cx\r\n"), transmute([]u8)string("cl\r\n")},
	})
	binds := make(map[u32]Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi, extras = 9}
	binds[4] = {kind = .Claude}                 // relabelled shell -> blocked
	binds[5] = {kind = .Pi}                     // Atlas home
	binds[6] = {kind = .Shell}                  // vanished -> pruned
	binds[7] = {kind = .Codex}                  // relabelled claude -> blocked
	binds[8] = {kind = .Codex, plain = {0, 160, 2}} // plain Codex -> adopted & prompt refused
	binds[9] = {kind = .Codex}                  // full Codex -> adopted
	binds[10] = {kind = .Claude}                // relabelled codex -> blocked
	u1, u2, u3, u4 := "01a1d0d6-5353-7ff3-9308-ff91070ad531", "01a1d0d6-5353-7ff3-9308-ff91070ad532", "01a1d0d6-5353-7ff3-9308-ff91070ad533", "01a1d0d6-5353-7ff3-9308-ff91070ad534"
	text1 := fmt.tprintf(
		`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":"%s","session_dir":"","project":"%s","tabs":[` +
		`{{"kind":"pi","held":3}},{{"kind":"shell","title":"a","cwd":"%s","held":4}},{{"kind":"claude","claude_session_id":"%s","held":7}},` +
		`{{"kind":"codex","claude_session_id":"%s","held":8}},{{"kind":"codex","claude_session_id":"%s","held":9}},{{"kind":"codex","claude_session_id":"%s","held":10}}` +
		`],"active_tab":0}}],"home":{{"pi_session_id":"hhhh-home","held":5,"model_applied":"m-applied"}}}}`,
		w1.f.instance, proj, proj, proj, proj, u1, u2, u3, u4,
	)
	delete(agent_model_starting)
	agent_model_starting = strings.clone("m-other")
	hc_adopt_run(t, &w1.f, text1, binds)
	s1: ^Open_Session
	for &x in state.open_sessions do if !x.home do s1 = &x
	if testing.expect(t, s1 != nil && len(s1.tabs) == 6) {
		testing.expect(t, s1.tabs[0].status == .Running && s1.tabs[0].reload.extras == 9)
		hits += {.Pi_Extras_Kept}
		testing.expect(t, s1.tabs[1].status == .Not_Started && term_of(s1.tabs[1].id) == nil)
		testing.expect(t, term_of(s1.tabs[2].id) == nil && term_of(s1.tabs[5].id) == nil)
		hits += {.Kind_Mismatch_Blocked}
		plain_id, full_id := s1.tabs[3].id, s1.tabs[4].id
		testing.expect(t, tab_harness(s1.tabs[4]) == .Codex && term_of(plain_id) != nil && term_of(full_id) != nil)
		st8, _ := socket_tokens_start_of(8)
		st9, _ := socket_tokens_start_of(9)
		testing.expect(t, st9.kind == .Codex && st8.plain == {0, 160, 2} && st9.plain == {})
		hits += {.Codex_Kind_Verified}
		testing.expect(t, codex_plain_version(plain_id) == "0.160.2" && codex_plain_version(full_id) == "")
		r := run_command(Claude_Prompt{tab_id = plain_id, text = "hello"}, {kind = .Control})
		testing.expect_value(t, r.error, CODEX_PLAIN_REFUSAL)
		hits += {.Codex_Plain_Refused}
	}
	hs := home_session()
	testing.expect(t, hs != nil && hs.tabs[0].status == .Running && agent_model_starting == "m-applied")
	hits += {.Atlas_Model_Kept}
	_, f6 := socket_tokens_start_of(6)
	testing.expect(t, !f6, "vanished terminal 6 not pruned")
	hits += {.Vanished_Pruned}
	hc_check(t, check_tabs = true)
	hc_fake_done(w1)

	// Case 2: Missing tokens.json blocks all agents but still allows shell adoption.
	w2 := hc_fake_new(t, {
		mode  = .Welcome,
		terms = {hc_fake_term(3, "pi\r\n"), hc_fake_term(4, "cx\r\n"), hc_fake_term(5, "sh\r\n")},
		tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("cx\r\n"), transmute([]u8)string("sh\r\n")},
	})
	binds2 := make(map[u32]Held_Start, context.temp_allocator)
	binds2[3], binds2[4], binds2[5] = {kind = .Pi}, {kind = .Codex}, {kind = .Shell}
	text2 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-2","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"claude","claude_session_id":"%s","held":4}},{{"kind":"shell","title":"a","cwd":"%s","held":5}}],"active_tab":0}}]}}`, w2.f.instance, proj, proj, proj, u1, proj)
	hc_adopt_run(t, &w2.f, text2, binds2, clean = false, tokens = false)
	s2: ^Open_Session
	for &x in state.open_sessions do if !x.home do s2 = &x
	if testing.expect(t, s2 != nil && len(s2.tabs) == 3) {
		testing.expect(t, term_of(s2.tabs[0].id) == nil && term_of(s2.tabs[1].id) == nil)
		hits += {.Missing_Tokens_Agent_Blocked}
		testing.expect_value(t, s2.tabs[2].status, Tab_Status.Running)
		hits += {.Missing_Tokens_Shell_Ok}
	}
	hc_fake_done(w2)

	// Case 3: no_file session without pi adopts its shell and preserves no_file in workspace.json.
	w3 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3, "sh\r\n")}, tails = {transmute([]u8)string("sh\r\n")}})
	binds3 := make(map[u32]Held_Start, context.temp_allocator)
	binds3[3] = {kind = .Shell}
	text3 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"dddd-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":1}}]}}`, w3.f.instance, proj, proj, proj, proj)
	toast_clear()
	hc_adopt_run(t, &w3.f, text3, binds3)
	s3: ^Open_Session
	for &x in state.open_sessions do if !x.home do s3 = &x
	if testing.expect(t, s3 != nil && len(s3.tabs) == 2) {
		testing.expect(t, !s3.missing && s3.tabs[1].status == .Running && term_of(s3.tabs[1].id) != nil && s3.tabs[0].status == .Not_Started)
		testing.expect(t, !strings.contains(toast.text, "wasn't restored") && strings.contains(workspace_json(), `"pi_session_id":"dddd-nopi","no_file":true`))
		hits += {.No_File_Session_Ok}
	}
	hc_fake_done(w3)

	// Case 4: Another holder instance in workspace.json blocks adoption, keeps terminal, and saves current instance.
	w4 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}})
	text4 := fmt.tprintf(`{{"v":1,"holder":"another-holder","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"cccc-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":0}}]}}`, proj, proj, proj, proj)
	hc_adopt_run(t, &w4.f, text4, binds3)
	s4 := &state.open_sessions[len(state.open_sessions) - 1]
	testing.expect_value(t, s4.tabs[1].status, Tab_Status.Not_Started)
	hc_fence_ping(t, &w4.f)
	testing.expect_value(t, fake_holder_count(&w4.f, .Release, 3), 0)
	x4 := new_term(9201)
	x4.running, x4.pty = true, Pty{fd = -1, held = 3}
	testing.expect(t, strings.contains(workspace_json(), fmt.tprintf(`"holder":"%s"`, w4.f.instance)))
	x4.pty.held, x4.running = 0, false
	hc_fake_done(w4)
	hits += {.Other_Instance_Blocked}

	for hit in Hit do testing.expectf(t, hit in hits, "adopt matrix witness %v never reached", hit)
}

// ---- 8. Adopted pi integration stamps (#281), core/current reload vs restart, and core_collect_keep ----

@(test)
holder_adopt_pi_integration_and_collect_keep :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {
		Stamp_Equiv, Outdated_Flagged, Current_Clean, Link_Reloads, Version_Restarts,
		Names_Mismatch_Restarts, Restamped_On_Reload, Collect_Keep_Kept, Collect_Keep_Guards,
	}
	hits: bit_set[Hit]

	root := hc_temp_dir(t, "dh-piint-*")
	proj := hc_temp_dir(t, "dh-piint-proj-*")
	vdir := fmt.tprintf("%s/core", root)
	old_key, new_key := "0.1.0-aaaaaaaaaaaa", "0.2.0-bbbbbbbbbbbb"
	rel := "Deckhand Core.app/Contents/Resources/integrations/pi"
	make_int :: proc(dir, body: string) {
		os.make_directory_all(fmt.tprintf("%s/extensions/desk", dir))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", dir), transmute([]u8)string(`{"v":1,"extensions":[{"name":"desk","required":true,"does":"desk"}]}`))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions/desk/index.ts", dir), transmute([]u8)body)
	}
	old_int := fmt.tprintf("%s/%s/%s", vdir, old_key, rel)
	new_int := fmt.tprintf("%s/%s/%s", vdir, new_key, rel)
	make_int(old_int, "// desk v1\n")
	make_int(new_int, "// desk v2\n")
	testing.expect(t, core_make_current(vdir, old_key) == "" && core_make_current(vdir, new_key) == "")

	// Part A: #281 outdated stamp vs current stamp vs pre-stamp Atlas (plain non-versioned integration dirs).
	plain_v1 := fmt.tprintf("%s/core-v1/pi", root)
	plain_v1_copy := fmt.tprintf("%s/core-v1-copy/pi", root)
	plain_v2 := fmt.tprintf("%s/core-v2/pi", root)
	make_int(plain_v1, "// desk v1\n")
	make_int(plain_v1_copy, "// desk v1\n")
	make_int(plain_v2, "// desk v2\n")
	pi_integration_override = plain_v1; pi_integration_forget()
	stamp_v1 := pi_integration_stamp()
	pi_integration_override = plain_v1_copy; pi_integration_forget()
	testing.expect(t, stamp_v1 != 0 && pi_integration_stamp() == stamp_v1, "same content stamp differs")
	pi_integration_override = plain_v2; pi_integration_forget()
	stamp_v2 := pi_integration_stamp()
	testing.expect(t, stamp_v2 != 0 && stamp_v2 != stamp_v1, "v2 stamp must differ")
	hits += {.Stamp_Equiv}

	old_build, _ := core_key_build(old_key)
	new_build, _ := core_key_build(new_key)
	extras := pi_integration_extras()

	w1 := hc_fake_new(t, {
		mode  = .Welcome,
		terms = {hc_fake_term(3, "a\r\n"), hc_fake_term(4, "b\r\n"), hc_fake_term(5, "c\r\n")},
		tails = {transmute([]u8)string("a\r\n"), transmute([]u8)string("b\r\n"), transmute([]u8)string("c\r\n")},
	})
	b1 := make(map[u32]Held_Start, context.temp_allocator)
	b1[3] = {kind = .Pi, extras = extras, integration = stamp_v1}
	b1[4] = {kind = .Pi, extras = extras, integration = stamp_v2}
	b1[5] = {kind = .Pi, extras = extras, integration = 0}
	text1 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"old-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}},{{"pi_session_id":"cur-2","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":4}}],"active_tab":0}}],"home":{{"pi_session_id":"atlas-3","held":5}}}}`, w1.f.instance, proj, proj, proj, proj, proj)
	hc_adopt_run(t, &w1.f, text1, b1)
	old_tab, cur_tab: ^Tab
	for &s in state.open_sessions do if !s.home {
		if s.pi_session_id == "old-1" do old_tab = &s.tabs[0]
		if s.pi_session_id == "cur-2" do cur_tab = &s.tabs[0]
	}
	hs := home_session()
	if testing.expect(t, old_tab != nil && cur_tab != nil && hs != nil) {
		atlas_tab := &hs.tabs[0]
		testing.expect(t, old_tab.reload.integration_stale && reload_outdated(old_tab) && atlas_tab.reload.integration_stale && reload_outdated(atlas_tab))
		hits += {.Outdated_Flagged}
		testing.expect(t, !cur_tab.reload.integration_stale && !reload_outdated(cur_tab))
		hits += {.Current_Clean}
		s3, f3 := socket_tokens_start_of(3)
		testing.expect(t, f3 && s3.integration == stamp_v1)
		old_tab.agent, atlas_tab.agent, cur_tab.agent = .Idle, .Idle, .Idle
		msg, can := reload_message(true)
		testing.expect(t, restart_bar_shows() && can && strings.has_prefix(msg, "Deckhand updated — Restart 2 idle tabs"), msg)
	}
	hc_fake_done(w1)

	// Part B: core/current link reloads, old version/unknown restarts, reload_took_integration & core_collect_keep.
	pi_integration_override = new_int; pi_integration_forget()
	testing.expect_value(t, pi_integration_stamp(), stamp_v2)
	w2 := hc_fake_new(t, {
		mode  = .Welcome,
		terms = {hc_fake_term(3, "a\r\n"), hc_fake_term(4, "b\r\n"), hc_fake_term(5, "c\r\n"), hc_fake_term(6, "d\r\n")},
		tails = {transmute([]u8)string("a\r\n"), transmute([]u8)string("b\r\n"), transmute([]u8)string("c\r\n"), transmute([]u8)string("d\r\n")},
	})
	b2 := make(map[u32]Held_Start, context.temp_allocator)
	b2[3] = {kind = .Pi, extras = extras, integration = stamp_v1, origin = .Link, build = old_build}
	b2[4] = {kind = .Pi, extras = extras, integration = stamp_v2, origin = .Link, build = new_build}
	b2[5] = {kind = .Pi, extras = extras, integration = stamp_v2, origin = .Version, build = old_build}
	b2[6] = {kind = .Pi, extras = extras, integration = stamp_v2}
	text2 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"link-old","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}},{{"pi_session_id":"link-new","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":4}}],"active_tab":0}},{{"pi_session_id":"version-old","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":5}}],"active_tab":0}},{{"pi_session_id":"unknown","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":6}}],"active_tab":0}}]}}`, w2.f.instance, proj, proj, proj, proj, proj, proj, proj, proj, proj)
	hc_adopt_run(t, &w2.f, text2, b2)
	tabs := make(map[string]^Tab, 4, context.temp_allocator)
	for &s in state.open_sessions do if !s.home && len(s.tabs) > 0 do tabs[s.pi_session_id] = &s.tabs[0]
	lo, ln, vo, un := tabs["link-old"], tabs["link-new"], tabs["version-old"], tabs["unknown"]
	if testing.expect(t, lo != nil && ln != nil && vo != nil && un != nil) {
		for x in ([]^Tab{lo, ln, vo, un}) {testing.expect_value(t, x.status, Tab_Status.Running); x.agent = .Idle}
		testing.expect(t, lo.reload.stale && !lo.reload.integration_stale && !reload_outdated(lo) && lo.reload.origin == .Link)
		testing.expect(t, !ln.reload.stale && !reload_outdated(ln))
		msg, can := reload_message(false)
		testing.expect(t, reload_bar_shows() && can && strings.has_prefix(msg, "Deckhand updated — Reload 1 idle tab"), msg)
		hits += {.Link_Reloads}

		testing.expect(t, !vo.reload.stale && reload_outdated(vo) && !un.reload.stale && reload_outdated(un))
		rmsg, rcan := reload_message(true)
		testing.expect(t, restart_bar_shows() && rcan && strings.has_prefix(rmsg, "Deckhand updated — Restart 2 idle tabs"), rmsg)
		hits += {.Version_Restarts}

		s3, f3 := socket_tokens_start_of(3)
		testing.expect(t, f3 && s3.origin == .Link && s3.build == old_build && s3.integration == stamp_v1)
		keep, unk := core_collect_keep()
		testing.expect(t, unk && len(keep) == 1 && keep[0] == old_build)
		un.status = .Exited
		_, unk = core_collect_keep()
		testing.expect(t, !unk)

		names := lo.reload.names
		lo.reload.names = 12345
		reload_took_integration(lo)
		testing.expect(t, lo.reload.integration == stamp_v1 && lo.reload.integration_stale)
		hits += {.Names_Mismatch_Restarts}

		lo.reload.names, lo.reload.integration_stale = names, false
		reload_took_integration(lo)
		s3, f3 = socket_tokens_start_of(3)
		testing.expect(t, lo.reload.integration == stamp_v2 && lo.reload.build == new_build && f3 && s3.integration == stamp_v2 && s3.build == new_build)
		hits += {.Restamped_On_Reload}
	}
	hc_fake_done(w2)

	// Part C: core_collect_keep guards for unseen kept terminals, held_away, unreachable, and lost.
	w3 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3, "a\r\n"), hc_fake_term(4, "b\r\n")}, tails = {transmute([]u8)string("a\r\n"), transmute([]u8)string("b\r\n")}})
	b3 := make(map[u32]Held_Start, context.temp_allocator)
	b3[3] = {kind = .Pi, origin = .Version, build = old_build}
	hc_adopt_run(t, &w3.f, fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[]}}`, w3.f.instance, proj), b3, clean = false)
	kept := 0
	for _, h in hc.held do if h.kept do kept += 1
	keep, unk := core_collect_keep()
	testing.expect(t, kept == 2 && unk && len(keep) == 1 && keep[0] == old_build)
	hc.held[4].eof = true
	keep, unk = core_collect_keep()
	testing.expect(t, !unk && len(keep) == 1 && keep[0] == old_build)
	hits += {.Collect_Keep_Kept}

	append(&state.open_sessions, Open_Session{id = 76})
	append(&state.open_sessions[len(state.open_sessions) - 1].tabs, Tab{id = 77, kind = Shell_Tab{}, held_away = 9})
	_, unk = core_collect_keep(); testing.expect(t, unk, "held_away")
	state.open_sessions[len(state.open_sessions) - 1].tabs[0].held_away = 0
	_, unk = core_collect_keep(); testing.expect(t, !unk)
	hc.unreachable = true; _, unk = core_collect_keep(); testing.expect(t, unk, "unreachable"); hc.unreachable = false
	hc.lost = true; _, unk = core_collect_keep(); testing.expect(t, unk, "lost"); hc.lost = false
	hc_fake_done(w3)
	hits += {.Collect_Keep_Guards}

	for hit in Hit do testing.expectf(t, hit in hits, "pi integration witness %v never reached", hit)
}

// ---- 9. Unclaimed terminal policy & unattached held tabs waiting ----

@(test)
holder_unclaimed_and_unattached_policy :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Unclaimed_Kept, Unclaimed_Ended_Released, Listed_Mismatch_Released, Unlisted_Kept, Unattached_Waits, Unattached_Direct_Starts}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-uncl-*")

	// A. --fresh (clean=false): live unclaimed terminal kept with toast, ended unclaimed released.
	ended := hc_fake_term(7)
	ended.exit = hw.Exit_Status{code = 0}
	w1 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3), ended}})
	toast_clear()
	hc_adopt_run(t, &w1.f, `{"v":1,"projects":[],"open_sessions":[]}`, nil, clean = false)
	testing.expect(t, hc_wait_count(&w1.f, .Release, 7))
	hc_fence_ping(t, &w1.f)
	testing.expect(t, fake_holder_count(&w1.f, .Release, 3) == 0 && fake_holder_count(&w1.f, .Release, 7) == 1 && strings.contains(toast.text, "1 kept session wasn't restored"))
	sync.lock(&hc.mu)
	testing.expect(t, hc.held[3] != nil && hc.held[3].kept)
	sync.unlock(&hc.mu)
	hc_fake_done(w1)
	hits += {.Unclaimed_Kept, .Unclaimed_Ended_Released}

	// B. Clean restore: listed-but-mismatched terminal released; unlisted terminal kept.
	w2 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3), hc_fake_term(8)}})
	b2 := make(map[u32]Held_Start, context.temp_allocator)
	b2[3], b2[8] = {kind = .Pi}, {kind = .Shell}
	text2 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"bbbb-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":0}}]}}`, w2.f.instance, proj, proj, proj, proj)
	hc_adopt_run(t, &w2.f, text2, b2)
	testing.expect(t, hc_wait_count(&w2.f, .Release, 3))
	hc_fence_ping(t, &w2.f)
	testing.expect(t, fake_holder_count(&w2.f, .Release, 3) == 1 && fake_holder_count(&w2.f, .Release, 8) == 0)
	hc_fake_done(w2)
	hits += {.Listed_Mismatch_Released, .Unlisted_Kept}

	// C. Unreachable holder (.Refuse): held tabs wait (not started, held ids preserved), never-held shell starts directly.
	w3 := hc_fake_new(t, {mode = .Refuse})
	text3 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"dddd-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"shell","title":"a","cwd":"%s","held":4}},{{"kind":"shell","title":"b","cwd":"%s"}}],"active_tab":0}}]}}`, w3.f.instance, proj, proj, proj, proj, proj)
	hc_adopt_run(t, &w3.f, text3, nil)
	s3 := &state.open_sessions[len(state.open_sessions) - 1]
	if testing.expect_value(t, len(s3.tabs), 3) {
		s3.missing = false
		focus_session(s3.id, {kind = .UI})
		testing.expect(t, s3.tabs[0].status == .Not_Started && term_of(s3.tabs[0].id) == nil && s3.tabs[1].status == .Not_Started)
		testing.expect_value(t, s3.tabs[2].status, Tab_Status.Running)
		saved := workspace_json()
		testing.expect(t, strings.contains(saved, `"held":3`) && strings.contains(saved, `"held":4`) && strings.contains(saved, fmt.tprintf(`"holder":"%s"`, w3.f.instance)))
		testing.expect_value(t, fake_holder_count(&w3.f, .Spawn), 0)
		if x := term_of(s3.tabs[2].id); x != nil do pty_kill_group(&x.pty, i32(posix.Signal.SIGKILL))
		hits += {.Unattached_Waits, .Unattached_Direct_Starts}
	}
	hc_fake_done(w3)
	for hit in Hit do testing.expectf(t, hit in hits, "unclaimed/unattached witness %v never reached", hit)
}

// ---- 10. Holder loss, recovery (reattach / gone / alive-attach-only / hung stop / an unrelated pid), and stop identity ----

@(test)
holder_lost_and_recover_lifecycle :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {
		Lost_No_Restart, Recover_Reattached, Recover_Old_Run_Gone, Recover_Alive_Attach_Only,
		Recover_Hung_Stop_Refused, Non_Holder_Not_Alive, Recover_Unrelated_Pid, Stop_Identity_Rule, Stop_Non_Holder_Ignored,
	}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-rec-*")
	holder_send_timeout = SEND_TIMEOUT_LOST

	// 1. Lost while alive: no restart offered/allowed, workspace keeps held id; then Holder_Recover reattaches same run.
	w1 := hc_fake_new(t, {mode = .Welcome, no_read = true, terms = {hc_fake_term(3)}, rejoin_output = transmute([]u8)string("back again")})
	if s, ok := hc_lost_alive_setup(t, &w1.f, proj); ok {
		tab := &s.tabs[0]
		testing.expect(t, !tab_is_dead(tab))
		restart_if_dead(s, user = true)
		testing.expect(t, tab.status == .Exited && !run_command(Pi_Restart{tab_id = tab.id}, {kind = .UI}).ok && tab.status == .Exited)
		saved := workspace_json()
		testing.expect(t, strings.contains(saved, `"held":3`) && strings.contains(saved, fmt.tprintf(`"holder":"%s"`, w1.f.instance)))
		v := holder_lost_view()
		testing.expect(t, v.lost && v.alive && !v.stop)
		hits += {.Lost_No_Restart}

		sync.atomic_store(&w1.f.no_read, false)
		r := run_command(Holder_Recover{}, {kind = .UI})
		testing.expect(t, r.ok && hc.on && !sync.atomic_load(&hc.lost) && sync.atomic_load(&w1.f.hellos) == 2, r.error)
		testing.expect(t, tab.status == .Running && tab_held_away(tab) == 0)
		if x := term_of(tab.id); testing.expect(t, x != nil) do testing.expect_value(t, x.pty.held, u32(3))
		for _ in 0 ..< 50 {pump_all(); if hc_term_shows(tab.id, "back again") do break; time.sleep(10 * time.Millisecond)}
		testing.expect(t, hc_term_shows(tab.id, "back again") && !holder_lost_view().lost && holder_wanted())
		testing.expect(t, fake_holder_count(&w1.f, .Spawn) == 0 && fake_holder_count(&w1.f, .Release, 3) == 0)
		hc_check(t, check_tabs = true)
		hits += {.Recover_Reattached}
	}
	hc_fake_done(w1)

	// 2. Old run gone (another instance answers): tab ends saying why, old hc.released[4] NOT sent to new run, second recover refused.
	w2 := hc_fake_new(t, {mode = .Welcome, no_read = true, terms = {hc_fake_term(3), hc_fake_term(4)}, rejoin_instance = "another-holder-run"})
	if s, ok := hc_lost_alive_setup(t, &w2.f, proj); ok {
		tab := &s.tabs[0]
		sync.lock(&hc.mu); hc.released[4] = true; sync.unlock(&hc.mu)
		sync.atomic_store(&w2.f.no_read, false)
		r := run_command(Holder_Recover{}, {kind = .UI})
		testing.expect(t, r.ok && hc.on && tab.status == .Exited && tab_held_away(tab) == 0 && tab_is_dead(tab))
		testing.expect(t, hc_term_shows(tab.id, "session holder stopped") && fake_holder_count(&w2.f, .Spawn) == 0)
		hc_fence_ping(t, &w2.f)
		testing.expect(t, fake_holder_count(&w2.f, .Release, 4) == 0 && !run_command(Holder_Recover{}, {kind = .UI}).ok)
		hits += {.Recover_Old_Run_Gone}
	}
	hc_fake_done(w2)

	// 3. Running holder not accepting (full backlog): attach-only keeps socket, launches no second holder, preserves hc.released[9], offers stop;
	//    and stop=true refuses non-holder binary leaving state unchanged.
	w3 := hc_fake_new(t, {mode = .Welcome, no_read = true, terms = {hc_fake_term(3)}})
	if s, ok := hc_lost_alive_setup(t, &w3.f, proj); ok {
		tab := &s.tabs[0]
		sync.atomic_store(&w3.f.stop, true)
		thread.join(w3.f.th); thread.destroy(w3.f.th); w3.f.th = nil
		sock_close(w3.f.lfd); sock_unlink(w3.f.path); w3.f.lfd = -1
		b := hc_backlog_full(t, w3.f.dir)
		defer hc_backlog_done(&b)
		delete(hc.path); hc.path = strings.clone(b.path)
		sync.lock(&hc.mu); hc.released[9] = true; sync.unlock(&hc.mu)
		HOLDER_RECHECKS = RECHECKS_NOW
		r := run_command(Holder_Recover{}, {kind = .UI})
		testing.expect(t, !r.ok && strings.contains(r.error, "still isn't answering") && os.exists(b.path))
		files, _ := os.read_all_directory_by_path(w3.f.dir, context.temp_allocator)
		for x in files do testing.expectf(t, !holder_sock_name_ok(x.name) || x.name == "holder-0000b10c.sock", "extra holder: %s", x.name)
		v := holder_lost_view()
		testing.expect(t, sync.atomic_load(&hc.lost) && v.alive && v.stop)
		sync.lock(&hc.mu); testing.expect(t, hc.released[9]); sync.unlock(&hc.mu)
		hits += {.Recover_Alive_Attach_Only}

		// no start time to prove it by (holder_alive: its pid runs): stop is refused, nothing changes
		start := hc.pid_start
		hc.pid_start = 0
		rs := run_command(Holder_Recover{stop = true}, {kind = .UI})
		hc.pid_start = start
		testing.expect(t, !rs.ok && strings.contains(rs.error, "not a session holder") && sync.atomic_load(&hc.lost) && tab_held_away(tab) == 3)
		testing.expect(t, strings.contains(workspace_json(), `"held":3`))
		hits += {.Recover_Hung_Stop_Refused}

		// the same pid, but not a session holder's executable (the fake is this test binary): not
		// alive, so nothing offers to stop it, and holder_alive and holder_proven_dead agree
		when TEST_HOOKS {
			holder_bin_name = HOLDER_BIN
			v = holder_lost_view()
			testing.expect(t, v.lost && !v.alive && !v.stop && holder_proven_dead() && holder_alive() == !holder_proven_dead())
		}
		hits += {.Non_Holder_Not_Alive}
	}
	hc_fake_done(w3)

	// 4. An unrelated live process at the lost holder's pid (a pid reused: another start time; or the
	//    same start time but not a session holder): proven dead by the one rule, so Recover
	//    automatically starts a new holder (here the fake, answering as another run) and never
	//    signals that process. Before, holder_alive was the pid alone: recovery never came.
	for reused in ([]bool{true, false}) {
		w4 := hc_fake_new(t, {mode = .Welcome, no_read = true, terms = {hc_fake_term(3)}, rejoin_instance = "another-holder-run"})
		if s, ok := hc_lost_alive_setup(t, &w4.f, proj); ok {
			tab := &s.tabs[0]
			other := posix.fork()
			if other == 0 {posix.execv("/bin/sleep", raw_data([]cstring{"/bin/sleep", "30", nil})); posix._exit(1)}
			testing.expect(t, other > 0, "fork")
			defer if other > 0 {posix.kill(other, .SIGKILL); st: c.int; posix.waitpid(other, &st, {})}
			for i := 0; i < 5000 && !strings.has_suffix(holder_pid_exe(i32(other)), "/sleep"); i += 1 do time.sleep(time.Millisecond)
			hc.pid = i32(other)
			hc.pid_start = holder_pid_start(i32(other)) + (reused ? 1 : 0)
			testing.expectf(t, sync.atomic_load(&hc.lost) && !holder_alive() && holder_proven_dead(), "reused %v: an unrelated live pid is not the holder", reused)
			testing.expect(t, holder_alive() == !holder_proven_dead() && !holder_lost_view().alive)
			sync.atomic_store(&w4.f.no_read, false)
			holder_auto = {}
			holder_auto_tick()
			testing.expectf(t, hc.on && !sync.atomic_load(&hc.lost) && hc.instance == "another-holder-run", "reused %v: Recover automatically attached a new holder (lost %v, instance %q)", reused, sync.atomic_load(&hc.lost), hc.instance)
			testing.expect(t, tab.status == .Exited && tab_held_away(tab) == 0 && hc_term_shows(tab.id, "session holder stopped"))
			st: c.int
			testing.expect(t, posix.waitpid(other, &st, {.NOHANG}) == 0, "the unrelated process was signalled")
			hits += {.Recover_Unrelated_Pid}
		}
		hc_fake_done(w4)
	}

	// 4. holder_stop_ours pure rule + live /bin/sleep child never signalled by holder_stop_pid.
	ours := Lock_Holder{pid = 42, start = 1000, exe = "/x/deckhand-core"}
	testing.expect(t, holder_stop_ours(1000, ours, true) && !holder_stop_ours(1000, ours, false) && !holder_stop_ours(0, ours, true))
	reused, other_exe := ours, ours
	reused.start, other_exe.exe = 2000, "/x/zsh"
	testing.expect(t, !holder_stop_ours(1000, reused, true) && !holder_stop_ours(1000, other_exe, true))
	hits += {.Stop_Identity_Rule}

	pid := posix.fork()
	if pid == 0 {posix.execv("/bin/sleep", raw_data([]cstring{"/bin/sleep", "30", nil})); posix._exit(1)}
	if testing.expect(t, pid > 0, "fork") {
		defer {posix.kill(pid, .SIGKILL); st: c.int; posix.waitpid(pid, &st, {})}
		for i := 0; i < 5000 && !strings.has_suffix(holder_pid_exe(i32(pid)), "/sleep"); i += 1 do time.sleep(time.Millisecond)
		testing.expect(t, strings.has_suffix(holder_pid_exe(i32(pid)), "/sleep"))
		holder_stop_pid(i32(pid), holder_pid_start(i32(pid)))
		st: c.int
		testing.expect(t, posix.waitpid(pid, &st, {.NOHANG}) == 0, "non-holder child was signalled")
		hits += {.Stop_Non_Holder_Ignored}
	}

	for hit in Hit do testing.expectf(t, hit in hits, "recover witness %v never reached", hit)
}

// ---- 11. Automatic rejoin after holder drop (#108), other-instance refusal, quit & lost RELEASE ----

@(test)
holder_rejoin_and_drop_resilience :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Rejoined_Same, Rejoin_Other_Refused, Quit_During_Rejoin_Goodbye, Lost_Release_Resent}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-rej-*")

	// A. #108: holder drops core -> automatic rejoin keeps tab Running, receives output & sends input on conn 2.
	w1 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, rejoin_output = transmute([]u8)string("after the drop")})
	b1 := make(map[u32]Held_Start, context.temp_allocator)
	b1[3] = {kind = .Pi}
	hc_adopt_run(t, &w1.f, fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"eeee-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}}]}}`, w1.f.instance, proj, proj, proj), b1)
	s1 := &state.open_sessions[len(state.open_sessions) - 1]
	s1.missing = false
	tab := &s1.tabs[0]
	if testing.expect_value(t, tab.status, Tab_Status.Running) {
		sync.atomic_store(&w1.f.drop, true)
		rejoined := false
		for _ in 0 ..< 300 {
			pump_all()
			if sync.atomic_load(&w1.f.hellos) >= 2 && hc_term_shows(tab.id, "after the drop") {rejoined = true; break}
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, rejoined && !sync.atomic_load(&hc.lost) && hc.on && tab.status == .Running && tab_held_away(tab) == 0 && !holder_term_lost(3))
		holder_input(3, transmute([]u8)string("typed after"))
		hc_expect_rejoined_terminal(t, &w1.f, "typed after")
		testing.expect(t, fake_holder_count(&w1.f, .Spawn) == 0 && fake_holder_count(&w1.f, .Release) == 0)
		hc_check(t, check_tabs = true)
		hits += {.Rejoined_Same}
	}
	hc_fake_done(w1)

	// B. Rejoin refuses a WELCOME from a different holder instance.
	w2 := hc_fake_new(t, {mode = .Welcome, rejoin_instance = "another-holder-run", terms = {hc_fake_term(3)}, rejoin_output = transmute([]u8)string("not ours")})
	if testing.expect(t, holder_wanted()) {
		sync.atomic_store(&w2.f.drop, true)
		testing.expect(t, wait_until(3000, proc() -> bool {return sync.atomic_load(&hc.lost)}) && sync.atomic_load(&w2.f.hellos) == 2)
		sync.lock(&hc.mu)
		h := hc.held[3]
		testing.expect(t, h != nil && h.lost && !strings.contains(string(h.buf[:]), "not ours"))
		sync.unlock(&hc.mu)
		testing.expect_value(t, fake_holder_count(&w2.f, .Spawn), 0)
		hits += {.Rejoin_Other_Refused}
	}
	hc_fake_done(w2)

	// C. Quit while rejoining waits for relisten/reattach and sends GOODBYE{shutdown} on conn 2.
	w3 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, relisten_delay = 400 * time.Millisecond})
	if testing.expect(t, holder_wanted()) {
		sync.atomic_store(&w3.f.drop, true)
		if testing.expect(t, wait_until(2000, proc() -> bool {return sync.atomic_load(&hc.rejoining)})) {
			holder_shutdown()
			said := false
			for _ in 0 ..< 200 {
				for g in fake_holder_got(&w3.f) do if g.kind == .Goodbye && g.mode == "shutdown" && g.conn == 2 do said = true
				if said do break
				time.sleep(10 * time.Millisecond)
			}
			testing.expect(t, said, "GOODBYE{shutdown} did not reach conn 2")
			hits += {.Quit_During_Rejoin_Goodbye}
		}
	}
	hc_fake_done(w3)

	// D. Unread RELEASE lost in a drop is resent on conn 2; still-held terminal 4 is not released.
	w4 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3), hc_fake_term(4)}})
	if testing.expect(t, holder_wanted()) {
		sync.atomic_store(&w4.f.deaf, true)
		holder_release(3)
		sync.atomic_store(&w4.f.drop, true)
		again := false
		for _ in 0 ..< 300 {
			for g in fake_holder_got(&w4.f) do if g.kind == .Release && g.terminal == 3 && g.conn == 2 do again = true
			if again do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, again && fake_holder_count(&w4.f, .Release, 4) == 0 && !sync.atomic_load(&hc.lost))
		hits += {.Lost_Release_Resent}
	}
	hc_fake_done(w4)
	for hit in Hit do testing.expectf(t, hit in hits, "rejoin witness %v never reached", hit)
}

// ---- 12. Upgrade lifecycle, release-wait, loss cleanup, mid-upgrade quiesce, and once-per-run notices ----

@(test)
holder_upgrade_lifecycle_and_quiesce :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {
		Frames_Behind_Tails, Drop_Waits_For_Release, Lost_Clears_Pending, Spawn_Fails_Fast,
		Upgrading_Told_Once, Goodbye_Leaves_Crash_Style, Goodbye_After_Pending, Rev1_Unavailable_Once,
	}
	hits: bit_set[Hit]

	// A. Reattach processes OUTPUT + EXITED that arrived in the same write behind TAILs.
	w1 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3, "x")}, tails = {transmute([]u8)string("x")}, upgrade_output = transmute([]u8)string("after the upgrade")})
	if testing.expect(t, holder_wanted()) {
		r := holder_upgrade("/fake/deckhand-core")
		defer delete(r.error)
		testing.expect(t, r.ok, r.error)
		done := wait_until(1000, proc() -> bool {
			sync.lock(&hc.mu); defer sync.unlock(&hc.mu)
			h := hc.held[3]
			return h != nil && h.eof && strings.contains(string(h.buf[:]), "after the upgrade")
		})
		sync.lock(&hc.mu)
		h := hc.held[3]
		testing.expect(t, done && h != nil && h.exit == Exit_Info{known = true, code = 7})
		sync.unlock(&hc.mu)
		hits += {.Frames_Behind_Tails}
	}
	hc_fake_done(w1)

	// B. Upgrade answered by drop waits for upgrade_release before returning, so immediate second upgrade is never refused as "already running".
	w2 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, upgrade_drops = true})
	if testing.expect(t, holder_wanted()) {
		when ODIN_TEST do holder_test_before_upgrade_release = proc() {time.sleep(30 * time.Millisecond)}
		r1 := holder_upgrade("/fake/deckhand-core")
		defer delete(r1.error)
		testing.expect(t, !r1.ok && strings.contains(r1.error, "nothing was upgraded") && !holder_upgrading() && holder_wanted())
		r2 := holder_upgrade("/fake/deckhand-core")
		defer delete(r2.error)
		testing.expect(t, !r2.ok && strings.contains(r2.error, "nothing was upgraded") && !holder_upgrading() && fake_holder_count(&w2.f, .Upgrade) == 2)
		when ODIN_TEST do holder_test_before_upgrade_release = nil
		hits += {.Drop_Waits_For_Release}
	}
	hc_fake_done(w2)

	// C. Losing holder during upgrade reports lost, clears upgrading, and drops pending frames without sending them.
	w3 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, upgrade_drops = true, rejoin_instance = "another-holder-run"})
	if testing.expect(t, holder_wanted()) {
		rel := make([dynamic]u8, context.temp_allocator)
		hw.encode(&rel, .Release, 9, hw.Empty{})
		sync.lock(&hc.wmu); append(&hc.pending, ..rel[:]); sync.unlock(&hc.wmu)
		r := holder_upgrade("/fake/deckhand-core")
		defer delete(r.error)
		sync.lock(&hc.wmu); plen := len(hc.pending); sync.unlock(&hc.wmu)
		testing.expect(t, r.lost && !r.ok && !holder_upgrading() && plen == 0 && fake_holder_count(&w3.f, .Release, 9) == 0)
		hits += {.Lost_Clears_Pending}
	}
	hc_fake_done(w3)

	// D. Mid-upgrade guards: spawn fails fast, upgrading toast shown once, goodbye waits then leaves crash-style.
	w4 := hc_fake_new(t, {mode = .Welcome})
	if testing.expect(t, holder_wanted()) {
		sync.lock(&hc.wmu); hc.upgrading = true; sync.unlock(&hc.wmu)
		start := time.tick_now()
		_, sok := holder_spawn({"/bin/sh"}, "/", {"PATH=/usr/bin:/bin"}, 80, 24, 640, 384)
		sync.lock(&hc.wmu); qlen := len(hc.pending); sync.unlock(&hc.wmu)
		testing.expect(t, !sok && time.tick_since(start) < time.Second && qlen == 0)
		hits += {.Spawn_Fails_Fast}

		toast_clear()
		testing.expect(t, !holder_wanted() && strings.contains(toast.text, "upgrad"))
		toast_clear()
		testing.expect(t, !holder_wanted() && toast.text == "")
		hits += {.Upgrading_Told_Once}

		holder_quit_upgrade_wait = 60 * time.Millisecond
		@(static) pumped: int
		pumped = 0
		start = time.tick_now()
		sent := holder_goodbye("handover", proc(_: rawptr) {pumped += 1})
		testing.expect(t, !sent && time.tick_since(start) < 2 * time.Second && hc.handed && hc.handover && pumped > 0)
		time.sleep(30 * time.Millisecond)
		testing.expect_value(t, fake_holder_count(&w4.f, .Goodbye), 0)
		sync.lock(&hc.wmu); hc.upgrading = false; sync.unlock(&hc.wmu)
		hits += {.Goodbye_Leaves_Crash_Style}
	}
	hc_fake_done(w4)

	// E. GOODBYE waits for upgrade_release to flush queued RELEASE before sending GOODBYE.
	w5 := hc_fake_new(t, {mode = .Welcome})
	if testing.expect(t, holder_wanted()) {
		holder_quit_upgrade_wait = HOLDER_WAIT
		rel := make([dynamic]u8, context.temp_allocator)
		hw.encode(&rel, .Release, 9, hw.Empty{})
		sync.lock(&hc.wmu); hc.upgrading = true; append(&hc.pending, ..rel[:]); sync.unlock(&hc.wmu)
		sync.lock(&hc.mu); hc.up_done = true; sync.unlock(&hc.mu)
		th := thread.create_and_start(proc() {time.sleep(30 * time.Millisecond); upgrade_release()})
		defer thread.destroy(th)
		testing.expect(t, holder_goodbye("shutdown"))
		thread.join(th)
		testing.expect(t, hc_wait_count(&w5.f, .Goodbye))
		ri, gi := -1, -1
		for g, i in fake_holder_got(&w5.f) {
			if g.kind == .Release && g.terminal == 9 && ri < 0 do ri = i
			if g.kind == .Goodbye && gi < 0 do gi = i
		}
		testing.expectf(t, ri >= 0 && gi > ri, "RELEASE at %d, GOODBYE at %d", ri, gi)
		hits += {.Goodbye_After_Pending}
	}
	hc_fake_done(w5)

	// F. Rev-1 holder upgrade unavailable notice shown once as non-error without starting upgrade.
	holder_client_forget()
	hc.on, hc.adopt_done, hc.holder_rev = true, true, 1
	toast_clear()
	holder_upgrade_tick()
	testing.expect(t, strings.contains(toast.text, "can't be updated in place") && !toast.err && !hc.upgrading)
	toast_clear()
	holder_upgrade_tick()
	testing.expect_value(t, toast.text, "")
	holder_client_forget()
	hits += {.Rev1_Unavailable_Once}

	for hit in Hit do testing.expectf(t, hit in hits, "upgrade lifecycle witness %v never reached", hit)
}

// ---- 13. Deterministic upgrade/rejoin concurrency race matrix ----

@(test)
holder_upgrade_rejoin_concurrency_races :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Race_Epipe_Rejoin, Race_Rejoin_Refuses_Upgrade, Race_Wmu_Held_Pending_Safe, Race_Half_Close_Reattach}
	hits: bit_set[Hit]

	// Race 1: UPGRADE gets EPIPE while reader pauses after EOF; both settle, holder rejoins, !both_seen.
	{
		w := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}})
		hc_race = {pause_reader = true, pause_upgrade_fail = true, fake = &w.f}
		when ODIN_TEST {
			holder_test_after_reader_drop = proc() {
				hc_race_check_mutex()
				if sync.atomic_load(&hc_race.pause_reader) {
					sync.atomic_store(&hc_race.pause_reader, false)
					sync.sema_post(&hc_race.reader_at_drop)
					sync.sema_wait(&hc_race.release_reader)
				}
				hc_race_check_mutex()
			}
			holder_test_after_upgrade_send = proc(sent: bool) {
				hc_race_check_mutex()
				if !sent && sync.atomic_load(&hc_race.pause_upgrade_fail) {
					sync.atomic_store(&hc_race.pause_upgrade_fail, false)
					sync.sema_post(&hc_race.upgrade_after_send)
					sync.sema_wait(&hc_race.release_upgrade)
				}
				hc_race_check_mutex()
			}
			holder_test_after_connect_close = proc() {hc_race_check_mutex(); sync.atomic_store(&hc_race.connect_closed, true)}
		}
		if testing.expect(t, holder_wanted()) {
			sync.atomic_store(&w.f.drop, true)
			if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.reader_at_drop, 3 * time.Second)) {
				res: Holder_Upgrade_Result
				th := thread.create_and_start_with_poly_data(&res, hc_race_upgrade_worker)
				ok_send := testing.expect(t, sync.sema_wait_with_timeout(&hc_race.upgrade_after_send, 3 * time.Second))
				hc_race_unblock()
				thread.join(th); thread.destroy(th)
				defer delete(res.error)
				if ok_send {
					testing.expect(t, wait_until(3000, proc() -> bool {
						return sync.atomic_load(&hc.lost) || (sync.atomic_load(&hc_race.connect_closed) && !sync.atomic_load(&hc.rejoining) && hc.on && sync.atomic_load(&hc_race.fake.hellos) >= 2)
					}))
					testing.expect(t, !res.ok && !res.lost && strings.contains(res.error, "cannot send UPGRADE") && hc.on && !sync.atomic_load(&hc.lost) && !holder_upgrading() && !sync.atomic_load(&hc.rejoining) && !sync.atomic_load(&hc_race.both_seen))
					holder_input(3, transmute([]u8)string("after-r1"))
					hc_expect_rejoined_terminal(t, &w.f, "after-r1")
					hits += {.Race_Epipe_Rejoin}
				}
			}
		}
		hc_race_unblock(); hc_race_hooks_clear(); hc_fake_done(w)
	}

	// Race 2: Reader paused inside rejoin after closing dead fd; concurrent holder_upgrade refused "reattaching", 0 UPGRADE sent.
	{
		w := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}})
		hc_race = {pause_connect_close = true, fake = &w.f}
		when ODIN_TEST {
			holder_test_after_connect_close = proc() {
				hc_race_check_mutex()
				if sync.atomic_load(&hc_race.pause_connect_close) {
					sync.atomic_store(&hc_race.pause_connect_close, false)
					sync.sema_post(&hc_race.rejoin_fd_closed)
					sync.sema_wait(&hc_race.release_rejoin_conn)
				}
				hc_race_check_mutex()
			}
		}
		if testing.expect(t, holder_wanted()) {
			sync.atomic_store(&w.f.drop, true)
			if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.rejoin_fd_closed, 3 * time.Second)) {
				r2 := holder_upgrade("/fake/deckhand-core")
				defer delete(r2.error)
				hc_race_check_mutex()
				sync.sema_post(&hc_race.release_rejoin_conn)
				testing.expect(t, !r2.ok && !r2.lost && strings.contains(r2.error, "reattaching") && !holder_upgrading())
				testing.expect(t, wait_until(3000, proc() -> bool {
					return sync.atomic_load(&hc.lost) || (!sync.atomic_load(&hc.rejoining) && hc.on && sync.atomic_load(&hc_race.fake.hellos) >= 2)
				}))
				testing.expect(t, hc.on && !sync.atomic_load(&hc.lost) && !sync.atomic_load(&hc_race.both_seen) && fake_holder_count(&w.f, .Upgrade) == 0)
				holder_input(3, transmute([]u8)string("after-r2"))
				hc_expect_rejoined_terminal(t, &w.f, "after-r2")
				hits += {.Race_Rejoin_Refuses_Upgrade}
			}
		}
		hc_race_unblock(); hc_race_hooks_clear(); hc_fake_done(w)
	}

	// Race 3: Failed UPGRADE write holds hc.wmu until upgrade_release_locked finishes, protecting pending frames queued during rejoin.
	{
		w := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}})
		hc_race = {pause_reader = true, pause_upgrade_fail = true, pause_connect_close = true, fake = &w.f}
		when ODIN_TEST {
			holder_test_after_reader_drop = proc() {
				hc_race_check_mutex()
				if sync.atomic_load(&hc_race.pause_reader) {sync.atomic_store(&hc_race.pause_reader, false); sync.sema_post(&hc_race.reader_at_drop); sync.sema_wait(&hc_race.release_reader)}
				hc_race_check_mutex()
			}
			holder_test_after_upgrade_send = proc(sent: bool) {
				hc_race_check_mutex()
				if !sent && sync.atomic_load(&hc_race.pause_upgrade_fail) {sync.atomic_store(&hc_race.pause_upgrade_fail, false); sync.sema_post(&hc_race.upgrade_after_send); sync.sema_wait(&hc_race.release_upgrade)}
				hc_race_check_mutex()
			}
			holder_test_after_connect_close = proc() {
				hc_race_check_mutex()
				if sync.atomic_load(&hc_race.pause_connect_close) {sync.atomic_store(&hc_race.pause_connect_close, false); sync.sema_post(&hc_race.rejoin_fd_closed); sync.sema_wait(&hc_race.release_rejoin_conn)}
				hc_race_check_mutex()
			}
		}
		if testing.expect(t, holder_wanted()) {
			sync.atomic_store(&w.f.drop, true)
			if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.reader_at_drop, 3 * time.Second)) {
				res: Holder_Upgrade_Result
				th := thread.create_and_start_with_poly_data(&res, hc_race_upgrade_worker)
				if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.upgrade_after_send, 3 * time.Second)) {
					wmu_released_early := sync.try_lock(&hc.wmu)
					if wmu_released_early do sync.unlock(&hc.wmu)
					sync.sema_post(&hc_race.release_reader)
					if wmu_released_early {
						if sync.sema_wait_with_timeout(&hc_race.rejoin_fd_closed, 3 * time.Second) do holder_input(3, transmute([]u8)string("queued-during-rejoin"))
						sync.sema_post(&hc_race.release_upgrade)
						thread.join(th); thread.destroy(th)
						sync.sema_post(&hc_race.release_rejoin_conn)
					} else {
						sync.sema_post(&hc_race.release_upgrade)
						thread.join(th); thread.destroy(th)
						if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.rejoin_fd_closed, 3 * time.Second)) {
							holder_input(3, transmute([]u8)string("queued-during-rejoin"))
						}
						sync.sema_post(&hc_race.release_rejoin_conn)
					}
					defer delete(res.error)
					testing.expect(t, !wmu_released_early && !sync.atomic_load(&hc_race.both_seen))
					testing.expect(t, wait_until(3000, proc() -> bool {
						return sync.atomic_load(&hc.lost) || (!sync.atomic_load(&hc.rejoining) && hc.on && sync.atomic_load(&hc_race.fake.hellos) >= 2)
					}))
					testing.expect(t, !sync.atomic_load(&hc.lost) && !holder_upgrading())
					hc_expect_rejoined_terminal(t, &w.f, "queued-during-rejoin")
					hits += {.Race_Wmu_Held_Pending_Safe}
				} else {
					hc_race_unblock(); thread.join(th); thread.destroy(th); delete(res.error)
				}
			}
		}
		hc_race_unblock(); hc_race_hooks_clear(); hc_fake_done(w)
	}

	// Race 4: Half-closed peer lets UPGRADE write succeed while reader sees EOF -> takes holder_reattach cleanly.
	{
		w := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, drop_half_close = true})
		hc_race = {pause_reader = true, fake = &w.f}
		when ODIN_TEST {
			holder_test_after_reader_drop = proc() {
				if sync.atomic_load(&hc_race.pause_reader) {sync.atomic_store(&hc_race.pause_reader, false); sync.sema_post(&hc_race.reader_at_drop); sync.sema_wait(&hc_race.release_reader)}
			}
			holder_test_after_upgrade_send = proc(sent: bool) {if sent do sync.sema_post(&hc_race.upgrade_after_send)}
			holder_test_before_upgrade_release = proc() {sync.atomic_store(&hc_race.reattached, true)}
		}
		if testing.expect(t, holder_wanted()) {
			sync.atomic_store(&w.f.drop, true)
			if testing.expect(t, sync.sema_wait_with_timeout(&hc_race.reader_at_drop, 3 * time.Second)) {
				res: Holder_Upgrade_Result
				th := thread.create_and_start_with_poly_data(&res, hc_race_upgrade_worker)
				ok_send := testing.expect(t, sync.sema_wait_with_timeout(&hc_race.upgrade_after_send, 3 * time.Second))
				sync.sema_post(&hc_race.release_reader)
				thread.join(th); thread.destroy(th)
				defer delete(res.error)
				if ok_send {
					testing.expect(t, sync.atomic_load(&hc_race.reattached) && !res.ok && !res.lost && !res.timed_out && strings.contains(res.error, "nothing was upgraded"))
					testing.expect(t, !holder_upgrading() && !sync.atomic_load(&hc.rejoining) && hc.on && !sync.atomic_load(&hc.lost))
					holder_input(3, transmute([]u8)string("after-r4"))
					hc_expect_rejoined_terminal(t, &w.f, "after-r4")
					hits += {.Race_Half_Close_Reattach}
				}
			}
		}
		hc_race_unblock(); hc_race_hooks_clear(); hc_fake_done(w)
	}

	for hit in Hit do testing.expectf(t, hit in hits, "concurrency race witness %v never reached", hit)
}

// ---- 14. Shell foreground busy check (#135), full socket non-blocking, and missing-record fail-closed ----

@(test)
holder_shell_busy_check :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {
		Login_Busy, Prompt_Idle, Timeout_Unknown, Fg_Busy, Reattach_Unknown, Late_Unknown,
		Multi_Shared_Deadline, Lost_Unknown, Exited_Idle, Full_Socket_Fast, No_Record_Fail_Closed,
	}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-fg-*")
	pid := i64(os.get_pid())
	send :: proc(tab: u64) -> string {return run_command(Send_Text{tab_id = tab, text = "y"}, {kind = .Control}).error}

	// Part A: Full FOREGROUND state machine (login command, idle, timeout, busy, reattach, late, 8-term deadline, lost, exited).
	w1 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3), hc_fake_term(4)}, fg_pgid = pid})
	s1 := hc_fg_adopt(t, &w1.f, proj)
	if len(s1.tabs) == 3 {
		sh, login := s1.tabs[1].id, s1.tabs[2].id
		st4, _ := socket_tokens_start_of(4)
		st3, _ := socket_tokens_start_of(3)
		testing.expect(t, close_needs_confirm(s1.tabs[2]) && send(login) == FG_BUSY && st4.command && !st3.command)
		hits += {.Login_Busy}

		testing.expect(t, !close_needs_confirm(s1.tabs[1]) && send(sh) == "")
		hits += {.Prompt_Idle}

		sync.atomic_store(&w1.f.fg_pgid, 0)
		testing.expect(t, close_needs_confirm(s1.tabs[1]) && send(sh) == FG_UNKNOWN)
		hits += {.Timeout_Unknown}

		sync.atomic_store(&w1.f.fg_pgid, 424242)
		testing.expect(t, close_needs_confirm(s1.tabs[1]) && send(sh) == FG_BUSY)
		hits += {.Fg_Busy}

		sync.atomic_store(&w1.f.fg_pgid, pid)
		testing.expect(t, !close_needs_confirm(s1.tabs[1]))
		sync.atomic_store(&w1.f.fg_pgid, 0)
		sync.atomic_store(&hc_fg_unasked, false)
		th := thread.create_and_start(hc_fg_reattach_soon)
		x := term_of(sh)
		testing.expect_value(t, pty_foreground(&x.pty), Foreground.Unknown)
		thread.join(th); thread.destroy(th)
		testing.expect(t, !sync.atomic_load(&hc_fg_unasked))
		hits += {.Reattach_Unknown}

		sync.atomic_store(&hc_fg_unasked, false)
		th = thread.create_and_start(hc_fg_answer_late)
		testing.expect_value(t, pty_foreground(&x.pty), Foreground.Unknown)
		thread.join(th); thread.destroy(th)
		testing.expect(t, !sync.atomic_load(&hc_fg_unasked))
		hits += {.Late_Unknown}

		ids := make([dynamic]u32, context.temp_allocator)
		pids := make([dynamic]i32, context.temp_allocator)
		for _ in 0 ..< 8 {
			p, ok := holder_spawn({"/bin/sh"}, "/", {"PATH=/usr/bin:/bin"}, 80, 24, 640, 384)
			testing.expect(t, ok)
			append(&ids, p.held); append(&pids, p.pid)
		}
		start := time.tick_now()
		testing.expect(t, holder_foreground_check(ids[:], pids[:]) == .Unknown && time.tick_since(start) < time.Second)
		hits += {.Multi_Shared_Deadline}

		sync.lock(&hc.mu); h3 := hc.held[3]; h3.eof, h3.lost = true, true; sync.unlock(&hc.mu)
		testing.expect(t, close_needs_confirm(s1.tabs[1]) && send(sh) == FG_UNKNOWN)
		hits += {.Lost_Unknown}

		sync.lock(&hc.mu); h3.lost = false; sync.unlock(&hc.mu)
		testing.expect(t, pty_foreground(&x.pty) == .Idle && !close_needs_confirm(s1.tabs[1]))
		hits += {.Exited_Idle}
	}
	hc_fake_done(w1)

	// Part B: Full socket returns Unknown immediately without blocking or marking stuck.
	w2 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3), hc_fake_term(4)}, fg_pgid = pid, no_read = true})
	holder_send_timeout = 200 * time.Millisecond
	s2 := hc_fg_adopt(t, &w2.f, proj)
	if len(s2.tabs) == 3 {
		fd := posix.FD(hc.fd)
		fl := posix.fcntl(fd, .GETFL)
		posix.fcntl(fd, .SETFL, fl | i32(posix.O_Flags{.NONBLOCK}))
		junk := make([]u8, 64 * 1024, context.temp_allocator)
		for posix.write(fd, raw_data(junk), len(junk)) > 0 {}
		posix.fcntl(fd, .SETFL, fl)
		start := time.tick_now()
		testing.expect(t, close_needs_confirm(s2.tabs[1]) && time.tick_since(start) < 150 * time.Millisecond)
		sync.lock(&hc.mu)
		fg_out := hc.held[3].fg_out
		stuck := sync.atomic_load(&hc.stuck)
		sync.unlock(&hc.mu)
		testing.expect(t, !fg_out && !stuck && send(s2.tabs[1].id) == FG_UNKNOWN)
		hits += {.Full_Socket_Fast}
	}
	hc_fake_done(w2)

	// Part C: Adopted shell without tokens.json record fails closed as busy.
	w3 := hc_fake_new(t, {mode = .Welcome, terms = {hc_fake_term(3)}, fg_pgid = pid})
	b3 := make(map[u32]Held_Start, context.temp_allocator)
	b3[3] = {kind = .Shell}
	text3 := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"ffff-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":1}}]}}`, w3.f.instance, proj, proj, proj, proj)
	hc_adopt_run(t, &w3.f, text3, b3, tokens = false)
	s3 := &state.open_sessions[len(state.open_sessions) - 1]
	if testing.expect(t, len(s3.tabs) == 2 && s3.tabs[1].status == .Running) {
		testing.expect(t, close_needs_confirm(s3.tabs[1]) && send(s3.tabs[1].id) == FG_BUSY)
		hits += {.No_Record_Fail_Closed}
	}
	hc_fake_done(w3)
	for hit in Hit do testing.expectf(t, hit in hits, "busy check witness %v never reached", hit)
}

// ---- 15. INPUT_IF_IDLE guarding (#141, rev 8) and legacy FOREGROUND+INPUT fallback (rev 7) ----

@(test)
holder_input_guard_matrix :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = hc_begin(t)
	Hit :: enum {Rev8_Written, Rev8_Login_Blocked, Rev8_Too_Long, Rev8_Busy, Rev8_Unknown, Rev8_Gone, Ui_Plain_Input, Rev7_Legacy_Fallback}
	hits: bit_set[Hit]
	proj := hc_temp_dir(t, "dh-guard-*")
	pid := i64(os.get_pid())
	send :: proc(tab: u64, text := "ls\n") -> string {return run_command(Send_Text{tab_id = tab, text = text}, {kind = .Control}).error}

	// Part A: holder_rev 8 uses INPUT_IF_IDLE for control send_text, plain INPUT for UI paste.
	w1 := hc_fake_new(t, {mode = .Welcome, holder_rev = 8, terms = {hc_fake_term(3), hc_fake_term(4)}, fg_pgid = pid})
	s1 := hc_fg_adopt(t, &w1.f, proj)
	if len(s1.tabs) == 3 {
		sh, login := s1.tabs[1].id, s1.tabs[2].id
		term_feed_replayed(term_of(sh), transmute([]u8)string(BRACKETED))

		testing.expect(t, send(sh) == "" && hc_wait_count(&w1.f, .Input_If_Idle, 3, 1))
		testing.expect(t, hc_got_payload(&w1.f, .Input_If_Idle, 3) == "\x1b[200~ls\x1b[201~\r" && fake_holder_count(&w1.f, .Foreground, 3) == 0 && fake_holder_count(&w1.f, .Input, 3) == 0)
		hits += {.Rev8_Written}

		testing.expect(t, send(login) == FG_BUSY && fake_holder_count(&w1.f, .Input_If_Idle, 4) == 0)
		hits += {.Rev8_Login_Blocked}

		testing.expect(t, send(sh, strings.repeat("x", 65 * 1024, context.temp_allocator)) == "text too long for a shell prompt: a control caller sends at most 64 KB" && fake_holder_count(&w1.f, .Input_If_Idle, 3) == 1)
		hits += {.Rev8_Too_Long}

		sync.atomic_store(&w1.f.fg_pgid, 424242); testing.expect_value(t, send(sh), FG_BUSY); hits += {.Rev8_Busy}
		sync.atomic_store(&w1.f.fg_pgid, 0);      testing.expect_value(t, send(sh), FG_UNKNOWN); hits += {.Rev8_Unknown}
		sync.atomic_store(&w1.f.input_gone, true); testing.expect_value(t, send(sh), "the tab's process has exited"); hits += {.Rev8_Gone}
		testing.expect(t, hc_wait_count(&w1.f, .Input_If_Idle, 3, 4) && fake_holder_count(&w1.f, .Foreground, 3) == 0 && fake_holder_count(&w1.f, .Input, 3) == 0)

		run_command(Send_Text{tab_id = sh, text = "ls\n"}, {kind = .UI})
		testing.expect(t, hc_wait_count(&w1.f, .Input, 3, 1) && strings.has_suffix(hc_got_payload(&w1.f, .Input, 3), "\x1b[201~"))
		hits += {.Ui_Plain_Input}
	}
	hc_fake_done(w1)

	// Part B: holder_rev 7 falls back to FOREGROUND + plain INPUT with trailing Enter after bracketed paste.
	w2 := hc_fake_new(t, {mode = .Welcome, holder_rev = 7, terms = {hc_fake_term(3), hc_fake_term(4)}, fg_pgid = pid})
	s2 := hc_fg_adopt(t, &w2.f, proj)
	if len(s2.tabs) == 3 {
		term_feed_replayed(term_of(s2.tabs[1].id), transmute([]u8)string(BRACKETED))
		testing.expect_value(t, send(s2.tabs[1].id, "ls\r\n"), "")
		testing.expect(t, fake_holder_count(&w2.f, .Input_If_Idle) == 0 && fake_holder_count(&w2.f, .Foreground, 3) >= 1)
		testing.expect(t, hc_wait_count(&w2.f, .Input, 3, 1) && hc_got_payload(&w2.f, .Input, 3) == "\x1b[200~ls\x1b[201~\r")
		hits += {.Rev7_Legacy_Fallback}
	}
	hc_fake_done(w2)
	for hit in Hit do testing.expectf(t, hit in hits, "input guard witness %v never reached", hit)
}
