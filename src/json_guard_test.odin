package main

// JSON from outside Deckhand must never crash it. core:encoding/json recurses
// per nesting level (100 KB of "[" overflows the stack) and its unquote writes
// 3 bytes per invalid UTF-8 byte into a buffer sized for the input (a bounds
// trap). Each hostile input runs in a forked child, so a crash fails the test
// instead of killing the test runner. The core's guards, and the scan of
// every parse site, are in src/core/json_guard_test.odin.

import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// Runs body in a forked child. ok: the child returned normally (exit 0);
// otherwise why (a signal or an exit code).
@(private = "file")
survives :: proc(body: proc()) -> (ok: bool, why: string) {
	pid := posix.fork()
	if pid == 0 {
		// the test runner's crash handlers wait for a runner thread the child does not have
		for sig in ([]posix.Signal{.SIGSEGV, .SIGBUS, .SIGILL, .SIGTRAP, .SIGABRT, .SIGFPE}) do posix.signal(sig, auto_cast posix.SIG_DFL)
		body()
		posix._exit(0)
	}
	if pid < 0 do return false, "fork failed"
	status: i32
	start := time.tick_now()
	for {
		r := posix.waitpid(pid, &status, {.NOHANG})
		if r == pid do break
		if r < 0 && posix.errno() != .EINTR do return false, "waitpid failed"
		if time.tick_since(start) > 30 * time.Second {
			posix.kill(pid, .SIGKILL)
			posix.waitpid(pid, &status, {})
			return false, "hung (killed after 30 s)"
		}
		time.sleep(5 * time.Millisecond)
	}
	if posix.WIFSIGNALED(status) do return false, fmt.tprintf("killed by signal %d", posix.WTERMSIG(status))
	if posix.WIFEXITED(status) && posix.WEXITSTATUS(status) != 0 do return false, fmt.tprintf("exit %d", posix.WEXITSTATUS(status))
	return true, ""
}

// Hostile lines: deep arrays, deep objects, and strings of invalid UTF-8
// (more than 4 bad bytes, enough to overrun unquote's slack).
HOSTILE_DEEP :: 100_000
@(private = "file")
hostile_deep_array :: proc() -> string {return strings.repeat("[", HOSTILE_DEEP, context.temp_allocator)}
@(private = "file")
hostile_deep_object :: proc() -> string {
	return strings.concatenate({strings.repeat(`{"a":`, HOSTILE_DEEP, context.temp_allocator), "1", strings.repeat("}", HOSTILE_DEEP, context.temp_allocator)}, context.temp_allocator)
}
HOSTILE_BAD_UTF8 :: "\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe"
@(private = "file")
hostile_hello_bad_utf8 :: proc() -> string {
	return strings.concatenate({`{"id":"h","v":1,"type":"hello","token":"`, strings.repeat(HOSTILE_BAD_UTF8, 64, context.temp_allocator), `"}`}, context.temp_allocator)
}

// JSON5 inputs core:encoding/json's tokenizer reads differently from a naive
// scan. After "0x" it swallows the next rune unseen, whatever it is (a quote,
// a closer, a comment's '/'), and the parser ignores the Invalid_Number: a
// scan that saw that rune opens a string the parser never sees, or closes a
// level the parser keeps open. And it recurses once per comment in a row
// (get_token -> get_token), so a long run of comments overflows the stack.
HOSTILE_JSON5_N :: 60_000
@(private = "file")
hostile_json5 :: proc(n := HOSTILE_JSON5_N, comments := 1_000_000) -> [7]string {
	opens := strings.repeat("[", n, context.temp_allocator)
	return {
		strings.concatenate({`[0x"`, opens}, context.temp_allocator),
		strings.concatenate({`[0x'`, opens}, context.temp_allocator),
		strings.repeat("[0x]", n, context.temp_allocator),
		strings.repeat("[0x}", n, context.temp_allocator),
		strings.concatenate({"[0x/*", opens}, context.temp_allocator),
		strings.concatenate({"[", strings.repeat("/**/", comments / 10, context.temp_allocator), "1]"}, context.temp_allocator),
		strings.concatenate({"[", strings.repeat("//\n", comments, context.temp_allocator), "1]"}, context.temp_allocator),
	}
}

@(private = "file")
hostile_line: string

// ---- every entry point a test can reach: hostile input is refused like any bad JSON ----

@(private = "file")
Site :: struct {
	name:    string,
	refused: proc(text: string) -> bool, // true: handled as bad JSON
}

@(private = "file")
SITES := [?]Site {
	{"app_input_event_check", proc(s: string) -> bool {return app_input_event_check(s) != ""}},
}

@(private = "file")
site_now: int

@(test)
json_guard_every_reachable_site_refuses_hostile_json :: proc(t: ^testing.T) {
	inputs := [?]string {
		hostile_deep_array(),
		hostile_deep_object(),
		hostile_hello_bad_utf8(), // a string of invalid UTF-8 (the hello's shape: an object)
		strings.concatenate({`{"type":"x","a":"`, strings.repeat("\xc3", 64, context.temp_allocator), `"}`}, context.temp_allocator),
	}
	all := make([dynamic]string, context.temp_allocator)
	append(&all, ..inputs[:])
	json5 := hostile_json5(comments = 100_000)
	append(&all, ..json5[:])
	for site, i in SITES {
		for input, k in all {
			site_now, hostile_line = i, input
			ok, why := survives(proc() {
				if !SITES[site_now].refused(hostile_line) do posix._exit(3)
			})
			testing.expectf(t, ok, "%s, hostile input %d: %s", site.name, k, why == "exit 3" ? "accepted" : why)
		}
	}
}
