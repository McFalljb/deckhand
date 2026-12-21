package main

// show_file: a session's own agent (a pi tab's bridge, a Claude tab's CLI: caller panel) shows the
// user a file: a Markdown file in a Markdown tab (rendered, following the disk, an anchor), any
// other text file in an editor tab (a line). The tab opens in the agent's own session, right after
// the agent's tab, behind the user's view; never in another session. Display only: any file the
// user could open (outside the project too), never a credentials file; binary, huge, missing
// files and folders are refused with a hint. Agents still cannot edit editor tabs. The live side
// is tests/scripts/agent-show.sh.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core"

// Two sessions in real folders (a: a pi tab, a Claude tab and a shell tab; b on screen), Home,
// and a folder outside every project.
@(private = "file")
sf_reset :: proc(t: ^testing.T) -> (a, b, home: u64, dir, outside: string) {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	state^ = core.State{}
	core.platform, win_os = {}, {}
	dir = fmt.aprintf("build/test-data/show-file-%d", os.get_pid())
	os.remove_all(dir)
	for name in ([]string{"alpha", "beta"}) {
		cwd, _ := filepath.join({dir, name}, context.allocator)
		os.make_directory_all(strings.concatenate({cwd, "/docs"}, context.temp_allocator))
		_ = os.write_entire_file(strings.concatenate({cwd, "/README.md"}, context.temp_allocator), transmute([]u8)string("# Title\n\n## Setup\n\ntext\n"))
		_ = os.write_entire_file(strings.concatenate({cwd, "/notes.txt"}, context.temp_allocator), transmute([]u8)string("one\ntwo\nthree\nfour\n"))
		_ = os.write_entire_file(strings.concatenate({cwd, "/docs/guide.md"}, context.temp_allocator), transmute([]u8)string("# Guide\n"))
		append(&state.projects, core.Project{id = core.new_id(), cwd = core.fs_real(cwd)})
		s := core.Open_Session{id = core.new_id(), pi_session_id = fmt.aprintf("pi-%s", name), cwd = core.fs_real(cwd), project_id = state.projects[len(state.projects) - 1].id}
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Agent_Tab{harness = .Claude}, title = "claude", status = .Running})
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "zsh", status = .Running})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
	}
	h := core.Open_Session{id = core.new_id(), home = true}
	append(&h.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "Home", status = .Running})
	h.active_tab = h.tabs[0].id
	append(&state.open_sessions, h)
	state.home = h.id
	state.current_session = state.open_sessions[1].id // the user looks at b
	outside = fmt.aprintf("%s/outside", dir)
	os.make_directory_all(outside)
	_ = os.write_entire_file(strings.concatenate({outside, "/sre-questions.md"}, context.temp_allocator), transmute([]u8)string("# Questions\n"))
	_ = os.write_entire_file(strings.concatenate({outside, "/log.txt"}, context.temp_allocator), transmute([]u8)string("a\nb\n"))
	return state.open_sessions[0].id, state.open_sessions[1].id, h.id, dir, outside
}

@(private = "file")
sf_done :: proc(dir: string) {
	for &s in state.open_sessions {
		#reverse for tab in s.tabs {
			#partial switch _ in tab.kind {
			case core.Editor_Tab, core.Markdown_Tab: core.run_command(core.Close_Tab{tab_id = tab.id}, {kind = .Internal})
			}
		}
	}
	os.remove_all(dir)
}

@(private = "file")
sf_tab :: proc(session: u64, i: int) -> u64 {return core.find_session(session).tabs[i].id}

@(private = "file")
sf_count :: proc(session: u64) -> int {return len(core.find_session(session).tabs)}

@(private = "file")
sf_index :: proc(session: u64, tab_id: u64) -> int {
	for tab, i in core.find_session(session).tabs do if tab.id == tab_id do return i
	return -1
}

// A pi tab and a Claude tab show a Markdown file and a text file: the right tab kind, in their own
// session, right after their own tab, behind the user's view.
@(test)
show_file_own_session_next_to_the_agent :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, b, _, dir, _ := sf_reset(t)
	defer sf_done(dir)
	pi := core.Caller{kind = .Panel, tab_id = sf_tab(a, 0)}
	claude := core.Caller{kind = .Panel, tab_id = sf_tab(a, 1), claude = true}
	for caller in ([]core.Caller{pi, claude}) {
		active := core.find_session(a).active_tab
		mode := state.layout.left_tab
		nb := sf_count(b)
		// a Markdown file, relative to the session's folder, with an anchor
		r := core.run_command(core.Show_File{path = "README.md", anchor = "#setup"}, caller)
		testing.expectf(t, r.ok && r.created_id != 0, "shows README.md: %s", r.error)
		testing.expect_value(t, state.layout.left_tab, mode)
		s, tab, _ := core.find_tab(r.created_id)
		testing.expect(t, s != nil && s.id == a, "in its own session")
		if tab != nil {
			mt, is := tab.kind.(core.Markdown_Tab)
			testing.expect(t, is, "a Markdown tab")
			testing.expect_value(t, mt.path, fmt.tprintf("%s/README.md", core.find_session(a).cwd))
			testing.expect(t, !mt.source, "rendered (the preview)")
			v := md_view_of(tab.id)
			testing.expect(t, v != nil && v.want == "setup", "scrolls to the anchor (# dropped)")
		}
		testing.expect_value(t, sf_index(a, r.created_id), sf_index(a, caller.tab_id) + 1)
		testing.expect_value(t, core.json_path(r.data, "kind"), "markdown")
		// a text file in an editor tab, at a line
		r2 := core.run_command(core.Show_File{path = "notes.txt", line = 3}, caller)
		testing.expectf(t, r2.ok, "shows notes.txt: %s", r2.error)
		s2, tab2, _ := core.find_tab(r2.created_id)
		testing.expect(t, s2 != nil && s2.id == a, "in its own session")
		if tab2 != nil {
			et, is := tab2.kind.(core.Editor_Tab)
			testing.expect(t, is && !et.preview, "an ordinary editor tab")
			e := editor_of(tab2.id)
			l, _ := ed_line_col(e, e.cursor)
			testing.expect_value(t, l, 3)
		}
		testing.expect_value(t, sf_index(a, r2.created_id), sf_index(a, caller.tab_id) + 1)
		testing.expect_value(t, core.json_path(r2.data, "kind"), "editor")
		// behind the user's view: the session on screen, a's active tab and b stay as they were
		testing.expect_value(t, state.current_session, b)
		testing.expect_value(t, core.find_session(a).active_tab, active)
		testing.expect_value(t, sf_count(b), nb)
		// naming its own session is fine; another is refused, nothing opened there
		r3 := core.run_command(core.Show_File{path = "docs/guide.md", session = a}, caller)
		testing.expectf(t, r3.ok, "its own session by id: %s", r3.error)
		r4 := core.run_command(core.Show_File{path = "notes.txt", session = b}, caller)
		testing.expectf(t, !r4.ok && strings.contains(r4.error, "own session") && core.json_path(r4.data, "code") == "other_session", "another session refused: %s", r4.error)
		testing.expect_value(t, sf_count(b), nb)
		// shown again: the same tab, not a second one, and still behind
		n := sf_count(a)
		r5 := core.run_command(core.Show_File{path = fmt.tprintf("%s/notes.txt", core.find_session(a).cwd), line = 1}, caller)
		testing.expect_value(t, r5.created_id, r2.created_id)
		testing.expect_value(t, sf_count(a), n)
		testing.expect_value(t, core.find_session(a).active_tab, active)
		testing.expect_value(t, state.current_session, b)
		e := editor_of(r2.created_id)
		l, _ := ed_line_col(e, e.cursor)
		testing.expect_value(t, l, 1)
		testing.expect_value(t, core.json_path(r5.data, "already_open"), "true")
		sf_done_tabs(a)
	}
}

@(private = "file")
sf_done_tabs :: proc(session: u64) {
	for {
		found := u64(0)
		for tab in core.find_session(session).tabs {
			#partial switch _ in tab.kind {
			case core.Editor_Tab, core.Markdown_Tab: found = tab.id
			}
		}
		if found == 0 do return
		core.run_command(core.Close_Tab{tab_id = found}, {kind = .Internal})
	}
}

// Who may send it: a session's own agents (pi, Claude), the
// user, scripts and control; never an app. An agent still has no command that edits an editor
// tab: it may show a file, the user edits it.
@(test)
show_file_callers_and_no_agent_edits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, b, home, dir, _ := sf_reset(t)
	defer sf_done(dir)
	sa := core.find_session(a)
	ro_id := core.new_id()
	append(&sa.tabs, core.Tab{id = ro_id, kind = core.Agent_Tab{harness = .Claude}, title = "claude", status = .Running})
	ro := core.Caller{kind = .Panel, tab_id = ro_id, claude = true}
	pi := core.Caller{kind = .Panel, tab_id = sf_tab(a, 0)}
	// a Claude tab shows files (display only)
	r := core.run_command(core.Show_File{path = "notes.txt"}, ro)
	testing.expectf(t, r.ok, "a Claude tab shows a file: %s", r.error)
	ed := r.created_id
	testing.expect_value(t, sf_index(a, ed), sf_index(a, ro_id) + 1)
	// ...and cannot edit it, nor can any agent (no command that changes an editor tab or a file:
	// tests/authority/matrix.golden)
	e := editor_of(ed)
	testing.expect(t, e != nil && !e.readonly, "the user edits it as usual")
	// the user and scripts: the session on screen, in front (as open_file)
	r = core.run_command(core.Show_File{path = "notes.txt"}, {kind = .Script})
	testing.expectf(t, r.ok, "a script shows a file: %s", r.error)
	s, _, _ := core.find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == b, "in the session on screen")
	testing.expect_value(t, core.find_session(b).active_tab, r.created_id)
	// Home's agent (control, bound to Home): defaults to Atlas's own session when session is omitted, or opens in a named session; behind the user's view
	atlas := core.Caller{kind = .Control, tab_id = sf_tab(home, 0)}
	r = core.run_command(core.Show_File{path = fmt.tprintf("%s/README.md", sa.cwd)}, atlas)
	testing.expectf(t, r.ok, "Atlas shows a file in its own session: %s", r.error)
	s, _, _ = core.find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == home, "opened in Atlas's own session")
	testing.expect_value(t, state.current_session, b)
	active := core.find_session(a).active_tab
	r = core.run_command(core.Show_File{path = fmt.tprintf("%s/README.md", sa.cwd), session = a}, atlas)
	testing.expectf(t, r.ok, "Atlas names a session: %s", r.error)
	s, _, _ = core.find_tab(r.created_id)
	testing.expect(t, s != nil && s.id == a, "in the session it named")
	testing.expect_value(t, core.find_session(a).active_tab, active)
	testing.expect_value(t, state.current_session, b)
}

// An agent never moves the user's view: a tab it did not open, or the tab the user looks at, keeps
// its caret and scroll (already_open, nothing moved).
@(test)
show_file_already_open_never_moves_the_user :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, b, _, dir, _ := sf_reset(t)
	defer sf_done(dir)
	pi := core.Caller{kind = .Panel, tab_id = sf_tab(a, 0)}
	claude := core.Caller{kind = .Panel, tab_id = sf_tab(a, 1), claude = true}
	cwd := core.find_session(a).cwd
	// the user's own tab (opened by the user, on screen in a): untouched
	ru := core.run_command(core.Open_File{path = fmt.tprintf("%s/notes.txt", cwd), session = a, line = 2}, {kind = .Script})
	testing.expect(t, ru.ok, ru.error)
	r := core.run_command(core.Show_File{path = "notes.txt", line = 4}, pi)
	testing.expect(t, r.ok && r.created_id == ru.created_id, "the same tab")
	testing.expect_value(t, core.json_path(r.data, "already_open"), "true")
	e := editor_of(ru.created_id)
	l, _ := ed_line_col(e, e.cursor)
	testing.expect_value(t, l, 2)
	// a tab the pi opened, which another agent (Claude) asks for: untouched
	rm := core.run_command(core.Show_File{path = "README.md"}, pi)
	testing.expect(t, rm.ok, rm.error)
	r = core.run_command(core.Show_File{path = "README.md", anchor = "setup"}, claude)
	testing.expect(t, r.ok && r.created_id == rm.created_id, "the same tab")
	testing.expect_value(t, md_view_of(rm.created_id).want, "")
	// its own tab, while the user looks at it: untouched
	core.run_command(core.Focus_Tab{tab_id = rm.created_id}, {kind = .Script})
	testing.expect_value(t, state.current_session, a)
	r = core.run_command(core.Show_File{path = "README.md", anchor = "setup"}, pi)
	testing.expect(t, r.ok && core.json_path(r.data, "already_open") == "true", r.error)
	testing.expect_value(t, md_view_of(rm.created_id).want, "")
	// its own tab, not on screen: scrolled as asked
	core.run_command(core.Focus_Session{session = b}, {kind = .Script})
	r = core.run_command(core.Show_File{path = "README.md", anchor = "setup"}, pi)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, md_view_of(rm.created_id).want, "setup")
}
