package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(test)
test_spawn_guard_allowlist :: proc(t: ^testing.T) {
	when ODIN_TEST {
		// Inherited SHELL must be cleared by core_fake_home_init so login_shell() cannot silently
		// pull in the user's real shell (it falls back to /bin/zsh, which the allowlist refuses).
		testing.expect_value(t, os.get_env("SHELL", context.temp_allocator), "")

		// Allowed: /bin/sh (login stand-in or non-harness -c script)
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-l"}), "")
		testing.expect_value(t, test_spawn_argv_reason({"/bin/sh", "-c", "exec sleep 30"}), "")

		// Refused: /bin/sh -c trying to exec a real harness
		for ex in ([]string{"exec pi \"$@\"", "exec claude \"$@\"", "exec codex \"$@\"", "exec copilot \"$@\"", "exec agy \"$@\""}) {
			why := test_spawn_argv_reason({"/bin/sh", "-l", "-c", ex, "prog"})
			testing.expectf(t, why != "", "expected refusal for /bin/sh -c %q", ex)
		}

		// Allowed: fake executable inside TMPDIR or fake HOME
		tmp := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
		home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
		testing.expect_value(t, test_spawn_argv_reason({fmt.tprintf("%s/fake-pi.sh", tmp)}), "")
		testing.expect_value(t, test_spawn_argv_reason({fmt.tprintf("%s/fake-bin/pi", home)}), "")

		// Allowed: non-existent absolute path (failed-launch tests)
		testing.expect_value(t, test_spawn_argv_reason({"/nonexistent/shell", "-l"}), "")

		// Refused: real login shells, real system binaries, bare names, and path traversal
		for bad in ([]string{"/bin/zsh", "/bin/bash", "/bin/sleep", "pi", "claude", "/tmp/../../../../bin/zsh", fmt.tprintf("%s/../bin/zsh", tmp)}) {
			why := test_spawn_argv_reason({bad})
			testing.expectf(t, why != "", "expected refusal for %q", bad)
		}
		testing.expect(t, test_spawn_argv_reason({}) != "", "empty argv refused")
	}
}
