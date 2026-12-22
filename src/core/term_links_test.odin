package core

// Links in terminal tabs (term_links_core.odin): which URLs are refused, and where terminal_link
// opens one. Finding them on the grid is the window's (window/crates/deckhand-terminal).

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
opened: [dynamic]string

@(test)
term_url_allowed_cases :: proc(t: ^testing.T) {
	for u in ([]string{"https://example.com", "http://localhost:8080/x", "mailto:a@example.invalid", "HTTPS://Example.com/"}) {
		testing.expectf(t, term_url_allowed(u), "%s should open", u)
	}
	for u in ([]string{"file:///etc/passwd", "javascript:alert(1)", "data:text/html,hi", "vscode://x", "ssh://host", "https://", "http:///x", "mailto:", "https://exa mple.com", "https://example.com/\x07", "", "about:blank", "  https://example.com"}) {
		testing.expectf(t, !term_url_allowed(u), "%q should be refused", u)
	}
}

// A URL that reads as another one than it opens.
@(test)
term_url_refuses_misleading :: proc(t: ^testing.T) {
	// #2: a backslash anywhere, user info before the host
	for u in ([]string{"https://a.com\\@evil.com/", "https://a.com/x\\y", "https://user@evil.com/", "https://a.com:pw@evil.com", "http://good.example@evil.example/x"}) {
		testing.expectf(t, !term_url_allowed(u), "%q should be refused", u)
	}
	// an @ in the path or query is fine
	for u in ([]string{"https://example.com/@user", "https://example.com/?to=a@b.c", "mailto:a@example.invalid"}) {
		testing.expectf(t, term_url_allowed(u), "%q should open", u)
	}
	// #4: the scheme compares as ASCII (İ lowercases to i)
	testing.expect(t, !term_url_allowed("maİlto:a@example.invalid"), "maİlto refused")
	testing.expect(t, !term_url_allowed("httpſ://example.com"), "httpſ refused")
	// #5: anything one_line would change, and invalid UTF-8
	for u in ([]string{"https://example.com/‮evil", "https://exa​mple.com/", "https://example.com/⁦x", "https://example.com/\xff", "https://example.com/­"}) {
		testing.expectf(t, !term_url_allowed(u), "%q should be refused", u)
	}
}

// A State with one open session holding a shell tab (no process) and Home.
@(private = "file")
link_setup :: proc() -> (shell_tab, home_tab_id: u64) {
	context.allocator = tk_reset()
	clear(&opened)
	win_os = {set_clipboard = proc(s: string) {}, open_url = proc(url: string) -> bool {append(&opened, strings.clone(url, runtime.heap_allocator())); return true}}
	append(&state.projects, Project{id = new_id(), cwd = "/tmp", label = "proj"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = "/tmp"}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	append(&s.tabs, Tab{id = new_id(), kind = Shell_Tab{}, title = "sh", status = .Exited})
	shell_tab = s.tabs[1].id
	s.active_tab = shell_tab
	append(&state.open_sessions, s)
	state.current_session = s.id
	h := Open_Session{id = new_id(), home = true}
	append(&h.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "Atlas", status = .Exited})
	home_tab_id = h.tabs[0].id
	append(&state.open_sessions, h)
	return
}

@(test)
term_link_command :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	tab, home := link_setup()
	ui := Caller{kind = .UI}
	// refused schemes never open, whoever asks
	for u in ([]string{"file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "myapp://x"}) {
		r := run_command(Terminal_Link{tab_id = tab, url = u}, ui)
		testing.expectf(t, !r.ok, "%s refused", u)
	}
	testing.expect_value(t, len(opened), 0)
	// mailto and ⌘-click's (external) go to the default app
	r := run_command(Terminal_Link{tab_id = tab, url = "mailto:a@example.invalid"}, ui)
	testing.expect(t, r.ok, r.error)
	r = run_command(Terminal_Link{tab_id = tab, url = "https://example.com/ext", external = true}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(opened), 2)
	if len(opened) == 2 {
		testing.expect_value(t, opened[0], "mailto:a@example.invalid")
		testing.expect_value(t, opened[1], "https://example.com/ext")
	}
	// ⇧⌘-click's http(s) (not external): Deckhand's browser in the terminal's session, in
	// front, when the window has one; here it has none: the default browser
	n := len(state.open_sessions[0].tabs)
	r = run_command(Terminal_Link{tab_id = tab, url = "https://example.com/b"}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(state.open_sessions[0].tabs), n)
	testing.expect_value(t, opened[len(opened) - 1], "https://example.com/b")
	// Home's terminal (Atlas) has no browser tabs: the default browser
	before := len(opened)
	r = run_command(Terminal_Link{tab_id = home, url = "https://example.com/h"}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(opened), before + 1)
	// not a terminal tab
	r = run_command(Terminal_Link{tab_id = 999999, url = "https://example.com/x"}, ui)
	testing.expect(t, !r.ok)
}

@(test)
term_link_events :: proc(t: ^testing.T) {
	// #6: an event never shows a user name or password; the command targets its tab
	red := command_json(Terminal_Link{tab_id = 5, url = "https://alice:pw@example.com/x"}, redact = true)
	testing.expectf(t, !strings.contains(red, "pw") && !strings.contains(red, "alice"), "redacted: %s", red)
	testing.expect_value(t, command_tab(Terminal_Link{tab_id = 5, url = "https://example.com"}), 5)
}

@(test)
term_link_open_fails :: proc(t: ^testing.T) {
	tk_window(t)
	// #5: the default app refusing the URL is a failure, not ok
	context.allocator = runtime.heap_allocator()
	tab, _ := link_setup()
	win_os.open_url = proc(url: string) -> bool {return false}
	r := run_command(Terminal_Link{tab_id = tab, url = "mailto:a@example.invalid"}, {kind = .UI})
	testing.expect(t, !r.ok, "open_url refused: not ok")
}

@(test)
term_file_url_parse :: proc(t: ^testing.T) {
	// percent-decoding, localhost, line, range, heading anchor
	p, l, a, ok := file_url_parse("file:///Users/test/my%20plan.md")
	testing.expect(t, ok, "percent-encoded space")
	testing.expect_value(t, p, "/Users/test/my plan.md")
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "")

	p, l, a, ok = file_url_parse("file://localhost/tmp/src/main.odin#L12")
	testing.expect(t, ok, "localhost + #L12")
	testing.expect_value(t, p, "/tmp/src/main.odin")
	testing.expect_value(t, l, 12)
	testing.expect_value(t, a, "")

	p, l, a, ok = file_url_parse("FILE:///tmp/src/main.odin#L12-L20")
	testing.expect(t, ok, "uppercase scheme + range")
	testing.expect_value(t, p, "/tmp/src/main.odin")
	testing.expect_value(t, l, 12)
	testing.expect_value(t, a, "")

	p, l, a, ok = file_url_parse("file:///tmp/docs/plan.md#my-heading")
	testing.expect(t, ok, "heading anchor")
	testing.expect_value(t, p, "/tmp/docs/plan.md")
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "my-heading")

	// rejected: non-local host, NUL bytes, control chars, invalid UTF-8, bad escapes, non-file scheme
	for bad in ([]string{
		"file://evil.com/etc/passwd",
		"file://user@localhost/etc/passwd",
		"file:///tmp/a%00b",
		"file:///tmp/a\x00b",
		"file:///tmp/a%0ab",
		"file:///tmp/a%ffb",
		"file:///tmp/a%2",
		"file://",
		"file://localhost",
		"https://example.com/a.md",
	}) {
		_, _, _, rok := file_url_parse(bad)
		testing.expectf(t, !rok, "%q should be refused by file_url_parse", bad)
	}

	// Local machine hostname (GNU ls --hyperlink, rg, eza, kitty) is accepted.
	hbuf: [256]u8
	if posix.gethostname(raw_data(hbuf[:]), len(hbuf)) == .OK {
		hn := 0
		for hn < len(hbuf) && hbuf[hn] != 0 do hn += 1
		if hn > 0 {
			host := string(hbuf[:hn])
			hp, hl, _, hok := file_url_parse(fmt.tprintf("file://%s/tmp/local.md#L7", host))
			testing.expect(t, hok, "local hostname file:// URI accepted")
			testing.expect_value(t, hp, "/tmp/local.md")
			testing.expect_value(t, hl, 7)
		}
	}

	// Slow network/automount paths (/net, /Volumes) are refused without touching the filesystem.
	testing.expect(t, term_file_refused("/net/attacker.example/notes.md"), "/net refused")
	testing.expect(t, term_file_refused("/Volumes/DisconnectedShare/notes.md"), "/Volumes refused")
}
