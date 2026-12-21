package core

// Editor tabs and the file-system model through the command layer: open
// (dedupe, refusals), editing and undo, line endings, atomic saves, files
// changing on disk, find/replace, the git gutter, and the file commands
// (delete to the Trash confirms). No processes: the session is made by hand.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
trashed: [dynamic]string

// A clean State with one open session (its pi tab not running) in a fresh
// temp folder that is also a project. Returns that folder.
@(private = "file")
setup :: proc() -> string {
	context.allocator = runtime.heap_allocator()
	// a git read of the last test's still on a worker must not land on this test's editors: let
	// those finish, and keep the ids going (a fresh State would start them again, and a late
	// Git_Head_Done for the old tab would name a tab of this test)
	settle(proc() -> bool {return !any_git_loading()})
	next_id := state.next_id
	ids := make([dynamic]u64, context.temp_allocator)
	context.allocator = tk_reset()
	state.next_id = next_id
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-editor-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir := fs_real(made, context.allocator)
	// these tests write files and run git in dir: never anywhere else
	cwd, _ := os.get_working_directory(context.temp_allocator)
	ensure(strings.has_prefix(dir, "/") && strings.contains(dir, "/deckhand-editor-test-") && os.is_directory(dir) && dir != fs_real(cwd), "editor tests: no temp folder")
	append(&state.projects, Project{id = new_id(), cwd = dir, label = "proj"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("s-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	clear(&trashed)
	fs_trash_fn = proc(path: string) -> bool {
		append(&trashed, strings.clone(path, runtime.heap_allocator()))
		to := fmt.tprintf("%s.trashed", path)
		return os.rename(path, to) == nil
	}
	return dir
}

@(private = "file")
write :: proc(dir, name, text: string) -> string {
	p, _ := filepath.join({dir, name}, context.temp_allocator)
	os.make_directory_all(filepath.dir(p))
	_ = os.write_entire_file(p, transmute([]u8)text)
	return p
}

@(private = "file")
read :: proc(path: string) -> string {
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

@(private = "file")
open :: proc(t: ^testing.T, path: string, loc := #caller_location) -> u64 {
	r := run_command(Open_File{path = path}, {kind = .Script})
	testing.expectf(t, r.ok, "open %s: %s", path, r.error, loc = loc)
	return r.created_id
}

@(test)
editor_open_dedupe_and_refusals :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State outlives a test
	dir := setup()
	p := write(dir, "src/a.ts", "const a = 1;\n")
	r1 := run_command(Open_File{path = "src/a.ts", line = 1, col = 7}, {kind = .Script}) // relative to the session's folder
	testing.expect(t, r1.ok, r1.error)
	r2 := run_command(Open_File{path = p}, {kind = .Script})
	testing.expect_value(t, r2.created_id, r1.created_id) // the same tab, focused
	testing.expect_value(t, len(cur().tabs), 2)
	testing.expect_value(t, cur().active_tab, r1.created_id)
	_, tab, _ := find_tab(r1.created_id)
	testing.expect_value(t, tab.title, "a.ts")
	testing.expect_value(t, tk_win.views[r1.created_id].line, 1) // the window is asked to show the line
	// state JSON shows the tab as an editor with its path and dirty flag
	testing.expect_value(t, json_path(state_json(), "open_sessions.0.tabs.1.kind"), "editor")
	testing.expect_value(t, json_path(state_json(), "open_sessions.0.tabs.1.dirty"), "false")
	// refusals: missing, folder; a binary file opens (its editor says why it is not shown)
	testing.expect_value(t, run_command(Open_File{path = "nope.txt"}, {kind = .Script}).error, "no such file")
	testing.expect_value(t, run_command(Open_File{path = "src"}, {kind = .Script}).error, "that is a folder")
	bin := write(dir, "b.bin", "\x7fELF\x00\x01\x02")
	rb := run_command(Open_File{path = bin}, {kind = .Script})
	testing.expect(t, rb.ok)
}

@(test)
editor_close_dirty_asks :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State outlives a test
	dir := setup()
	e := open(t, write(dir, "c.txt", "x"))
	clean := run_command(Close_Tab{tab_id = e}, {kind = .Script})
	testing.expect(t, clean.ok) // nothing unsaved: closes at once
	testing.expect(t, e not_in tk_win.views)
	e = open(t, write(dir, "c.txt", "x"))
	id := e
	tk_window_dirty(id, fmt.tprintf("%s/c.txt", dir))
	r := run_command(Close_Tab{tab_id = id}, {kind = .UI})
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expect(t, strings.contains(r.confirm_summary, "unsaved changes"), r.confirm_summary)
	testing.expect(t, run_command(Close_Tab{tab_id = id, confirm = r.confirm_token}, {kind = .UI}).ok)
	testing.expect(t, id not_in tk_win.views)
	testing.expect_value(t, read(fmt.tprintf("%s/c.txt", dir)), "x")
}

@(test)
fs_commands_inside_projects :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator() // State outlives a test
	dir := setup()
	r := run_command(Create_File{path = "sub/new.txt"}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, os.exists(fmt.tprintf("%s/sub/new.txt", dir)))
	testing.expect_value(t, run_command(Create_File{path = "sub/new.txt"}, {kind = .Script}).error, "already exists")
	testing.expect(t, run_command(Create_Dir{path = "d1/d2"}, {kind = .Script}).ok)
	// outside every project, the project root itself, .git: refused
	testing.expect_value(t, run_command(Create_File{path = "/tmp/deckhand-outside.txt"}, {kind = .Script}).error, "only inside a project folder")
	testing.expect_value(t, run_command(Delete_Path{path = dir}, {kind = .UI}).error, "not on a project folder itself")
	testing.expect_value(t, run_command(Create_File{path = ".git/x"}, {kind = .Script}).error, "not inside .git")
	testing.expect_value(t, run_command(Create_File{path = "../escape.txt"}, {kind = .Script}).error, "only inside a project folder")
	// rename: open tabs follow
	e := open(t, fmt.tprintf("%s/sub/new.txt", dir))
	testing.expect(t, run_command(Rename_Path{from = "sub", to = "moved"}, {kind = .Script}).ok)
	_, tab, _ := find_tab(e)
	testing.expect_value(t, tab.kind.(Editor_Tab).path, fmt.tprintf("%s/moved/new.txt", dir))
	// delete: always confirmed (class delete); a script cannot confirm it itself
	rs := run_command(Delete_Path{path = "moved/new.txt"}, {kind = .Script})
	testing.expect_value(t, rs.error, "needs_confirmation")
	testing.expect(t, rs.confirm_by_user)
	testing.expect(t, os.exists(fmt.tprintf("%s/moved/new.txt", dir)))
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, state.pending_confirmations[0].class, Command_Class.Delete)
	// the user confirms in the UI -> moved to the Trash
	tok := state.pending_confirmations[0].token
	testing.expect(t, run_command(Delete_Path{path = "moved/new.txt", confirm = tok}, {kind = .UI}).ok)
	testing.expect_value(t, len(trashed), 1)
	testing.expect(t, !os.exists(fmt.tprintf("%s/moved/new.txt", dir)))
	// reveal in Finder: remembered, never opened from tests
	testing.expect(t, run_command(Reveal_In_Finder{path = "d1"}, {kind = .Script}).ok)
	testing.expect_value(t, fs_model.revealed, fmt.tprintf("%s/d1", dir))
}

// Drains the inbox until done() (workers report through it), at most 5 s.
@(private = "file")
settle :: proc(done: proc() -> bool) {
	for _ in 0 ..< 500 {
		inbox_drain()
		if done() do return
		time.sleep(10 * time.Millisecond)
	}
}

@(private = "file")
any_git_loading :: proc() -> bool {
	for s in fs_model.status do if s.loading do return true
	return false
}

// A second project with an open session (not current); returns its folder and session.
@(private = "file")
second_session :: proc() -> (dir: string, s: ^Open_Session) {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-editor-test-b-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir = fs_real(made, context.allocator)
	append(&state.projects, Project{id = new_id(), cwd = dir, label = "projb"})
	ns := Open_Session{id = new_id(), pi_session_id = strings.clone("s-2"), project_id = state.projects[len(state.projects) - 1].id, cwd = dir}
	append(&ns.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	ns.active_tab = ns.tabs[0].id
	append(&state.open_sessions, ns)
	return dir, &state.open_sessions[len(state.open_sessions) - 1]
}

@(test)
review_delete_parks_the_resolved_path :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	a := setup()
	b, sb := second_session()
	write(a, "x.txt", "a")
	write(b, "x.txt", "b")
	r := run_command(Delete_Path{path = "x.txt"}, {kind = .Script}) // relative to session A (current)
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expect(t, strings.contains(r.confirm_summary, fmt.tprintf("%s/x.txt", a)), r.confirm_summary)
	// the user switches to session B, then confirms the bar
	state.current_session = sb.id
	p := state.pending_confirmations[0]
	parked := p.command.(Delete_Path)
	testing.expect_value(t, parked.path, fmt.tprintf("%s/x.txt", a))
	testing.expect(t, run_command(Delete_Path{path = parked.path, confirm = p.token}, {kind = .UI}).ok)
	testing.expect(t, !os.exists(fmt.tprintf("%s/x.txt", a)), "A's file trashed")
	testing.expect(t, os.exists(fmt.tprintf("%s/x.txt", b)), "B's file kept")
}

@(test)
review_paths_resolve_against_the_callers_session :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	a := setup()
	sa := cur()
	atab := sa.tabs[0].id
	b, sb := second_session()
	write(a, "f.txt", "in a")
	write(b, "f.txt", "in b")
	state.current_session = sb.id // the user looks at B
	ctl := Caller{kind = .Control, tab_id = atab} // bound to session A's pi tab
	r := run_command(Open_File{path = "f.txt"}, ctl)
	testing.expect(t, r.ok, r.error)
	s, etab, _ := find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == sa.id, "opened in the caller's own session")
	if etab != nil do testing.expect_value(t, etab.kind.(Editor_Tab).path, fmt.tprintf("%s/f.txt", a))
	// inside its own project: no confirmation
	testing.expect(t, run_command(Create_File{path = "new.txt"}, ctl).ok)
	testing.expect(t, os.exists(fmt.tprintf("%s/new.txt", a)))
	// another known project: confirmation (class fs_write), the absolute path parked
	rc := run_command(Create_File{path = fmt.tprintf("%s/other.txt", b)}, ctl)
	testing.expect_value(t, rc.error, "needs_confirmation")
	testing.expect(t, !os.exists(fmt.tprintf("%s/other.txt", b)))
	testing.expect_value(t, state.pending_confirmations[len(state.pending_confirmations) - 1].class, Command_Class.Fs_Write)
	rr := run_command(Rename_Path{from = fmt.tprintf("%s/f.txt", b), to = fmt.tprintf("%s/g.txt", b)}, ctl)
	testing.expect_value(t, rr.error, "needs_confirmation")
	// a pi tab's bridge (panel caller) stays inside its own session's project
	pan := Caller{kind = .Panel, tab_id = atab}
	pr := run_command(Create_File{path = fmt.tprintf("%s/p.txt", b)}, pan)
	testing.expect(t, !pr.ok && !os.exists(fmt.tprintf("%s/p.txt", b)), pr.error)
	// the user and scripts: the session on screen (opening the file showed A; back to B)
	state.current_session = sb.id
	testing.expect(t, run_command(Create_File{path = "user.txt"}, {kind = .Script}).ok)
	testing.expect(t, os.exists(fmt.tprintf("%s/user.txt", b)))
}

@(test)
review2_own_root_includes_the_session_folder :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := setup()
	s := cur()
	// the session runs in a worktree outside the project folder
	wt := fmt.tprintf("%s-wt", dir)
	os.make_directory_all(wt)
	defer os.remove_all(wt)
	s.cwd = fs_real(wt, context.allocator)
	ctl := Caller{kind = .Control, tab_id = s.tabs[0].id}
	testing.expect(t, run_command(Create_File{path = "in-wt.txt"}, ctl).ok, "inside its own session folder: no confirmation")
	testing.expect(t, os.exists(fmt.tprintf("%s/in-wt.txt", s.cwd)))
	pr, _ := files_cmd_apply(Create_File{path = "p.txt"}, Caller{kind = .Panel, tab_id = s.tabs[0].id})
	testing.expect(t, pr.ok, pr.error)
	testing.expect(t, run_command(Create_File{path = fmt.tprintf("%s/in-proj.txt", dir)}, ctl).ok, "the project folder too")
}

// The copy's receipt must identify the document in the background editor,
// not the matching basename in the integration, with no open on refusal.
@(test)
editor_prompt_copy :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := setup()
	data := fmt.tprintf("%s/data", dir)
	notes := fmt.tprintf("%s/notes", dir)
	os.make_directory_all(data)
	os.make_directory_all(notes)
	state.settings.home_dir = strings.clone(notes)
	tk_env(t, "DECKHAND_DATA_DIR", data)
	tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/agent", dir))
	tk_env(t, "DECKHAND_CMD", "true")
	ledger_reset(data)
	defer ledger_reset()
	pi := pi_integration_for_test(t)
	defer pi_integration_test_done(pi)
	body :: "---\ndescription: Review\n---\nReview ${1:-my work}.\n"
	source := write(pi, "prompts/review.md", body)
	bundled := open(t, source)
	s := cur()
	s.home, state.home, s.tabs[0].status = true, s.id, .Running
	// Atlas has no IDE (panes.odin session_has_ide): its tabs as Atlas's own session lays them out
	session_panes_free(s)
	session_panes_init(s)
	cmd, err := parse_command(`{"type":"prompt_create","harness":"pi","scope":"global","name":"review","from":"prompt:pi:review"}`, context.temp_allocator)
	if !testing.expect_value(t, err, "") do return
	ui := Caller{kind = .UI}
	r := run_command(cmd, ui)
	if !testing.expect(t, r.ok, r.error) do return
	path := fmt.tprintf("%s/instructions/prompts/review.md", notes)
	testing.expect_value(t, read(path), body)
	testing.expect(t, !os.exists(fmt.tprintf("%s/agent/prompts/review.md", dir)))
	testing.expect_value(t, json_path(r.data, "path"), path)
	copied := session_focused_id(s)
	_, ct, _ := find_tab(copied)
	if !testing.expect(t, ct != nil && copied != bundled) do return
	testing.expect_value(t, ct.kind.(Editor_Tab).path, path)
	tabs := len(s.tabs)
	session_show_tab(s, bundled)
	before := session_focused_id(s)
	testing.expect_value(t, before, bundled)
	r = run_command(cmd, ui)
	testing.expect(t, !r.ok && r.error == "You already have a copy")
	testing.expect_value(t, json_path(r.data, "path"), path)
	testing.expect_value(t, len(s.tabs), tabs)
	testing.expect_value(t, session_focused_id(s), before)
	testing.expect_value(t, read(source), body)
}
