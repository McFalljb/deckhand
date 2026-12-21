package core

// Sessions started outside Deckhand show without a manual Rescan (core.rescan_when_active,
// commands.odin): the window coming to the front runs one, at most once every
// RESCAN_ON_ACTIVE since the last scan began, never while one runs, and in tests only when asked.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
rescan_when_window_active :: proc(t: ^testing.T) {
	tk_window(t)
	when TEST_HOOKS {
		context.allocator = runtime.heap_allocator()
		base := fmt.tprintf("%s/pd-rescan-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
		old_dir := strings.clone(os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator))
		old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
		old_claude := strings.clone(os.get_env("CLAUDE_CONFIG_DIR", context.temp_allocator))
		old_codex := strings.clone(os.get_env("CODEX_HOME", context.temp_allocator))
		os.set_env("PI_CODING_AGENT_DIR", base)
		os.set_env("HOME", base)
		os.unset_env("CLAUDE_CONFIG_DIR")
		os.unset_env("CODEX_HOME")
		saved_active := tk_win.active
		restore_env :: proc(k, v: string) {
			if v == "" do os.unset_env(k)
			else do os.set_env(k, v)
			delete(v)
		}
		defer {
			restore_env("PI_CODING_AGENT_DIR", old_dir)
			restore_env("HOME", old_home)
			restore_env("CLAUDE_CONFIG_DIR", old_claude)
			restore_env("CODEX_HOME", old_codex)
			os.remove_all(base)
			rescan_on_active_tests = false
			tk_win.active = saved_active
			tk_window_facts()
			inbox_drain()
		}
		long_ago := time.tick_add(time.tick_now(), -RESCAN_ON_ACTIVE - time.Second)
		// pi ran in a terminal: its session is in the store, not in Deckhand's list
		cwd := fmt.tprintf("%s/outside", base)
		os.make_directory_all(cwd)
		d := fmt.tprintf("%s/sessions/--outside--", base)
		os.make_directory_all(d)
		header := fmt.tprintf(`{{"type":"session","version":3,"id":"s1","cwd":%q}}` + "\n", cwd)
		_ = os.write_entire_file(fmt.tprintf("%s/2026-11-16T10-00-00-000Z_s1.jsonl", d), transmute([]u8)header)
		listed :: proc(path: string) -> bool {
			for p in state.projects do if p.cwd == path do return true
			return false
		}
		testing.expect(t, !listed(cwd), "not listed before")
		front :: proc(drain_after := true) {
			tk_win.active = false
			tk_window_facts()
			inbox_drain()
			tk_win.active = true
			tk_window_facts()
			if drain_after do inbox_drain()
		}
		// unit tests: not unless asked
		rescan_at = long_ago
		front()
		testing.expect(t, scan_thread == nil, "a unit test that does not ask: none")
		rescan_on_active_tests = true
		// within RESCAN_ON_ACTIVE of the last scan: none
		rescan_at = time.tick_now()
		front()
		testing.expect(t, scan_thread == nil, "within RESCAN_ON_ACTIVE: none")
		// later: the window to the front runs one (do not drain inbox yet so a fast worker's
		// Rescan_Done cannot clear scan_thread before we observe it in flight)
		rescan_at = long_ago
		front(drain_after = false)
		testing.expect(t, scan_thread != nil, "a Rescan runs")
		// never while one runs
		started := rescan_at
		testing.expect(t, time.tick_diff(long_ago, started) > RESCAN_ON_ACTIVE, "the Rescan is the last scan")
		rescan_at = long_ago
		testing.expect(t, !rescan_when_active(), "not while one runs")
		rescan_at = started
		deadline := time.tick_now()
		for scan_thread != nil && time.tick_since(deadline) < 10 * time.Second {
			inbox_drain()
			time.sleep(5 * time.Millisecond)
		}
		testing.expect(t, scan_thread == nil, "the Rescan finished")
		testing.expect(t, listed(cwd), "the outside session's project listed")
		// it counts as the last scan: the next activation waits again
		front()
		testing.expect(t, scan_thread == nil, "just scanned: none")
	}
}
