package core

// deck.view projections (ui_view.odin) and the UI host supervisor's pure parts
// (ui_supervisor.odin). Requirements (W01 DR-09, §3.2): every selector is a JSON object; an
// unknown one is "" and 0; no projection carries a confirmation's token, command or key, a
// harness's default flags, or (for a browser or a hub) a path; what a terminal printing changes
// re-renders nothing (no selector's hash moves); a change a selector names moves its hash and
// only the selectors that name it. Pure: a local State, never the global one; files: a temp folder.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
uvt_state :: proc() -> State {
	s: State
	s.projects = make([dynamic]Project, context.temp_allocator)
	append(&s.projects, Project{id = 1, label = "repo", name = "repo", cwd = "/Users/someone/secret-path/repo"})
	s.open_sessions = make([dynamic]Open_Session, context.temp_allocator)
	os_ := Open_Session{id = 10, project_id = 1, title = "work", cwd = "/Users/someone/secret-path/repo"}
	os_.tabs = make([dynamic]Tab, context.temp_allocator)
	append(&os_.tabs, Tab{id = 100, kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
	append(&os_.tabs, Tab{id = 101, kind = Shell_Tab{}, title = "zsh", status = .Running})
	append(&os_.tabs, Tab{id = 102, kind = Editor_Tab{}, title = "main.odin", status = .Running})
	append(&s.open_sessions, os_)
	s.current_session = 10
	s.pending_confirmations = make([dynamic]Pending_Confirmation, context.temp_allocator)
	append(&s.pending_confirmations, Pending_Confirmation{token = "TOKEN-sekrit-1234", summary = "Close tab", key = "KEY-sekrit", command = Close_Tab{tab_id = 101, confirm = "TOKEN-sekrit-1234"}, class = .Tab_Close, id = 7})
	s.settings.harness_flags[.Claude] = "--api-key FLAG-sekrit"
	s.settings.harness_flags[.Pi] = "--token FLAG-sekrit-pi"
	return s
}

@(private = "file")
uvt_all :: proc(s: ^State, scope: Ui_View_Scope) -> (texts: map[string]string, hashes: map[string]u64) {
	texts = make(map[string]string, context.temp_allocator)
	hashes = make(map[string]u64, context.temp_allocator)
	for sel in UI_VIEW_SELECTORS {
		t, h := ui_view_json(s, sel, scope)
		texts[sel], hashes[sel] = t, h
	}
	return
}

@(test)
ui_view_selectors_are_objects :: proc(t: ^testing.T) {
	s := uvt_state()
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}, {profile = "compact", platform = "web"}}) {
		for sel in UI_VIEW_SELECTORS {
			text, hash := ui_view_json(&s, sel, scope)
			v, err := json.parse_string(text, allocator = context.temp_allocator)
			_, isobj := v.(json.Object)
			testing.expectf(t, err == nil && isobj, "%s: a JSON object (%v): %s", sel, err, text)
			testing.expect(t, hash != 0 && hash == ui_view_hash(text), "its hash")
			again, h2 := ui_view_json(&s, sel, scope)
			testing.expect(t, again == text && h2 == hash, "deterministic")
		}
	}
	text, hash := ui_view_json(&s, "no_such_selector", {})
	testing.expect(t, text == "" && hash == 0, "an unknown selector")
	// the empty State too
	empty: State
	for sel in UI_VIEW_SELECTORS {
		text, _ := ui_view_json(&empty, sel, {})
		_, err := json.parse_string(text, allocator = context.temp_allocator)
		testing.expectf(t, err == nil, "%s of an empty State", sel)
	}
}

@(test)
ui_view_redacts :: proc(t: ^testing.T) {
	s := uvt_state()
	hits := 0
	for scope in ([]Ui_View_Scope{{}, {web = true}, {hub = true}}) {
		texts, _ := uvt_all(&s, scope)
		for sel, text in texts {
			for secret in ([]string{"TOKEN-sekrit", "KEY-sekrit", "FLAG-sekrit", "harness_flags", "token", "confirm\""}) {
				testing.expectf(t, !strings.contains(text, secret), "%s (%v) leaks %q: %s", sel, scope, secret, text)
			}
			if (scope.web || scope.hub) do testing.expectf(t, !strings.contains(text, "secret-path"), "%s: no path for a browser or a hub", sel)
			if strings.contains(text, "secret-path") do hits += 1
		}
	}
	// sometimes: the window's own scope does carry the paths, and attention the confirmation
	testing.expect(t, hits > 0, "the window's scope carries paths")
	att, _ := ui_view_json(&s, "attention", {web = true})
	testing.expect(t, strings.contains(att, `"summary":"Close tab"`) && strings.contains(att, `"id":7`), "the confirmation's summary and id are there")
}

@(test)
ui_view_invalidation :: proc(t: ^testing.T) {
	s := uvt_state()
	_, before := uvt_all(&s, {web = true})
	// a terminal printing: no selector moves (terminal output re-renders nothing)
	s.open_sessions[0].tabs[1].output_recent = true
	s.open_sessions[0].tabs[1].has_term = true
	_, after := uvt_all(&s, {web = true})
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, before[sel] == after[sel], "%s moved on terminal output", sel)
	// a tab renamed: tabs moves, settings and jobs do not
	s.open_sessions[0].tabs[1].title = "renamed"
	_, renamed := uvt_all(&s, {web = true})
	testing.expect(t, renamed["tabs"] != after["tabs"], "tabs moves on a rename")
	for sel in ([]string{"settings", "jobs", "usage", "workspaces", "client"}) do testing.expectf(t, renamed[sel] == after[sel], "%s did not move", sel)
	// a harness flag changed: nothing moves (it is never projected)
	s.settings.harness_flags[.Codex] = "--other"
	_, flags := uvt_all(&s, {web = true})
	for sel in UI_VIEW_SELECTORS do testing.expectf(t, flags[sel] == renamed[sel], "%s moved on a harness flag", sel)
	// the theme: settings moves
	s.settings.reduce_motion = true
	_, motion := uvt_all(&s, {web = true})
	testing.expect(t, motion["settings"] != flags["settings"], "settings moves")
	// toggle-off identity: back to the start, the hashes are the start's
	s.settings.reduce_motion = false
	_, back := uvt_all(&s, {web = true})
	testing.expect(t, back["settings"] == flags["settings"], "back to the same hash")
}

@(test)
ui_supervisor_lines :: proc(t: ^testing.T) {
	c, m, ok := ui_supervisor_split("w3\t{\"type\":\"ui.full\"}")
	testing.expect(t, ok && c == "w3" && m == `{"type":"ui.full"}`, "a client's line")
	for bad in ([]string{"", "w3", "\t{}", "w3\t", "w3\tnot json", "w3 {}"}) {
		_, _, ok2 := ui_supervisor_split(bad)
		testing.expectf(t, !ok2, "%q refused", bad)
	}
	found := false
	for f in CORE_FEATURES do if f == FEATURE_UI_TREE do found = true
	testing.expect(t, found, "ui_tree_v1 in the hello's features")
}

@(test)
ui_supervisor_package_reads :: proc(t: ^testing.T) {
	root := fmt.tprintf("%s/deckhand-uiview-%d", "/tmp", posix.getpid())
	defer os.remove_all(root)
	os.make_directory(root)
	os.make_directory(fmt.tprintf("%s/deckhand", root))
	_ = os.write_entire_file(fmt.tprintf("%s/api.lua", root), transmute([]u8)string("return {API_REVISION = 1}\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/root.lua", root), transmute([]u8)string("return \"x\\n\"\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/notes.txt", root), transmute([]u8)string("skipped"))
	text, err := ui_host_package_json(root)
	testing.expectf(t, err == "", "reads: %s", err)
	v, perr := json.parse_string(text, allocator = context.temp_allocator)
	testing.expect(t, perr == nil, "JSON")
	files := v.(json.Object)["files"].(json.Array)
	testing.expect_value(t, len(files), 2)
	testing.expect(t, files[0].(json.Object)["path"].(json.String) == "api.lua", "sorted")
	testing.expect(t, files[1].(json.Object)["provider"].(json.String) == "deckhand", "the first folder is the provider")
	testing.expect(t, files[1].(json.Object)["source"].(json.String) == "return \"x\\n\"\n", "the bytes, escaped and back")
	// a link is refused, not followed
	posix.symlink("/etc/hosts", strings.clone_to_cstring(fmt.tprintf("%s/deckhand/link.lua", root), context.temp_allocator))
	_, lerr := ui_host_package_json(root)
	testing.expect(t, strings.contains(lerr, "link"), "a link refused")
	os.remove(fmt.tprintf("%s/deckhand/link.lua", root))
	// a file over the limit
	big := make([]u8, UI_HOST_FILE_MAX + 1, context.temp_allocator)
	for &c in big do c = '-'
	_ = os.write_entire_file(fmt.tprintf("%s/deckhand/big.lua", root), big)
	_, berr := ui_host_package_json(root)
	testing.expect(t, strings.contains(berr, "size"), "a file over the limit refused")
}

// The real deckhand-ui-host, started as the supervisor starts it (the package over the config
// fd, the keepalive pipe): a subscriber gets a ui.full under its client id, and a stop reaps it.
@(test)
ui_supervisor_runs_the_host :: proc(t: ^testing.T) {
	bin := #directory + "/../../build/deckhand-ui-host"
	if !os.exists(bin) {
		testing.expectf(t, false, "%s is not built: odin build tools/deckhand-ui-host -out:build/deckhand-ui-host", bin)
		return
	}
	saved := ui_sup
	defer ui_sup = saved
	ui_sup = Ui_Supervisor{stdin_fd = -1, stdout_fd = -1, keepalive_fd = -1, bin_override = bin, dir_override = #directory + "/../../ui"}
	err := ui_supervisor_start()
	testing.expectf(t, err == "", "starts: %s", err)
	if err != "" do return
	defer ui_supervisor_stop()
	pid := ui_sup.pid
	in_ := "{\"type\":\"view.full\",\"rev\":1,\"views\":{}}\n{\"type\":\"ui.subscribe\",\"client\":\"w9\",\"profile\":\"desktop\",\"have\":0,\"api\":1}\n"
	testing.expect(t, posix.write(ui_sup.stdin_fd, raw_data(in_), uint(len(in_))) == len(in_), "written")
	got := make([dynamic]u8, context.temp_allocator)
	for i := 0; i < 500 && strings.index_byte(string(got[:]), '\n') < 0; i += 1 {
		pfd := [1]posix.pollfd{{fd = ui_sup.stdout_fd, events = {.IN}}}
		if posix.poll(&pfd[0], 1, 20) <= 0 do continue
		chunk: [65536]u8
		n := posix.read(ui_sup.stdout_fd, raw_data(chunk[:]), len(chunk))
		if n > 0 do append(&got, ..chunk[:n])
		else if n == 0 do break
	}
	line := string(got[:])
	if nl := strings.index_byte(line, '\n'); nl >= 0 do line = line[:nl]
	client, msg, ok := ui_supervisor_split(line)
	testing.expectf(t, ok && client == "w9" && strings.has_prefix(msg, `{"v":1,"type":"ui.full"`), "a ui.full for w9: %.200s", line)
	ui_supervisor_stop()
	testing.expect(t, ui_sup.pid == 0 && ui_sup.stdin_fd < 0 && ui_sup.stops == 1, "stopped")
	for i := 0; i < 300 && len(ui_sup.stopping) > 0; i += 1 {
		ui_supervisor_reap() // never a wait in stop: the tick reaps it
		time.sleep(10 * time.Millisecond)
	}
	st: i32
	testing.expect(t, posix.waitpid(posix.pid_t(pid), &st, {.NOHANG}) < 0, "reaped")
	delete(ui_sup.stopping)
	delete(ui_sup.sent_look)
}
