package core

// Links followed from a Markdown tab: who may open one, what the user confirms, and that pi's
// bridge reads the same confirmation.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"

@(private = "file")
opened: [dynamic]string
@(private = "file")
md_events: [dynamic]string

@(private = "file")
md_clear_opened :: proc() {
	for s in opened do delete(s, runtime.heap_allocator())
	clear(&opened)
}

// Clean State + temp folder project + one Markdown tab. Registers temp_allocator reset
// FIRST in testing.cleanup (LIFO -> runs last) so every test exits with 0 leaks / 0 bad frees.
@(private = "file")
md_setup :: proc(t: ^testing.T, name, text: string) -> (dir: string, tab_id: u64) {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	context.allocator = runtime.heap_allocator()
	context.allocator = tk_reset()
	md_clear_opened()
	win_os.open_url = proc(url: string) -> bool { append(&opened, strings.clone(url, runtime.heap_allocator())); return true }
	dir = tk_dir(t, "deckhand-md-test")
	append(&state.projects, Project{id = new_id(), cwd = dir, label = "proj"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	path := fmt.tprintf("%s/%s", dir, name)
	os.make_directory_all(filepath.dir(path))
	_ = os.write_entire_file(path, transmute([]u8)text)
	r := run_command(Markdown_Open{path = path}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	tab_id = r.created_id
	testing.cleanup(t, proc(_: rawptr) {
		md_clear_opened()
		delete(opened)
		delete(md_events)
		opened, md_events = {}, {}
	}, nil)
	return
}

// 1. Link callers, credential redaction and
//    pi-bridge confirmation wire parity (build/pi-confirmations.json == fixtures/confirmations.json).
@(test)
markdown_links_and_pi_confirmations :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	ctl := Caller{kind = .Control}
	ui := Caller{kind = .UI}

	// Caller policy + redaction (user:pass@ and good@evil)
	_, tab := md_setup(t, "a.md", "# Top\n\n[site](https://example.com/x) [mail](mailto:a@example.invalid) [up](#top) [b](b.md) [cred](https://user:pass@host.example/p?q=1) [spoof](https://good.example@evil.example/x)\n")
	for url in ([]string{"https://example.com/x", "mailto:a@example.invalid"}) {
		r := run_command(Markdown_Follow{tab_id = tab, url = url}, ctl)
		testing.expect_value(t, r.error, "needs_confirmation")
		testing.expect(t, r.confirm_by_user && r.confirm_token == "", "only user confirms external link")
	}
	testing.expect_value(t, len(opened), 0)
	testing.expect_value(t, state.pending_confirmations[0].class, Command_Class.Open_Link)
	_ = run_command(Markdown_Follow{tab_id = tab, url = "https://example.com/x"}, ctl)
	testing.expect_value(t, len(state.pending_confirmations), 2) // deduped

	// User confirms first parked entry -> opens; user direct click opens without asking
	r := run_command(Markdown_Follow{tab_id = tab, url = "https://example.com/x", confirm = state.pending_confirmations[0].token}, ui)
	testing.expect(t, r.ok && len(opened) == 1 && opened[0] == "https://example.com/x", r.error)
	testing.expect(t, run_command(Markdown_Follow{tab_id = tab, url = "mailto:a@example.invalid"}, ui).ok)
	testing.expect_value(t, len(opened), 2)
	// Anchors open to every caller without confirmation
	testing.expect(t, run_command(Markdown_Follow{tab_id = tab, url = "#top"}, ctl).ok)

	// Redaction in confirm summary, Command_Event JSON, and state_json()
	cred_cmd := Markdown_Follow{tab_id = tab, url = "https://user:pass@host.example/p?q=1"}
	rc := run_command(cred_cmd, ctl)
	testing.expect_value(t, rc.error, "needs_confirmation")
	testing.expectf(t, strings.has_suffix(rc.confirm_summary, ": open https://host.example/p?q=1?"), "%q", rc.confirm_summary)
	testing.expect(t, !strings.contains(event_json(Command_Event{caller = ctl, command = cred_cmd, result = rc}), "user:pass"), "event redacts user:pass")
	testing.expect(t, !strings.contains(state_json(), "user:pass"), "snapshot redacts user:pass")
	rs := run_command(Markdown_Follow{tab_id = tab, url = "https://good.example@evil.example/x"}, ctl)
	testing.expectf(t, strings.has_suffix(rs.confirm_summary, ": open https://evil.example/x?"), "%q", rs.confirm_summary)
	testing.expect_value(t, len(opened), 2)

	// pi-bridge confirmation fixture parity (integrations/pi/test/fixtures/confirmations.json)
	URLS :: [?]string{"https://user:pass@host.example/p?code=abc123&state=xyz#frag", "https://docs.example/a?q=1#sec", "mailto:alice@example.com?subject=hi"}
	doc := strings.builder_make(context.temp_allocator)
	for u in URLS do fmt.sbprintf(&doc, "[x](%s)\n\n", u)
	_, ptab := md_setup(t, "a.md", strings.to_string(doc))
	events_reset()
	saved := window.test_event
	defer window.test_event = saved
	window.test_event = proc(ev: Event) {
		if e, ok := ev.(Command_Event); ok && e.caller.kind == .UI do append(&md_events, strings.clone(event_json(ev), runtime.heap_allocator()))
	}
	out := strings.builder_make(context.temp_allocator)
	strings.write_string(&out, "{\"cases\":[")
	for u, i in URLS {
		for e in md_events do delete(e, runtime.heap_allocator())
		clear(&md_events)
		cmd := Markdown_Follow{tab_id = ptab, url = u}
		rp := run_command(cmd, ctl)
		testing.expect_value(t, rp.error, "needs_confirmation")
		pend, reply := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
		write_pending_confirmations(&pend, state.pending_confirmations[:])
		write_result(&reply, rp)
		token := state.pending_confirmations[len(state.pending_confirmations) - 1].token
		ok := run_command(Markdown_Follow{tab_id = ptab, url = u, confirm = token}, ui)
		testing.expect(t, ok.ok && len(md_events) == 1, ok.error)
		id := fmt.tprintf("%d", rp.confirm_id)
		testing.expect(t, rp.confirm_id != 0, "reply has confirm_id")
		testing.expect(t, strings.contains(strings.to_string(reply), fmt.tprintf(`"id":%s`, id)), "reply id")
		testing.expect(t, strings.contains(strings.to_string(pend), fmt.tprintf(`"id":%s`, id)), "pending id")
		testing.expect(t, len(md_events) > 0 && strings.contains(md_events[0], fmt.tprintf(`"confirmation":%s`, id)), "event confirmation id")
		if i > 0 do strings.write_byte(&out, ',')
		fmt.sbprintf(&out, "\n{{\"sent\":%s,\n\"reply\":%s,\n\"state\":{{\"pending_confirmations\":%s}},\n\"event\":%s}}", command_json(cmd), strings.to_string(reply), strings.to_string(pend), len(md_events) > 0 ? md_events[0] : "null")
	}
	strings.write_string(&out, "]}\n")
	for e in md_events do delete(e, runtime.heap_allocator())
	clear(&md_events)
	got := strings.to_string(out)
	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core")
	_ = os.write_entire_file(fmt.tprintf("%s/build/pi-confirmations.json", root), transmute([]u8)got)
	want, err := os.read_entire_file(fmt.tprintf("%s/integrations/pi/test/fixtures/confirmations.json", root), context.temp_allocator)
	testing.expectf(t, err == nil && string(want) == got, "integrations/pi/test/fixtures/confirmations.json differs from build/pi-confirmations.json")

}
