package core

// Compile-time unit-test spawn guard (`when ODIN_TEST`): refuses any unit-test attempt to launch
// a real harness (`pi`, `claude`, `codex`, `copilot`, `agy`) or the user's real login shell
// through Deckhand's process-start choke points.
//
// Allowlist for argv[0] under `ODIN_TEST`:
//   (a) `/bin/sh` (with `-c`/`-lc`/`-ic` checked for bare harness words)
//   (b) safe system stand-ins (`/bin/sleep`, `/bin/cat`, `/usr/bin/true`, `/bin/true`, `/usr/bin/false`, `/bin/false`)
//   (c) a path whose `realpath(argv[0])` is strictly inside the test's `TMPDIR` or fake `HOME`
//   (d) a non-existent absolute path with no `..` (failed-launch tests)
// Shared utility runners (`run_bounded_exit`, `run_group`, `skill_verify_run_argv`) additionally
// allow a fixed list of non-harness build/git/OS utilities (and unwrap `/usr/bin/env`).
// Compiles to nothing in non-test and release builds.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"

when ODIN_TEST {
	@(private = "file")
	TEST_GUARD_HARNESSES := [?]string{"pi", "claude", "codex", "copilot", "agy"}

	@(private = "file")
	TEST_GUARD_STANDINS := [?]string{
		"/bin/sleep", "/bin/cat", "/usr/bin/true", "/bin/true", "/usr/bin/false", "/bin/false",
	}

	@(private = "file")
	TEST_GUARD_TOOLS := [?]string{
		"git", "chmod", "/bin/chmod", "ln", "sleep", "/bin/cp", "/usr/bin/cp",
		"/usr/bin/codesign", "/usr/bin/xattr", "/usr/bin/ditto", "/usr/bin/tar",
		"/usr/bin/zipinfo", "/usr/bin/cc", "/bin/launchctl", "/usr/sbin/lsof",
		"/usr/sbin/spctl", "/usr/libexec/PlistBuddy", "/bin/ps", "ps", "odin", "/usr/bin/curl",
	}

	@(private = "file")
	test_spawn_realpath :: proc(path: string) -> (string, bool) {
		if path == "" do return "", false
		buf: [posix.PATH_MAX]u8
		r := posix.realpath(strings.clone_to_cstring(path, context.temp_allocator), raw_data(buf[:]))
		if r == nil do return "", false
		return strings.clone(string(r), context.temp_allocator), true
	}

	@(private = "file")
	test_spawn_path_under :: proc(path, dir: string) -> bool {
		clean := strings.trim_right(dir, "/")
		if clean == "" || !strings.has_prefix(path, clean) do return false
		return len(path) > len(clean) && path[len(clean)] == '/'
	}

	@(private = "file")
	test_spawn_under_dir :: proc(real_path, dir: string) -> bool {
		if dir == "" do return false
		if test_spawn_path_under(real_path, dir) do return true
		if real_dir, ok := test_spawn_realpath(dir); ok {
			return test_spawn_path_under(real_path, real_dir)
		}
		return false
	}

	test_spawn_is_temp_or_home :: proc(path: string) -> bool {
		if path == "" || !filepath.is_abs(path) || strings.contains(path, "..") do return false
		real_path, ok := test_spawn_realpath(path)
		if !ok do return false
		tmp := os.get_env("TMPDIR", context.temp_allocator)
		home := os.get_env("HOME", context.temp_allocator)
		return test_spawn_under_dir(real_path, tmp) || test_spawn_under_dir(real_path, home)
	}

	@(private = "file")
	test_spawn_sh_script :: proc(argv: []string) -> (string, bool) {
		for i := 1; i < len(argv); i += 1 {
			a := argv[i]
			if a == "--" || len(a) < 2 || a[0] != '-' do break
			if strings.index_byte(a[1:], 'c') >= 0 {
				if i + 1 < len(argv) do return argv[i + 1], true
				return "", false
			}
		}
		return "", false
	}

	@(private = "file")
	test_spawn_sh_harness_word :: proc(script: string) -> string {
		is_before :: proc(b: u8) -> bool {
			return b == ' ' || b == '\t' || b == '\n' || b == '\r' || b == ';' || b == '|' || b == '&' || b == '(' || b == '"' || b == '\''
		}
		is_after :: proc(b: u8) -> bool {
			return b == ' ' || b == '\t' || b == '\n' || b == '\r' || b == ';' || b == '|' || b == '&' || b == ')' || b == '"' || b == '\''
		}
		is_cmd_pos :: proc(s: string, pos: int) -> bool {
			k := pos
			if k > 0 && (s[k - 1] == '"' || s[k - 1] == '\'') do k -= 1
			for k > 0 && (s[k - 1] == ' ' || s[k - 1] == '\t') do k -= 1
			if k == 0 do return true
			b := s[k - 1]
			if b == ';' || b == '|' || b == '&' || b == '\n' || b == '\r' || b == '(' do return true
			w := k
			for w > 0 && !is_before(s[w - 1]) do w -= 1
			prev := s[w:k]
			return prev == "exec" || prev == "command" || prev == "then" || prev == "do" || prev == "else" || prev == "elif"
		}
		for name in TEST_GUARD_HARNESSES {
			off := 0
			for off < len(script) {
				rel := strings.index(script[off:], name)
				if rel < 0 do break
				pos := off + rel
				end := pos + len(name)
				if (pos == 0 || is_before(script[pos - 1])) && (end == len(script) || is_after(script[end])) && is_cmd_pos(script, pos) {
					return name
				}
				off = pos + 1
			}
		}
		return ""
	}

	@(private = "file")
	test_spawn_fail :: proc(choke, reason: string, argv: []string, loc := #caller_location) -> ! {
		cmd := strings.join(argv, " ", context.temp_allocator)
		if len(cmd) > 200 do cmd = fmt.tprintf("%s...", cmd[:200])
		fmt.eprintfln("[FATAL] unit-test spawn guard (%s called from %s:%d %s): %s [argv: %s]", choke, loc.file_path, loc.line, loc.procedure, reason, cmd)
		os.exit(1)
	}

	test_spawn_argv_reason :: proc(argv: []string, allow_tools := false) -> string {
		if len(argv) == 0 do return "empty argv"
		arg0 := argv[0]
		if allow_tools && (arg0 == "/usr/bin/env" || arg0 == "env") {
			i := 1
			for i < len(argv) {
				a := argv[i]
				if a == "-i" || a == "-0" || a == "-" {
					i += 1
				} else if a == "-u" && i + 1 < len(argv) {
					i += 2
				} else if strings.index_byte(a, '=') >= 0 {
					i += 1
				} else {
					break
				}
			}
			if i >= len(argv) do return ""
			return test_spawn_argv_reason(argv[i:], allow_tools)
		}
		if arg0 == "/bin/sh" || (allow_tools && arg0 == "sh") {
			if script, ok := test_spawn_sh_script(argv); ok {
				if name := test_spawn_sh_harness_word(script); name != "" {
					return fmt.tprintf("refusing %s -c referencing harness %q (set DECKHAND_*_CMD stand-in)", arg0, name)
				}
			}
			return ""
		}
		for s in TEST_GUARD_STANDINS do if arg0 == s do return ""
		if allow_tools {
			for t in TEST_GUARD_TOOLS do if arg0 == t do return ""
		}
		if test_spawn_is_temp_or_home(arg0) || (filepath.is_abs(arg0) && !strings.contains(arg0, "..") && !os.exists(arg0)) do return ""
		return fmt.tprintf("argv[0] %q is not allowlisted (allowed: /bin/sh, safe stand-ins, realpath under TMPDIR/HOME, or non-existent absolute path)", arg0)
	}

	test_guard_argv :: proc(choke: string, argv: []string, loc := #caller_location, allow_tools := false) {
		if why := test_spawn_argv_reason(argv, allow_tools); why != "" do test_spawn_fail(choke, why, argv, loc)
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
