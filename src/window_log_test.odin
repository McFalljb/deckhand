package main

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

import "core"
import "uilua"

// window.log: stamped lines, redacted as job notes are, rotated past its cap into window.log.1.
@(test)
window_log_redacts_and_rotates :: proc(t: ^testing.T) {
	dir := test_dir("wlog-rot")
	saved := window_log
	window_log = {}
	defer {
		core.log_file_close(&window_log)
		window_log = saved
	}
	path := fmt.tprintf("%s/window.log", dir)
	testing.expect(t, core.log_file_open(&window_log, path, cap = 600))
	wlog("the background core refused this window: api_key=sk-ant-abcdefghijklmnopqrstuvwxyz0123")
	b, _ := os.read_entire_file(path, context.temp_allocator)
	text := string(b)
	testing.expectf(t, strings.has_prefix(text, "20") && strings.contains(text, "Z Deckhand: the background core refused"), "stamped: %q", text)
	testing.expectf(t, !strings.contains(text, "abcdefghijklmnopqrstuvwxyz0123"), "redacted: %q", text)
	for i in 0 ..< 40 do wlog("reconnect attempt", i, "failed: Deckhand's background core sent no state")
	testing.expect(t, os.exists(fmt.tprintf("%s.1", path)), "rotated")
	testing.expect(t, !os.exists(fmt.tprintf("%s.2", path)), "two files at most")
	st, err := os.stat(path, context.temp_allocator)
	testing.expect(t, err == nil && st.size <= 600, "capped")
	when ODIN_OS == .Darwin {
		mode := st.mode & {.Read_Group, .Write_Group, .Read_Other, .Write_Other}
		testing.expectf(t, mode == {}, "private: %v", st.mode)
	}
}

// A UI failure must be visible offline even if no further frame commits.
// Keep its category and origin, never the payload or any user's file name.
@(test)
window_diagnostics :: proc(t: ^testing.T) {
	path := fmt.tprintf("%s/diagnostics.log", test_dir("desk-diagnostics"))
	if !testing.expect(t, core.log_file_open(&desk_log, path)) do return
	defer core.log_file_close(&desk_log)
	uilua.diag_observer = desk_lua_issue
	defer uilua.diag_observer = nil
	h: uilua.Host
	uilua.host_init(&h)
	defer uilua.host_destroy(&h)
	uilua.host_diag(&h.diags, "deckhand", "deckhand.settings", "deckhand/components/settings.lua", 19, uilua.DIAG_ERROR, "memory limit exceeded: private-input")
	uilua.host_diag(&h.diags, "user", "private-input", "/private-input.lua", 4, uilua.DIAG_WARN, "private-input")
	data, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, strings.contains(string(data), "error lua_memory_limit settings.lua:19 deckhand.settings"))
	testing.expect(t, strings.contains(string(data), "warning ui_diagnostic ui:4 external"))
	testing.expect(t, !strings.contains(string(data), "private-input"))
	for _ in 0..<3 do desk_measure(.Layout, desk_stamp())
	desk_flush(force = true)
	desk_flush(force = true)
	data, _ = os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, strings.count(string(data), "perf Layout window_log_test.odin:"), 1)
}

// A fresh temp folder for these tests (TMPDIR is the test process's own: tmpdir_test.odin).
test_dir :: proc(tag: string) -> string {
	d := fmt.aprintf("%s/dh-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	return d
}
