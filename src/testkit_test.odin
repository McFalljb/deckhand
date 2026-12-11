package main

// The window's part of the shared test kit; the rest is the core's (src/core/testkit_test.odin):
// core.tk_dir, core.tk_env, core.tk_env_keep, core.tk_reset.

import "base:runtime"
import "core"

// The core's globals (core.tk_reset) and the window's OS hooks as a new process has them; no
// clipboard. Returns the heap allocator: `context.allocator = tk_window_reset()`.
tk_window_reset :: proc() -> runtime.Allocator {
	core.tk_reset()
	win_os = {set_clipboard = proc(s: string) {}}
	return runtime.heap_allocator()
}
