package core

// A fake session holder for the app side's tests (holder_client_test.odin): one listening
// socket in a temp runtime dir, served by a thread that answers HELLO as told (WELCOME with
// the given terminals and TAILs, REFUSED, or nothing), then records every frame the app sends
// and answers SPAWN, PING, FOREGROUND (fg_pgid) and GOODBYE. It runs in this process, so the peer checks pass (same
// pid at both ends). Never the real holder, never launchd (DECKHAND_HOLDER_DIRECT=1 in case a
// start falls through to a launch).

import "base:runtime"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import hw "../holderwire"
import "../trust"

@(private = "file")
fake_holder_ids: [1]string

// The test binary's executable name: the fake holder's (holder_stop_ours reads it). Read once.
fake_holder_bin_name :: proc() -> string {
	@(static) name: string
	if name == "" {
		exe := holder_pid_exe(i32(posix.getpid()))
		name = strings.clone(exe[strings.last_index_byte(exe, '/') + 1:], runtime.heap_allocator())
	}
	return name
}

Fake_Mode :: enum {
	Welcome,
	Refuse,
	Silent, // accepts, never answers
	Hangup, // accepts one connection, closes it unanswered and goes away (a holder shutting down)
}

Fake_Got :: struct {
	kind:     hw.Kind,
	terminal: u32,
	mode:     string, // GOODBYE's
	conn:     int, // which HELLO's connection it came on (1 = the first)
	payload:  string, // INPUT's bytes (temp)
}

Fake_Holder :: struct {
	mode:      Fake_Mode,
	refuse_code: string, // .Refuse's code ("wire" when empty)
	no_read:   bool, // after the WELCOME, never read again (the app's sends block)
	no_listen: bool, // only the dirs: no socket, no thread
	instance:  string,
	previous:  string,
	terms:     []hw.Welcome_Terminal,
	tails:     [][]u8, // one per terminal (its offset - len = the TAIL's start)
	output:    []u8, // sent as OUTPUT of the first terminal right after the TAILs (while the app attaches)
	// UPGRADE: the fake closes the connection, as the exec does, and answers the reattach with
	// WELCOME{previous: upgrade}, the TAILs and then, in the same write, this as OUTPUT of the
	// first terminal and its EXITED (code 7). After that it sends nothing more, PONG included.
	upgrade_output: []u8,
	upgraded:  bool,
	// The holder's pong-timeout drop (#108): once the test sets drop (atomic), the fake closes the
	// connection, as conn_drop does, and keeps listening. A later HELLO is WELCOMEd again (with
	// rejoin_instance in place of instance when set: a different holder run), the TAILs, then
	// rejoin_output as OUTPUT of the first terminal.
	drop:            bool,
	drop_half_close: bool, // on drop, shutdown(SHUT_WR) and drain until client closes (so client sees EOF while a racing write can still succeed)
	trace:           ^Holder_Trace, // optional reconnect transcript
	rejoin_instance: string,
	rejoin_output:   []u8,
	rejoin_delay:    time.Duration, // the second WELCOME waits this long (the core is reattaching meanwhile)
	relisten_delay:  time.Duration, // after the drop the socket is gone this long (connects fail: the core waits with no connection)
	deaf:            bool, // (atomic) the fake reads nothing more until it drops: what the app sends stays unread, as with a holder that drops a core
	upgrade_drops:   bool, // UPGRADE: the fake closes as a pong-timeout drop does (no upgrade: the next WELCOME says crash)
	fg_pgid:         i64, // (atomic) FOREGROUND is answered with this foreground group; 0: not yet (late:
	                      // once it is set, each held-back one is answered first, saying "at the prompt", an old state)
	fg_owed:         [dynamic]u32, // the fake thread's: the terminals of FOREGROUNDs not answered yet
	holder_rev:      i64, // WELCOME's (0: 1, an old holder that knows no INPUT_IF_IDLE)
	input_gone:      bool, // (atomic) INPUT_IF_IDLE is answered "gone"; else by fg_pgid: written (the
	                       // shell's own group), busy (another), no answer (0)
	hellos:    int, // HELLOs so far (atomic)
	helloed:   bool, // a HELLO came (atomic)
	key:       [32]u8,
	dir:       string, // the runtime dir (also home_root/..)
	path:      string,
	lfd, cfd:  Sock_Fd,
	th:        ^thread.Thread,
	wake:      Wake_Pipe,
	mu:        sync.Mutex,
	got:       [dynamic]Fake_Got,
	stop:      bool,
	saved_root: string,
}

// A runtime dir and data dir of the test's own, the fake listening in it. keep_sessions as given.
fake_holder_start :: proc(t: ^testing.T, f: ^Fake_Holder, keep := true) {
	context.allocator = runtime.heap_allocator()
	fake_holder_ids[0] = trust.own_signature().identifier
	for i in 0 ..< 32 do f.key[i] = u8(i * 13 + 1)
	if f.instance == "" do f.instance = "fake-instance-1"
	if f.previous == "" do f.previous = "handover"
	f.dir = fmt.aprintf("%s/dkf-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.set_env("DECKHAND_RUNTIME_DIR", f.dir)
	os.set_env("DECKHAND_HOLDER_DIRECT", "1") // never launchd, whatever a start falls through to
	testing.expect_value(t, runtime_dir_prepare(f.dir, RUNTIME_HOLDER_NEED), "")
	f.saved_root = home_root
	home_root = fmt.aprintf("%s/data", f.dir)
	os.make_directory_all(home_root)
	f.path = fmt.aprintf("%s/holder-0000fa01.sock", f.dir)
	f.cfd, f.lfd = -1, -1
	holder_client_forget()
	holder_test_allowed = true
	when TEST_HOOKS do holder_peer_ids = fake_holder_ids[:] // the fake is this test binary: its own identifier (P9)
	when TEST_HOOKS do holder_bin_name = fake_holder_bin_name() // and its own executable (holder_alive)
	state.settings.keep_sessions = keep
	if f.no_listen do return
	ok: bool
	f.lfd, ok = sock_listen(f.path)
	testing.expect(t, ok, "fake holder listens")
	f.stop = false
	_ = wake_pipe_open(&f.wake)
	f.th = thread.create_and_start_with_data(f, fake_holder_main)
	if f.th == nil do wake_pipe_close(&f.wake)
}

fake_holder_stop :: proc(f: ^Fake_Holder) {
	if hc.on do holder_shutdown() // whatever it attached to stops (a real holder, if a test went wrong)
	holder_client_forget()
	holder_test_allowed = false
	when TEST_HOOKS do holder_peer_ids = trust.CORE_IDS
	when TEST_HOOKS do holder_bin_name = HOLDER_BIN
	sync.atomic_store(&f.stop, true)
	wake_pipe_signal(&f.wake)
	if f.cfd >= 0 do sock_shutdown(f.cfd)
	if f.th != nil {
		thread.join(f.th)
		thread.destroy(f.th)
		f.th = nil
	}
	wake_pipe_close(&f.wake)
	if f.lfd >= 0 {
		sock_close(f.lfd)
		sock_unlink(f.path)
		f.lfd = -1
	}
	socket_tokens_disable(false)
	home_root = f.saved_root
	os.unset_env("DECKHAND_HOLDER_DIRECT")
	state.settings.keep_sessions = false
	for g in f.got do delete(g.payload, runtime.heap_allocator())
	delete(f.got)
	f.got = nil
	delete(f.fg_owed)
	f.fg_owed = nil
}

// The frames the app sent so far (after HELLO), copied.
fake_holder_got :: proc(f: ^Fake_Holder) -> []Fake_Got {
	sync.lock(&f.mu)
	defer sync.unlock(&f.mu)
	return strings_clone_got(f.got[:])
}

@(private = "file")
strings_clone_got :: proc(g: []Fake_Got) -> []Fake_Got {
	out := make([]Fake_Got, len(g), context.temp_allocator)
	copy(out, g)
	return out
}

fake_holder_count :: proc(f: ^Fake_Holder, kind: hw.Kind, terminal: u32 = 0) -> int {
	n := 0
	for g in fake_holder_got(f) do if g.kind == kind && (terminal == 0 || g.terminal == terminal) do n += 1
	return n
}

// Waits up to ms for cond (polled every 10 ms).
wait_until :: proc(ms: int, cond: proc() -> bool) -> bool {
	for _ in 0 ..< ms / 10 {
		if cond() do return true
		time.sleep(10 * time.Millisecond)
	}
	return cond()
}

@(private = "file")
fake_send :: proc(f: ^Fake_Holder, kind: hw.Kind, id: u32, msg: $T) {
	out := make([dynamic]u8, context.temp_allocator)
	hw.encode(&out, kind, id, msg)
	sock_write_all(f.cfd, out[:])
}

@(private = "file")
fake_holder_main :: proc(data: rawptr) {
	f := (^Fake_Holder)(data)
	context.allocator = runtime.heap_allocator()
	for !sync.atomic_load(&f.stop) {
		if !wake_poll_readable(f.lfd, &f.wake, 50) do continue
		fd, ok := sock_accept(f.lfd, 0)
		if !ok do continue
		if f.mode == .Hangup {
			sock_close(f.lfd)
			sock_unlink(f.path)
			f.lfd = -1
			time.sleep(20 * time.Millisecond) // the app has sent HELLO: EOF, not a refusal
			sock_close(fd)
			return
		}
		f.cfd = fd
		fake_serve(f)
		sock_close(fd)
		f.cfd = -1
		if f.relisten_delay > 0 && sync.atomic_load(&f.drop) && sync.atomic_load(&f.hellos) == 1 {
			sock_close(f.lfd)
			sock_unlink(f.path)
			f.lfd = -1
			wake_pipe_wait(&f.wake, max(int(time.duration_milliseconds(f.relisten_delay)), 1))
			if !sync.atomic_load(&f.stop) do f.lfd, _ = sock_listen(f.path)
		}
		free_all(context.temp_allocator)
	}
}

@(private = "file")
fake_serve :: proc(f: ^Fake_Holder) {
	rx: hw.Stream
	defer hw.stream_destroy(&rx)
	buf := make([]u8, 64 * 1024)
	defer delete(buf)
	hello := false
	for !sync.atomic_load(&f.stop) {
		if hello && sync.atomic_load(&f.hellos) == 1 && sync.atomic_load(&f.drop) {
			if f.drop_half_close {
				posix.shutdown(posix.FD(f.cfd), .WR)
				for !sync.atomic_load(&f.stop) {
					if !wake_poll_readable(f.cfd, &f.wake, 50) do continue
					if sock_read(f.cfd, buf) <= 0 do break
				}
			}
			return // the holder's conn_drop: closed, nothing more
		}
		if hello && sync.atomic_load(&f.hellos) == 1 && sync.atomic_load(&f.deaf) {
			wake_pipe_wait(&f.wake, 10)
			continue
		}
		if hello && f.no_read {
			wake_pipe_wait(&f.wake, 10)
			continue
		}
		if len(f.fg_owed) > 0 && sync.atomic_load(&f.fg_pgid) != 0 {
			for id in f.fg_owed do fake_send(f, .Foreground_Is, id, hw.Foreground_Is{pgid = i64(posix.getpid())}) // late, and old
			clear(&f.fg_owed)
		}
		if !wake_poll_readable(f.cfd, &f.wake, 50) do continue
		n := sock_read(f.cfd, buf)
		if n <= 0 do return
		hw.stream_feed(&rx, buf[:n])
		for {
			fr, err := hw.stream_next(&rx)
			if err != .None do break
			kind := hw.Kind(fr.kind)
			if !hello {
				if kind != .Hello do return
				hello = true
				sync.atomic_store(&f.helloed, true)
				sync.atomic_add(&f.hellos, 1)
				switch f.mode {
				case .Refuse:
					fake_send(f, .Refused, 0, hw.Refused{code = f.refuse_code != "" ? f.refuse_code : "wire", error = "fake: refused"})
					// open until the app closes, as the holder lingers: the app checks its peer
					// before it acts on the REFUSED (a closed peer can't be read)
					for _ in 0 ..< 100 {
						if sync.atomic_load(&f.stop) do break
						if wake_poll_readable(f.cfd, &f.wake, 10) && sock_read(f.cfd, buf) <= 0 do break
					}
					return
				case .Silent, .Hangup:
				case .Welcome:
					rejoin := sync.atomic_load(&f.hellos) > 1
					if rejoin && f.rejoin_delay > 0 {
						wake_pipe_wait(&f.wake, max(int(time.duration_milliseconds(f.rejoin_delay)), 1))
						if sync.atomic_load(&f.stop) do return
					}
					w := hw.Welcome{wire = hw.WIRE, instance = rejoin && f.rejoin_instance != "" ? f.rejoin_instance : f.instance, pid = i64(posix.getpid()), holder_rev = max(f.holder_rev, 1), previous = f.upgraded ? "upgrade" : rejoin ? "crash" : f.previous, hmac_key = string(hex.encode(f.key[:], context.temp_allocator)), terminals = f.terms}
					out := make([dynamic]u8, context.temp_allocator)
					replay := rejoin && f.trace != nil
					if replay do w.terminals = f.trace.listed
					hw.encode(&out, .Welcome, 0, w)
					for wt, i in w.terminals {
						tail := i < len(f.tails) ? f.tails[i] : nil
						if replay do tail = transmute([]u8)fmt.tprintf("id-%d", wt.id)
						hw.encode_output(&out, .Tail, u32(wt.id), wt.offset - u64(len(tail)), tail)
					}
					if replay && sync.atomic_load(&f.hellos) == 2 {
						if f.trace.fault == .Truncated {
							// Lose the last byte of the last TAIL. Keep the peer readable
							// for the identity check until the core closes its end.
							sync.atomic_store(&f.trace.cut, sock_write_all(f.cfd, out[:len(out)-1]))
							posix.shutdown(posix.FD(f.cfd), .WR)
							continue
						}
						if f.trace.fault == .EOF do hw.encode(&out, .Foreground_Is, 3, hw.Foreground_Is{pgid = 103})
					}
					if len(f.output) > 0 && len(f.terms) > 0 && !f.upgraded {
						hw.encode_output(&out, .Output, u32(f.terms[0].id), f.terms[0].offset, f.output)
					}
					if rejoin && len(f.rejoin_output) > 0 && len(f.terms) > 0 {
						hw.encode_output(&out, .Output, u32(f.terms[0].id), f.terms[0].offset, f.rejoin_output)
					}
					if f.upgraded && len(f.upgrade_output) > 0 && len(f.terms) > 0 {
						t0 := f.terms[0]
						hw.encode_output(&out, .Output, u32(t0.id), t0.offset, f.upgrade_output)
						hw.encode(&out, .Exited, u32(t0.id), hw.Exited{code = 7, offset = t0.offset + u64(len(f.upgrade_output))})
					}
					sock_write_all(f.cfd, out[:]) // one write: what follows the TAILs arrives with them
				}
				continue
			}
			g := Fake_Got{kind = kind, terminal = fr.terminal, conn = sync.atomic_load(&f.hellos)}
			if kind == .Input do g.payload = strings.clone(string(fr.payload), runtime.heap_allocator()) // freed by fake_holder_stop
			rid, rbytes, re := hw.decode_input_if_idle(fr)
			if kind == .Input_If_Idle && re == .None do g.payload = strings.clone(string(rbytes), runtime.heap_allocator())
			#partial switch kind {
			case .Spawn:
				fake_send(f, .Spawned, fr.terminal, hw.Spawned{pid = i64(posix.getpid()), pgid = i64(posix.getpid())})
			case .Ping:
				if !f.upgraded do fake_send(f, .Pong, 0, hw.Empty{})
			case .Foreground:
				if pg := sync.atomic_load(&f.fg_pgid); pg == 0 do append(&f.fg_owed, fr.terminal)
				else do fake_send(f, .Foreground_Is, fr.terminal, hw.Foreground_Is{pgid = pg})
			case .Input_If_Idle:
				pg := sync.atomic_load(&f.fg_pgid)
				res := sync.atomic_load(&f.input_gone) ? "gone" : pg == i64(posix.getpid()) ? "written" : "busy"
				if re == .None && (pg != 0 || res == "gone") do fake_send(f, .Input_Result, fr.terminal, hw.Input_Result{id = i64(rid), result = res})
			case .Upgrade:
				if f.upgrade_drops {
					sync.lock(&f.mu)
					append(&f.got, g)
					sync.unlock(&f.mu)
					return // a drop, not an exec: the same image answers the next HELLO
				}
				f.upgraded = true
				sync.lock(&f.mu)
				append(&f.got, g)
				sync.unlock(&f.mu)
				return // the exec: this connection closes; the next one is the new image's
			case .Goodbye:
				m: hw.Goodbye
				hw.decode(fr, .Goodbye, &m, context.temp_allocator)
				g.mode = m.mode == "handover" ? "handover" : "shutdown"
				if m.mode == "handover" {
					acks := make([dynamic]hw.Ack_Terminal, context.temp_allocator)
					listed := f.terms
					if f.trace != nil && g.conn > 1 do listed = f.trace.listed
					for wt in listed do append(&acks, hw.Ack_Terminal{id = wt.id, offset = wt.offset})
					fake_send(f, .Goodbye_Ack, 0, hw.Goodbye_Ack{terminals = acks[:]})
				}
			}
			sync.lock(&f.mu)
			append(&f.got, g)
			sync.unlock(&f.mu)
		}
	}
}

// EOF -> automatic rejoin, or an interrupted TAIL / another holder run ->
// lost -> Restart session holder. A row is a complete, replayable schedule.
@(private = "file")
Holder_Fault :: enum {EOF, Truncated, Reused}

@(private = "file")
Holder_Trace :: struct {
	fault:  Holder_Fault,
	listed: []hw.Welcome_Terminal,
	cut:    bool, // written by the fake after sending a partial TAIL
}

@(private = "file")
holder_trace_stop :: proc(f: ^Fake_Holder) {
	if f.dir == "" do return
	tk_reset() // frees the terminals, closing their held PTYs before the client goes
	delete(held_holder)
	held_holder = ""
	home := home_root
	fake_holder_stop(f)
	os.remove_all(f.dir)
	delete(home)
	delete(f.path)
	delete(f.dir)
	f^ = {}
}

@(private = "file")
holder_trace_replay :: proc(t: ^testing.T, f: ^Fake_Holder, trace: ^Holder_Trace, reverse: bool) -> bool {
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
	defer holder_trace_stop(f)
	f.trace = trace
	f.terms = []hw.Welcome_Terminal{{id = 3, pid = 103, cols = 24, rows = 4}, {id = 4, pid = 104, cols = 24, rows = 4}}
	if trace.fault == .Reused do f.rejoin_instance = "next-run"
	fake_holder_start(t, f)
	if !testing.expectf(t, f.th != nil && f.lfd >= 0, "fake not listening") do return false
	held_holder = strings.clone(f.instance)
	s := Open_Session{id = 1, tabs = make([dynamic]Tab, context.temp_allocator)}
	state.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	for i in 0 ..< 2 {
		id := reverse ? 4 - i : 3 + i
		append(&s.tabs, Tab{id = u64(10 + id), kind = Shell_Tab{}, held = u32(id), status = .Not_Started})
	}
	append(&state.open_sessions, s)
	holder_adopt_all()
	for tab in s.tabs {
		x := term_of(tab.id)
		if !testing.expectf(t, x != nil && x.running && x.pty.held == u32(tab.id - 10), "initial ownership: tab %d", tab.id) do return false
	}
	sync.atomic_store(&f.drop, true)
	wake_pipe_signal(&f.wake)
	// The reader signals either loss or the foreground response behind the
	// second WELCOME. No clock-driven interleaving or polling for output.
	sync.lock(&hc.mu)
	until := time.tick_add(time.tick_now(), 3 * time.Second)
	for !hc.lost && hc.held[3] != nil && hc.held[3].fg == 0 {
		left := time.tick_diff(time.tick_now(), until)
		if left <= 0 do break
		sync.cond_wait_with_timeout(&hc.cond, &hc.mu, left)
	}
	lost, joined := hc.lost, hc.epoch == 1 && hc.held[3] != nil && hc.held[3].fg == 103
	sync.unlock(&hc.mu)
	if !testing.expectf(t, trace.fault == .EOF ? joined && !lost : lost && !joined, "%v: lost=%v joined=%v", trace.fault, lost, joined) do return false
	if !testing.expectf(t, sync.atomic_load(&trace.cut) == (trace.fault == .Truncated), "%v: partial write", trace.fault) do return false
	pump_all()
	if lost {
		for &tab in s.tabs do if !testing.expectf(t, tab.status == .Exited && tab_held_away(&tab) == u32(tab.id - 10), "tab %d not waiting", tab.id) do return false
		r := holder_recover(false)
		if !testing.expectf(t, r.ok, "%v: %s", trace.fault, r.error) do return false
	}
	if !testing.expectf(t, !holder_lost_view().lost && holder_wanted() && sync.atomic_load(&f.hellos) == (lost ? 3 : 2), "%v: not attached", trace.fault) do return false
	// Every id is accounted for exactly once: claimed by its old tab, or
	// deliberately kept unseen (unknown to this workspace / another run).
	sync.lock(&hc.mu)
	accounted := len(hc.held) == len(trace.listed)
	for wt in trace.listed {
		h := hc.held[u32(wt.id)]
		claim := wt.id != 9 && trace.fault != .Reused
		accounted = accounted && h != nil && h.id == u32(wt.id) && h.claimed == claim && h.kept != claim
	}
	sync.unlock(&hc.mu)
	if !testing.expectf(t, accounted && len(terms) == 2, "%v: orphaned terminal", trace.fault) do return false
	inputs := make(map[u32]bool, context.temp_allocator)
	for &tab in s.tabs {
		id := u32(tab.id - 10)
		live := false
		for wt in trace.listed do if wt.id == i64(id) && trace.fault != .Reused do live = true
		x := term_of(tab.id)
		owned := x != nil && x.running == live && x.pty.held == (live ? id : 0) && x.pty.pid == (live ? i32(100 + id) : 0)
		settled := tab.status == (live ? .Running : .Exited) && tab_held_away(&tab) == 0 && tab.held == 0
		if !testing.expectf(t, owned && settled, "%v: tab %d expected live=%v", trace.fault, tab.id, live) do return false
		if live {
			b := strings.builder_make(context.temp_allocator)
			screen_dump(x.gt, &b)
			if !testing.expectf(t, strings.contains(strings.to_string(b), fmt.tprintf("id-%d", id)), "tab %d wrong tail", tab.id) do return false
			term_paste(x, fmt.tprintf("tab-%d", tab.id))
			inputs[id] = true
		}
	}
	// A reply on the new connection fences all earlier writes before inspecting the wire.
	if !testing.expectf(t, holder_goodbye("handover"), "GOODBYE not sent") do return false
	sync.lock(&hc.mu)
	until = time.tick_add(time.tick_now(), 3 * time.Second)
	for !hc.acked && !hc.lost {
		left := time.tick_diff(time.tick_now(), until)
		if left <= 0 do break
		sync.cond_wait_with_timeout(&hc.cond, &hc.mu, left)
	}
	acked := hc.acked
	sync.unlock(&hc.mu)
	for g in fake_holder_got(f) do if g.kind == .Input {
		if !testing.expectf(t, inputs[g.terminal] && g.conn == (lost ? 3 : 2) && g.payload == fmt.tprintf("tab-%d", 10 + g.terminal), "misrouted input %v", g) do return false
		delete_key(&inputs, g.terminal)
	}
	return testing.expectf(t, acked && len(inputs) == 0 && fake_holder_count(f, .Spawn) == 0 && fake_holder_count(f, .Release) == 0, "%v: missing ACK/INPUT or unexpected spawn/release", trace.fault)
}

@(test)
holder_fault_traces :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	tk_env_keep(t, "DECKHAND_RUNTIME_DIR", "DECKHAND_HOLDER_DIRECT")
	f := new(Fake_Holder)
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		holder_trace_stop((^Fake_Holder)(p))
		free(p, runtime.heap_allocator())
	}, f)
	h: struct {eof, truncated, reused, unknown, mixed, reversed, recovered: int}
	for reverse in ([]bool{false, true}) {
		for fault in Holder_Fault {
			for mask in 0 ..< 4 {
				if fault != .Truncated && mask != 3 do continue
				listed := make([dynamic]hw.Welcome_Terminal, context.temp_allocator)
				for id in ([]int{9, 4, 3}) {
					if id == 9 && fault == .EOF do continue
					if id != 9 && mask & (1 << uint(id - 3)) == 0 do continue
					append(&listed, hw.Welcome_Terminal{id = i64(id), pid = i64(100 + id), cols = 24, rows = 4, offset = 4})
				}
				trace := Holder_Trace{fault = fault, listed = listed[:]}
				if !holder_trace_replay(t, f, &trace, reverse) {
					testing.expectf(t, false, "fault=%v survivors=%d reverse=%v", fault, mask, reverse)
					return
				}
				switch fault {
				case .EOF: h.eof += 1
				case .Truncated: h.truncated += 1
				case .Reused: h.reused += 1
				}
				if fault != .EOF do h.unknown += 1
				if fault == .Truncated && mask != 0 do h.recovered += 1
				if mask == 1 || mask == 2 do h.mixed += 1
				if reverse do h.reversed += 1
			}
		}
	}
	fmt.println("holder traces", h)
	testing.expectf(t, h.eof > 0 && h.truncated > 0 && h.reused > 0 && h.unknown > 0 && h.mixed > 0 && h.reversed > 0 && h.recovered > 0, "unreached: %v", h)
}
