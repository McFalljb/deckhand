package main

// The window's part of the shared test kit; the rest is the core's (src/core/testkit_test.odin):
// core.tk_dir, core.tk_env, core.tk_env_keep, core.tk_reset.

import "base:runtime"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core"
import cw "corewire"

// The core's globals (core.tk_reset) and the window's OS hooks as a new process has them; no
// clipboard. Returns the heap allocator: `context.allocator = tk_window_reset()`.
tk_window_reset :: proc() -> runtime.Allocator {
	core.tk_reset()
	win_os = {set_clipboard = proc(s: string) {}}
	return runtime.heap_allocator()
}

// The window attached to a stand-in core over a socketpair: the window's end is client.sock (win),
// the test reads what it sent and answers on core. `fc: Tk_Fake_Client; tk_fake_client(t, &fc);
// defer tk_fake_client_done(&fc)`: done closes both ends, frees what the client kept and puts the
// client back as it was (restore = false: the test does, in a defer of its own).
Tk_Fake_Client :: struct {
	win, core: cw.Sock_Transport,
	saved:     Client,
}

tk_fake_client :: proc(t: ^testing.T, fc: ^Tk_Fake_Client) {
	heap := runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	fc.saved = client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	cw.sock_open(&fc.win, fds[0])
	cw.sock_open(&fc.core, fds[1])
	client.sock = &fc.win
}

tk_fake_client_done :: proc(fc: ^Tk_Fake_Client, restore := true) {
	heap := runtime.heap_allocator()
	cw.sock_destroy(&fc.win)
	cw.sock_destroy(&fc.core)
	for k, r in client.results {
		delete(k, heap)
		core.result_free(r)
	}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	if restore do client = fc.saved
}

// Fonts and Clay once, at 1x, without a window (layout only, no drawing); false if the fonts fail.
tk_ui_fonts :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	app.dpi = 1
	font.size = ATLAS_MIN
	font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	if !fonts_apply(theme_font_config(theme()), 1) do return false
	ui_init()
	ready = true
	return true
}
