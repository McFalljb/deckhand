package main

// Window title UTF-8 safety (issue #411):
// Sokol's _sapp.window_title is a fixed 128-byte buffer that overwrites byte 127 with '\0'
// without respecting UTF-8 rune boundaries, causing [NSString stringWithUTF8String:] to return
// nil and -[NSWindow setTitle:nil] to throw NSInternalInconsistencyException (SIGABRT) on macOS.

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:unicode/utf8"
import "core"

@(test)
window_title_sanitize_sokol_boundaries :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Exact issue #411 minimal reproduction:
	// "github · " (10 bytes) + 114-byte ASCII title + " — Deckhand" (13 bytes) = 137 bytes.
	// Bytes 125..127 are 0xE2 0x80 0x94 ('—').
	prompt := "look at https://github.com/example-org/example-terraform-aws-platform-infrastructure/pull/1234 is this right here?"
	testing.expect_value(t, len(prompt), 114)
	full := fmt.tprintf("github · %s — Deckhand", prompt)
	testing.expect_value(t, len(full), 137)
	testing.expect_value(t, full[125], u8(0xE2))
	testing.expect_value(t, full[126], u8(0x80))
	testing.expect_value(t, full[127], u8(0x94))

	clamped := window_title_sanitize(full, SOKOL_TITLE_MAX_BYTES)
	testing.expect(t, len(clamped) <= SOKOL_TITLE_MAX_BYTES, "clamped title fits in Sokol buffer")
	testing.expect(t, utf8.valid_string(clamped), "clamped title is valid UTF-8")
	testing.expect_value(t, len(clamped), 125) // stops cleanly before 3-byte '—'
	testing.expect(t, strings.has_suffix(clamped, "here? "), "no partial em-dash bytes left behind")

	// Unclamped (macOS dh_mac_set_title path) preserves full valid title without truncation.
	unclamped := window_title_sanitize(full)
	testing.expect_value(t, unclamped, full)

	// Sweep 2-byte ('·'), 3-byte ('—'), and 4-byte ('🚀') runes across every boundary near byte 127.
	runes := []string{"·", "—", "🚀"}
	for r in runes {
		for prefix_len := 120; prefix_len <= 130; prefix_len += 1 {
			prefix := strings.repeat("a", prefix_len, context.temp_allocator)
			s := fmt.tprintf("%s%s — Deckhand", prefix, r)
			out := window_title_sanitize(s, SOKOL_TITLE_MAX_BYTES)
			testing.expectf(t, len(out) <= SOKOL_TITLE_MAX_BYTES, "prefix=%d rune=%q len=%d > 127", prefix_len, r, len(out))
			testing.expectf(t, utf8.valid_string(out), "prefix=%d rune=%q produced invalid UTF-8", prefix_len, r)
			testing.expectf(t, strings.index_byte(out, 0) < 0, "prefix=%d rune=%q contains NUL", prefix_len, r)
			// Verify exact boundary: rune is kept iff prefix_len + len(r) <= 127.
			if prefix_len + len(r) <= SOKOL_TITLE_MAX_BYTES {
				testing.expectf(t, len(out) >= prefix_len + len(r), "prefix=%d rune=%q unexpectedly dropped", prefix_len, r)
			} else if prefix_len <= SOKOL_TITLE_MAX_BYTES {
				testing.expectf(t, len(out) == prefix_len, "prefix=%d rune=%q expected len %d got %d", prefix_len, r, prefix_len, len(out))
			}
		}
	}

	// Raw invalid UTF-8 bytes and embedded NULs are sanitized to valid NUL-free UTF-8.
	bad_bytes := [?]u8{'o', 'k', 0x00, ' ', 0xE2, 0x80, '!', 0x80}
	bad := string(bad_bytes[:])
	san := window_title_sanitize(bad)
	testing.expect(t, utf8.valid_string(san), "invalid UTF-8 replaced with valid UTF-8")
	testing.expect(t, strings.index_byte(san, 0) < 0, "embedded NUL stripped")
	testing.expect(t, strings.has_prefix(san, "ok "), "valid prefix preserved across stripped NUL")
	san_clamped := window_title_sanitize(bad, 4)
	testing.expect(t, len(san_clamped) <= 4 && utf8.valid_string(san_clamped), "clamped invalid UTF-8 stays valid and bounded")
}

@(test)
update_window_title_handles_multibyte_across_127 :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_state := state^
	saved_title := app.window_title
	app.window_title = ""
	defer {
		delete(app.window_title)
		app.window_title = saved_title
		core.inbox_drain()
		state^ = saved_state
	}

	state^ = core.State{}
	p := core.Project{id = 1, group = .Projects, cwd = strings.clone("/tmp/github"), label = strings.clone("github")}
	append(&state.projects, p)
	prompt := "look at https://github.com/example-org/example-terraform-aws-platform-infrastructure/pull/1234 is this right here?"
	sess_row := core.Session{id = strings.clone("s10"), title = strings.clone(prompt)}
	append(&state.sessions, sess_row)
	s := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone("/tmp/github")}
	append(&state.open_sessions, s)
	state.current_session = 10
	defer {
		delete(p.cwd)
		delete(p.label)
		delete(state.sessions[0].id)
		delete(state.sessions[0].title)
		delete(s.pi_session_id)
		delete(s.cwd)
		delete(state.projects)
		delete(state.sessions)
		delete(state.open_sessions)
	}

	// Must not crash on macOS (routes through dh_mac_set_title instead of Sokol's 128-byte buffer).
	update_window_title()
	expected := fmt.tprintf("github · %s — Deckhand", prompt)
	testing.expect_value(t, app.window_title, expected)
	testing.expect(t, utf8.valid_string(app.window_title), "stored window title is valid UTF-8")

	// Session title containing truncated multi-byte UTF-8 and an embedded NUL must be sanitized
	// (before the fix, update_window_title stored and forwarded raw invalid UTF-8 unchanged).
	bad_title_bytes := [?]u8{'b', 'a', 'd', 0x00, ' ', 0xE2, 0x80}
	delete(state.sessions[0].title)
	state.sessions[0].title = strings.clone(string(bad_title_bytes[:]))
	update_window_title()
	testing.expect(t, utf8.valid_string(app.window_title), "invalid UTF-8 session title sanitized before setting window title")
	testing.expect(t, strings.index_byte(app.window_title, 0) < 0, "embedded NUL stripped before setting window title")

	// Guard against reintroducing direct sapp.set_window_title calls in main.odin (issue #411:
	// Sokol's 128-byte buffer truncates mid-rune and passes nil to -[NSWindow setTitle:]).
	main_src :: #load("main.odin", string)
	testing.expect(t, !strings.contains(main_src, "sapp.set_window_title"), "main.odin must route window titles through platform_set_window_title, never sapp.set_window_title")

	// Also verify macOS native helper safely tolerates NULL and truncated UTF-8 without throwing.
	when ODIN_OS == .Darwin {
		dh_mac_set_title(nil)
		trunc := [?]u8{0xE2, 0x80, 0x00}
		dh_mac_set_title(cstring(&trunc[0]))
	}
}
