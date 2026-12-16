#+build darwin, linux
package core

// #78: children are started with posix_spawn (no atfork handlers in a child that shares our
// flocks), and a refused lock names its holder (lock_holder.odin), which is only ever signalled
// when it is a leftover Deckhand process and still the same process.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import "../trust"

// A job's pi keeps the run lock (spawned with it), the lookup names pi as its holder, and the
// alert's text says so; nothing else signals it.
@(test)
lock_holder_names_spawned_child :: proc(t: ^testing.T) {
	dir, _ := os.make_directory_temp("", "lockholder-*", context.temp_allocator)
	defer os.remove_all(dir)
	path := filepath.join({dir, INSTANCE_LOCK_FILE}, context.temp_allocator) or_else ""
	r := Job_Run{dir = dir, lock_fd = run_lock(path)}
	if !testing.expect(t, r.lock_fd >= 0, "the lock") do return
	ok := run_spawn(&r, {"/bin/sleep", "30"}, []string{"PATH=/usr/bin:/bin"}, dir, filepath.join({dir, "stderr.log"}, context.temp_allocator) or_else "")
	posix.close(posix.FD(r.lock_fd))
	if !testing.expect(t, ok, "run_spawn") do return
	defer {
		if p := r.pid; p > 0 do posix.kill(-p, .SIGKILL)
		thread.join(r.th)
		thread.destroy(r.th)
	}
	testing.expect(t, run_lock(path) < 0, "pi keeps the run lock after ours is closed")

	h := lock_holder_find(path)
	testing.expect_value(t, h.pid, i32(r.pid))
	testing.expect_value(t, h.ppid, i32(posix.getpid()))
	testing.expect_value(t, h.others, 0)
	testing.expectf(t, strings.has_suffix(h.exe, "sleep"), "its program: %q", h.exe)
	testing.expect(t, h.start != 0, "its start time")
	_, _, refused := instance_locks_take(dir)
	testing.expect_value(t, refused, Instance_Refusal.Older)
	msg := instance_message(0, refused, instance_holder_of(dir, refused))
	testing.expectf(t, strings.contains(msg, fmt.tprintf("process %d (", r.pid)) && strings.contains(msg, "sleep"), "the alert: %q", msg)
	testing.expect_value(t, lock_holder_find(filepath.join({dir, "none"}, context.temp_allocator) or_else "").pid, i32(0))

	// not a Deckhand executable, and its parent lives: never offered, never signalled
	testing.expect(t, !lock_holder_endable(h), "sleep is not endable")
	testing.expect(t, !lock_holder_end(h, 10 * time.Millisecond), "nor ended")
	// a record that claims a Deckhand leftover at that pid: the re-check finds another process
	fake := h
	fake.ppid, fake.threads, fake.exe = 1, 1, "/Users/me/.Trash/Deckhand.app/Contents/MacOS/Deckhand"
	testing.expect(t, !lock_holder_same(fake), "not the same process")
	_ = lock_holder_end(fake, 10 * time.Millisecond)
	for bad in ([]i32{0, 1, -1, -i32(r.pid)}) {
		b := fake
		b.pid = bad
		testing.expectf(t, !lock_holder_endable(b), "pid %d", bad)
		testing.expectf(t, !lock_holder_end(b, 10 * time.Millisecond), "pid %d", bad)
	}
	st: i32
	testing.expect_value(t, posix.waitpid(r.pid, &st, {.NOHANG}), posix.pid_t(0)) // still running
	testing.expect(t, posix.kill(r.pid, posix.Signal(0)) == .OK, "still running")
}

@(test)
lock_exe_deckhand_paths :: proc(t: ^testing.T) {
	yes := []string{
		"/Applications/Deckhand.app/Contents/MacOS/Deckhand",
		"/Users/me/.Trash/Deckhand 10.41.22.app/Contents/MacOS/Deckhand",
		"/Applications/pi-desk.app/Contents/MacOS/pi-desk",
	}
	no := []string{
		"/bin/sleep",
		"/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", // the session holder
		// the background core: launchd's (ppid 1), single-threaded while it starts (review of #84)
		"/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve",
		"/Applications/Deckhand.app/Contents/MacOS/Deckhand Helper",
		"/Applications/Deckhand.app/Contents/MacOS/DeckhandX",
		"/Applications/Other.app/Contents/MacOS/Deckhand",
		"/tmp/Deckhand.app/Deckhand",
		"/tmp/Deckhand",
		"",
	}
	for p in yes do testing.expectf(t, lock_exe_deckhand(p), "%q", p)
	for p in no do testing.expectf(t, !lock_exe_deckhand(p), "%q", p)
}

// Changes' and git's runs (run_bounded_exit, posix_spawn): its folder, its input on stdin, its
// output and exit code; killed at the timeout.
@(test)
run_bounded_exit_spawns :: proc(t: ^testing.T) {
	dir, _ := os.make_directory_temp("", "runbounded-*", context.temp_allocator)
	defer os.remove_all(dir)
	real, _ := filepath.abs(dir, context.temp_allocator)
	out, code, ran := run_bounded_exit(dir, {"sh", "-c", "pwd -P; cat; echo err >&2; exit 3"}, 5 * time.Second, "the input\n")
	testing.expect(t, ran, "ran")
	testing.expect_value(t, code, 3)
	lines := strings.split_lines(strings.trim_space(out), context.temp_allocator)
	testing.expectf(t, len(lines) == 2 && strings.has_suffix(lines[0], filepath.base(real)) && lines[1] == "the input", "out: %q", out)
	start := time.tick_now()
	_, _, ran = run_bounded_exit("", {"sleep", "5"}, 100 * time.Millisecond)
	testing.expect(t, !ran, "timed out")
	testing.expect(t, time.tick_since(start) < 2 * time.Second, "killed at the timeout")
	_, _, ran = run_bounded_exit("", {"/nonexistent/deckhand-test"}, time.Second)
	testing.expect(t, !ran, "a missing program does not run")
}

// Before each signal the holder must still be the leftover found: the same start and program,
// ppid 1, one thread, and the lock file still open (review of #84).
@(test)
lock_holder_still_rechecks :: proc(t: ^testing.T) {
	h := Lock_Holder{pid = 4242, ppid = 1, start = 99, exe = "/Applications/Deckhand.app/Contents/MacOS/Deckhand", threads = 1}
	testing.expect(t, lock_holder_still(h, h, true), "the same leftover")
	testing.expect(t, !lock_holder_still(h, h, false), "the lock file no longer open")
	now := h
	now.threads = 3
	testing.expect(t, !lock_holder_still(h, now, true), "more threads: not a stuck fork child")
	now = h
	now.start = 100
	testing.expect(t, !lock_holder_still(h, now, true), "another start: pid reused")
	now = h
	now.exe = "/bin/sleep"
	testing.expect(t, !lock_holder_still(h, now, true), "another program")
	now = h
	now.ppid = 77
	testing.expect(t, !lock_holder_still(h, now, true), "a parent again")
	now = h
	now.pid = 4243
	testing.expect(t, !lock_holder_still(h, now, true), "another pid")
}

// The bundle id flip (docs/DEVELOPING.md "The flip"): a background core from before it refuses
// the new window with the identifier refusal, which every release since 0.2.0 words as this one
// does (window_hello_refusal); only that refusal is a restart's reason.
@(test)
lock_holder_restart_refusal_text :: proc(t: ^testing.T) {
	h := Window_Hello{token_ok = true, same_user = true, still = true, code = .Wrong_Identity}
	testing.expect(t, core_refused_identity(window_hello_refusal(h)), window_hello_refusal(h))
	for d in ([]trust.Decision{.Bad_Signature, .Wrong_Signer, .No_Code, .No_Runtime, .Debuggable}) {
		h.code = d
		testing.expectf(t, !core_refused_identity(window_hello_refusal(h)), "%v: %q", d, window_hello_refusal(h))
	}
	h.code = .Allow
	h.same_user = false
	testing.expect(t, !core_refused_identity(window_hello_refusal(h)), "another user")
	testing.expect(t, !core_refused_identity(""), "no refusal")
	testing.expect(t, core_refused_identity(fmt.tprintf("the background core refused this window: %s", CORE_REFUSED_IDENTITY)), "as the window words it (client_core_hello)")
}

@(test)
lock_exe_core_serve_paths :: proc(t: ^testing.T) {
	yes := []string{
		"/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve",
		"/Users/me/Library/Application Support/pi-desk/core/0.5.0-aaaaaaaaaaaa/Deckhand Core.app/Contents/MacOS/deckhand-core-serve",
		"/Users/me/Library/Application Support/Deckhand/core/0.6.0-bbbbbbbbbbbb/Deckhand Core.app/Contents/MacOS/deckhand-core-serve",
	}
	no := []string{
		"/Applications/Deckhand.app/Contents/MacOS/Deckhand", // the window
		"/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", // the session holder
		"/Applications/Deckhand.app/Contents/Helpers/Other Core.app/Contents/MacOS/deckhand-core-serve",
		"/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/MacOS/deckhand-core-serve",
		"/tmp/deckhand-core-serve",
		"/tmp/Deckhand Core.app/Contents/MacOS/deckhand-core-serve2",
		"/bin/sleep",
		"",
	}
	for p in yes do testing.expectf(t, lock_exe_core_serve(p), "%q", p)
	for p in no do testing.expectf(t, !lock_exe_core_serve(p), "%q", p)
}

// A process holding core.lock, spawned as run_spawn starts a job (the lock fd its own): exe is
// what it runs. Its thread reaps it (no zombie left for lock_proc_ident); r outlives it (the
// thread has its pointer).
@(private = "file")
lh_spawn_holder :: proc(t: ^testing.T, r: ^Job_Run, dir, exe: string) -> (ok: bool) {
	path := filepath.join({dir, CORE_LOCK_FILE}, context.temp_allocator) or_else ""
	r^ = Job_Run{dir = dir, lock_fd = run_lock(path)}
	if !testing.expect(t, r.lock_fd >= 0, "the lock") do return
	ok = run_spawn(r, {exe, "30"}, []string{"PATH=/usr/bin:/bin"}, dir, filepath.join({dir, "stderr.log"}, context.temp_allocator) or_else "")
	posix.close(posix.FD(r.lock_fd))
	testing.expect(t, ok, "run_spawn")
	return
}

// (a) A Deckhand core (a Deckhand Core.app's deckhand-core-serve) holding core.lock that refused
// this window for its identifier qualifies for Restart Background Core, and is stopped by it: the
// lock is free after. Anything else about it (another refusal, another pid on core.sock, a second
// holder, no start time) never qualifies.
@(test)
lock_holder_restart_core_verified :: proc(t: ^testing.T) {
	dir, _ := os.make_directory_temp("", "lockcore-*", context.temp_allocator)
	defer os.remove_all(dir)
	macos := filepath.join({dir, "Deckhand Core.app", "Contents", "MacOS"}, context.temp_allocator) or_else ""
	testing.expect_value(t, os.make_directory_all(macos), nil)
	exe := filepath.join({macos, CORE_SERVE_BIN}, context.temp_allocator) or_else ""
	// A renamed /bin/sleep may be a multicall binary (Ubuntu's uutils dispatches by argv[0])
	// or need re-signing (macOS). Build a sleeper under the core's own name instead.
	src := "#include <unistd.h>\nint main(void) { sleep(30); return 0; }\n"
	out, code, ran := run_bounded_exit("", {"/usr/bin/cc", "-x", "c", "-", "-o", exe}, 10 * time.Second, src, merge_stderr = true)
	if !testing.expectf(t, ran && code == 0, "build stand-in core: %s", out) do return
	r: Job_Run
	if !lh_spawn_holder(t, &r, dir, exe) do return
	pid := r.pid // its thread sets r.pid to 0 once it reaped it (kill(-0) is our own group)
	defer {
		if p := r.pid; p > 0 do posix.kill(-p, .SIGKILL)
		thread.join(r.th)
		thread.destroy(r.th)
	}
	h := instance_holder_of(dir, .Running)
	testing.expect_value(t, h.pid, i32(pid))
	testing.expectf(t, lock_exe_core_serve(h.exe), "its program: %q", h.exe)
	refusal := fmt.tprintf("the background core refused this window: %s", CORE_REFUSED_IDENTITY)
	testing.expect(t, lock_holder_restartable_core(refusal, h.pid, h), "a verified pre-flip core is offered the restart")
	testing.expect(t, !lock_holder_restartable_core("the background core refused this window: This Deckhand is older than the one last used with these sessions", h.pid, h), "another refusal")
	testing.expect(t, !lock_holder_restartable_core(refusal, h.pid + 1, h), "core.sock's peer is another process")
	testing.expect(t, !lock_holder_restartable_core(refusal, 0, h), "no peer")
	b := h
	b.others = 1
	testing.expect(t, !lock_holder_restartable_core(refusal, h.pid, b), "a second process with core.lock")
	b = h
	b.start = 0
	testing.expect(t, !lock_holder_restartable_core(refusal, h.pid, b), "no start time")
	b = h
	b.pid, b.exe = i32(posix.getpid()), h.exe
	testing.expect(t, !lock_holder_restartable_core(refusal, b.pid, b), "this process")
	testing.expect(t, lock_holder_core_stop(h, 2 * time.Second), "stopped")
	_, alive := lock_proc_ident(i32(pid))
	testing.expect(t, !alive, "gone (a zombie at most, until its thread reaps it)")
	testing.expect_value(t, instance_holder_now(dir).pid, i32(0)) // its lock went with it
}

// (b) An unrelated process (sleep) holding core.lock never qualifies, even with the identifier
// refusal and its pid as core.sock's peer, and is never signalled; nor is a record that claims a
// core's executable at its pid (lock_holder_core_stop checks the process again).
@(test)
lock_holder_restart_core_never_unverified :: proc(t: ^testing.T) {
	dir, _ := os.make_directory_temp("", "lockother-*", context.temp_allocator)
	defer os.remove_all(dir)
	r: Job_Run
	if !lh_spawn_holder(t, &r, dir, "/bin/sleep") do return
	defer {
		if p := r.pid; p > 0 do posix.kill(-p, .SIGKILL)
		thread.join(r.th)
		thread.destroy(r.th)
	}
	h := instance_holder_of(dir, .Running)
	testing.expect_value(t, h.pid, i32(r.pid))
	refusal := fmt.tprintf("the background core refused this window: %s", CORE_REFUSED_IDENTITY)
	testing.expect(t, !lock_holder_restartable_core(refusal, h.pid, h), "sleep is not a core")
	testing.expect(t, !lock_holder_core_stop(h, 10 * time.Millisecond), "nor stopped")
	fake := h
	fake.exe = "/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core-serve"
	testing.expect(t, lock_holder_restartable_core(refusal, fake.pid, fake), "the record alone would qualify")
	testing.expect(t, !lock_holder_core_stop(fake, 10 * time.Millisecond), "the re-check finds another program: never signalled")
	win := h
	win.exe = "/Applications/Deckhand.app/Contents/MacOS/Deckhand"
	testing.expect(t, !lock_holder_restartable_core(refusal, win.pid, win), "a window")
	st: i32
	testing.expect_value(t, posix.waitpid(r.pid, &st, {.NOHANG}), posix.pid_t(0)) // still running
	testing.expect(t, posix.kill(r.pid, posix.Signal(0)) == .OK, "still running")
}
