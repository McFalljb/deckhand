package core

// Compile-time unit-test spawn guard (`when ODIN_TEST`): refuses any unit-test attempt to launch
// a real harness (`pi`, `claude`, `codex`, `copilot`, `agy`) or the user's real login shell
// through Deckhand's process-start choke points.
//
// Allowlist for argv[0] under `ODIN_TEST`:
//   (a) `/bin/sh` (with `-c` checked so it cannot `exec` a real harness)
//   (b) an absolute path strictly inside the test's temp dir (`TMPDIR`) or fake `HOME`
//   (c) an absolute path that does not exist on disk (failed-launch tests)
// Compiles to nothing in non-test and release builds.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"

when ODIN_TEST {
	@(private = "file")
	TEST_GUARD_HARNESS_EXECS := [?]string{"exec pi", "exec claude", "exec codex", "exec copilot", "exec agy"}

	@(private = "file")
	test_spawn_path_under :: proc(path, dir: string) -> bool {
		clean := strings.trim_right(dir, "/")
		if clean == "" || !strings.has_prefix(path, clean) do return false
		return len(path) > len(clean) && path[len(clean)] == '/'
	}

	@(private = "file")
	test_spawn_under_dir :: proc(path, dir: string) -> bool {
		if dir == "" do return false
		if test_spawn_path_under(path, dir) do return true
		buf: [posix.PATH_MAX]u8
		if r := posix.realpath(strings.clone_to_cstring(dir, context.temp_allocator), raw_data(buf[:])); r != nil {
			return test_spawn_path_under(path, string(r))
		}
		return false
	}

	test_spawn_is_temp_or_home :: proc(path: string) -> bool {
		if path == "" || !filepath.is_abs(path) || strings.contains(path, "..") do return false
		tmp := os.get_env("TMPDIR", context.temp_allocator)
		home := os.get_env("HOME", context.temp_allocator)
		if test_spawn_under_dir(path, tmp) || test_spawn_under_dir(path, home) do return true
		t := strings.trim_right(tmp, "/")
		if t == "" || t == "/tmp" || t == "/private/tmp" || test_spawn_path_under(t, "/tmp") || test_spawn_path_under(t, "/private/tmp") {
			return test_spawn_path_under(path, "/tmp") || test_spawn_path_under(path, "/private/tmp")
		}
		return false
	}

	@(private = "file")
	test_spawn_fail :: proc(choke, reason: string, argv: []string, loc := #caller_location) -> ! {
		cmd := strings.join(argv, " ", context.temp_allocator)
		if len(cmd) > 200 do cmd = fmt.tprintf("%s...", cmd[:200])
		panic(fmt.tprintf("unit-test spawn guard (%s called from %s:%d %s): %s [argv: %s]", choke, loc.file_path, loc.line, loc.procedure, reason, cmd))
	}

	test_spawn_argv_reason :: proc(argv: []string) -> string {
		if len(argv) == 0 do return "empty argv"
		arg0 := argv[0]
		if arg0 == "/bin/sh" {
			for i := 1; i + 1 < len(argv); i += 1 {
				if argv[i] == "-c" {
					for ex in TEST_GUARD_HARNESS_EXECS do if strings.contains(argv[i + 1], ex) {
						return fmt.tprintf("refusing /bin/sh -c containing %q (set DECKHAND_*_CMD stand-in)", ex)
					}
					break
				}
			}
			return ""
		}
		if test_spawn_is_temp_or_home(arg0) || (filepath.is_abs(arg0) && !strings.contains(arg0, "..") && !os.exists(arg0)) do return ""
		return fmt.tprintf("argv[0] %q is not allowlisted (allowed: /bin/sh, path under TMPDIR/HOME, or non-existent absolute path)", arg0)
	}

	test_guard_argv :: proc(choke: string, argv: []string, loc := #caller_location) {
		if why := test_spawn_argv_reason(argv); why != "" do test_spawn_fail(choke, why, argv, loc)
	}

	test_guard_term_start :: proc(argv: []string, start: Held_Start, loc := #caller_location) {
		#partial switch start.kind {
		case .Pi:      if hook_env(.Cmd) == ""         do test_spawn_fail("term_start", "refusing real pi tab without DECKHAND_CMD stand-in", argv, loc)
		case .Claude:  if hook_env(.Claude_Cmd) == ""  do test_spawn_fail("term_start", "refusing real claude tab without DECKHAND_CLAUDE_CMD stand-in", argv, loc)
		case .Codex:   if hook_env(.Codex_Cmd) == ""   do test_spawn_fail("term_start", "refusing real codex tab without DECKHAND_CODEX_CMD stand-in", argv, loc)
		case .Copilot: if hook_env(.Copilot_Cmd) == "" do test_spawn_fail("term_start", "refusing real copilot tab without DECKHAND_COPILOT_CMD stand-in", argv, loc)
		case .Agy:     if hook_env(.Agy_Cmd) == ""     do test_spawn_fail("term_start", "refusing real agy tab without DECKHAND_AGY_CMD stand-in", argv, loc)
		}
		test_guard_argv("term_start", argv, loc)
	}
}
