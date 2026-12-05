package core

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(test)
test_spawn_guard_allowlist :: proc(t: ^testing.T) {
	when ODIN_TEST {
		// Inherited SHELL must be cleared by core_fake_home_init so login_shell() cannot silently
		// pull in the user's real shell (it falls back to /bin/zsh, which the allowlist refuses).
		testing.expect_value(t, os.get_env("SHELL", context.temp_allocator), "")

		// Allowed: /bin/sh (login stand-in or non-harness -c script, including word-boundary lookalikes)
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-l"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-c", "exec sleep 30"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-lc", "exec pip install foo"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-ic", "exec picocom /dev/null"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-c", "exec claude_stub"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-c", "/tmp/fake/bin/claude update"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-c", "command -v claude >/dev/null"}), "")

		// Allowed: safe system stand-ins
		for ok_bin in ([]string{"/bin/sleep", "/bin/cat", "/usr/bin/true", "/usr/bin/false"}) {
			testing.expect_value(t, test_spawn_argv_reason({ok_bin}), "")
		}

		// Refused: /bin/sh -c / -lc / -ic invoking bare harness words
		for ex in ([]string{"exec pi \"$@\"", "exec claude \"$@\"", "exec codex \"$@\"", "exec copilot \"$@\"", "exec agy \"$@\"", "command pi", "codex --help", "cd /tmp && pi"}) {
			for flag in ([]string{"-c", "-lc", "-ic"}) {
				why := test_spawn_argv_reason({"/bin/sh", flag, ex, "prog"})
				testing.expectf(t, why != "", "expected refusal for /bin/sh %s %q", flag, ex)
			}
		}

		// Allowed: real fake executable inside TMPDIR or fake HOME
		tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
		home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
		fake_tmp := fmt.tprintf("%s/fake-pi.sh", tmp)
		fake_home := fmt.tprintf("%s/fake-bin/pi", home)
		os.make_directory_all(filepath.dir(fake_home))
		_ = os.write_entire_file(fake_tmp, transmute([]u8)string("#!/bin/sh\n"))
		_ = os.write_entire_file(fake_home, transmute([]u8)string("#!/bin/sh\n"))
		defer os.remove(fake_tmp)
		defer os.remove(fake_home)
		testing.expect_value(t, test_spawn_argv_reason({fake_tmp}), "")
		testing.expect_value(t, test_spawn_argv_reason({fake_home}), "")

		// Refused: symlink inside TMPDIR pointing outside TMPDIR/HOME (realpath escape)
		escape_link := fmt.tprintf("%s/sneaky-zsh", tmp)
		_ = os.remove(escape_link)
		if testing.expect(t, posix.symlink("/bin/zsh", strings.clone_to_cstring(escape_link, context.temp_allocator)) == .OK, "symlink") {
			defer os.remove(escape_link)
			testing.expect(t, test_spawn_argv_reason({escape_link}) != "", "symlink escape to /bin/zsh refused")
		}

		// Refused: existing file under /tmp outside this test's TMPDIR
		if tmp != "/tmp" && tmp != "/private/tmp" && home != "/tmp" && home != "/private/tmp" {
			outside := fmt.tprintf("/tmp/dh-guard-outside-%d", posix.getpid())
			_ = os.write_entire_file(outside, transmute([]u8)string("#!/bin/sh\n"))
			defer os.remove(outside)
			testing.expect(t, test_spawn_argv_reason({outside}) != "", "file in /tmp outside TMPDIR refused")
		}

		// Tool runner mode: /usr/bin/env unwraps and checks the wrapped command
		testing.expect_value(t, test_spawn_argv_reason({"/usr/bin/env", "CODEX_HOME=/tmp/x", fake_tmp, "--version"}, allow_tools = true), "")
		testing.expect(t, test_spawn_argv_reason({"/usr/bin/env", "CODEX_HOME=/tmp/x", "/bin/zsh", "-l"}, allow_tools = true) != "", "env-wrapped real shell refused")

		// Allowed: non-existent absolute path (failed-launch tests)
		testing.expect_value(t, test_spawn_argv_reason({"/nonexistent/shell", "-l"}), "")

		// Refused: real login shells, bare names, and path traversal
		for bad in ([]string{"/bin/zsh", "/bin/bash", "pi", "claude", "/tmp/../../../../bin/zsh", fmt.tprintf("%s/../bin/zsh", tmp)}) {
			why := test_spawn_argv_reason({bad})
			testing.expectf(t, why != "", "expected refusal for %q", bad)
		}
		testing.expect(t, test_spawn_argv_reason({}) != "", "empty argv refused")
	}
}
