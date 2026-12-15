package holder

// An in-process holder and a fake core over a socketpair, with /bin/sh children. Every test
// pumps holder_step on its own thread and verifies structural invariants (hl_check / hl_ring_check).

import "base:runtime"
import "core:bytes"
import "core:c"
import "core:crypto"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "../holderwire"

// ---- Shared package test harness (also used by state_test, reexec_test, supervisor_test) ----

Got :: struct {
	kind:    holderwire.Kind,
	term:    u32,
	payload: []u8,
}

Fake :: struct {
	fd:     c.int,
	rx:     holderwire.Stream,
	frames: [dynamic]Got,
	seen:   int, // frames wait_for has looked at
	eof:    bool,
}

when ODIN_OS == .Linux {
	LS_DEV_FD :: []string{"0", "1", "2", "3"}
} else {
	LS_DEV_FD :: []string{"0", "1", "2", "3", "4"}
}

test_cfg :: proc() -> Config {
	cfg := default_config()
	cfg.quiet = true
	cfg.idle_exit = time.Hour
	cfg.reap_interval = 5 * time.Millisecond
	cfg.exit_grace = 300 * time.Millisecond
	cfg.shutdown_wait = 500 * time.Millisecond
	return cfg
}

new_test_holder :: proc(t: ^testing.T, cfg := Config{}) -> ^Holder {
	cfg := cfg
	if cfg.pong_timeout == 0 do cfg = test_cfg()
	h, err := holder_new(cfg)
	testing.expect_value(t, err, Start_Error.None)
	return h
}

fake_connect :: proc(t: ^testing.T, h: ^Holder) -> ^Fake {
	sv: [2]c.int
	sync.mutex_lock(&fork_lock)
	ok := socketpair(AF_UNIX, SOCK_STREAM, 0, &sv) == 0
	if ok do for fd in sv do set_cloexec(fd)
	sync.mutex_unlock(&fork_lock)
	testing.expect(t, ok)
	set_nonblock(sv[0])
	set_nosigpipe(sv[0])
	testing.expect(t, holder_attach(h, sv[1]))
	f := new(Fake)
	f.fd = sv[0]
	return f
}

fake_free :: proc(f: ^Fake) {
	if f == nil do return
	if f.fd >= 0 do close(f.fd)
	for g in f.frames do delete(g.payload)
	delete(f.frames)
	holderwire.stream_destroy(&f.rx)
	free(f)
}

fake_write :: proc(f: ^Fake, b: []u8) {
	b := b
	for len(b) > 0 {
		n := send(f.fd, raw_data(b), len(b), MSG_NOSIGNAL)
		if n <= 0 do return
		b = b[n:]
	}
}

fake_send :: proc(f: ^Fake, kind: holderwire.Kind, term: u32, msg: $T) {
	out := make([dynamic]u8, context.temp_allocator)
	holderwire.encode(&out, kind, term, msg)
	fake_write(f, out[:])
}

fake_input :: proc(f: ^Fake, term: u32, s: string) {
	out := make([dynamic]u8, context.temp_allocator)
	holderwire.encode_input(&out, term, transmute([]u8)s)
	fake_write(f, out[:])
}

fake_read :: proc(f: ^Fake) {
	buf: [64 * 1024]u8
	for {
		n := recv(f.fd, &buf, len(buf), 0)
		if n == 0 do f.eof = true
		if n <= 0 do break
		holderwire.stream_feed(&f.rx, buf[:n])
	}
	for {
		fr, err := holderwire.stream_next(&f.rx)
		if err != .None do break
		append(&f.frames, Got{holderwire.Kind(fr.kind), fr.terminal, bytes.clone(fr.payload)})
	}
}

wait_for :: proc(h: ^Holder, f: ^Fake, kind: holderwire.Kind, term: u32 = 0, timeout := 3 * time.Second) -> (Got, bool) {
	start := time.tick_now()
	for {
		for f.seen < len(f.frames) {
			g := f.frames[f.seen]
			f.seen += 1
			if g.kind == kind && g.term == term do return g, true
		}
		if time.tick_since(start) > timeout do return {}, false
		holder_step(h, 2)
		fake_read(f)
	}
}

fake_hangup :: proc(f: ^Fake) {sock_shutdown(f.fd, SHUT_WR)}

wait_eof :: proc(h: ^Holder, f: ^Fake, timeout := 3 * time.Second) -> bool {
	start := time.tick_now()
	for !f.eof {
		if time.tick_since(start) > timeout do return false
		holder_step(h, 2)
		fake_read(f)
	}
	return true
}

pump :: proc(h: ^Holder, d: time.Duration, f: ^Fake = nil) {
	start := time.tick_now()
	for time.tick_since(start) < d {
		holder_step(h, 2)
		if f != nil do fake_read(f)
	}
}

hello :: proc(t: ^testing.T, h: ^Holder, f: ^Fake) -> holderwire.Welcome {
	fake_send(f, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE})
	g, ok := wait_for(h, f, .Welcome)
	testing.expect(t, ok, "no WELCOME")
	w: holderwire.Welcome
	testing.expect_value(t, holderwire.decode(holderwire.Frame{u8(g.kind), g.term, g.payload}, .Welcome, &w, context.temp_allocator), holderwire.Msg_Error.None)
	return w
}

decode_got :: proc(g: Got, kind: holderwire.Kind, msg: ^$T) -> bool {
	return holderwire.decode(holderwire.Frame{u8(g.kind), g.term, g.payload}, kind, msg, context.temp_allocator) == .None
}

sh_spawn :: proc(f: ^Fake, id: u32, script: string, cols := i64(80), rows := i64(24), xpixel := i64(640), ypixel := i64(384)) {
	fake_send(f, .Spawn, id, holderwire.Spawn {
		argv = {"/bin/sh", "-c", script}, env = {"PATH=/usr/bin:/bin", "LANG=C"}, cwd = "/",
		cols = cols, rows = rows, xpixel = xpixel, ypixel = ypixel,
	})
}

spawn_ok :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, id: u32, script: string) -> holderwire.Spawned {
	sh_spawn(f, id, script)
	g, ok := wait_for(h, f, .Spawned, id)
	testing.expectf(t, ok, "terminal %d: no SPAWNED", id)
	s: holderwire.Spawned
	decode_got(g, .Spawned, &s)
	return s
}

output_of :: proc(t: ^testing.T, f: ^Fake, term: u32, from: u64 = 0) -> string {
	sb := strings.builder_make(context.temp_allocator)
	at := from
	for g in f.frames {
		if g.term != term || (g.kind != .Output && g.kind != .Tail) do continue
		start, b, _ := holderwire.decode_output(holderwire.Frame{u8(g.kind), g.term, g.payload})
		if g.kind == .Tail do at = start
		else do testing.expectf(t, start == at, "terminal %d: OUTPUT starts at %d, expected %d", term, start, at)
		strings.write_bytes(&sb, b)
		at = start + u64(len(b))
	}
	return strings.to_string(sb)
}

wait_output :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, term: u32, want: string, timeout := 3 * time.Second) -> bool {
	start := time.tick_now()
	for !strings.contains(output_of(t, f, term), want) {
		if time.tick_since(start) > timeout do return false
		holder_step(h, 2)
		fake_read(f)
	}
	return true
}

exited_of :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, term: u32) -> (holderwire.Exited, bool) {
	g, ok := wait_for(h, f, .Exited, term)
	e: holderwire.Exited
	if ok do decode_got(g, .Exited, &e)
	return e, ok
}

test_run_dir :: proc(t: ^testing.T, name: string) -> (run: string, crun: cstring) {
	r: [4]u8
	crypto.rand_bytes(r[:])
	tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if tmp == "" do tmp = "/tmp"
	run = fmt.tprintf("%s/dh-%s-%s", tmp, name, string(hex.encode(r[:], context.temp_allocator)))
	crun = strings.clone_to_cstring(run, context.temp_allocator)
	// A parallel holder or relaunch bind can briefly set the process umask to 0177,
	// leaving a 0600 directory we cannot enter. chmod is independent of the mask.
	if testing.expect_value(t, posix.mkdir(crun, posix.S_IRWXU), posix.result.OK) {
		testing.expect_value(t, posix.chmod(crun, posix.S_IRWXU), posix.result.OK)
	}
	return
}

mask_empty :: proc(s: string) -> bool {
	v, ok := strconv.parse_u64_of_base(strings.trim_space(s), 16)
	return ok && v == 0
}

slice_eq :: proc(a, b: []string) -> bool {
	if len(a) != len(b) do return false
	for x, i in a do if x != b[i] do return false
	return true
}

// ---- Structural invariants (Rule 1: pure read-only, invoked automatically across tests) ----

@(private = "file")
hl_ring_check :: proc(t: ^testing.T, r: ^Ring, cap: int, loc := #caller_location) {
	if cap <= 0 {
		testing.expectf(t, len(r.buf) == 0 && r.head == 0, "ring cap=%d non-empty len=%d head=%d", cap, len(r.buf), r.head, loc = loc)
		return
	}
	testing.expectf(t, len(r.buf) <= cap, "ring len %d > cap %d", len(r.buf), cap, loc = loc)
	if len(r.buf) < cap do testing.expectf(t, r.head == 0, "ring not full len=%d cap=%d head=%d", len(r.buf), cap, r.head, loc = loc)
	else do testing.expectf(t, r.head >= 0 && r.head < cap, "ring head %d out of [0, %d)", r.head, cap, loc = loc)
}

@(private = "file")
hl_check :: proc(t: ^testing.T, h: ^Holder, loc := #caller_location) {
	if h == nil do return
	testing.expect(t, h.instance != "", "holder instance empty", loc = loc)
	testing.expectf(t, h.previous == "none" || h.previous == "handover" || h.previous == "crash", "bad previous %q", h.previous, loc = loc)
	testing.expectf(t, h.successor == "" || len(h.successor) == 64, "bad successor len %d", len(h.successor), loc = loc)
	testing.expectf(t, (h.listen_fd >= 0) == (h.sock_path != ""), "listen_fd=%d sock_path=%q out of sync", h.listen_fd, h.sock_path, loc = loc)
	if h.shutting_down do testing.expect(t, h.listen_fd < 0 && h.sock_path == "" && h.core == nil, "shutting_down still listening or attached", loc = loc)
	if h.done do testing.expect(t, h.listen_fd < 0 && h.sock_path == "", "done holder still listening", loc = loc)

	core_found, active_welcomed := false, 0
	serials := make(map[u64]bool, len(h.conns), context.temp_allocator)
	for cn in h.conns {
		if !testing.expect(t, cn != nil, "nil conn", loc = loc) do continue
		testing.expectf(t, cn.fd >= 0 && cn.out_head >= 0 && cn.out_head <= len(cn.out), "conn fd=%d out_head=%d len=%d", cn.fd, cn.out_head, len(cn.out), loc = loc)
		testing.expectf(t, cn.serial > 0 && cn.serial <= h.serials && !(cn.serial in serials), "bad or dup serial %d", cn.serial, loc = loc)
		serials[cn.serial] = true
		if cn.linger do testing.expect(t, cn.closing, "linger without closing", loc = loc)
		if cn == h.core do core_found = true
		if cn.welcomed && !cn.closing && !cn.dead {
			active_welcomed += 1
			testing.expect(t, cn == h.core, "active welcomed conn != h.core", loc = loc)
		}
	}
	if h.core != nil do testing.expect(t, core_found && h.core.welcomed && !h.core.dead && !h.core.closing, "invalid h.core", loc = loc)
	testing.expectf(t, active_welcomed <= 1, "multiple active welcomed conns: %d", active_welcomed, loc = loc)

	tids := make(map[u32]bool, len(h.terms), context.temp_allocator)
	for tm in h.terms {
		if !testing.expect(t, tm != nil, "nil term", loc = loc) do continue
		testing.expectf(t, tm.id != 0 && !(tm.id in tids), "bad or dup term id %d", tm.id, loc = loc)
		tids[tm.id] = true
		hl_ring_check(t, &tm.tail, h.cfg.tail_cap, loc)
		testing.expectf(t, u64(ring_len(&tm.tail)) <= tm.offset, "term %d tail %d > offset %d", tm.id, ring_len(&tm.tail), tm.offset, loc = loc)
		if tm.released do testing.expectf(t, tm.master < 0 && len(tm.input) == 0, "released term %d holds master=%d input=%d", tm.id, tm.master, len(tm.input), loc = loc)
		if !tm.pending do testing.expectf(t, tm.exec_fd < 0, "non-pending term %d holds exec_fd %d", tm.id, tm.exec_fd, loc = loc)
		if tm.final do testing.expectf(t, tm.reaped && !tm.pending, "final term %d not reaped or pending", tm.id, loc = loc)
		if tm.eof do testing.expectf(t, len(tm.input) == 0, "eof term %d has %d queued input", tm.id, len(tm.input), loc = loc)
		testing.expectf(t, tm.cols >= 1 && tm.cols <= MAX_COLS && tm.rows >= 1 && tm.rows <= MAX_ROWS, "term %d bad size %dx%d", tm.id, tm.cols, tm.rows, loc = loc)
	}
}

// ---- Composable LIFO testing.cleanup fixtures & protocol helpers ----

@(private = "file")
Hl_Clean :: struct {
	t:     ^testing.T,
	h:     ^Holder,
	f:     ^Fake,
	path:  string,
	alloc: runtime.Allocator,
}

@(private = "file")
hl_begin :: proc(t: ^testing.T) {
	// Registered FIRST so it runs LAST in LIFO after all holder/fake/dir cleanups.
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
}

@(private = "file")
hl_holder :: proc(t: ^testing.T, cfg := Config{}) -> ^Holder {
	h := new_test_holder(t, cfg)
	if h == nil do return nil
	cl := new(Hl_Clean, runtime.heap_allocator())
	cl^ = {t = t, h = h, alloc = context.allocator}
	testing.cleanup(t, proc(p: rawptr) {
		cl := (^Hl_Clean)(p)
		context.allocator = cl.alloc
		hl_check(cl.t, cl.h)
		holder_free(cl.h, true)
		free(cl, runtime.heap_allocator())
	}, cl)
	hl_check(t, h)
	return h
}

@(private = "file")
hl_connect :: proc(t: ^testing.T, h: ^Holder) -> ^Fake {
	f := fake_connect(t, h)
	cl := new(Hl_Clean, runtime.heap_allocator())
	cl^ = {f = f, alloc = context.allocator}
	testing.cleanup(t, proc(p: rawptr) {
		cl := (^Hl_Clean)(p)
		context.allocator = cl.alloc
		fake_free(cl.f)
		free(cl, runtime.heap_allocator())
	}, cl)
	return f
}

@(private = "file")
hl_rig :: proc(t: ^testing.T, cfg := Config{}) -> (h: ^Holder, f: ^Fake, w: holderwire.Welcome) {
	hl_begin(t)
	h = hl_holder(t, cfg)
	if h == nil do return
	f = hl_connect(t, h)
	w = hello(t, h, f)
	hl_check(t, h)
	return
}

@(private = "file")
hl_dir :: proc(t: ^testing.T, name: string) -> string {
	dir, _ := test_run_dir(t, name)
	cl := new(Hl_Clean, runtime.heap_allocator())
	cl.path = strings.clone(dir, runtime.heap_allocator())
	testing.cleanup(t, proc(p: rawptr) {
		cl := (^Hl_Clean)(p)
		_ = os.remove_all(cl.path)
		delete(cl.path, runtime.heap_allocator())
		free(cl, runtime.heap_allocator())
	}, cl)
	return dir
}

@(private = "file")
hl_expect_msg :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, kind: holderwire.Kind, $T: typeid, term: u32 = 0, timeout := 3 * time.Second, loc := #caller_location) -> (m: T, ok: bool) {
	g, got := wait_for(h, f, kind, term, timeout)
	ok = got && decode_got(g, kind, &m)
	testing.expectf(t, ok, "terminal %d: expected %v", term, kind, loc = loc)
	return
}

@(private = "file")
hl_wait_terms :: proc(h: ^Holder, want: int, f: ^Fake = nil, timeout := 3 * time.Second) -> bool {
	start := time.tick_now()
	for len(h.terms) != want {
		if time.tick_since(start) > timeout do return false
		holder_step(h, 2)
		if f != nil do fake_read(f)
	}
	return true
}

@(private = "file")
hl_release_wait :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, id: u32, want := 0, loc := #caller_location) {
	fake_send(f, .Release, id, holderwire.Empty{})
	testing.expectf(t, hl_wait_terms(h, want, f), "terminal %d: RELEASE did not leave %d terms", id, want, loc = loc)
}

@(private = "file")
hl_handover :: proc(t: ^testing.T, h: ^Holder, f: ^Fake, successor := false, check_linger := false) -> holderwire.Goodbye_Ack {
	fake_send(f, .Goodbye, 0, holderwire.Goodbye{mode = "handover", successor = successor})
	ack, _ := hl_expect_msg(t, h, f, .Goodbye_Ack, holderwire.Goodbye_Ack)
	if check_linger {
		pump(h, 40 * time.Millisecond, f)
		testing.expect(t, !f.eof, "holder closed right after GOODBYE_ACK instead of lingering")
	}
	fake_hangup(f)
	testing.expect(t, wait_eof(h, f), "holder did not close after core hangup")
	hl_check(t, h)
	return ack
}

// ---- 1. Differential ring buffer model ----

@(test)
ring_model_differential :: proc(t: ^testing.T) {
	hl_begin(t)
	Hit :: enum {Zero_Cap, Empty_Push, Partial_Fill, Exact_Cap, Wrap_Once, Wrap_Multi, Over_Cap}
	hits: bit_set[Hit]
	rng: u64 = 0x9e3779b97f4a7c15
	next_u32 :: proc(s: ^u64) -> u32 {
		s^ = s^ * 6364136223846793005 + 1442695040888963407
		return u32(s^ >> 32)
	}
	for cap in ([]int{0, 1, 2, 7, 8, 16}) {
		r: Ring
		defer ring_destroy(&r)
		model := make([dynamic]u8, context.temp_allocator)
		wraps := 0
		if cap == 0 do hits += {.Zero_Cap}
		lens := []int{0, 1, max(cap - 1, 0), 1, cap, cap + 3, 2 * cap + 5, 1}
		for step in 0 ..< len(lens) + 24 {
			n := step < len(lens) ? lens[step] : int(next_u32(&rng) % u32(max(cap * 2 + 3, 4)))
			chunk := make([]u8, n, context.temp_allocator)
			for i in 0 ..< n do chunk[i] = u8('!' + (int(next_u32(&rng)) % 90))
			prev_len := ring_len(&r)
			ring_push(&r, cap, chunk)
			hl_ring_check(t, &r, cap)
			if cap > 0 {
				append(&model, ..chunk)
				if len(model) > cap do remove_range(&model, 0, len(model) - cap)
			}
			testing.expectf(t, string(ring_bytes(&r)) == string(model[:]), "cap=%d step=%d mismatch", cap, step)
			testing.expect_value(t, ring_len(&r), len(model))
			if n == 0 do hits += {.Empty_Push}
			else if cap > 0 {
				if len(model) < cap do hits += {.Partial_Fill}
				else if prev_len < cap && n < cap do hits += {.Exact_Cap}
				else if n >= cap do hits += {.Over_Cap}
				else {
					wraps += 1
					hits += {.Wrap_Once}
					if wraps >= 2 do hits += {.Wrap_Multi}
				}
			}
		}
	}
	for hit in Hit do testing.expectf(t, hit in hits, "ring witness %v never reached", hit)
}

// ---- 2. Terminal lifecycle: SPAWN, INPUT/OUTPUT offsets, RESIZE, FOREGROUND, SIGNAL, RELEASE ----

@(test)
terminal_lifecycle_io_resize_signals :: proc(t: ^testing.T) {
	h, f, w := hl_rig(t)
	if h == nil do return
	Hit :: enum {Spawned, Foreground, Bad_Resize_Ignored, Resized, Exited_Ordered, Post_Reap_Signal_Noop, Release_Ended, Sig_Pid, Sig_Pgroup, Release_Live}
	hits: bit_set[Hit]

	testing.expect(t, w.previous == "none" && w.holder_rev == i64(HOLDER_REV) && len(w.terminals) == 0)

	// Phase 1: spawn -> pixels & foreground -> bad/good resize -> input/output -> exit -> release.
	s := spawn_ok(t, h, f, 7, `stty size; printf 'ready\n'; read x; stty size; printf 'got:%s\n' "$x"; exit 3`)
	testing.expect(t, s.pid > 0 && s.pgid == s.pid && wait_output(t, h, f, 7, "24 80") && wait_output(t, h, f, 7, "ready"))
	hits += {.Spawned}
	t7 := live_term(h, 7)
	if !testing.expect(t, t7 != nil) do return
	ws: Winsize
	ioctl(t7.master, TIOCGWINSZ, &ws)
	testing.expect_value(t, ws, Winsize{ws_row = 24, ws_col = 80, ws_xpixel = 640, ws_ypixel = 384})

	fake_send(f, .Foreground, 7, holderwire.Empty{})
	fg, fgok := hl_expect_msg(t, h, f, .Foreground_Is, holderwire.Foreground_Is, 7)
	testing.expect(t, fgok && fg.pgid == s.pid)
	hits += {.Foreground}

	fake_send(f, .Resize, 7, holderwire.Resize{cols = 100, rows = 30, xpixel = 900, ypixel = 70000}) // past u16: ignored
	pump(h, 15 * time.Millisecond, f)
	ioctl(t7.master, TIOCGWINSZ, &ws)
	testing.expect_value(t, ws, Winsize{ws_row = 24, ws_col = 80, ws_xpixel = 640, ws_ypixel = 384})
	hits += {.Bad_Resize_Ignored}

	fake_send(f, .Resize, 7, holderwire.Resize{cols = 100, rows = 30, xpixel = 900, ypixel = 65535})
	fake_input(f, 7, "hello\n")
	e, eok := exited_of(t, h, f, 7)
	testing.expect(t, eok && e.code == 3 && e.signal == 0)
	ioctl(t7.master, TIOCGWINSZ, &ws)
	testing.expect_value(t, ws, Winsize{ws_row = 30, ws_col = 100, ws_xpixel = 900, ws_ypixel = 65535})
	out := output_of(t, f, 7)
	testing.expect(t, strings.contains(out, "30 100") && strings.contains(out, "got:hello") && e.offset == u64(len(out)), out)
	hits += {.Resized}

	last_out, exited_at := -1, -1
	for fr, i in f.frames {
		if fr.term == 7 && fr.kind == .Output do last_out = i
		if fr.term == 7 && fr.kind == .Exited do exited_at = i
	}
	testing.expect(t, last_out < exited_at, "OUTPUT after EXITED")
	hits += {.Exited_Ordered}

	fake_send(f, .Signal, 7, holderwire.Signal{signal = 15, target = "pid"})
	pump(h, 15 * time.Millisecond, f)
	testing.expect_value(t, len(h.terms), 1)
	hits += {.Post_Reap_Signal_Noop}
	hl_release_wait(t, h, f, 7)
	hits += {.Release_Ended}

	// Phase 2: SIGNAL pid and pgroup (kills background child in same process group).
	spawn_ok(t, h, f, 1, "exec /bin/sleep 5")
	fake_send(f, .Signal, 1, holderwire.Signal{signal = 15, target = "pid"})
	e1, ok1 := exited_of(t, h, f, 1)
	testing.expect(t, ok1 && e1.signal == 15)
	hl_release_wait(t, h, f, 1)
	hits += {.Sig_Pid}

	spawn_ok(t, h, f, 2, `/bin/sleep 5 & echo "bg=$!"; wait`)
	testing.expect(t, wait_output(t, h, f, 2, "\n"))
	out2 := output_of(t, f, 2)
	bg := 0
	if idx := strings.index(out2, "bg="); testing.expect(t, idx >= 0, out2) {
		for ch in out2[idx + 3:] {
			if ch < '0' || ch > '9' do break
			bg = bg * 10 + int(ch - '0')
		}
	}
	testing.expect(t, bg > 0)
	fake_send(f, .Signal, 2, holderwire.Signal{signal = 15, target = "pgroup"})
	e2, ok2 := exited_of(t, h, f, 2)
	testing.expect(t, ok2 && e2.signal == 15)
	gone := false
	for _ in 0 ..< 100 {
		if kill(c.int(bg), 0) != 0 {gone = true; break}
		time.sleep(5 * time.Millisecond)
	}
	testing.expect(t, gone, "background child survived pgroup signal")
	hl_release_wait(t, h, f, 2)
	hits += {.Sig_Pgroup}

	// Phase 3: RELEASE live terminal hangs up child and sends no EXITED.
	s3 := spawn_ok(t, h, f, 3, "exec /bin/sleep 5")
	hl_release_wait(t, h, f, 3)
	testing.expect(t, kill(c.int(s3.pid), 0) != 0, "child outlived RELEASE")
	for fr in f.frames do testing.expect(t, fr.term != 3 || fr.kind != .Exited, "EXITED after RELEASE")
	hl_check(t, h)
	hits += {.Release_Live}
	for hit in Hit do testing.expectf(t, hit in hits, "lifecycle witness %v never reached", hit)
}

// ---- 3. Spawn refusal matrix, cwd handling, and pre-exec gate ----

@(test)
spawn_refusal_matrix_and_exec_gate :: proc(t: ^testing.T) {
	hl_begin(t)
	gate: [2]c.int
	sync.mutex_lock(&fork_lock)
	testing.expect(t, pipe(&gate) == 0)
	for fd in gate do set_cloexec(fd)
	sync.mutex_unlock(&fork_lock)
	defer {close(gate[0]); close(gate[1])}

	cfg := test_cfg()
	cfg.spawn_timeout, cfg.test_spawn_gate = 10 * time.Second, gate[0]
	h := hl_holder(t, cfg)
	if h == nil do return
	f := hl_connect(t, h)
	hello(t, h, f)

	Hit :: enum {
		Id_Zero, Missing_Prog, Rel_Argv, Bad_Cols_Zero, Bad_Cols_Max, Bad_Rows_Max, Bad_Cols_U16,
		Bad_Cwd_Enotdir, Inherit_Cwd, Id_In_Use, Bad_Resize_Kept, Gated_Pong, Gated_Early_Input, Gated_Timeout,
	}
	hits: bit_set[Hit]

	// Part A: gated pre-exec spawn keeps loop responsive, preserves early input, and times out cleanly.
	sh_spawn(f, 1, `read x; printf 'got:%s\n' "$x"; exit 0`)
	fake_input(f, 1, "early\n")
	start := time.tick_now()
	fake_send(f, .Ping, 0, holderwire.Empty{})
	_, pong := wait_for(h, f, .Pong, 0, 5 * time.Second)
	testing.expect(t, pong && time.tick_since(start) < 5 * time.Second, "no PONG while gated")
	for g in f.frames do testing.expect(t, g.kind != .Spawned, "SPAWNED before exec")
	hits += {.Gated_Pong}

	b: u8 = 1
	write(gate[1], &b, 1)
	_, ok1 := wait_for(h, f, .Spawned, 1)
	testing.expect(t, ok1 && wait_output(t, h, f, 1, "got:early"), "gated SPAWNED or early INPUT lost")
	_, e1 := exited_of(t, h, f, 1)
	testing.expect(t, e1)
	hl_release_wait(t, h, f, 1)
	hits += {.Gated_Early_Input}

	h.cfg.spawn_timeout = 150 * time.Millisecond
	sh_spawn(f, 2, "exit 0")
	mt, tok := hl_expect_msg(t, h, f, .Spawn_Failed, holderwire.Spawn_Failed, 2, 5 * time.Second)
	testing.expect(t, tok && strings.contains(mt.error, "timed out") && hl_wait_terms(h, 0, f, 2 * time.Second) && live_term(h, 2) == nil)
	hits += {.Gated_Timeout}

	h.cfg.test_spawn_gate, h.cfg.spawn_timeout = 0, 10 * time.Second

	// Part B: non-directory cwd fails with ENOTDIR without executing; empty cwd inherits.
	dir := hl_dir(t, "cwd")
	marker := fmt.tprintf("%s/ran", dir)
	cwd_req := holderwire.Spawn{argv = {"/bin/sh", "-c", `: > "$1"`, "sh", marker}, cwd = "/bin/sh", cols = 80, rows = 24}
	fake_send(f, .Spawn, 10, cwd_req)
	mc, cok := hl_expect_msg(t, h, f, .Spawn_Failed, holderwire.Spawn_Failed, 10)
	testing.expect_value(t, mc.error, fmt.tprintf("exec: errno %d", int(posix.Errno.ENOTDIR)))
	for fr in f.frames do testing.expect(t, fr.term != 10 || fr.kind != .Spawned)
	testing.expect(t, cok && hl_wait_terms(h, 0, f) && !os.exists(marker), "bad cwd executed or leaked")
	hits += {.Bad_Cwd_Enotdir}

	cwd_req.cwd = ""
	fake_send(f, .Spawn, 11, cwd_req)
	_, ok11 := wait_for(h, f, .Spawned, 11)
	_, ex11 := exited_of(t, h, f, 11)
	testing.expect(t, ok11 && ex11 && os.exists(marker))
	hl_release_wait(t, h, f, 11)
	hits += {.Inherit_Cwd}

	// Part C: table-driven refusal matrix + live-term preservation across invalid resizes.
	base := holderwire.Spawn{argv = {"/bin/sh", "-c", "exit 0"}, env = {"PATH=/usr/bin:/bin"}, cwd = "/", cols = 80, rows = 24}
	cases := []struct {id: u32, req: holderwire.Spawn, hit: Hit} {
		{0, base, .Id_Zero},
		{21, {argv = {"/nonexistent/prog"}, cwd = "/", cols = 80, rows = 24}, .Missing_Prog},
		{22, {argv = {"sh"}, cwd = "/", cols = 80, rows = 24}, .Rel_Argv},
		{23, {argv = base.argv, cwd = "/", cols = 0, rows = 24}, .Bad_Cols_Zero},
		{24, {argv = base.argv, cwd = "/", cols = MAX_COLS + 1, rows = 24}, .Bad_Cols_Max},
		{25, {argv = base.argv, cwd = "/", cols = 80, rows = MAX_ROWS + 1}, .Bad_Rows_Max},
		{26, {argv = base.argv, cwd = "/", cols = 70000, rows = 24}, .Bad_Cols_U16},
	}
	for c in cases {
		fake_send(f, .Spawn, c.id, c.req)
		m, ok := hl_expect_msg(t, h, f, .Spawn_Failed, holderwire.Spawn_Failed, c.id)
		testing.expect(t, ok && m.error != "")
		hits += {c.hit}
	}

	spawn_ok(t, h, f, 28, "exec /bin/sleep 30")
	sh_spawn(f, 28, "exit 0")
	mdup, dok := hl_expect_msg(t, h, f, .Spawn_Failed, holderwire.Spawn_Failed, 28)
	testing.expect(t, dok && mdup.error != "")
	hits += {.Id_In_Use}

	fake_send(f, .Resize, 28, holderwire.Resize{cols = 100000, rows = 30, xpixel = 1, ypixel = 1})
	fake_send(f, .Resize, 28, holderwire.Resize{cols = 100, rows = 0, xpixel = 1, ypixel = 1})
	pump(h, 15 * time.Millisecond, f)
	testing.expect(t, hl_wait_terms(h, 1, f, 5 * time.Second))
	if t28 := live_term(h, 28); testing.expect(t, t28 != nil) {
		ws: Winsize
		ioctl(t28.master, TIOCGWINSZ, &ws)
		testing.expect_value(t, ws, Winsize{ws_row = 24, ws_col = 80, ws_xpixel = 640, ws_ypixel = 384})
		hits += {.Bad_Resize_Kept}
	}
	hl_check(t, h)
	for hit in Hit do testing.expectf(t, hit in hits, "spawn refusal witness %v never reached", hit)
}

// ---- 4. Grandchild holding PTY slave does not block EXITED (exit_grace) ----

@(test)
exited_while_grandchild_holds_pty :: proc(t: ^testing.T) {
	h, f, _ := hl_rig(t)
	if h == nil do return
	start := time.tick_now()
	pidf := fmt.tprintf("%s/grandchild.pid", hl_dir(t, "gc"))
	defer {
		b, _ := os.read_entire_file(pidf, context.temp_allocator)
		if pid, pok := strconv.parse_int(strings.trim_space(string(b))); pok && pid > 1 do kill(c.int(pid), SIGKILL)
	}
	spawn_ok(t, h, f, 1, fmt.tprintf(`(trap '' HUP; exec /bin/sleep 30) & echo $! > %s; printf bye; exit 2`, pidf))
	e, ok := exited_of(t, h, f, 1)
	testing.expect(t, ok && time.tick_since(start) < 10 * time.Second && e.code == 2)
	out := output_of(t, f, 1)
	testing.expect(t, out == "bye" && e.offset == u64(len(out)))
	hl_check(t, h)
}

// ---- 5. Child process hygiene: cloexec, stdio-only fds, original NOFILE, signals/sigmask ----

@(test)
child_process_hygiene :: proc(t: ^testing.T) {
	hl_begin(t)
	Hit :: enum {Cloexec_Pipe, Stdio_Clear, Fd_Limit_Raised, Child_Sigpipe_Default, Child_Mask_Empty, Child_Orig_Nofile, Child_Only_Stdio}
	hits: bit_set[Hit]

	F_GETFD :: 1
	fds: [2]c.int
	sync.mutex_lock(&fork_lock)
	testing.expect_value(t, pipe(&fds), 0)
	cloexec_inherited()
	sync.mutex_unlock(&fork_lock)
	defer {close(fds[0]); close(fds[1])}
	for fd in fds do testing.expectf(t, fcntl(fd, F_GETFD) & FD_CLOEXEC != 0, "fd %d not cloexec", fd)
	hits += {.Cloexec_Pipe}
	for fd in c.int(0) ..< 3 do testing.expectf(t, fcntl(fd, F_GETFD) & FD_CLOEXEC == 0, "stdio fd %d cloexec", fd)
	hits += {.Stdio_Clear}

	orig_rl: Rlimit
	testing.expect_value(t, getrlimit(RLIMIT_NOFILE, &orig_rl), 0)
	defer setrlimit(RLIMIT_NOFILE, &orig_rl)
	low := orig_rl
	low.cur = min(orig_rl.cur, 256)
	testing.expect_value(t, setrlimit(RLIMIT_NOFILE, &low), 0)
	raise_fd_limit()
	now_rl: Rlimit
	getrlimit(RLIMIT_NOFILE, &now_rl)
	testing.expect(t, now_rl.cur > low.cur || low.cur >= min(orig_rl.max, OPEN_MAX), "NOFILE not raised")
	hits += {.Fd_Limit_Raised}

	ign, old_act := Sigaction{handler = 1}, Sigaction{}
	sigaction(SIGPIPE, &ign, &old_act)
	defer sigaction(SIGPIPE, &old_act, nil)
	block, old_mask: u32 = 1 << u32(SIGUSR2 - 1), 0
	pthread_sigmask(SIG_BLOCK, &block, &old_mask)
	defer pthread_sigmask(SIG_SETMASK, &old_mask, nil)

	h := hl_holder(t)
	if h == nil do return
	f := hl_connect(t, h)
	hello(t, h, f)
	spawn_ok(t, h, f, 1, "exec /bin/sleep 5") // decoy holding another open PTY master
	spawn_ok(t, h, f, 2, `(yes; echo "st=$?" >&2) | head -c 1 >/dev/null; echo "NOFILE=$(ulimit -n)"; exec /bin/ps -o sigmask= -p $$`)
	_, ok2 := exited_of(t, h, f, 2)
	out2 := output_of(t, f, 2)
	lines := strings.split_lines(strings.trim_space(out2), context.temp_allocator)
	testing.expectf(t, ok2 && strings.contains(out2, "st=141"), "SIGPIPE not default: %q", out2)
	hits += {.Child_Sigpipe_Default}
	want_nofile := fmt.tprintf("NOFILE=%d", low.cur)
	has_nofile := false
	for line in strings.split_lines(out2, context.temp_allocator) do if strings.trim_space(line) == want_nofile {has_nofile = true; break}
	testing.expectf(t, has_nofile, "NOFILE not restored (want %q): %q", want_nofile, out2)
	hits += {.Child_Orig_Nofile}
	testing.expectf(t, len(lines) > 0 && mask_empty(lines[len(lines) - 1]), "sigmask not empty: %q", out2)
	hits += {.Child_Mask_Empty}

	spawn_ok(t, h, f, 3, `exec /bin/ls /dev/fd`)
	_, ok3 := exited_of(t, h, f, 3)
	fds_out := strings.fields(output_of(t, f, 3), context.temp_allocator)
	testing.expectf(t, ok3 && slice_eq(fds_out, LS_DEV_FD), "child holds extra fds: %v", fds_out)
	hits += {.Child_Only_Stdio}
	hl_check(t, h)
	for hit in Hit do testing.expectf(t, hit in hits, "hygiene witness %v never reached", hit)
}

// ---- 6. Handover, detached >TAIL_CAP tail, HMAC isolation, and successor reservation ----

@(test)
handover_tail_and_successor_protocol :: proc(t: ^testing.T) {
	cfg := test_cfg()
	cfg.successor_ttl = time.Hour
	h, a, wa := hl_rig(t, cfg)
	if h == nil do return
	Hit :: enum {
		Plain_Handover, Live_Continued, Hmac_Isolated, Detached_Tail_Cap, No_Dup_Exited,
		Secret_Refused_Empty, Secret_Refused_Wrong, Secret_Refused_Short, Secret_Welcomed,
		Secret_One_Use, Secret_Expired, Plain_No_Secret,
	}
	hits: bit_set[Hit]

	// Part A: live handover -> ack offsets match, linger verified, next core gets exact TAIL + OUTPUT.
	spawn_ok(t, h, a, 1, `read x; echo "line $x"; read y; echo "second $y"; exit 0`)
	fake_input(a, 1, "1\n")
	testing.expect(t, wait_output(t, h, a, 1, "line 1"))
	pump(h, 15 * time.Millisecond, a)
	ack_a := hl_handover(t, h, a, false, check_linger = true)
	got_a := output_of(t, a, 1)
	testing.expect(t, len(ack_a.terminals) == 1 && ack_a.terminals[0].offset == u64(len(got_a)) && ack_a.successor_secret == "")
	testing.expect_value(t, a.frames[len(a.frames) - 1].kind, holderwire.Kind.Goodbye_Ack)
	hits += {.Plain_Handover}

	b := hl_connect(t, h)
	wb := hello(t, h, b)
	testing.expect(t, wb.previous == "handover" && wb.terminals[0].offset == ack_a.terminals[0].offset && wb.terminals[0].exit == nil)
	testing.expect(t, wb.hmac_key == wa.hmac_key && wb.instance == wa.instance && len(wa.hmac_key) == 64)
	tg, tok := wait_for(h, b, .Tail, 1)
	tstart, tbytes, _ := holderwire.decode_output(holderwire.Frame{u8(tg.kind), tg.term, tg.payload})
	testing.expect(t, tok && tstart == 0 && string(tbytes) == got_a)
	fake_input(b, 1, "2\n")
	e1, e1ok := exited_of(t, h, b, 1)
	all1 := output_of(t, b, 1)
	testing.expect(t, e1ok && strings.has_prefix(all1, got_a) && strings.contains(all1[len(got_a):], "second 2") && e1.offset == u64(len(all1)))
	hl_release_wait(t, h, b, 1)
	hits += {.Live_Continued}

	for fk in ([]^Fake{a, b}) do for fr in fk.frames {
		has := strings.contains(string(fr.payload), wa.hmac_key)
		testing.expectf(t, has == (fr.kind == .Welcome), "HMAC key in %v frame: %v", fr.kind, has)
	}
	hits += {.Hmac_Isolated}

	// Part B: detached >TAIL_CAP output never stalls; next WELCOME reports exit + exact TAIL_CAP, no EXITED.
	spawn_ok(t, h, b, 2, `read x; yes 0123456789abcde | head -c 1500000; printf END; exit 5`)
	fake_input(b, 2, "go\n")
	hl_handover(t, h, b)
	start := time.tick_now()
	for !h.terms[0].final && time.tick_since(start) < 3 * time.Second do holder_step(h, 2)
	total := h.terms[0].offset
	testing.expect(t, h.terms[0].final && total > TAIL_CAP + 400000, "detached child stalled")

	c1 := hl_connect(t, h)
	wc := hello(t, h, c1)
	ex, has_exit := wc.terminals[0].exit.?
	testing.expect(t, wc.previous == "handover" && len(wc.terminals) == 1 && wc.terminals[0].offset == total && has_exit && ex.code == 5)
	tg2, tok2 := wait_for(h, c1, .Tail, 2)
	ts2, tb2, _ := holderwire.decode_output(holderwire.Frame{u8(tg2.kind), tg2.term, tg2.payload})
	testing.expect(t, tok2 && len(tb2) == TAIL_CAP && ts2 == total - TAIL_CAP && strings.has_suffix(string(tb2), "END"))
	hits += {.Detached_Tail_Cap}
	pump(h, 25 * time.Millisecond, c1)
	for fr in c1.frames do testing.expect(t, fr.kind != .Exited, "EXITED for terminal WELCOME listed ended")
	hl_release_wait(t, h, c1, 2)
	hits += {.No_Dup_Exited}

	// Part C: successor secret reservation (refusal matrix, linger, one-use rotation, TTL expiry, plain).
	expect_refused :: proc(t: ^testing.T, h: ^Holder, secret: string) {
		fk := hl_connect(t, h)
		fake_send(fk, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE, successor_secret = secret})
		r, ok := hl_expect_msg(t, h, fk, .Refused, holderwire.Refused)
		testing.expect(t, ok && r.code == "secret" && (secret == "" || !strings.contains(r.error, secret)))
		pump(h, 20 * time.Millisecond, fk)
		testing.expect(t, !fk.eof, "closed right after REFUSED{secret}")
		fake_hangup(fk)
		testing.expect(t, wait_eof(h, fk))
	}
	sec1 := strings.clone(hl_handover(t, h, c1, true).successor_secret, context.temp_allocator)
	testing.expect_value(t, len(sec1), 64)
	expect_refused(t, h, ""); hits += {.Secret_Refused_Empty}
	expect_refused(t, h, "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"); hits += {.Secret_Refused_Wrong}
	expect_refused(t, h, sec1[:32]); hits += {.Secret_Refused_Short}

	s_ok := hl_connect(t, h)
	fake_send(s_ok, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE, successor_secret = sec1})
	_, welcomed := wait_for(h, s_ok, .Welcome)
	testing.expect(t, welcomed)
	hits += {.Secret_Welcomed}

	sec2 := strings.clone(hl_handover(t, h, s_ok, true).successor_secret, context.temp_allocator)
	testing.expect(t, len(sec2) == 64 && sec2 != sec1)
	expect_refused(t, h, sec1)
	hits += {.Secret_One_Use}

	s_ok2 := hl_connect(t, h)
	fake_send(s_ok2, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE, successor_secret = sec2})
	_, welcomed2 := wait_for(h, s_ok2, .Welcome)
	testing.expect(t, welcomed2)

	h.cfg.successor_ttl = 150 * time.Millisecond
	sec3 := strings.clone(hl_handover(t, h, s_ok2, true).successor_secret, context.temp_allocator)
	testing.expect(t, len(sec3) == 64 && sec3 != sec2)
	pump(h, h.cfg.successor_ttl + 30 * time.Millisecond)
	after_exp := hl_connect(t, h)
	hello(t, h, after_exp)
	hits += {.Secret_Expired}
	testing.expect_value(t, hl_handover(t, h, after_exp, false).successor_secret, "")
	wf := hello(t, h, hl_connect(t, h))
	testing.expect_value(t, wf.previous, "handover")
	hits += {.Plain_No_Secret}

	for fk in ([]^Fake{c1, s_ok, s_ok2}) do for fr in fk.frames {
		testing.expectf(t, !strings.contains(string(fr.payload), sec2) || fr.kind == .Goodbye_Ack, "secret2 in %v frame", fr.kind)
		testing.expectf(t, !strings.contains(string(fr.payload), sec3) || fr.kind == .Goodbye_Ack, "secret3 in %v frame", fr.kind)
	}
	hl_check(t, h)
	for hit in Hit do testing.expectf(t, hit in hits, "handover witness %v never reached", hit)
}

// ---- 7. Connection admission, early-header/deadline/peer checks, ping timeout, and #108 rejoin ----

@(test)
connection_admission_ping_and_rejoin :: proc(t: ^testing.T) {
	hl_begin(t)
	Hit :: enum {
		Awake_Clock, Early_Frame_Dropped, Trickle_Deadline, Early_Header_Input, Early_Header_Big_Hello,
		Unknown_Kind, Refused_Attached, Refused_Wire, Ping_Kept_Alive, Silent_Dropped, Rejoined_Live,
	}
	hits: bit_set[Hit]

	a0, t0 := awake_now(), time.tick_now()
	time.sleep(30 * time.Millisecond)
	da, dt := time.tick_diff(a0, awake_now()), time.tick_since(t0)
	testing.expectf(t, da >= 20 * time.Millisecond && da <= dt + 5 * time.Millisecond, "awake %v tick %v", da, dt)
	hits += {.Awake_Clock}

	cfg := test_cfg()
	cfg.hello_timeout, cfg.pong_timeout = 150 * time.Millisecond, time.Hour
	h := hl_holder(t, cfg)
	if h == nil do return

	// Trickling HELLO dropped at hello_timeout from accept (not extended by each byte).
	trickle := hl_connect(t, h)
	hdr := make([dynamic]u8, context.temp_allocator)
	holderwire.put_header(&hdr, u8(holderwire.Kind.Hello), 0, 100)
	TRICKLE :: 9 + 100
	sent, start := 0, time.tick_now()
	for !trickle.eof && sent < TRICKLE && time.tick_since(start) < 10 * time.Second {
		fake_write(trickle, sent < len(hdr) ? hdr[sent:sent + 1] : transmute([]u8)string(" "))
		sent += 1
		pump(h, 15 * time.Millisecond, trickle)
	}
	testing.expectf(t, trickle.eof && sent < TRICKLE, "trickle eof=%v sent=%d", trickle.eof, sent)
	hits += {.Trickle_Deadline}

	// Early non-HELLO and header-only rejections (hello_timeout = 1h proves refusal came from header).
	h.cfg.hello_timeout = time.Hour
	early := hl_connect(t, h)
	fake_send(early, .Ping, 0, holderwire.Empty{})
	testing.expect(t, wait_eof(h, early) && len(early.frames) == 0)
	hits += {.Early_Frame_Dropped}

	for kind in ([]u8{u8(holderwire.Kind.Input), u8(holderwire.Kind.Hello)}) {
		fk := hl_connect(t, h)
		raw := make([dynamic]u8, context.temp_allocator)
		size := kind == u8(holderwire.Kind.Hello) ? u32(holderwire.MAX_CONTROL + 1) : u32(holderwire.MAX_PAYLOAD)
		holderwire.put_header(&raw, kind, 1, int(size))
		append(&raw, ..make([]u8, 1000, context.temp_allocator))
		fake_write(fk, raw[:])
		testing.expect(t, wait_eof(h, fk, 5 * time.Second))
		hits += {kind == u8(holderwire.Kind.Input) ? .Early_Header_Input : .Early_Header_Big_Hello}
	}

	when ODIN_OS != .Linux {
		cp := hl_connect(t, h)
		hello(t, h, cp)
		ping := make([dynamic]u8, context.temp_allocator)
		holderwire.encode(&ping, .Ping, 0, holderwire.Empty{})
		sync.mutex_lock(&fork_lock)
		pid := c.int(posix.fork())
		if pid == 0 {write(cp.fd, raw_data(ping), len(ping)); _exit(0)}
		sync.mutex_unlock(&fork_lock)
		st: c.int
		waitpid(pid, &st, 0)
		testing.expect(t, wait_eof(h, cp) && h.core == nil)
		for fr in cp.frames do testing.expect(t, fr.kind != .Pong, "acted on changed peer")
	}

	// Attached core: unknown kind, concurrent refusals, ping keepalive, silence drop, #108 rejoin.
	a := hl_connect(t, h)
	hello(t, h, a)
	sp := spawn_ok(t, h, a, 1, `printf 'ready\n'; while read x; do printf 'got:%s\n' "$x"; done`)
	testing.expect(t, wait_output(t, h, a, 1, "ready"))

	unk := make([dynamic]u8, context.temp_allocator)
	holderwire.put_header(&unk, 99, 0, 0)
	fake_write(a, unk[:])
	um, uok := hl_expect_msg(t, h, a, .Unknown, holderwire.Unknown)
	testing.expect(t, uok && um.kind == 99)
	hits += {.Unknown_Kind}

	for rc in ([]struct {wire: i64, code: string, hit: Hit}{{holderwire.WIRE, "attached", .Refused_Attached}, {0, "wire", .Refused_Wire}}) {
		fk := hl_connect(t, h)
		fake_send(fk, .Hello, 0, holderwire.Hello{wire = rc.wire})
		rm, rok := hl_expect_msg(t, h, fk, .Refused, holderwire.Refused)
		testing.expect(t, rok && rm.code == rc.code && wait_eof(h, fk))
		hits += {rc.hit}
	}

	fake_send(a, .Ping, 0, holderwire.Empty{})
	_, pok0 := wait_for(h, a, .Pong)
	testing.expect(t, pok0)

	h.cfg.pong_timeout = time.Second
	start = time.tick_now()
	for time.tick_since(start) < 1200 * time.Millisecond {
		fake_send(a, .Ping, 0, holderwire.Empty{})
		_, pok := wait_for(h, a, .Pong)
		testing.expect(t, pok)
		pump(h, 40 * time.Millisecond, a)
	}
	testing.expect(t, !a.eof && h.core != nil, "pinging core dropped")
	hits += {.Ping_Kept_Alive}

	h.cfg.pong_timeout = 250 * time.Millisecond
	testing.expect(t, wait_eof(h, a, 5 * time.Second) && h.core == nil, "silent core not dropped")
	hits += {.Silent_Dropped}
	h.cfg.pong_timeout = time.Hour

	b := hl_connect(t, h)
	wb := hello(t, h, b)
	testing.expect_value(t, wb.previous, "crash")
	if testing.expect_value(t, len(wb.terminals), 1) {
		testing.expect(t, wb.terminals[0].pid == sp.pid && wb.terminals[0].exit == nil)
		testing.expect(t, wait_output(t, h, b, 1, "ready"), "no TAIL on rejoin")
		fake_input(b, 1, "again\n")
		testing.expect(t, wait_output(t, h, b, 1, "got:again") && len(h.terms) == 1)
		hits += {.Rejoined_Live}
	}
	hl_check(t, h)
	for hit in Hit do testing.expectf(t, hit in hits, "admission witness %v never reached", hit)
}

// ---- 8. Output backpressure and input queue cap / stall drop ----

@(test)
flow_control_backpressure_and_input_cap :: proc(t: ^testing.T) {
	cfg := test_cfg()
	cfg.queue_cap, cfg.input_cap = 256 * 1024, 256 * 1024
	cfg.input_stall, cfg.pong_timeout = 80 * time.Millisecond, time.Hour
	h, f, _ := hl_rig(t, cfg)
	if h == nil do return
	Hit :: enum {Out_Queue_Full, Out_Master_Paused, Out_Drained_All, In_Queue_Capped, In_Stall_Dropped, Core_Stayed_Attached}
	hits: bit_set[Hit]

	// Part A: Output backpressure pauses master reads when core queue hits queue_cap, then drains all.
	spawn_ok(t, h, f, 1, `yes 0123456789abcdef | head -c 1200000; printf END`)
	start := time.tick_now()
	for queued(h.core) < cfg.queue_cap {
		if time.tick_since(start) > 10 * time.Second {testing.expect(t, false, "queue never filled"); return}
		holder_step(h, 2)
	}
	hits += {.Out_Queue_Full}

	stuck := h.terms[0].offset
	start = time.tick_now()
	for i := 0; i < 40 || time.tick_since(start) < 60 * time.Millisecond; i += 1 do holder_step(h, 2)
	testing.expect(t, h.terms[0].offset == stuck && stuck < u64(cfg.queue_cap + 1024 * 1024) && queued(h.core) >= cfg.queue_cap && !h.terms[0].reaped)
	hits += {.Out_Master_Paused}

	e, ok := hl_expect_msg(t, h, f, .Exited, holderwire.Exited, 1, 15 * time.Second)
	out := output_of(t, f, 1)
	testing.expect(t, ok && strings.has_suffix(out, "END") && e.offset == u64(len(out)))
	hl_release_wait(t, h, f, 1)
	hits += {.Out_Drained_All}

	// Part B: Input queue cap + stall drop keeps core attached.
	spawn_ok(t, h, f, 2, `stty raw -echo; printf 'ready\n'; exec /bin/sleep 60`)
	testing.expect(t, wait_output(t, h, f, 2, "ready"))
	chunk := make([]u8, 64 * 1024, context.temp_allocator)
	for &b in chunk do b = 'x'
	frame := make([dynamic]u8, context.temp_allocator)
	holderwire.encode_input(&frame, 2, chunk)
	TOTAL :: 2 * 1024 * 1024
	logged_before, sent, at, most := h.logged, 0, 0, 0
	start = time.tick_now()
	for sent < TOTAL && time.tick_since(start) < 5 * time.Second {
		left := len(frame) - at
		if n := send(f.fd, &frame[at], c.size_t(left), MSG_NOSIGNAL); n > 0 {
			at += int(n)
			if at == len(frame) {at = 0; sent += len(chunk)}
		}
		holder_step(h, 0)
		if tm := live_term(h, 2); tm != nil do most = max(most, len(tm.input))
		fake_read(f)
	}
	testing.expectf(t, sent == TOTAL && most <= cfg.input_cap + len(frame) + READ_CHUNK, "sent=%d most=%d", sent, most)
	hits += {.In_Queue_Capped}
	if h.logged == logged_before do pump(h, cfg.input_stall + 40 * time.Millisecond, f)
	testing.expect(t, h.logged > logged_before, "input_stall drop never logged")
	hits += {.In_Stall_Dropped}

	fake_send(f, .Ping, 0, holderwire.Empty{})
	_, pong := wait_for(h, f, .Pong)
	testing.expect(t, pong && h.core != nil)
	hl_check(t, h)
	hits += {.Core_Stayed_Attached}
	for hit in Hit do testing.expectf(t, hit in hits, "flow control witness %v never reached", hit)
}

// ---- 9. GOODBYE{shutdown} unlinks/reaps and idle_exit lifecycle ----

@(test)
shutdown_and_idle_exit :: proc(t: ^testing.T) {
	hl_begin(t)
	Hit :: enum {Shut_Unlinked_While_Reaping, Shut_Reaped_And_Eof, Idle_Empty_Unlinked, Idle_Waited_For_Term, Idle_After_Term_End}
	hits: bit_set[Hit]
	run := hl_dir(t, "shut")

	// 1. Shutdown stops listening immediately while reaping a SIGHUP-ignoring child.
	cfg1 := test_cfg()
	cfg1.run_dir, cfg1.shutdown_wait = run, 2 * time.Second
	h1 := hl_holder(t, cfg1)
	if h1 == nil do return
	path1 := strings.clone(h1.sock_path, context.temp_allocator)
	f1 := hl_connect(t, h1)
	hello(t, h1, f1)
	spawn_ok(t, h1, f1, 1, `trap "" HUP; echo ready; exec /bin/sleep 5`)
	testing.expect(t, wait_output(t, h1, f1, 1, "ready"))
	fake_send(f1, .Goodbye, 0, holderwire.Goodbye{mode = "shutdown"})
	start := time.tick_now()
	for !h1.shutting_down && time.tick_since(start) < time.Second do holder_step(h1, 10)
	testing.expect(t, h1.shutting_down && !h1.done && !os.exists(path1) && h1.listen_fd == -1)
	hl_check(t, h1)
	hits += {.Shut_Unlinked_While_Reaping}

	// 2. Normal GOODBYE{shutdown} hangs up, reaps, exits 0, and closes core connection.
	h2 := hl_holder(t)
	if h2 == nil do return
	f2 := hl_connect(t, h2)
	hello(t, h2, f2)
	s2 := spawn_ok(t, h2, f2, 1, "exec /bin/sleep 5")
	fake_send(f2, .Goodbye, 0, holderwire.Goodbye{mode = "shutdown"})
	start = time.tick_now()
	for !h2.done && time.tick_since(start) < 2 * time.Second do holder_step(h2, 2)
	testing.expect(t, h2.done && h2.exit_code == 0 && h2.terms[0].reaped && kill(c.int(s2.pid), 0) != 0)
	start = time.tick_now()
	for !f2.eof && time.tick_since(start) < 5 * time.Second {fake_read(f2); if !f2.eof do time.sleep(time.Millisecond)}
	testing.expect(t, f2.eof, "core connection still open after shutdown")
	hl_check(t, h2)
	hits += {.Shut_Reaped_And_Eof}

	// 3. Idle exit with no core/terms unlinks socket; with a live term waits until it ends.
	icfg := test_cfg()
	icfg.run_dir, icfg.idle_exit = run, 80 * time.Millisecond
	start = time.tick_now() // before holder_new() sets h3.idle_since so setup/scheduling latency cannot trip the lower bound
	h3 := hl_holder(t, icfg)
	if h3 == nil do return
	path3 := strings.clone(h3.sock_path, context.temp_allocator)
	for !h3.done && time.tick_since(start) < time.Second do holder_step(h3, 20)
	elapsed := time.tick_since(start)
	testing.expectf(t, h3.done && elapsed >= icfg.idle_exit && !os.exists(path3), "done=%v elapsed=%v want>=%v exists=%v", h3.done, elapsed, icfg.idle_exit, os.exists(path3))
	hits += {.Idle_Empty_Unlinked}

	icfg.run_dir = ""
	h4 := hl_holder(t, icfg)
	if h4 == nil do return
	f4 := hl_connect(t, h4)
	hello(t, h4, f4)
	spawn_ok(t, h4, f4, 1, "read x; exit 0")
	hl_handover(t, h4, f4)
	pump(h4, 150 * time.Millisecond)
	testing.expect(t, !h4.done, "exited while terminal running")
	hits += {.Idle_Waited_For_Term}
	close(h4.terms[0].master)
	h4.terms[0].master = -1
	start = time.tick_now()
	for !h4.done && time.tick_since(start) < time.Second do holder_step(h4, 10)
	testing.expect(t, h4.done)
	hl_check(t, h4)
	hits += {.Idle_After_Term_End}
	for hit in Hit do testing.expectf(t, hit in hits, "shutdown/idle witness %v never reached", hit)
}

// ---- 10. Start checks (run_dir mode, shared/exclusive instance.lock) and accept EMFILE backoff ----

@(test)
start_checks_and_accept_emfile :: proc(t: ^testing.T) {
	hl_begin(t)
	Hit :: enum {Bad_Mode_Refused, Shared_Lock_Ok, Sock_Unlinked, Lock_Busy, Emfile_Backed_Off, Emfile_Recovered}
	hits: bit_set[Hit]

	base := hl_dir(t, "start")
	run := fmt.tprintf("%s/run", base)
	cs :: proc(s: string) -> cstring {return strings.clone_to_cstring(s, context.temp_allocator)}
	testing.expect_value(t, posix.mkdir(cs(run), posix.S_IRWXU), posix.result.OK)
	chmod(cs(run), 0o755)

	cfg := test_cfg()
	cfg.run_dir = run
	h, err := holder_new(cfg)
	testing.expect(t, err == .Run_Dir && h == nil)
	hits += {.Bad_Mode_Refused}

	chmod(cs(run), 0o700)
	cfg.data_dir = base
	h, err = holder_new(cfg)
	testing.expect_value(t, err, Start_Error.None)
	if h != nil {
		hl_check(t, h)
		testing.expect(t, strings.has_prefix(h.sock_path, run) && os.exists(h.sock_path))
		h2, err2 := holder_new(cfg)
		testing.expect_value(t, err2, Start_Error.None)
		hl_check(t, h2)
		holder_free(h2)
		hits += {.Shared_Lock_Ok}
		path := strings.clone(h.sock_path, context.temp_allocator)
		holder_free(h)
		testing.expect(t, !os.exists(path))
		hits += {.Sock_Unlinked}
	}

	fd := open(cs(fmt.tprintf("%s/instance.lock", base)), O_RDWR | O_CLOEXEC)
	if testing.expectf(t, fd >= 0, "open lock: errno %d", errno()) {
		defer close(fd)
		locked := false
		for _ in 0 ..< 100 {
			if flock(fd, LOCK_EX | LOCK_NB) == 0 {locked = true; break}
			time.sleep(5 * time.Millisecond)
		}
		testing.expect(t, locked)
		h_busy, berr := holder_new(cfg)
		testing.expect(t, berr == .Lock_Busy && h_busy == nil)
		holder_free(h_busy)
		hits += {.Lock_Busy}
	}

	emcfg := test_cfg()
	emcfg.run_dir, emcfg.test_accept_errno = run, EMFILE
	hem := hl_holder(t, emcfg)
	if hem == nil do return
	addr: posix.sockaddr_un
	addr.sun_family = .UNIX
	for i in 0 ..< len(hem.sock_path) do addr.sun_path[i] = c.char(hem.sock_path[i])
	when ODIN_OS == .Darwin do addr.sun_len = u8(size_of(addr))
	sync.mutex_lock(&fork_lock)
	cfd := posix.FD(socket(AF_UNIX, SOCK_STREAM, 0))
	set_cloexec(c.int(cfd))
	sync.mutex_unlock(&fork_lock)
	defer posix.close(cfd)
	testing.expect(t, posix.connect(cfd, (^posix.sockaddr)(&addr), size_of(addr)) == .OK)

	steps, logged, start := 0, hem.logged, time.tick_now()
	for time.tick_since(start) < 250 * time.Millisecond {holder_step(hem, 50); steps += 1}
	testing.expectf(t, steps < 25 && hem.logged - logged == 1, "steps=%d logs=%d", steps, hem.logged - logged)
	hits += {.Emfile_Backed_Off}

	hem.cfg.test_accept_errno = 0
	start = time.tick_now()
	for len(hem.conns) == 0 && time.tick_since(start) < time.Second do holder_step(hem, 20)
	testing.expect_value(t, len(hem.conns), 1)
	hl_check(t, hem)
	hits += {.Emfile_Recovered}
	for hit in Hit do testing.expectf(t, hit in hits, "start/emfile witness %v never reached", hit)
}

// ---- 11. INPUT_IF_IDLE (#141): written at prompt, busy on fg job or queued input, gone ----

@(test)
input_if_idle :: proc(t: ^testing.T) {
	h, f, _ := hl_rig(t)
	if h == nil do return
	Hit :: enum {Written, Busy_Fg_Job, Busy_Queued, Gone}
	hits: bit_set[Hit]

	guarded :: proc(f: ^Fake, term: u32, id: u64, s: string) {
		out := make([dynamic]u8, context.temp_allocator)
		holderwire.encode_input_if_idle(&out, term, id, transmute([]u8)s)
		fake_write(f, out[:])
	}

	// 1. At prompt: written.
	spawn_ok(t, h, f, 7, `printf 'ready\n'; read x; printf 'got:%s\n' "$x"; read y`)
	testing.expect(t, wait_output(t, h, f, 7, "ready"))
	guarded(f, 7, 41, "hello\n")
	r, ok := hl_expect_msg(t, h, f, .Input_Result, holderwire.Input_Result, 7)
	testing.expect(t, ok && r.id == 41 && r.result == "written" && wait_output(t, h, f, 7, "got:hello"))
	hits += {.Written}

	// 2. Foreground job in its own process group: busy, nothing written.
	sp8 := spawn_ok(t, h, f, 8, `set -m; printf 'ready\n'; /bin/sleep 30; printf 'after\n'; read x; printf 'got:%s\n' "$x"`)
	testing.expect(t, wait_output(t, h, f, 8, "ready"))
	fg_pgid: i64
	start := time.tick_now()
	for time.tick_since(start) < 3 * time.Second {
		fake_send(f, .Foreground, 8, holderwire.Empty{})
		fg, fgok := hl_expect_msg(t, h, f, .Foreground_Is, holderwire.Foreground_Is, 8)
		if fgok && fg.pgid > 0 && fg.pgid != sp8.pid {fg_pgid = fg.pgid; break}
		pump(h, 5 * time.Millisecond, f)
	}
	testing.expect(t, fg_pgid > 0 && fg_pgid != sp8.pid, "foreground job never took terminal")
	guarded(f, 8, 42, "nope\n")
	r, ok = hl_expect_msg(t, h, f, .Input_Result, holderwire.Input_Result, 8)
	testing.expect(t, ok && r.id == 42 && r.result == "busy")
	if fg_pgid > 0 do kill(-c.int(fg_pgid), c.int(posix.Signal.SIGTERM))
	testing.expect(t, wait_output(t, h, f, 8, "after", 3 * time.Second))
	fake_input(f, 8, "late\n")
	testing.expect(t, wait_output(t, h, f, 8, "got:late"), "refused bytes entered the shell")
	hits += {.Busy_Fg_Job}

	// 3. Earlier input still queued: busy, nothing more queued.
	spawn_ok(t, h, f, 9, `stty -icanon -echo; printf 'ready\n'; exec /bin/sleep 5`)
	testing.expect(t, wait_output(t, h, f, 9, "ready"))
	big := make([dynamic]u8, context.temp_allocator)
	holderwire.encode_input(&big, 9, transmute([]u8)strings.repeat("x", 256 * 1024, context.temp_allocator))
	for rest := big[:]; len(rest) > 0; {
		if n := send(f.fd, raw_data(rest), len(rest), MSG_NOSIGNAL); n > 0 do rest = rest[n:]
		holder_step(h, 2)
		fake_read(f)
	}
	t9 := live_term(h, 9)
	start = time.tick_now()
	for t9 != nil && len(t9.input) == 0 && time.tick_since(start) < time.Second do holder_step(h, 2)
	queued_before := t9 != nil ? len(t9.input) : 0
	testing.expect(t, queued_before > 0)
	guarded(f, 9, 44, "nope\n")
	r, ok = hl_expect_msg(t, h, f, .Input_Result, holderwire.Input_Result, 9)
	testing.expect(t, ok && r.id == 44 && r.result == "busy" && (t9 != nil ? len(t9.input) : 0) <= queued_before)
	hits += {.Busy_Queued}

	// 4. Unknown terminal: gone.
	guarded(f, 99, 43, "x\n")
	r, ok = hl_expect_msg(t, h, f, .Input_Result, holderwire.Input_Result, 99)
	testing.expect(t, ok && r.id == 43 && r.result == "gone")
	hits += {.Gone}

	hl_check(t, h)
	for hit in Hit do testing.expectf(t, hit in hits, "input_if_idle witness %v never reached", hit)
}

// ---- 12. Linux-specific orphan pidfd fallback and stray-reaper tracking ----

@(test)
linux_orphan_and_stray_reaping :: proc(t: ^testing.T) {
	when ODIN_OS != .Linux do return
	else {
		test_pidfd_errno = ENOSYS
		defer test_pidfd_errno = 0
		sync.mutex_lock(&fork_lock)
		pid := c.int(posix.fork())
		if pid == 0 {for {posix.sleep(60)}}
		sync.mutex_unlock(&fork_lock)
		defer if pid > 0 {
			kill(pid, SIGKILL)
			st: c.int
			waitpid(pid, &st, 0)
		}
		if !testing.expect(t, pid > 0, "fork failed") do return
		h := Holder{kq = -1, cfg = Config{quiet = true}}
		term := Term{id = 7, pid = pid, orphan = true, master = -1}
		append(&h.terms, &term)
		defer delete(h.terms)
		defer if h.kq >= 0 do close(h.kq)
		orphans_watch(&h)
		testing.expect(t, !term.reaped)
		orphans_poll(&h)
		testing.expect(t, !term.reaped)
		kill(pid, SIGKILL)
		st: c.int
		waitpid(pid, &st, 0)
		pid = 0
		orphans_poll(&h)
		testing.expect(t, term.reaped && term.exit.code == i64(-1))

		spawn_exit :: proc() -> c.int {
			sync.mutex_lock(&fork_lock)
			p := c.int(posix.fork())
			if p == 0 do _exit(0)
			sync.mutex_unlock(&fork_lock)
			return p
		}
		k, l := spawn_exit(), spawn_exit()
		defer if k > 0 {
			st2: c.int
			waitpid(k, &st2, 0)
		}
		defer if l > 0 {
			st2: c.int
			waitpid(l, &st2, 0)
		}
		if !testing.expect(t, k > 0, "spawn_exit k failed") || !testing.expect(t, l > 0, "spawn_exit l failed") do return
		h2 := Holder{keeper_pid = k}
		append(&h2.sup_launchers, l)
		defer delete(h2.sup_launchers)
		time.sleep(200 * time.Millisecond)
		reap_strays(&h2)
		ek, el := k, l
		rk := waitpid(k, &st, WNOHANG)
		if rk != 0 do k = 0
		testing.expect_value(t, rk, ek)
		rl := waitpid(l, &st, WNOHANG)
		if rl != 0 do l = 0
		testing.expect_value(t, rl, el)
	}
}
