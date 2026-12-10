package main

// Links in terminal tabs (term_links.odin): which URLs are found in a row of
// text, which schemes are refused, OSC 8 hyperlinks read from libghostty-vt,
// soft-wrapped URLs, and where terminal_link opens one.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core"
import gh "ghostty"

@(private = "file")
opened: [dynamic]string

// The URL found at rune index `at` of `line` ("" = none).
@(private = "file")
url_in :: proc(line: string, at: int) -> string {
	rs := make([dynamic]rune, context.temp_allocator)
	for r in line do append(&rs, r)
	lo, hi, ok := find_url_at(rs[:], at)
	if !ok do return ""
	b := strings.builder_make(context.temp_allocator)
	for r in rs[lo:hi + 1] do strings.write_rune(&b, r)
	return strings.to_string(b)
}

@(test)
term_url_detection :: proc(t: ^testing.T) {
	// a plain URL, the pointer anywhere on it
	testing.expect_value(t, url_in("see https://example.com/a/b now", 4), "https://example.com/a/b")
	testing.expect_value(t, url_in("see https://example.com/a/b now", 20), "https://example.com/a/b")
	testing.expect_value(t, url_in("see https://example.com/a/b now", 2), "")
	testing.expect_value(t, url_in("see https://example.com/a/b now", 27), "")
	// trailing punctuation is not part of it
	testing.expect_value(t, url_in("Go to https://example.com/x.", 8), "https://example.com/x")
	testing.expect_value(t, url_in("at https://example.com/x, then", 8), "https://example.com/x")
	testing.expect_value(t, url_in("is it https://example.com/x?", 8), "https://example.com/x")
	testing.expect_value(t, url_in("'https://example.com/q?a=1&b=2';", 3), "https://example.com/q?a=1&b=2")
	testing.expect_value(t, url_in("\"http://example.com/\"", 3), "http://example.com/")
	// closing brackets: only the ones the URL opened stay
	testing.expect_value(t, url_in("(see https://example.com/x)", 8), "https://example.com/x")
	testing.expect_value(t, url_in("(https://en.wikipedia.org/wiki/Foo_(bar))", 8), "https://en.wikipedia.org/wiki/Foo_(bar)")
	testing.expect_value(t, url_in("[link](https://example.com/y).", 10), "https://example.com/y")
	testing.expect_value(t, url_in("<https://example.com/z>", 4), "https://example.com/z")
	testing.expect_value(t, url_in("https://example.com/a[1]]", 4), "https://example.com/a[1]")
	// box drawing (pi's frames) and wide characters end it
	testing.expect_value(t, url_in("│https://example.com/x│", 4), "https://example.com/x")
	// mailto
	testing.expect_value(t, url_in("mail mailto:someone@example.invalid.", 8), "mailto:someone@example.invalid")
	// the scheme must start a word, and have something after it
	testing.expect_value(t, url_in("xhttps://example.com", 4), "")
	testing.expect_value(t, url_in("https:// nothing", 2), "")
	testing.expect_value(t, url_in("HTTPS://EXAMPLE.COM/", 2), "HTTPS://EXAMPLE.COM/")
	// two on a row: the one under the pointer
	testing.expect_value(t, url_in("http://a.example http://b.example", 20), "http://b.example")
	// other schemes are never found in text
	testing.expect_value(t, url_in("file:///etc/passwd", 3), "")
	testing.expect_value(t, url_in("javascript:alert(1)", 3), "")
	testing.expect_value(t, url_in("ftp://example.com/", 3), "")
}

@(test)
term_url_allowed_cases :: proc(t: ^testing.T) {
	for u in ([]string{"https://example.com", "http://localhost:8080/x", "mailto:a@example.invalid", "HTTPS://Example.com/"}) {
		testing.expectf(t, core.term_url_allowed(u), "%s should open", u)
	}
	for u in ([]string{"file:///etc/passwd", "javascript:alert(1)", "data:text/html,hi", "vscode://x", "ssh://host", "https://", "http:///x", "mailto:", "https://exa mple.com", "https://example.com/\x07", "", "about:blank", "  https://example.com"}) {
		testing.expectf(t, !core.term_url_allowed(u), "%q should be refused", u)
	}
}

// A terminal of 30x5 with `text` written to it.
@(private = "file")
vt :: proc(text: string, cols: u16 = 30, rows: u16 = 5) -> gh.Terminal {
	g: gh.Terminal
	gh.terminal_new(nil, &g, cols, rows)
	gh.terminal_vt_write(g, raw_data(text), len(text))
	return g
}

@(test)
term_link_osc8 :: proc(t: ^testing.T) {
	// an OSC 8 link whose text is not its target, then plain text, then a refused one
	g := vt("a \x1b]8;;https://example.com/osc8\x1b\\click me\x1b]8;;\x1b\\ b\r\n\x1b]8;id=x;javascript:alert(1)\x1b\\bad\x1b]8;;\x1b\\ https://example.com/t\r\n")
	defer gh.terminal_free(g)
	l, ok := term_link_at_cell(g, 30, 5, {4, 0})
	testing.expect(t, ok, "the OSC 8 link")
	testing.expect_value(t, l.url, "https://example.com/osc8")
	testing.expect(t, l.osc8)
	testing.expect_value(t, l.a, [2]int{2, 0})
	testing.expect_value(t, l.b, [2]int{9, 0})
	_, ok = term_link_at_cell(g, 30, 5, {0, 0})
	testing.expect(t, !ok, "no link before it")
	_, ok = term_link_at_cell(g, 30, 5, {11, 0})
	testing.expect(t, !ok, "no link after it")
	// a javascript: target is never a link, whatever its text says
	_, ok = term_link_at_cell(g, 30, 5, {1, 1})
	testing.expect(t, !ok, "javascript: refused")
	// plain text beside it still is
	l, ok = term_link_at_cell(g, 30, 5, {10, 1})
	testing.expect(t, ok)
	testing.expect_value(t, l.url, "https://example.com/t")
	testing.expect(t, !l.osc8)
	testing.expect_value(t, l.a, [2]int{4, 1})
	testing.expect_value(t, l.b, [2]int{24, 1})
}

@(test)
term_link_soft_wrap :: proc(t: ^testing.T) {
	// 20 columns: the URL soft-wraps onto the next two rows
	url := "https://example.com/aaaaaaaaaabbbbbbbbbbcccccccccc"
	g := vt(strings.concatenate({"go ", url, " ok\r\n"}, context.temp_allocator), 20, 5)
	defer gh.terminal_free(g)
	for at in ([][2]int{{3, 0}, {5, 1}, {12, 2}}) {
		l, ok := term_link_at_cell(g, 20, 5, at)
		testing.expectf(t, ok, "a link at %v", at)
		testing.expect_value(t, l.url, url)
		testing.expect_value(t, l.a, [2]int{3, 0})
		testing.expect_value(t, l.b, [2]int{12, 2})
	}
	_, ok := term_link_at_cell(g, 20, 5, {15, 2})
	testing.expect(t, !ok, "past its end")
	// a hard line break ends it
	g2 := vt("https://example.com/a\r\nbcd\r\n", 20, 5)
	defer gh.terminal_free(g2)
	l, ok2 := term_link_at_cell(g2, 20, 5, {2, 0})
	testing.expect(t, ok2)
	testing.expect_value(t, l.url, "https://example.com/a")
	_, ok2 = term_link_at_cell(g2, 20, 5, {1, 1})
	testing.expect(t, !ok2)
}

// A table whose link column a program broke over three rows itself (CRLF, no soft wrap), as pi
// prints a long URL in a Markdown table: with OSC 8 (it re-opens the link on each row) a hover on
// any of its rows is the whole URL, underlined on all three rows and only in its column.
@(private = "file")
table_rows :: proc(osc8: bool) -> string {
	open := osc8 ? "\x1b]8;;https://github.com/acme/projects/pull/4242\x1b\\" : ""
	close := osc8 ? "\x1b]8;;\x1b\\" : ""
	return strings.concatenate({
		"│ Kind │ Link           │ Stat │\r\n",
		"│ PR   │ ", open, "https://github", close, " │ merg │\r\n",
		"│      │ ", open, ".com/acme/proj", close, " │ ed   │\r\n",
		"│      │ ", open, "ects/pull/4242", close, " │      │\r\n",
		"└──────┴────────────────┴──────┘\r\n",
	}, context.temp_allocator)
}

@(test)
term_link_osc8_hard_wrapped_table :: proc(t: ^testing.T) {
	g := vt(table_rows(true), 40, 8)
	defer gh.terminal_free(g)
	want := [3]core.Term_Link_Seg{{y = 1, x0 = 9, x1 = 22}, {y = 2, x0 = 9, x1 = 22}, {y = 3, x0 = 9, x1 = 22}}
	for at in ([][2]int{{15, 2}, {9, 1}, {22, 3}}) {
		l, ok := term_link_at_cell(g, 40, 8, at)
		testing.expectf(t, ok, "a link at %v", at)
		testing.expect_value(t, l.url, "https://github.com/acme/projects/pull/4242")
		testing.expect(t, l.osc8)
		testing.expect_value(t, l.a, [2]int{9, at.y}) // the hovered row's run
		testing.expect_value(t, l.b, [2]int{22, at.y})
		testing.expectf(t, l.nsegs == 3, "three rows underlined at %v: %d", at, l.nsegs)
		if l.nsegs == 3 do for w, i in want do testing.expect_value(t, l.segs[i], w)
	}
	// the other columns are no link
	for at in ([][2]int{{3, 1}, {26, 1}, {26, 2}, {12, 0}, {12, 4}}) {
		_, ok := term_link_at_cell(g, 40, 8, at)
		testing.expectf(t, !ok, "no link at %v", at)
	}
}

// An OSC 8 link whose label is wide characters (CJK, emoji), broken over three rows: each row's
// cells are one run (a wide character's second cell is the link's too), so the underline is one
// segment per row, never one per character.
@(test)
term_link_osc8_wide_label_hard_wrapped :: proc(t: ^testing.T) {
	open := "\x1b]8;;https://example.com/wide\x1b\\"
	close := "\x1b]8;;\x1b\\"
	text := strings.concatenate({
		"a ", open, "链接链接链接", close, " b\r\n",
		"a ", open, "🔗🔗🔗🔗🔗🔗", close, " b\r\n",
		"a ", open, "文档文档文档", close, " b\r\n",
	}, context.temp_allocator)
	g := vt(text, 30, 5)
	defer gh.terminal_free(g)
	for y in 0 ..< 3 {
		l, ok := term_link_at_cell(g, 30, 5, {4, y})
		testing.expectf(t, ok, "a link on row %d", y)
		testing.expect_value(t, l.url, "https://example.com/wide")
		testing.expect_value(t, l.a, [2]int{2, y})
		testing.expect_value(t, l.b, [2]int{13, y})
		testing.expectf(t, l.nsegs == 3, "one segment per row from row %d: %d", y, l.nsegs)
		if l.nsegs == 3 do for r in 0 ..< 3 do testing.expect_value(t, l.segs[r], core.Term_Link_Seg{y = r, x0 = 2, x1 = 13})
	}
}

// The same table in plain text: no guessing which rows go together, so a hover reads its row only
// (the first row's part is a URL, the others none), and nothing is underlined beyond a..b.
@(test)
term_link_plain_hard_wrapped_table :: proc(t: ^testing.T) {
	g := vt(table_rows(false), 40, 8)
	defer gh.terminal_free(g)
	l, ok := term_link_at_cell(g, 40, 8, {12, 1})
	testing.expect(t, ok)
	testing.expect_value(t, l.url, "https://github")
	testing.expect(t, !l.osc8)
	testing.expect_value(t, l.a, [2]int{9, 1})
	testing.expect_value(t, l.b, [2]int{22, 1})
	testing.expect_value(t, l.nsegs, 0)
	_, ok = term_link_at_cell(g, 40, 8, {12, 2})
	testing.expect(t, !ok, "the middle row alone is no URL")
}

// A State with one open session holding a shell tab (no process) and Home.
@(private = "file")
link_setup :: proc() -> (shell_tab, home_tab_id: u64) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}}
	clear(&opened)
	core.platform = {quit = proc() {}}
	win_os = {set_clipboard = proc(s: string) {}, open_url = proc(url: string) -> bool {append(&opened, strings.clone(url, runtime.heap_allocator())); return true}}
	append(&state.projects, core.Project{id = core.new_id(), cwd = "/tmp", label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = "/tmp"}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "sh", status = .Exited})
	shell_tab = s.tabs[1].id
	s.active_tab = shell_tab
	append(&state.open_sessions, s)
	state.current_session = s.id
	h := core.Open_Session{id = core.new_id(), home = true}
	append(&h.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "Atlas", status = .Exited})
	home_tab_id = h.tabs[0].id
	append(&state.open_sessions, h)
	return
}

@(test)
term_link_command :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tab, home := link_setup()
	ui := core.Caller{kind = .UI}
	// refused schemes never open, whoever asks
	for u in ([]string{"file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "myapp://x"}) {
		r := core.run_command(core.Terminal_Link{tab_id = tab, url = u}, ui)
		testing.expectf(t, !r.ok, "%s refused", u)
	}
	testing.expect_value(t, len(opened), 0)
	// only the user (a click) opens links from a terminal
	r := core.run_command(core.Terminal_Link{tab_id = tab, url = "https://example.com/x"}, {kind = .Control})
	testing.expect(t, !r.ok, "not for agents")
	r = core.run_command(core.Terminal_Link{tab_id = tab, url = "https://example.com/x"}, {kind = .Script})
	testing.expect(t, !r.ok, "not for scripts")
	// mailto and ⌘-click's (external) go to the default app
	r = core.run_command(core.Terminal_Link{tab_id = tab, url = "mailto:a@example.invalid"}, ui)
	testing.expect(t, r.ok, r.error)
	r = core.run_command(core.Terminal_Link{tab_id = tab, url = "https://example.com/ext", external = true}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(opened), 2)
	if len(opened) == 2 {
		testing.expect_value(t, opened[0], "mailto:a@example.invalid")
		testing.expect_value(t, opened[1], "https://example.com/ext")
	}
	// ⇧⌘-click's http(s) (not external): Deckhand's browser in the terminal's session, in
	// front, when the build has one; without CEF (this test build) the default browser
	n := len(state.open_sessions[0].tabs)
	r = core.run_command(core.Terminal_Link{tab_id = tab, url = "https://example.com/b"}, ui)
	testing.expect(t, r.ok, r.error)
	if CEF_BUILT_IN {
		testing.expect_value(t, len(state.open_sessions[0].tabs), n + 1)
		testing.expect_value(t, state.open_sessions[0].active_tab, r.created_id)
	} else {
		testing.expect_value(t, len(state.open_sessions[0].tabs), n)
		testing.expect_value(t, opened[len(opened) - 1], "https://example.com/b")
	}
	// Home's terminal (Atlas) has no browser tabs: the default browser
	before := len(opened)
	r = core.run_command(core.Terminal_Link{tab_id = home, url = "https://example.com/h"}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, len(opened), before + 1)
	// not a terminal tab
	r = core.run_command(core.Terminal_Link{tab_id = 999999, url = "https://example.com/x"}, ui)
	testing.expect(t, !r.ok)
}

@(test)
term_link_menu :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tab, home := link_setup()
	menu_open(Menu_Term_Link{tab_id = tab, url = "https://example.com/m"}, {10, 10})
	defer menu_close()
	labels := make([dynamic]string, context.temp_allocator)
	open_cmd, tab_cmd: core.Command
	open_keys, tab_keys := "", ""
	copy := ""
	for it in menu_items() {
		append(&labels, it.label)
		if it.label == "Open link" do open_cmd, open_keys = it.cmd, it.keys
		if it.label == "Open in browser tab" do tab_cmd, tab_keys = it.cmd, it.keys
		if it.label == "Copy link" do copy = it.copy
	}
	testing.expectf(t, slice_has(labels[:], "https://example.com/m"), "the URL shows: %v", labels)
	testing.expectf(t, slice_has(labels[:], "Open link"), "Open link: %v", labels)
	testing.expect(t, !slice_has(labels[:], "Open in default browser"), "Open link is the default browser now")
	testing.expect_value(t, copy, "https://example.com/m")
	// Open link: the default browser (external), as ⌘-click
	c, is := open_cmd.(core.Terminal_Link)
	testing.expect(t, is && c.url == "https://example.com/m" && c.tab_id == tab && c.external, "Open link is external")
	testing.expect_value(t, open_keys, "⌘-click")
	// Open in browser tab: not external, as ⇧⌘-click; only where a browser tab can open (this
	// test build has no CEF: never)
	testing.expect_value(t, slice_has(labels[:], "Open in browser tab"), term_link_tab_possible(tab))
	testing.expect_value(t, term_link_tab_possible(tab), CEF_BUILT_IN && cef_state != .Failed)
	if CEF_BUILT_IN && cef_state != .Failed {
		tc, tis := tab_cmd.(core.Terminal_Link)
		testing.expect(t, tis && tc.url == "https://example.com/m" && tc.tab_id == tab && !tc.external, "Open in browser tab is not external")
		testing.expect_value(t, tab_keys, "⇧⌘-click")
	}
	// never from Home's terminal (Atlas's) or another machine's
	testing.expect(t, !term_link_tab_possible(home), "Home: no browser tab")
	remote, _ := core.id_pack(3, tab)
	testing.expect(t, !term_link_tab_possible(remote), "another machine's: no browser tab")
	// a mail link: no browser tab row, Open link still the mail app's
	menu_open(Menu_Term_Link{tab_id = tab, url = "mailto:a@example.invalid"}, {10, 10})
	mail_open := false
	for it in menu_items() {
		testing.expect(t, it.label != "Open in browser tab")
		if it.label == "Open link" do if mc, mis := it.cmd.(core.Terminal_Link); mis && mc.external do mail_open = true
	}
	testing.expect(t, mail_open, "a mail link's Open link")

	slice_has :: proc(xs: []string, x: string) -> bool {
		for y in xs do if y == x do return true
		return false
	}
}

// ---- review round 1 ----

@(test)
term_url_refuses_misleading :: proc(t: ^testing.T) {
	// #2: a backslash anywhere, user info before the host
	for u in ([]string{"https://a.com\\@evil.com/", "https://a.com/x\\y", "https://user@evil.com/", "https://a.com:pw@evil.com", "http://good.example@evil.example/x"}) {
		testing.expectf(t, !core.term_url_allowed(u), "%q should be refused", u)
	}
	// an @ in the path or query is fine
	for u in ([]string{"https://example.com/@user", "https://example.com/?to=a@b.c", "mailto:a@example.invalid"}) {
		testing.expectf(t, core.term_url_allowed(u), "%q should open", u)
	}
	// #4: the scheme compares as ASCII (İ lowercases to i)
	testing.expect(t, !core.term_url_allowed("maİlto:a@example.invalid"), "maİlto refused")
	testing.expect(t, !core.term_url_allowed("httpſ://example.com"), "httpſ refused")
	testing.expect_value(t, url_in("x maİlto:a@example.invalid", 4), "")
	// #5: anything one_line would change, and invalid UTF-8
	for u in ([]string{"https://example.com/‮evil", "https://exa​mple.com/", "https://example.com/⁦x", "https://example.com/\xff", "https://example.com/­"}) {
		testing.expectf(t, !core.term_url_allowed(u), "%q should be refused", u)
	}
}

@(test)
term_link_wide :: proc(t: ^testing.T) {
	// #3: a wide character's second cell does not end the URL
	testing.expect_value(t, url_in("see https://日本.jp/x now", 6), "https://日本.jp/x")
	g := vt("a https://日本.jp/x b\r\n\x1b]8;;https://example.com/jp\x1b\\日本語\x1b]8;;\x1b\\ c\r\n")
	defer gh.terminal_free(g)
	// "a " then h..// (8 cells) at 2..9, 日 10-11, 本 12-13, ".jp/x" 14..18
	for x in ([]int{3, 10, 11, 13, 18}) {
		l, ok := term_link_at_cell(g, 30, 5, {x, 0})
		testing.expectf(t, ok, "a link at %d", x)
		testing.expect_value(t, l.url, "https://日本.jp/x")
		testing.expect_value(t, l.a, [2]int{2, 0})
		testing.expect_value(t, l.b, [2]int{18, 0})
	}
	// an OSC 8 link on wide text: every cell of it, the second halves too
	for x in ([]int{0, 1, 4, 5}) {
		l, ok := term_link_at_cell(g, 30, 5, {x, 1})
		testing.expectf(t, ok, "the OSC 8 link at %d", x)
		testing.expect_value(t, l.url, "https://example.com/jp")
		testing.expect_value(t, l.a, [2]int{0, 1})
		testing.expect_value(t, l.b, [2]int{5, 1})
	}
}

@(test)
term_link_events :: proc(t: ^testing.T) {
	// #6: an event never shows a user name or password; the command targets its tab
	red := core.command_json(core.Terminal_Link{tab_id = 5, url = "https://alice:pw@example.com/x"}, redact = true)
	testing.expectf(t, !strings.contains(red, "pw") && !strings.contains(red, "alice"), "redacted: %s", red)
	testing.expect_value(t, core.command_tab(core.Terminal_Link{tab_id = 5, url = "https://example.com"}), 5)
}

@(test)
term_link_label_keeps_host :: proc(t: ^testing.T) {
	// #2: a long URL is cut in its path or query, never in scheme://host
	long := strings.concatenate({"https://example.com/", strings.repeat("a", 300, context.temp_allocator), "/end"}, context.temp_allocator)
	got := link_label(long, 60)
	testing.expectf(t, strings.has_prefix(got, "https://example.com/"), "host kept: %q", got)
	testing.expectf(t, strings.has_suffix(got, "/end"), "end kept: %q", got)
	testing.expectf(t, strings.contains(got, "…") && strings.rune_count(got) <= 60, "cut to 60: %q", got)
	// a host longer than the budget: cut in its middle, its end kept (round 2)
	host := strings.concatenate({"https://", strings.repeat("b", 100, context.temp_allocator), ".example.com/path/x"}, context.temp_allocator)
	got = link_label(host, 60)
	testing.expectf(t, strings.has_prefix(got, "https://b") && strings.has_suffix(got, "bbb.example.com") && strings.rune_count(got) <= 60, "host cut in its middle: %q", got)
	// short ones as they are
	testing.expect_value(t, link_label("https://example.com/x", 60), "https://example.com/x")
}

@(test)
term_link_open_fails :: proc(t: ^testing.T) {
	// #5: the default app refusing the URL is a failure, not ok
	context.allocator = runtime.heap_allocator()
	tab, _ := link_setup()
	win_os.open_url = proc(url: string) -> bool {return false}
	r := core.run_command(core.Terminal_Link{tab_id = tab, url = "mailto:a@example.invalid"}, {kind = .UI})
	testing.expect(t, !r.ok, "open_url refused: not ok")
}

@(test)
term_link_rescan :: proc(t: ^testing.T) {
	// #8: the hover is looked up again only when the pointer moved or the grid changed
	context.allocator = runtime.heap_allocator()
	saved_w, saved_h := font.cell_w, font.cell_h
	defer font.cell_w, font.cell_h = saved_w, saved_h
	font.cell_w, font.cell_h = 10, 20
	g := vt("a https://example.com/x b\r\n")
	tm := Term_View{gt = g, cols = 30, rows = 5, w = 300, h = 100}
	defer {
		term_link_clear(&tm)
		gh.terminal_free(g)
	}
	link_cmd_held = true
	defer link_cmd_held = false
	pt := [2]f32{term_pad() + 5 * 10 + 5, term_pad() + 10}
	testing.expect(t, term_link_tick(&tm, pt))
	testing.expect_value(t, tm.link.url, "https://example.com/x")
	scans := tm.link_scans
	for _ in 0 ..< 5 do term_link_tick(&tm, pt)
	testing.expect_value(t, tm.link_scans, scans)
	// output arrives: looked up again
	s := "more\r\n"
	gh.terminal_vt_write(g, raw_data(s), len(s))
	tm.offset += u64(len(s))
	term_link_tick(&tm, pt)
	testing.expect_value(t, tm.link_scans, scans + 1)
	// the pointer moves: again
	term_link_tick(&tm, pt + {10, 0})
	testing.expect_value(t, tm.link_scans, scans + 2)
	// ⌘ let go: no link, whatever the grid
	link_cmd_held = false
	testing.expect(t, !term_link_tick(&tm, pt))
	testing.expect(t, !tm.link_on)
}

// ---- review round 2 ----

@(test)
term_link_label_bounded :: proc(t: ^testing.T) {
	// a mail link with a huge body: cut after the address
	body := strings.repeat("x", 60 * 1024, context.temp_allocator)
	mail := strings.concatenate({"mailto:a@example.invalid?body=", body}, context.temp_allocator)
	got := link_label(mail, 80)
	testing.expectf(t, strings.rune_count(got) <= 80, "mailto within 80: %d runes", strings.rune_count(got))
	testing.expectf(t, strings.has_prefix(got, "mailto:a@example.invalid"), "address kept: %q", got[:min(len(got), 100)])
	// a 300-character host: cut in its middle, its end (the registrable domain) kept
	host := strings.concatenate({"https://accounts.google.com.", strings.repeat("q", 260, context.temp_allocator), ".evil.io/login"}, context.temp_allocator)
	for max in ([]int{80, 60, 40}) {
		got = link_label(host, max)
		testing.expectf(t, strings.rune_count(got) <= max, "host within %d: %d runes %q", max, strings.rune_count(got), got[:min(len(got), 120)])
		testing.expectf(t, strings.contains(got, "qqqq.evil.io"), "host tail kept: %q", got[:min(len(got), 120)])
		testing.expectf(t, strings.has_prefix(got, "https://"), "scheme kept: %q", got[:min(len(got), 120)])
	}
	// a host that fits leaves no room for the path: still bounded
	h2 := strings.concatenate({"https://", strings.repeat("b", 77, context.temp_allocator), ".io/", strings.repeat("p", 50, context.temp_allocator)}, context.temp_allocator)
	got = link_label(h2, 80)
	testing.expectf(t, strings.rune_count(got) <= 80, "tight budget within 80: %d", strings.rune_count(got))
}

// ---- terminal file links ----

@(private = "file")
file_in :: proc(line: string, at: int, cwd: string) -> (matched, path: string, line_no: int, anchor: string, ok: bool) {
	rs := make([dynamic]rune, context.temp_allocator)
	for r in line do append(&rs, r)
	lo, hi, p, l, a, found := find_file_at(rs[:], at, cwd)
	if !found do return "", "", 0, "", false
	b := strings.builder_make(context.temp_allocator)
	for r in rs[lo:hi + 1] do if r > 0 do strings.write_rune(&b, r)
	return strings.to_string(b), p, l, a, true
}

@(test)
term_file_url_parse :: proc(t: ^testing.T) {
	// percent-decoding, localhost, line, range, heading anchor
	p, l, a, ok := core.file_url_parse("file:///Users/test/my%20plan.md")
	testing.expect(t, ok, "percent-encoded space")
	testing.expect_value(t, p, "/Users/test/my plan.md")
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "")

	p, l, a, ok = core.file_url_parse("file://localhost/tmp/src/main.odin#L12")
	testing.expect(t, ok, "localhost + #L12")
	testing.expect_value(t, p, "/tmp/src/main.odin")
	testing.expect_value(t, l, 12)
	testing.expect_value(t, a, "")

	p, l, a, ok = core.file_url_parse("FILE:///tmp/src/main.odin#L12-L20")
	testing.expect(t, ok, "uppercase scheme + range")
	testing.expect_value(t, p, "/tmp/src/main.odin")
	testing.expect_value(t, l, 12)
	testing.expect_value(t, a, "")

	p, l, a, ok = core.file_url_parse("file:///tmp/docs/plan.md#my-heading")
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
		_, _, _, rok := core.file_url_parse(bad)
		testing.expectf(t, !rok, "%q should be refused by file_url_parse", bad)
	}

	// Local machine hostname (GNU ls --hyperlink, rg, eza, kitty) is accepted.
	hbuf: [256]u8
	if posix.gethostname(raw_data(hbuf[:]), len(hbuf)) == .OK {
		hn := 0
		for hn < len(hbuf) && hbuf[hn] != 0 do hn += 1
		if hn > 0 {
			host := string(hbuf[:hn])
			hp, hl, _, hok := core.file_url_parse(fmt.tprintf("file://%s/tmp/local.md#L7", host))
			testing.expect(t, hok, "local hostname file:// URI accepted")
			testing.expect_value(t, hp, "/tmp/local.md")
			testing.expect_value(t, hl, 7)
		}
	}

	// Slow network/automount paths (/net, /Volumes) are refused without touching the filesystem.
	testing.expect(t, core.term_file_refused("/net/attacker.example/notes.md"), "/net refused")
	testing.expect(t, core.term_file_refused("/Volumes/DisconnectedShare/notes.md"), "/Volumes refused")
}

@(test)
term_file_detection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base := fmt.tprintf("/tmp/deckhand-term-file-links-%d", os.get_pid())
	os.remove_all(base)
	defer os.remove_all(base)
	home := fmt.tprintf("%s/home", base)
	proj := fmt.tprintf("%s/proj", home)
	sub := fmt.tprintf("%s/src", proj)
	ssh := fmt.tprintf("%s/.ssh", home)
	os.make_directory_all(sub)
	os.make_directory_all(ssh)
	saved_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer {
		os.set_env("HOME", saved_home)
		delete(saved_home)
	}
	os.set_env("HOME", home)

	readme := fmt.tprintf("%s/README.md", proj)
	main_f := fmt.tprintf("%s/main.odin", sub)
	paren_f := fmt.tprintf("%s/foo_(bar).md", proj)
	home_f := fmt.tprintf("%s/notes.md", home)
	space_f := fmt.tprintf("%s/my plan.md", proj)
	hash_f := fmt.tprintf("%s/notes#2.md", proj)
	env_f := fmt.tprintf("%s/.env", proj)
	env_local := fmt.tprintf("%s/.env.local", proj)
	ssh_key := fmt.tprintf("%s/id_rsa", ssh)
	bare_f := fmt.tprintf("%s/plainword", proj)
	for f in ([]string{readme, main_f, paren_f, home_f, space_f, hash_f, env_f, env_local, ssh_key, bare_f}) {
		_ = os.write_entire_file(f, transmute([]u8)string("hello\n"))
	}

	// absolute path
	m, p, l, a, ok := file_in(fmt.tprintf("open %s now", main_f), 8, proj)
	testing.expect(t, ok, "absolute path")
	testing.expect_value(t, m, main_f)
	testing.expect_value(t, p, main_f)
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "")

	// home-relative ~/...
	m, p, l, a, ok = file_in("see ~/notes.md#intro.", 6, proj)
	testing.expect(t, ok, "home-relative path with anchor and trailing dot")
	testing.expect_value(t, m, "~/notes.md#intro")
	testing.expect_value(t, p, home_f)
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "intro")

	// relative paths: dir/file:line, ./file:line:col, ../file, file.ext
	m, p, l, a, ok = file_in("error in src/main.odin:42:10: bad", 12, proj)
	testing.expect(t, ok, "relative path with :line:col and trailing colon")
	testing.expect_value(t, m, "src/main.odin:42:10")
	testing.expect_value(t, p, main_f)
	testing.expect_value(t, l, 42)

	m, p, l, a, ok = file_in("check ./src/main.odin:7,", 10, proj)
	testing.expect(t, ok, "./ relative with :line")
	testing.expect_value(t, m, "./src/main.odin:7")
	testing.expect_value(t, p, main_f)
	testing.expect_value(t, l, 7)

	m, p, l, a, ok = file_in("see ../README.md#L3-L9!", 8, sub)
	testing.expect(t, ok, "../ relative with #L3-L9")
	testing.expect_value(t, m, "../README.md#L3-L9")
	testing.expect_value(t, p, readme)
	testing.expect_value(t, l, 3)

	m, p, l, a, ok = file_in("read README.md now", 6, proj)
	testing.expect(t, ok, "file.ext in cwd")
	testing.expect_value(t, m, "README.md")
	testing.expect_value(t, p, readme)

	// wrappers and balanced parens
	m, p, l, a, ok = file_in("(see foo_(bar).md)", 8, proj)
	testing.expect(t, ok, "balanced parens preserved, outer ) trimmed")
	testing.expect_value(t, m, "foo_(bar).md")
	testing.expect_value(t, p, paren_f)

	m, p, l, a, ok = file_in("[plan](README.md).", 10, proj)
	testing.expect(t, ok, "markdown link target")
	testing.expect_value(t, m, "README.md")
	testing.expect_value(t, p, readme)

	// file:// in plain text with %20
	furl := fmt.tprintf("file://%s/my%%20plan.md#L5", proj)
	m, p, l, a, ok = file_in(fmt.tprintf("plan: %s.", furl), 10, proj)
	testing.expect(t, ok, "plain-text file:// URI")
	testing.expect_value(t, m, furl)
	testing.expect_value(t, p, space_f)
	testing.expect_value(t, l, 5)

	// Odin compiler error format path(line:col) and filenames containing '#'
	m, p, l, a, ok = file_in("Error at src/main.odin(42:5) here", 14, proj)
	testing.expect(t, ok, "Odin file(line:col) format")
	testing.expect_value(t, p, main_f)
	testing.expect_value(t, l, 42)
	m, p, l, a, ok = file_in("see notes#2.md now", 6, proj)
	testing.expect(t, ok, "filename containing literal #")
	testing.expect_value(t, p, hash_f)
	testing.expect_value(t, l, 0)
	testing.expect_value(t, a, "")

	// non-existent paths, directories, bare words, and credential files are NOT matched
	_, _, _, _, ok = file_in("missing src/does_not_exist.odin here", 12, proj)
	testing.expect(t, !ok, "missing file not matched")
	_, _, _, _, ok = file_in(fmt.tprintf("dir %s here", sub), 6, proj)
	testing.expect(t, !ok, "directory not matched")
	_, _, _, _, ok = file_in("word plainword here", 7, proj)
	testing.expect(t, !ok, "bare word without slash or extension not matched")
	_, _, _, _, ok = file_in("secret ./.env here", 9, proj)
	testing.expect(t, !ok, ".env not matched")
	_, _, _, _, ok = file_in(fmt.tprintf("secret %s here", env_local), 10, proj)
	testing.expect(t, !ok, ".env.local not matched")
	_, _, _, _, ok = file_in("key ~/.ssh/id_rsa here", 8, proj)
	testing.expect(t, !ok, "~/.ssh/id_rsa not matched")
	_, _, _, _, ok = file_in(fmt.tprintf("key %s here", ssh_key), 8, proj)
	testing.expect(t, !ok, "absolute id_rsa not matched")
}

@(test)
term_file_osc8_and_wrap :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	base := fmt.tprintf("/tmp/deckhand-term-file-osc8-%d", os.get_pid())
	os.remove_all(base)
	defer os.remove_all(base)
	os.make_directory_all(base)
	plan := fmt.tprintf("%s/plan.md", base)
	env_f := fmt.tprintf("%s/.env", base)
	long_dir := fmt.tprintf("%s/aaaaaaaaaa/bbbbbbbbbb", base)
	os.make_directory_all(long_dir)
	long_f := fmt.tprintf("%s/notes.md", long_dir)
	for f in ([]string{plan, env_f, long_f}) {
		_ = os.write_entire_file(f, transmute([]u8)string("# Title\n"))
	}

	// OSC 8 file:// hyperlink whose text differs from its target, plus refused missing & credential targets
	text := fmt.tprintf(
		"a \x1b]8;;file://%s#title\x1b\\open plan\x1b]8;;\x1b\\ \x1b]8;;file://%s\x1b\\secret\x1b]8;;\x1b\\ \x1b]8;;file://%s/nope.md\x1b\\miss\x1b]8;;\x1b\\\r\n",
		plan, env_f, base,
	)
	g := vt(text, 40, 5)
	defer gh.terminal_free(g)
	l, ok := term_link_at_cell(g, 40, 5, {5, 0}, base)
	testing.expect(t, ok, "OSC 8 file:// link")
	testing.expect(t, l.osc8, "osc8 flag")
	testing.expect(t, l.is_file, "is_file flag")
	testing.expect_value(t, l.url, plan)
	testing.expect_value(t, l.anchor, "title")
	testing.expect_value(t, l.a, [2]int{2, 0})
	testing.expect_value(t, l.b, [2]int{10, 0})

	// remote tab (allow_files = false) never resolves OSC 8 file://
	_, ok = term_link_at_cell(g, 40, 5, {5, 0}, base, allow_files = false)
	testing.expect(t, !ok, "remote tab refuses file://")

	// credential and missing OSC 8 file:// targets refused
	_, ok = term_link_at_cell(g, 40, 5, {14, 0}, base)
	testing.expect(t, !ok, "OSC 8 .env refused")
	_, ok = term_link_at_cell(g, 40, 5, {20, 0}, base)
	testing.expect(t, !ok, "OSC 8 missing file refused")

	// soft-wrapped file path across rows (20 cols)
	rel := "aaaaaaaaaa/bbbbbbbbbb/notes.md:14"
	g2 := vt(fmt.tprintf("go %s ok\r\n", rel), 20, 5)
	defer gh.terminal_free(g2)
	for at in ([][2]int{{3, 0}, {5, 1}, {15, 1}}) {
		wl, wok := term_link_at_cell(g2, 20, 5, at, base)
		testing.expectf(t, wok, "wrapped file link at %v", at)
		testing.expect(t, wl.is_file)
		testing.expect_value(t, wl.url, long_f)
		testing.expect_value(t, wl.line, 14)
		testing.expect_value(t, wl.a, [2]int{3, 0})
		testing.expect_value(t, wl.b, [2]int{15, 1})
	}
	_, wok := term_link_at_cell(g2, 20, 5, {17, 1}, base)
	testing.expect(t, !wok, "past wrapped file link end")
}

@(test)
term_file_link_menu :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tab, _ := link_setup()
	sid := state.open_sessions[0].id
	fpath := "/tmp/plan.md"

	menu_open(Menu_Term_Link{tab_id = tab, url = fpath, is_file = true, line = 12, anchor = "summary"}, {10, 10})
	defer menu_close()
	has_open, has_copy, has_browser, has_reveal := false, false, false, false
	open_cmd: core.Command
	open_keys, copy_val := "", ""
	for it in menu_items() {
		if it.label == "Open in Deckhand" {
			has_open = true
			open_cmd = it.cmd
			open_keys = it.keys
		}
		if it.label == "Copy path" {
			has_copy = true
			copy_val = it.copy
		}
		if it.label == "Open in browser tab" do has_browser = true
		if it.label == "Reveal in Finder" do has_reveal = true
	}
	testing.expect(t, has_open, "Open in Deckhand present")
	testing.expect_value(t, open_keys, "⌘-click")
	sf, is_sf := open_cmd.(core.Show_File)
	testing.expect(t, is_sf, "Open in Deckhand uses Show_File")
	testing.expect_value(t, sf.path, fpath)
	testing.expect_value(t, sf.line, 12)
	testing.expect_value(t, sf.anchor, "summary")
	testing.expect_value(t, sf.session, sid)
	testing.expect(t, has_copy, "Copy path present")
	testing.expect_value(t, copy_val, fpath)
	testing.expect(t, !has_browser, "never Open in browser tab for file links")
	testing.expect(t, has_reveal, "Reveal in Finder present for file inside project (/tmp)")
}
