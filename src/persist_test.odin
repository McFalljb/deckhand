package main

// Saved workspace tests (persist.odin). Same rules as core_test.odin: shared
// global State, one thread, harmless processes (/bin/sh, `sleep`).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core"

@(private = "file")
ws_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

// A temp dir (resolved: macOS TMPDIR is behind a symlink, and a shell's cwd
// is reported resolved).
@(private = "file")
tmp_dir :: proc(tag: string) -> string {return core.tk_temp("deckhand-ws", tag)}

// Fake pi store under a temp HOME: project i at cwds[i] with session ids[i].
@(private = "file")
ws_home :: proc(cwds: []string, ids: []string) -> string {
	home := tmp_dir("home")
	for cwd, i in cwds {
		dir := pi_store_dir_in(home, cwd)
		os.make_directory_all(dir)
		path := fmt.tprintf("%s/2026-10-30T10-00-0%d-000Z_%s.jsonl", dir, i, ids[i])
		header := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n", ids[i], cwd)
		_ = os.write_entire_file(path, transmute([]u8)header)
	}
	os.set_env("HOME", home)
	return home
}

@(private = "file")
pi_store_dir_in :: proc(home, cwd: string) -> string {
	name, _ := strings.replace_all(strings.trim_prefix(cwd, "/"), "/", "-", context.temp_allocator)
	return fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
}

@(private = "file")
project_by :: proc(cwd: string) -> ^core.Project {
	for &p in state.projects do if p.cwd == cwd do return &p
	return nil
}

// After a restart: empty State, rescanned store, the file restored and the
// first frame's focus done.
@(private = "file")
relaunch :: proc(t: ^testing.T, text: string) {
	ws_reset()
	core.rescan_now()
	err := core.workspace_restore(text)
	testing.expect_value(t, err, "")
	core.persist_after_layout(skip = false)
}

@(test)
workspace_missing_dirs :: proc(t: ^testing.T) {
	context.allocator = ws_reset()
	a, gone_proj := tmp_dir("a"), tmp_dir("gone")
	ws_home({a, gone_proj}, {"aaaa-1", "gggg-2"})
	os.remove(gone_proj) // project folder deleted; its session file is still in pi's store
	text := fmt.tprintf(`{{"v":1,
"projects":[{{"cwd":"/nowhere/at/all","name":"Gone"}}],
"open_sessions":[
 {{"pi_session_id":"dead-0","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"shell 1","cwd":"/nowhere/x"}}],"active_tab":1}},
 {{"pi_session_id":"gggg-2","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}}],"active_tab":0}},
 {{"pi_session_id":"nope-3","cwd":"/nowhere/at/all","session_dir":"","project":"/nowhere/at/all","tabs":[{{"kind":"pi"}},{{"kind":"browser"}}],"active_tab":0}}
],
"current_session":0}}`, a, a, gone_proj, gone_proj)
	relaunch(t, text)
	testing.expect_value(t, len(state.open_sessions), 3)
	if len(state.open_sessions) != 3 do return
	dead, gp, nowhere := &state.open_sessions[0], &state.open_sessions[1], &state.open_sessions[2]
	testing.expect(t, dead.missing, "session file never existed")
	testing.expect(t, gp.missing, "project folder deleted")
	testing.expect(t, nowhere.missing)
	testing.expect_value(t, len(nowhere.tabs), 1) // the unknown tab kind is dropped
	p := project_by("/nowhere/at/all")
	testing.expect(t, p != nil && p.missing && p.name == "Gone")
	pg := project_by(gone_proj)
	testing.expect(t, pg != nil && pg.missing)
	// the current session is gone: focusing it starts nothing
	testing.expect_value(t, state.current_session, dead.id)
	for tab in dead.tabs {
		testing.expect_value(t, tab.status, core.Tab_Status.Not_Started)
		testing.expect(t, core.term_of(tab.id) == nil)
	}
	// closing a gone session's shell tab works (no process to ask about)
	if !testing.expect(t, len(dead.tabs) == 2) do return
	closed_tabs_clear()
	defer closed_tabs_clear()
	closed_tab_record(dead.tabs[1].id)
	r := core.run_command(core.Close_Tab{tab_id = dead.tabs[1].id}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	closed_tabs_settle()
	// Reopen Closed Tab is window-only. Prove the stack really held this tab.
	testing.expect(t, len(closed_tabs) == 1 && !closed_tabs[0].pending && closed_tabs[0].what == "/nowhere/x")
	// state JSON shows them
	sj := core.state_json()
	testing.expect(t, strings.contains(sj, `"missing":true`) && strings.contains(sj, `"status":"not_started"`), sj)
	// restored sessions stay in the file even while gone (a volume may come
	// back): the save right after launch must not drop them
	saved := core.workspace_json()
	for id in ([]string{"dead-0", "nope-3", "gggg-2"}) do testing.expectf(t, strings.contains(saved, id), "%s dropped:\n%s", id, saved)
	// A second restore brings back the same sessions but not the closed tab.
	dir := tmp_dir("closed")
	core.persist_init(dir)
	core.persist_save()
	data, err := os.read_entire_file(core.persist.path, context.temp_allocator)
	testing.expect(t, err == nil && string(data) == saved && !strings.contains(string(data), "/nowhere/x"))
	closed_tabs_clear()
	ws_reset()
	core.rescan_now()
	core.persist_init(dir)
	core.persist_load()
	core.persist_after_layout(skip = false)
	if !testing.expect(t, core.persist.restored_clean && len(state.open_sessions) == 3) do return
	testing.expect(t, len(state.open_sessions[0].tabs) == 1 && len(closed_tabs) == 0)
}

// Browser tabs are saved per session (their URL and title) and come back in their own session's
// list; a restored session's pages load once it is first focused (browser_nav.odin).
@(test)
workspace_browser_tabs :: proc(t: ^testing.T) {
	context.allocator = ws_reset()
	a, b := tmp_dir("a"), tmp_dir("b")
	ws_home({a, b}, {"aaaa-1", "bbbb-2"})
	core.rescan_now()
	r := core.run_command(core.Open_Session_Cmd{project_id = project_by(a).id, pi_session_id = "aaaa-1"})
	sa := r.created_id
	r = core.run_command(core.Open_Session_Cmd{project_id = project_by(b).id, pi_session_id = "bbbb-2"})
	sb := r.created_id
	r = core.run_command(core.Browser_Open{session = sa, url = "https://a.example/one"}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Browser_Update{tab_id = r.created_id, what = {.Url}, url = "https://a.example/two"})
	r = core.run_command(core.Browser_Open{session = sb, url = "b.example"}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	r = core.run_command(core.Browser_Open{session = sa, url = "localhost:3000"}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	core.run_command(core.Focus_Session{session = sb}) // b current at quit
	saved := strings.clone(core.workspace_json())
	defer delete(saved)
	testing.expect(t, strings.contains(saved, `"kind":"browser","url":"https://a.example/two"`), saved)
	for id, _ in browsers do browser_drop(id)
	relaunch(t, saved)
	testing.expect_value(t, len(state.open_sessions), 2)
	if len(state.open_sessions) != 2 do return
	ra, rb := &state.open_sessions[0], &state.open_sessions[1]
	testing.expect_value(t, len(ra.tabs), 3)
	testing.expect_value(t, len(rb.tabs), 2)
	if len(ra.tabs) != 3 || len(rb.tabs) != 2 do return
	testing.expect_value(t, ra.tabs[1].kind.(core.Browser_Tab).url, "https://a.example/two")
	testing.expect_value(t, ra.tabs[2].kind.(core.Browser_Tab).url, "http://localhost:3000")
	testing.expect_value(t, rb.tabs[1].kind.(core.Browser_Tab).url, "https://b.example")
	// b is on screen: its page has its runtime; a's wait for a to be focused
	testing.expect_value(t, state.current_session, rb.id)
	testing.expect_value(t, rb.tabs[1].status, core.Tab_Status.Running)
	testing.expect(t, browser_of(rb.tabs[1].id) != nil)
	testing.expect_value(t, ra.tabs[1].status, core.Tab_Status.Not_Started)
	testing.expect(t, browser_of(ra.tabs[1].id) == nil)
	core.run_command(core.Focus_Session{session = ra.id}, {kind = .UI})
	testing.expect_value(t, ra.tabs[1].status, core.Tab_Status.Running)
	testing.expect_value(t, ra.tabs[2].status, core.Tab_Status.Running)
	testing.expect(t, browser_of(ra.tabs[2].id) != nil && browser_of(ra.tabs[2].id).url == "http://localhost:3000")
	for id, _ in browsers do browser_drop(id)
	for &s in state.open_sessions do for tab in s.tabs do core.drop_term(tab.id)
}
