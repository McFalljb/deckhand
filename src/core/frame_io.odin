package core

// The window's frame and the core's tick must never wait on the disk (#635): a slow open(2) (an
// antivirus scanner holding it) froze the window for seconds while the control plane's gathers
// read their stores on it. They are moving to background indexes; this check says what is
// left, and later refuses it.
//
// frame_io_scope marks this thread while the frame path runs (ui_window_view, the window's call;
// ui_supervisor_cp, the core tick's). Every filesystem call those gathers can reach passes its
// path through fio (fio_c for a C string), which returns it unchanged. In a scope it counts the
// call by its site (#caller_location) and logs a new site once per thread.
//
// Inside a strict frame_io_scope (strict = true: ui_window_view, ui_supervisor_cp, and the
// window bridge's files_only path when frame_io_strict or fsnap_on is enabled) every counted disk
// call is a failure: a unit test fails (an error logged), a scene fails (autotest:
// frame_io_failures). Nothing is allowed — independent of whether fsnap_reading is active. The
// rest of the frame (the projection, permission checks) runs in a non-strict scope and is only
// reported, as are unit tests that run without frame_io_strict or fsnap_on.
//
// A test can make a path prefix slow (frame_io_stall_set): an fio on it, on any thread, waits
// until frame_io_stall_release or the wait has passed, as a scanner holds an open(2).
//
// Test-hook builds only: in a release build fio returns the path and the rest does nothing.
//
// Not seen: what reads a file without an fio (a call added later; another package; SQLite's
// own opens); read/fstat/readdir on a descriptor an fio'd open returned (the open counts);
// getpwuid_r, getcwd and a unix socket's connect; a lock held by another thread while it reads.

import "base:runtime"
import "core:log"
import "core:strings"
import "core:sync"
import "core:time"

FRAME_IO_SITES :: 64

Frame_Io_Site :: struct {
	loc:   runtime.Source_Code_Location,
	part:  string, // the innermost frame_io_part then ("" = none; a literal)
	calls: int,
}

// Failures since the process started (scenes: autotest fails on any).
frame_io_failures: int

// Enforce strict zero-disk-on-tick on frame/tick scopes (true in app/scenes; unit tests opt in).
// Decoupled from fsnap_reading so disk I/O inside a strict frame_io_scope is always caught.
frame_io_strict := !ODIN_TEST

// What one thread's scopes did since the last frame_io_take.
Frame_Io :: struct {
	depth:        int, // scopes open now (they nest)
	strict_depth: int, // strict zero-disk scopes open now (they nest)
	scope:        string, // the outermost open scope's name (a literal)
	part:         string, // the innermost frame_io_part now (a literal)
	calls:        int, // filesystem calls in a scope
	sites:        [FRAME_IO_SITES]Frame_Io_Site, // where, in first-call order
	n:            int,
	dropped:      int, // calls at sites past FRAME_IO_SITES
}

when TEST_HOOKS {
	@(thread_local)
	frame_io: Frame_Io

	@(thread_local, private = "file")
	frame_io_logged: [FRAME_IO_SITES]runtime.Source_Code_Location // the sites this thread logged

	@(thread_local, private = "file")
	frame_io_logged_n: int

	@(private = "file")
	frame_io_stall: struct {
		on:     bool, // atomic: a prefix is set
		gen:    u64, // atomic: moved by a release
		hits:   int, // atomic: calls that waited
		mu:     sync.Mutex, // prefix, wait
		prefix: string, // heap
		wait:   time.Duration,
	}
}

// Marks this thread as on the frame path until the caller's scope ends.
// strict: when true, any filesystem call inside this scope increments frame_io_failures (and
// fails a unit test), independent of fsnap_reading.
@(deferred_out = frame_io_end)
frame_io_scope :: proc(name: string, strict := false) -> (was_strict: bool) {
	when TEST_HOOKS {
		if frame_io.depth == 0 do frame_io.scope = name
		frame_io.depth += 1
		if strict {
			frame_io.strict_depth += 1
			was_strict = true
		}
	}
	return
}

frame_io_end :: proc(was_strict := false) {
	when TEST_HOOKS {
		assert(frame_io.depth > 0, "frame_io_end without a scope")
		frame_io.depth -= 1
		if was_strict {
			assert(frame_io.strict_depth > 0, "frame_io_end strict without a strict scope")
			frame_io.strict_depth -= 1
		}
	}
}

// Names what the scope does until the caller's scope ends (the gather's parts): a site is counted
// per part. Not a scope: outside one nothing is counted.
@(deferred_out = frame_io_part_end)
frame_io_part :: proc(name: string) -> (prev: string) {
	when TEST_HOOKS {
		prev = frame_io.part
		frame_io.part = name
	}
	return
}

frame_io_part_end :: proc(prev: string) {
	when TEST_HOOKS do frame_io.part = prev
}

// path, unchanged: a filesystem call's path (see above).
fio :: #force_inline proc(path: string, loc := #caller_location) -> string {
	when TEST_HOOKS do if frame_io.depth > 0 || sync.atomic_load(&frame_io_stall.on) do frame_io_probe(path, loc)
	return path
}

fio_c :: #force_inline proc(path: cstring, loc := #caller_location) -> cstring {
	when TEST_HOOKS do if frame_io.depth > 0 || sync.atomic_load(&frame_io_stall.on) do frame_io_probe(string(path), loc)
	return path
}

// This thread's count since the last call, and a new count from zero (open scopes stay open).
frame_io_take :: proc() -> (out: Frame_Io) {
	when TEST_HOOKS {
		out = frame_io
		frame_io = {depth = out.depth, strict_depth = out.strict_depth, scope = out.scope, part = out.part}
	}
	return
}

// From now on an fio on prefix (the folder itself or below it) waits until
// frame_io_stall_release or until wait has passed. Tests.
frame_io_stall_set :: proc(prefix: string, wait: time.Duration) {
	when TEST_HOOKS {
		s := &frame_io_stall
		sync.guard(&s.mu)
		delete(s.prefix, runtime.heap_allocator())
		s.prefix = strings.clone(strings.trim_right(prefix, "/"), runtime.heap_allocator())
		s.wait = wait
		sync.atomic_store(&s.hits, 0)
		sync.atomic_store(&s.on, s.prefix != "")
	}
}

// How many calls have waited (or are waiting) since the last frame_io_stall_set.
frame_io_stall_hits :: proc() -> (hits: int) {
	when TEST_HOOKS do hits = sync.atomic_load(&frame_io_stall.hits)
	return
}

// The waits end now and no prefix is slow. Returns how many calls waited since the set.
frame_io_stall_release :: proc() -> (hits: int) {
	when TEST_HOOKS {
		s := &frame_io_stall
		sync.guard(&s.mu)
		sync.atomic_store(&s.on, false)
		sync.atomic_add(&s.gen, 1)
		delete(s.prefix, runtime.heap_allocator())
		s.prefix = ""
		hits = sync.atomic_load(&s.hits)
	}
	return
}

when TEST_HOOKS {
	@(private = "file")
	frame_io_probe :: proc(path: string, loc: runtime.Source_Code_Location) {
		if frame_io.depth > 0 do frame_io_count(loc)
		if !sync.atomic_load(&frame_io_stall.on) do return
		s := &frame_io_stall
		sync.lock(&s.mu)
		slow := s.prefix != "" && strings.has_prefix(path, s.prefix) && (len(path) == len(s.prefix) || path[len(s.prefix)] == '/')
		wait, gen := s.wait, sync.atomic_load(&s.gen)
		sync.unlock(&s.mu)
		if !slow do return
		sync.atomic_add(&s.hits, 1)
		start := time.tick_now()
		for sync.atomic_load(&s.gen) == gen && time.tick_since(start) < wait do time.sleep(time.Millisecond)
	}

	@(private = "file")
	frame_io_count :: proc(loc: runtime.Source_Code_Location) {
		same :: proc(a, b: runtime.Source_Code_Location) -> bool {
			return a.line == b.line && a.column == b.column && a.file_path == b.file_path
		}
		f := &frame_io
		f.calls += 1
		if f.strict_depth > 0 { // strict frame/tick scope: zero disk I/O allowed (independent of fsnap_reading)
			frame_io_failures += 1
			when ODIN_TEST do log.errorf("file I/O on %s (%s) at %s (%s:%d) inside strict frame I/O scope", f.scope, f.part, loc.procedure, loc.file_path, loc.line)
		}
		for &x in f.sites[:f.n] do if x.part == f.part && same(x.loc, loc) {
			x.calls += 1
			return
		}
		if f.n == FRAME_IO_SITES {
			f.dropped += 1
		} else {
			f.sites[f.n] = {loc, f.part, 1}
			f.n += 1
		}
		when !ODIN_TEST {
			for x in frame_io_logged[:frame_io_logged_n] do if same(x, loc) do return
			if frame_io_logged_n < FRAME_IO_SITES {
				frame_io_logged[frame_io_logged_n] = loc
				frame_io_logged_n += 1
				log_fln("Deckhand: file I/O on %s (%s) at %s (%s:%d); reported once", f.scope, f.part, loc.procedure, loc.file_path, loc.line)
			}
		}
	}
}
