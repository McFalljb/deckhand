#+build darwin, linux
package core

import "base:runtime"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"

// Probes the lowest available fd number by opening and closing a temporary pipe.
// If a loop leaks fds, this high-water mark climbs monotonically.
@(private = "file")
probe_next_fd :: proc() -> posix.FD {
	fds: [2]posix.FD
	if posix.pipe(&fds) != .OK do return -1
	hi := max(fds[0], fds[1])
	posix.close(fds[0])
	posix.close(fds[1])
	return hi
}

// Self-pipe invariants: zero-value safety (never touches stdin/fd 0), FD_CLOEXEC and O_NONBLOCK
// on both ends, non-blocking repeated signals, clean drain (no busy-spin), fallback when unopened,
// and double-close never closes a reused fd.
@(test)
wakeup_pipe_invariants_and_no_double_close :: proc(t: ^testing.T) {
	// Zero-initialized Wake_Pipe must be a safe no-op and never touch fd 0.
	z: Wake_Pipe
	wake_pipe_signal(&z)
	wake_pipe_drain(&z)
	wake_pipe_close(&z)
	testing.expect(t, !z.open, "zero wake pipe stays closed")
	testing.expect(t, z.fds[0] == -1 && z.fds[1] == -1, "closed wake pipe fds are -1")
	testing.expect(t, posix.fcntl(0, .GETFD) >= 0, "stdin fd 0 still open")

	// Opened pipe has FD_CLOEXEC and O_NONBLOCK on both ends.
	p: Wake_Pipe
	testing.expect(t, wake_pipe_open(&p), "wake_pipe_open succeeds")
	testing.expect(t, p.open && p.fds[0] >= 0 && p.fds[1] >= 0, "both pipe fds open")
	for x in p.fds {
		fd_flags := posix.fcntl(x, .GETFD)
		testing.expect(t, fd_flags >= 0 && (fd_flags & i32(posix.FD_CLOEXEC)) != 0, "FD_CLOEXEC set")
		fl_flags := posix.fcntl(x, .GETFL)
		testing.expect(t, fl_flags >= 0 && (fl_flags & i32(posix.O_NONBLOCK)) != 0, "O_NONBLOCK set")
	}

	// Repeated signals never block; wake_poll_readable wakes and drains cleanly without busy-spinning.
	quiet: [2]posix.FD
	testing.expect(t, posix.pipe(&quiet) == .OK, "quiet pipe")
	defer {
		posix.close(quiet[0])
		posix.close(quiet[1])
	}
	for _ in 0 ..< 100 do wake_pipe_signal(&p)
	t0 := time.tick_now()
	testing.expect(t, !wake_poll_readable(quiet[0], &p, 500), "wake pipe interrupts poll and returns false")
	testing.expect(t, time.tick_since(t0) < 100 * time.Millisecond, "wake interrupted promptly")
	// Pipe must be drained now: a 0ms poll on quiet+wake must NOT wake on stale bytes.
	testing.expect(t, !wake_poll_readable(quiet[0], &p, 0), "no spurious readability after drain")
	// Real data on quiet[0] still reports readable.
	b: u8 = 42
	testing.expect(t, posix.write(quiet[1], &b, 1) == 1, "write quiet pipe")
	testing.expect(t, wake_poll_readable(quiet[0], &p, 50), "target fd readable")
	got: u8
	testing.expect(t, posix.read(quiet[0], &got, 1) == 1 && got == 42, "read target byte")

	// Double-close safety: after closing p, open a sentinel pipe (which reuses the closed fd numbers),
	// then close/signal p again and verify the sentinel fds are untouched.
	wake_pipe_close(&p)
	testing.expect(t, !p.open && p.fds[0] == -1 && p.fds[1] == -1, "pipe closed and reset to -1")
	sentinel: [2]posix.FD
	testing.expect(t, posix.pipe(&sentinel) == .OK, "sentinel pipe")
	defer {
		posix.close(sentinel[0])
		posix.close(sentinel[1])
	}
	wake_pipe_signal(&p)
	wake_pipe_close(&p)
	testing.expect(t, posix.fcntl(sentinel[0], .GETFD) >= 0, "sentinel read fd not double-closed")
	testing.expect(t, posix.fcntl(sentinel[1], .GETFD) >= 0, "sentinel write fd not double-closed")
	sb: u8 = 7
	testing.expect(t, posix.write(sentinel[1], &sb, 1) == 1, "sentinel still writable")
	sg: u8
	testing.expect(t, posix.read(sentinel[0], &sg, 1) == 1 && sg == 7, "sentinel still readable")

	// Fallback when Wake_Pipe is closed: wake_poll_readable still polls target fd normally.
	testing.expect(t, !wake_poll_readable(quiet[0], &p, 5), "fallback poll times out cleanly on quiet fd")
	testing.expect(t, posix.write(quiet[1], &b, 1) == 1, "write for fallback")
	testing.expect(t, wake_poll_readable(quiet[0], &p, 50), "fallback poll sees readable fd")
	_ = posix.read(quiet[0], &got, 1)
}

// socket_start + socket_stop wakes accept_loop immediately (5 cycles well under 200ms vs ~450-500ms
// before self-pipe) and leaks zero fds across 20 cycles; double socket_stop is a safe no-op.
@(test)
wakeup_socket_stop_fast_and_no_fd_leak :: proc(t: ^testing.T) {
	dir, err := os.make_directory_temp("/tmp", "dkws-*", context.temp_allocator)
	testing.expect(t, err == nil && dir != "", "temp dir")
	if err != nil || dir == "" do return
	defer os.remove_all(dir)

	// Warm up one cycle so any one-time heap state is initialized before probing fds.
	testing.expect(t, socket_start(dir), "warmup socket_start")
	socket_stop()
	socket_stop() // double-stop safety

	base_fd := probe_next_fd()
	testing.expect(t, base_fd >= 0, "probe_next_fd")

	stop_total: time.Duration
	for i in 0 ..< 20 {
		testing.expect(t, socket_start(dir), "socket_start")
		if i < 5 do time.sleep(5 * time.Millisecond) // let accept_loop enter poll(100ms)
		t0 := time.tick_now()
		socket_stop()
		if i < 5 do stop_total += time.tick_since(t0)
	}
	socket_stop() // double-stop after cycles

	testing.expectf(
		t,
		stop_total < 200 * time.Millisecond,
		"5 socket_stop cycles took %v (expected < 200ms with wakeup pipe)",
		stop_total,
	)
	after_fd := probe_next_fd()
	testing.expectf(t, after_fd <= base_fd + 2, "socket start/stop leaked fds: base=%d after=%d", base_fd, after_fd)
}

// Term reader_stop_and_close wakes reader_main immediately, leaks zero fds across 20 cycles,
// tolerates double-stop, and still drains final PTY bytes on normal child exit.
@(test)
wakeup_term_reader_stop_fast_and_no_fd_leak :: proc(t: ^testing.T) {
	tm: Term
	testing.expect(t, term_init(&tm, 80, 24), "term_init")
	defer term_free(&tm)

	// 1. Real PTYs: 5 cycles of spawn -> let reader enter poll(100ms) -> stop must finish < 200ms.
	stop_total: time.Duration
	pids: [5]i32
	for i in 0 ..< 5 {
		p, ok := pty_spawn({"/bin/sh", "-c", "exec sleep 30"}, "/", {"PATH=/usr/bin:/bin", "LC_ALL=C"}, 80, 24)
		testing.expect(t, ok, "pty_spawn")
		if !ok do break
		pids[i] = p.pid
		tm.pty = p
		reader_start(&tm)
		time.sleep(5 * time.Millisecond) // let reader_main enter poll(100ms)
		t0 := time.tick_now()
		// pty_close appends to the package-global `dying` array on first use; keep it on the heap
		// allocator rather than this test's stack-local Tracking_Allocator.
		{
			context.allocator = runtime.heap_allocator()
			reader_stop_and_close(&tm)
		}
		stop_total += time.tick_since(t0)
		reader_stop_and_close(&tm) // double-stop safety
	}
	for pid in pids {
		if pid <= 0 do continue
		posix.kill(posix.pid_t(pid), .SIGKILL)
		for _ in 0 ..< 100 {
			pty_reap()
			if !pty_dying(pid) do break
			time.sleep(5 * time.Millisecond)
		}
	}
	testing.expectf(
		t,
		stop_total < 200 * time.Millisecond,
		"5 term reader_stop_and_close cycles took %v (expected < 200ms with wakeup pipe)",
		stop_total,
	)

	// 2. Normal exit still delivers final output bytes before EOF without truncation.
	p_eof, eof_ok := pty_spawn({"/bin/sh", "-c", "printf 'wake-final-bytes'"}, "/", {"PATH=/usr/bin:/bin", "LC_ALL=C"}, 80, 24)
	testing.expect(t, eof_ok, "pty_spawn eof")
	if eof_ok {
		tm.pty = p_eof
		tm.running = true
		reader_start(&tm)
		got := strings.builder_make(context.temp_allocator)
		deadline := time.tick_now()
		for time.tick_since(deadline) < 3 * time.Second {
			sync.lock(&tm.reader.mu)
			if len(tm.reader.inbox) > 0 {
				strings.write_bytes(&got, tm.reader.inbox[:])
				clear(&tm.reader.inbox)
			}
			eof := tm.reader.eof
			sync.unlock(&tm.reader.mu)
			if eof do break
			time.sleep(5 * time.Millisecond)
		}
		reader_stop_and_close(&tm)
		pty_reap()
		testing.expectf(t, strings.contains(strings.to_string(got), "wake-final-bytes"), "got %q", strings.to_string(got))
	}

	// 3. 20 reader_start / reader_stop_and_close cycles on a quiet pipe fd must not leak fds.
	base_fd := probe_next_fd()
	testing.expect(t, base_fd >= 0, "probe_next_fd")
	for _ in 0 ..< 20 {
		pfds: [2]posix.FD
		testing.expect(t, posix.pipe(&pfds) == .OK, "pipe for reader")
		fl := posix.fcntl(pfds[0], .GETFL)
		if fl >= 0 do posix.fcntl(pfds[0], .SETFL, fl | posix.O_NONBLOCK)
		tm.pty = Pty{fd = i32(pfds[0])}
		reader_start(&tm)
		reader_stop_and_close(&tm) // closes pfds[0] via pty_close and closes wake pipe
		posix.close(pfds[1])
		reader_stop_and_close(&tm) // idempotent double-stop
	}
	after_fd := probe_next_fd()
	testing.expectf(t, after_fd <= base_fd + 2, "term reader start/stop leaked fds: base=%d after=%d", base_fd, after_fd)
}

// Fake_Holder + Holder_Client connect/disconnect/stop completes rapidly with zero fd leaks across
// 20 cycles, and tolerates double-stop cleanly.
@(test)
wakeup_holder_client_and_fake_stop_fast_and_no_fd_leak :: proc(t: ^testing.T) {
	when TEST_HOOKS {
		cleanup_dir :: proc(f: ^Fake_Holder) {
			if f.dir != "" {
				os.remove_all(f.dir)
				delete(f.dir, runtime.heap_allocator())
				f.dir = ""
			}
			if f.path != "" {
				delete(f.path, runtime.heap_allocator())
				f.path = ""
			}
		}

		// Warmup cycle.
		{
			f: Fake_Holder
			fake_holder_start(t, &f)
			testing.expect(t, holder_client_start(), "warmup holder_client_start")
			holder_client_stop()
			holder_client_stop() // double-stop safety
			fake_holder_stop(&f)
			fake_holder_stop(&f) // double-stop safety
			cleanup_dir(&f)
		}

		base_fd := probe_next_fd()
		testing.expect(t, base_fd >= 0, "probe_next_fd")

		stop_total: time.Duration
		for i in 0 ..< 20 {
			f: Fake_Holder
			fake_holder_start(t, &f)
			testing.expect(t, holder_client_start(), "holder_client_start")
			if i < 5 do time.sleep(5 * time.Millisecond) // let both reader and fake enter poll()
			t0 := time.tick_now()
			holder_client_stop()
			fake_holder_stop(&f)
			if i < 5 do stop_total += time.tick_since(t0)
			if i == 0 {
				holder_client_stop()
				fake_holder_stop(&f)
			}
			cleanup_dir(&f)
		}
		os.unset_env("DECKHAND_RUNTIME_DIR")

		testing.expectf(
			t,
			stop_total < 200 * time.Millisecond,
			"5 holder_client + fake_holder stop cycles took %v (expected < 200ms with wakeup pipes)",
			stop_total,
		)
		after_fd := probe_next_fd()
		testing.expectf(t, after_fd <= base_fd + 2, "holder client/fake cycles leaked fds: base=%d after=%d", base_fd, after_fd)
	}
}
