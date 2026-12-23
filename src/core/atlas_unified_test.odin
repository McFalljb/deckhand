package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import cw "../corewire"

@(private = "file")
AU_UI :: Caller{kind = .UI}

@(private = "file")
Au_Env :: struct {
	dir:               string,
	old_home_root:     string,
	old_shell:         string,
	old_cmd:           string,
	old_claude_cmd:    string,
	old_claude_plugin: string,
	old_claude_found:  Claude_Found,
	old_state:         State,
	old_persist:       Persist,
	with_tab_host:     bool,
}

@(private = "file")
au_host_end: cw.Mem_End

@(private = "file")
au_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(au_host_end, context.temp_allocator)
		if err != .None do return
		text := string(f.payload)
		if json_path(text, "type") != "tab_host.call" do continue
		c, perr := tab_host_call_parse(text)
		if perr != "" do panic(perr)
		r := Result{ok = true, created_id = c.tab_id}
		msg := tab_host_msg_finished(c.id, r, true)
		assert(cw.mem_send(au_host_end, cw.JSON_CHANNEL, .Data, transmute([]u8)msg) == .None)
	}
}

@(private = "file")
au_setup :: proc(t: ^testing.T, with_tab_host := false) -> Au_Env {
	e: Au_Env
	e.old_home_root = home_root
	e.old_shell = strings.clone(os.get_env("SHELL", context.temp_allocator))
	e.old_cmd = strings.clone(os.get_env("DECKHAND_CMD", context.temp_allocator))
	e.old_claude_cmd = strings.clone(os.get_env("DECKHAND_CLAUDE_CMD", context.temp_allocator))
	e.old_claude_plugin = strings.clone(os.get_env("DECKHAND_CLAUDE_PLUGIN", context.temp_allocator))
	e.old_claude_found = harness_found[.Claude]
	e.old_state = state
	e.old_persist = persist
	e.with_tab_host = with_tab_host

	e.dir = fmt.aprintf("/tmp/dh-atlas-unified-%d-%d", os.get_pid(), time.now()._nsec)
	os.make_directory_all(e.dir)
	home_root = e.dir
	state = State{}
	persist = Persist{}
	persist_init(e.dir)
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	harness_found[.Claude] = .Yes
	if with_tab_host do au_host_end, _ = core_attach_window(au_on_frames)
	return e
}

@(private = "file")
au_teardown :: proc(e: ^Au_Env) {
	if e.with_tab_host do core_detach_window()
	for s in state.open_sessions {
		for tab in s.tabs do drop_term(tab.id)
	}
	persist = e.old_persist
	state = e.old_state
	home_root = e.old_home_root
	if e.old_shell == "" do os.unset_env("SHELL")
	else do os.set_env("SHELL", e.old_shell)
	if e.old_cmd == "" do os.unset_env("DECKHAND_CMD")
	else do os.set_env("DECKHAND_CMD", e.old_cmd)
	if e.old_claude_cmd == "" do os.unset_env("DECKHAND_CLAUDE_CMD")
	else do os.set_env("DECKHAND_CLAUDE_CMD", e.old_claude_cmd)
	if e.old_claude_plugin == "" do os.unset_env("DECKHAND_CLAUDE_PLUGIN")
	else do os.set_env("DECKHAND_CLAUDE_PLUGIN", e.old_claude_plugin)
	harness_found[.Claude] = e.old_claude_found
	delete(e.old_shell)
	delete(e.old_cmd)
	delete(e.old_claude_cmd)
	delete(e.old_claude_plugin)
	os.remove_all(e.dir)
	delete(e.dir)
}

// 1. Atlas has 4 leading pinned tabs (Chat + the 3 live ATLAS_PINNED_VIEWS); Close_Tab refuses closing
// tabs[0] and any pinned Atlas_View_Tab, and allows closing dynamic tabs.
// Atlas_View_Tabs never count as running processes in any_running() / quit_would_stop().
@(test)
atlas_unified_pinned_tabs_and_close_rules :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	// Restore Atlas without starting pi: Chat is .Not_Started, 3 views are .Running
	// An old saved workspace's legacy Atlas views (.Skills_Rules, .Mods, .Jobs) restore without a stale tab
	r := run_command(Restore_Session{pi_session_id = "atlas-pinned-1", home = true, tabs = {
		{kind = .Atlas_View, atlas_view = .Skills_Rules},
		{kind = .Atlas_View, atlas_view = .Mods, active = true},
		{kind = .Atlas_View, atlas_view = .Jobs},
		{kind = .Atlas_View, atlas_view = .Insights},
	}}, {kind = .Internal})
	testing.expectf(t, r.ok, "restore home: %s", r.error)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	testing.expect_value(t, len(hs.tabs), 4)
	testing.expect_value(t, session_pinned_count(hs), 4)
	testing.expect_value(t, hs.tabs[0].title, "Chat")
	testing.expect(t, hs.tabs[0].pinned, "Chat tab is pinned")
	_, is_pi := hs.tabs[0].kind.(Pi_Tab)
	testing.expect(t, is_pi)
	testing.expect_value(t, hs.tabs[0].status, Tab_Status.Not_Started)

	// Static Atlas_View_Tabs do not count as running processes for quit confirmation
	testing.expect(t, !any_running(), "Atlas_View_Tabs alone do not trigger any_running")
	testing.expect(t, !quit_would_stop(false), "quit_would_stop(false) false without running processes")
	testing.expect(t, !quit_would_stop(true), "quit_would_stop(true) false without running processes")

	// The 3 live views exist in ATLAS_PINNED_VIEWS order, marked pinned + .Running, and home_view_tab finds each
	want_titles := [3]string{"Inbox", "Memory", "Activity & Audit"}
	for v, vi in ATLAS_PINNED_VIEWS {
		idx := 1 + vi
		tab := hs.tabs[idx]
		testing.expect_value(t, tab.title, want_titles[vi])
		av, is_av := tab.kind.(Atlas_View_Tab)
		testing.expect(t, is_av, "pinned slot is Atlas_View_Tab")
		testing.expect_value(t, av.view, v)
		testing.expect_value(t, tab.title, atlas_view_title(v))
		testing.expect(t, tab.pinned)
		testing.expect_value(t, tab.status, Tab_Status.Running)
		found := home_view_tab(v)
		testing.expect(t, found != nil && found.id == tab.id)
	}

	// Close_Tab refuses tabs[0] with the exact existing error, and refuses every pinned Atlas_View_Tab
	testing.expect_value(t, run_command(Close_Tab{tab_id = hs.tabs[0].id}, AU_UI).error, "a session's pi tab cannot be closed")
	for v in ATLAS_PINNED_VIEWS {
		vt := home_view_tab(v)
		testing.expect_value(t, run_command(Close_Tab{tab_id = vt.id}, AU_UI).error, "a pinned tab cannot be closed")
	}

	// Dynamic tab (Shell_Tab) opens after all 4 pinned tabs and CAN be closed
	sh := run_command(New_Shell_Tab{session = hs.id}, AU_UI)
	testing.expectf(t, sh.ok && sh.created_id != 0, "new shell in Atlas: %s", sh.error)
	testing.expect_value(t, len(hs.tabs), 5)
	testing.expect_value(t, hs.tabs[4].id, sh.created_id)
	testing.expect(t, !hs.tabs[4].pinned)
	testing.expect_value(t, hs.tabs[4].title, "shell 1")
	hs.tabs[4].status = .Exited // no busy-process confirmation needed
	cl := run_command(Close_Tab{tab_id = sh.created_id}, AU_UI)
	testing.expectf(t, cl.ok, "close dynamic tab: %s", cl.error)
	testing.expect_value(t, len(hs.tabs), 4)

	// Legacy views (.Skills_Rules, .Mods, .Jobs) stay valid wire/workspace names but never get a tab
	for v in ([4]Atlas_View{.Skills_Rules, .Mods, .Jobs, .Insights}) {
		testing.expect(t, !atlas_view_is_pinned(v), "legacy view is not pinned")
		testing.expect(t, home_view_tab(v) == nil, "legacy view has no Atlas tab")
		testing.expect(t, enum_wire_name(v) != "", "legacy view keeps its wire name")
	}
	testing.expect_value(t, enum_wire_name(Atlas_View.Insights), "insights")
}

// 2. Unified selection: Set_Home{open=true/false} saves & restores last_non_home_session and
// keeps state.home_open == (state.home != 0 && state.current_session == state.home).
@(test)
atlas_unified_selection_and_home_open_mirror :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	// Create a regular project session and focus it
	proj_dir := fmt.aprintf("%s/proj", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id
	s1 := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	testing.expect(t, s1 != 0)
	testing.expect_value(t, state.current_session, s1)
	testing.expect(t, !state.home_open)

	// A qualified link mirrors Atlas on both clients. Every way back dismisses it.
	for cmd in ([]Command{Focus_Session{session = s1}, Set_Left_Tab{tab = .All_Jobs}, Set_Left_Tab{tab = .Files}, Show_No_Session{}}) {
		testing.expect(t, run_command(Set_Focus{"atlas:inbox"}, AU_UI).ok)
		testing.expect(t, run_command(cmd, AU_UI).ok)
		testing.expectf(t, state.focus_widget == "", "%s clears atlas:inbox", command_type(cmd))
		testing.expect(t, run_command(Focus_Session{session = s1}, AU_UI).ok)
	}

	// Set_Home{open=true} selects Atlas, sets home_open=true, and remembers s1
	r_open := run_command(Set_Home{open = true}, AU_UI)
	testing.expectf(t, r_open.ok, "Set_Home open: %s", r_open.error)
	testing.expect_value(t, state.current_session, state.home)
	testing.expect(t, state.home_open)
	testing.expect_value(t, state.last_non_home_session, s1)
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, key_tab(), home_tab())

	// Switching to a pinned view tab via Focus_Tab keeps Atlas current
	mem := home_view_tab(.Memory)
	testing.expect(t, run_command(Focus_Tab{tab_id = mem.id}, AU_UI).ok)
	testing.expect_value(t, state.current_session, state.home)
	testing.expect(t, state.home_open)
	testing.expect_value(t, home_session().active_tab, mem.id)

	// Set_Home{open=false} returns to last_non_home_session (s1)
	testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
	testing.expect_value(t, state.current_session, s1)
	testing.expect(t, !state.home_open)

	// Back is to the project's files too, if those were in front; from its session, to that
	for tab in ([]Left_Tab{.Files, .Sessions}) {
		testing.expect(t, run_command(Set_Left_Tab{tab = tab}, AU_UI).ok)
		testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
		testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
		testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
		testing.expect_value(t, state.current_session, s1)
		testing.expect_value(t, state.layout.left_tab, tab)
	}

	// A session that Atlas started meanwhile is the one Back names: it shows its agent, not an empty IDE
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, AU_UI).ok)
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	s2 := run_command(New_Chat{project_id = pid}, {kind = .Control, tab_id = home_tab().id}).created_id
	testing.expect(t, s2 != 0 && s2 != s1)
	testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
	testing.expect_value(t, state.current_session, s2)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	testing.expect(t, run_command(Focus_Session{session = s1}, AU_UI).ok)

	// Leaving either Atlas route for a global page keeps its named Back target.
	for tab in ([]Left_Tab{.Docks, .Inventory, .All_Jobs}) {
		for live in ([]bool{false, true}) {
			if live do testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
			else do testing.expect(t, run_command(Set_Focus{widget = "atlas"}, AU_UI).ok)
			testing.expect(t, run_command(Set_Left_Tab{tab = tab, keep_layout = true}, AU_UI).ok)
			testing.expect_value(t, state.layout.left_tab, tab)
			testing.expect(t, !state.home_open && state.focus_widget == "" && state.current_session == s1)
			testing.expect(t, run_command(Set_Left_Tab{tab = .Sessions, keep_layout = true}, AU_UI).ok)
			testing.expect_value(t, state.current_session, s1)
		}
	}

	// A tab pick dismisses a deep link and reveals its own project mode.
	project_tab := find_session(s1).tabs[0].id
	testing.expect(t, run_command(Set_Focus{widget = "atlas"}, AU_UI).ok)
	testing.expect(t, run_command(Focus_Tab{tab_id = project_tab}, {kind = .Control, tab_id = project_tab}).ok)
	testing.expect_value(t, state.focus_widget, "atlas")
	testing.expect(t, run_command(Focus_Tab{tab_id = project_tab}, AU_UI).ok)
	testing.expect_value(t, state.focus_widget, "")
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, AU_UI).ok)
	testing.expect(t, run_command(Focus_Tab{tab_id = project_tab}, AU_UI).ok)
	testing.expect(t, state.layout.left_tab == .Sessions)

	// Focus_Session directly on Atlas sets home_open=true and saves s1
	testing.expect(t, run_command(Focus_Session{session = state.home}, AU_UI).ok)
	testing.expect_value(t, state.current_session, state.home)
	testing.expect(t, state.home_open)
	testing.expect_value(t, state.last_non_home_session, s1)

	// Show_No_Session clears current_session and home_open
	testing.expect(t, run_command(Show_No_Session{}, AU_UI).ok)
	testing.expect_value(t, state.current_session, u64(0))
	testing.expect(t, !state.home_open)

	// The Deck is reachable even with no session under a global page or link.
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect(t, run_command(Set_Left_Tab{tab = .Docks}, AU_UI).ok)
	testing.expect(t, !state.home_open && state.current_session == 0)
	testing.expect(t, run_command(Show_No_Session{}, AU_UI).ok)
	testing.expect(t, state.layout.left_tab == .Sessions)
	testing.expect(t, run_command(Set_Focus{widget = "atlas"}, AU_UI).ok)
	testing.expect(t, run_command(Show_No_Session{}, AU_UI).ok)
	testing.expect_value(t, state.focus_widget, "")

	// Close s1 while Atlas is open; Set_Home{open=false} then returns to Deck (0)
	testing.expect(t, run_command(Focus_Session{session = s1}, AU_UI).ok)
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect_value(t, state.last_non_home_session, s1)
	find_session(s1).tabs[0].status = .Exited
	testing.expect(t, run_command(Close_Session{session = s1}, AU_UI).ok)
	testing.expect_value(t, state.last_non_home_session, u64(0))
	testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
	testing.expect_value(t, state.current_session, u64(0))
	testing.expect(t, !state.home_open)
}

// 3. Multi-tab operations + pinned tab ordering invariant across pane splits and moves.
@(test)
atlas_unified_multitab_and_pinned_pane_invariants :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t, with_tab_host = true)
	defer au_teardown(&e)

	// Prepare a sample file inside Atlas's folder for Open_File / Show_File
	main_dir := fmt.aprintf("%s/main", e.dir)
	defer delete(main_dir)
	os.make_directory_all(main_dir)
	note := fmt.aprintf("%s/note.md", main_dir)
	defer delete(note)
	_ = os.write_entire_file(note, transmute([]u8)string("# Hello\n"))
	code_file := fmt.aprintf("%s/main.txt", main_dir)
	defer delete(code_file)
	_ = os.write_entire_file(code_file, transmute([]u8)string("hello\n"))
	testing.expect(t, run_command(Set_Home_Dir{path = main_dir}, AU_UI).ok)
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)

	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	p0 := hs.panes[0].id
	atlas_ctl := Caller{kind = .Control, tab_id = hs.tabs[0].id}

	// Dynamic tabs: Shell, Claude, Browser, Open_File, Show_File (without session) all succeed in Atlas
	r_sh := run_command(New_Shell_Tab{session = hs.id}, AU_UI)
	testing.expectf(t, r_sh.ok, "New_Shell_Tab: %s", r_sh.error)
	r_cl := run_command(New_Claude_Tab{session = hs.id, harness = .Claude}, AU_UI)
	testing.expectf(t, r_cl.ok, "New_Claude_Tab: %s", r_cl.error)
	r_br := run_command(Browser_Open{url = "https://example.com"}, atlas_ctl)
	testing.expectf(t, r_br.ok, "Browser_Open: %s", r_br.error)
	r_of := run_command(Open_File{path = code_file}, AU_UI)
	testing.expectf(t, r_of.ok, "Open_File: %s", r_of.error)
	s_ed, _, _ := find_tab(r_of.created_id)
	testing.expect(t, s_ed != nil && s_ed.id == hs.id, "Open_File opened inside Atlas")
	r_sf := run_command(Show_File{path = note}, atlas_ctl)
	testing.expectf(t, r_sf.ok, "Show_File: %s", r_sf.error)
	s_of, _, _ := find_tab(r_sf.created_id)
	testing.expect(t, s_of != nil && s_of.id == hs.id, "Show_File opened inside Atlas")
	// Atlas has no IDE view: both are in its own strip, the user's open on screen there
	for id in ([]u64{r_of.created_id, r_sf.created_id}) {
		_, tab, _ := find_tab(id)
		testing.expect(t, tab != nil && tree_pane(&hs.session_tree, tab.pane) != nil && !ide_tab(hs, tab.kind), "an Atlas file tab in its own strip")
	}
	testing.expect(t, len(hs.ide.panes) == 0 && state.layout.left_tab == .Sessions, "no Atlas IDE")

	// Pinned invariant on pane_add_tab even when `after` points to a pinned tab
	dyn := pane_add_tab(hs, Tab{id = new_id(), kind = Shell_Tab{}, title = "dyn-after", status = .Exited}, after = hs.tabs[1].id)
	dyn_id := dyn.id
	_, _, dyn_idx := find_tab(dyn_id)
	testing.expectf(t, dyn_idx >= session_pinned_count(hs), "dynamic tab placed at %d >= pinned %d", dyn_idx, session_pinned_count(hs))

	// Pinned invariant on pane_move_tab: moving a dynamic tab to index 0 stays at >= pinned count
	testing.expect(t, run_command(Move_Tab{tab_id = dyn_id, pane = p0, index = 0}, AU_UI).ok)
	_, _, dyn_idx2 := find_tab(dyn_id)
	testing.expect_value(t, dyn_idx2, session_pinned_count(hs))

	// Split a pinned Atlas_View_Tab (Memory at index 2) into pane 2: its slot in s.tabs stays 2
	mem_id := home_view_tab(.Memory).id
	r_sp := run_command(Split_Pane{pane = p0, direction = .Right, tab_id = mem_id}, AU_UI)
	testing.expectf(t, r_sp.ok && r_sp.created_id != 0, "Split_Pane on Atlas: %s", r_sp.error)
	p1 := r_sp.created_id
	testing.expect_value(t, len(hs.panes), 2)
	_, _, mem_idx_split := find_tab(mem_id)
	testing.expect_value(t, mem_idx_split, 2)
	testing.expect_value(t, hs.tabs[2].pane, p1)
	testing.expect_value(t, session_check(hs), "")

	// Closing pane 2 returns Memory to pane 0 at its exact canonical slot (index 2)
	testing.expect(t, run_command(Close_Pane{pane = p1}, AU_UI).ok)
	testing.expect_value(t, len(hs.panes), 1)
	_, _, mem_idx_back := find_tab(mem_id)
	testing.expect_value(t, mem_idx_back, 2)
	testing.expect_value(t, hs.tabs[2].pane, p0)
	testing.expect_value(t, session_check(hs), "")
}

// 4. Security regression: dynamic Agent_Tab inside Atlas cannot bypass project memory scoping
// or read resolved problems, and exiting a dynamic tab in Atlas never triggers home_fork_exited.
@(test)
atlas_unified_security_and_dynamic_exit_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	proj_dir := fmt.aprintf("%s/other-proj", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	other_pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)

	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	main_tab_id := hs.tabs[0].id

	r_cl := run_command(New_Claude_Tab{session = hs.id, harness = .Claude}, AU_UI)
	testing.expectf(t, r_cl.ok, "New_Claude_Tab in Atlas: %s", r_cl.error)
	claude_tab_id := r_cl.created_id

	// Atlas's main Pi_Tab is exempt from project scoping and may see resolved problems
	atlas_main_ctl := Caller{kind = .Control, tab_id = main_tab_id}
	atlas_main_panel := Caller{kind = .Panel, tab_id = main_tab_id}
	_, main_ctl_proj := memory_caller_project_session(atlas_main_ctl)
	_, main_panel_proj := memory_caller_project_session(atlas_main_panel)
	testing.expect(t, !main_ctl_proj, "Atlas main .Control is not restricted to project tab")
	testing.expect(t, !main_panel_proj, "Atlas main .Panel is not restricted to project tab")

	// Dynamic Agent_Tab (and secondary Pi_Tab) inside Atlas have full Atlas memory/problems scope
	// while caller_is_home_main remains false so Home lifecycle ownership stays on tabs[0].
	for dyn_caller in ([]Caller{{kind = .Panel, tab_id = claude_tab_id, claude = true}, {kind = .Control, tab_id = claude_tab_id}}) {
		testing.expect(t, memory_caller_is_atlas(dyn_caller), "dynamic tab inside Home is an Atlas caller")
		testing.expect(t, !caller_is_home_main(dyn_caller), "caller_is_home_main stays false for dynamic tab")
		_, is_proj := memory_caller_project_session(dyn_caller)
		testing.expect(t, !is_proj, "dynamic Claude tab in Atlas is not restricted as a project tab")
		testing.expect(t, memory_caller_may_scoped_query(dyn_caller, other_pid, "", false), "Atlas dynamic tab may query another project_id")
		testing.expect(t, memory_caller_may_scoped_query(dyn_caller, 0, "Work", false), "Atlas dynamic tab may query another account")
		testing.expect(t, memory_caller_may_scoped_query(dyn_caller, 0, "", true), "Atlas dynamic tab may pass all_accounts")
		sc, serr := memory_resolve_search_scope(dyn_caller, Memory_Search{query = "test"})
		testing.expect_value(t, serr, "")
		testing.expect(t, !sc.is_project_tab && len(sc.allowed_projects) == 0 && sc.all_accounts && sc.allow_pi, "Atlas dynamic tab defaults to full cross-project all-accounts scope")
	}

	// Non-Home project tab MUST still be restricted by default.
	r_open := run_command(New_Chat{project_id = other_pid}, AU_UI)
	testing.expectf(t, r_open.ok, "New_Chat for other-proj: %s", r_open.error)
	if os_proj := find_session(r_open.created_id); testing.expect(t, os_proj != nil && len(os_proj.tabs) > 0) {
		proj_caller := Caller{kind = .Panel, tab_id = os_proj.tabs[0].id}
		testing.expect(t, !memory_caller_is_atlas(proj_caller), "non-Home project tab is not Atlas")
		ds, is_proj := memory_caller_project_session(proj_caller)
		testing.expect(t, is_proj && ds == os_proj, "non-Home tab is project-scoped")
		testing.expect(t, !memory_caller_may_scoped_query(proj_caller, 999999, "", false), "project tab cannot query foreign project_id when disabled")
		testing.expect(t, !memory_caller_may_scoped_query(proj_caller, 0, "Work", false), "project tab cannot query another account")
	}

	// Exiting a dynamic tab inside Atlas MUST NOT trigger home_fork_exited
	orig_id := strings.clone(hs.pi_session_id)
	defer delete(orig_id)
	fake_from := fmt.aprintf("%s/2026-11-01T00-00-00-000Z_old-fork.jsonl", home_dir())
	state.home_fork_from = fake_from // owned by state
	r_exit := run_command(Tab_Exited{tab_id = claude_tab_id, exit = {known = true, code = 1}}, {kind = .Internal})
	testing.expect(t, r_exit.ok)
	testing.expect_value(t, state.home_fork_from, fake_from)
	testing.expect_value(t, hs.pi_session_id, orig_id)
	delete(state.home_fork_from)
	state.home_fork_from = ""
}

// 5. Files sidebar & Atlas folder: home_files_dir(), files_base(), files_tree_name(),
// fs_base_roots(), and immediate hs.cwd update on Set_Home_Dir.
@(test)
atlas_unified_files_sidebar_and_home_dir :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return

	// Without main folder: home_files_dir() is <home_root>/atlas (NOT <home_root>/home)
	atlas_dir := fs_real(fmt.tprintf("%s/atlas", e.dir))
	raw_home := fs_real(home_dir())
	testing.expect_value(t, fs_real(home_files_dir()), atlas_dir)
	testing.expect_value(t, files_base(), atlas_dir)
	testing.expect_value(t, files_tree_name(), agent_name())
	roots := fs_base_roots()
	has_atlas, has_raw_home := false, false
	for r in roots {
		if r == atlas_dir do has_atlas = true
		if r == raw_home do has_raw_home = true
	}
	testing.expect(t, !has_atlas, "fs_base_roots does not expose <home_root>/atlas to non-users")
	testing.expect(t, !has_raw_home, "fs_base_roots does not expose raw <home_root>/home transcripts")

	// Set_Home_Dir updates hs.cwd, home_files_dir(), and files_base() immediately (without polluting fs_base_roots)
	main_dir := fmt.aprintf("%s/my-desk", e.dir)
	defer delete(main_dir)
	os.make_directory_all(main_dir)
	testing.expect(t, run_command(Set_Home_Dir{path = main_dir}, AU_UI).ok)
	real_main := fs_real(main_dir)
	testing.expect_value(t, fs_real(hs.cwd), real_main)
	testing.expect_value(t, fs_real(home_files_dir()), real_main)
	testing.expect_value(t, files_base(), real_main)
	testing.expect_value(t, files_tree_name(), agent_name())
	roots2 := fs_base_roots()
	has_main := false
	for r in roots2 do if r == real_main do has_main = true
	testing.expect(t, !has_main, "fs_base_roots does not expose main folder unless registered as a project")
}

// 6. Persistence round-trip: default Atlas writes minimal "home" JSON; Atlas with dynamic tabs,
// non-zero active_tab, and split panes saves & restores completely (preserving active_tab when drawer_open).
@(test)
atlas_unified_persistence_roundtrip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	// Default Atlas state -> minimal "home":{"pi_session_id":"..."} (no "tabs", no "panes")
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	hid := strings.clone(hs.pi_session_id)
	defer delete(hid)
	min_json := strings.clone(workspace_json())
	defer delete(min_json)
	testing.expect(t, strings.contains(min_json, fmt.tprintf(`"home":{{"pi_session_id":"%s"}}`, hid)), min_json)

	// Add dynamic tabs (Shell + Editor) and split panes (Memory + Shell in pane 1, focused on Memory)
	sh_r := run_command(New_Shell_Tab{session = hs.id}, AU_UI)
	testing.expectf(t, sh_r.ok, "shell tab: %s", sh_r.error)
	sample := fmt.aprintf("%s/doc.txt", e.dir)
	defer delete(sample)
	_ = os.write_entire_file(sample, transmute([]u8)string("hi\n"))
	ed_tab := pane_add_tab(hs, Tab{id = new_id(), kind = Editor_Tab{path = strings.clone(sample)}, title = "doc.txt", status = .Running})
	ed_id := ed_tab.id

	p0 := hs.panes[0].id
	mem_id := home_view_tab(.Memory).id
	sp_r := run_command(Split_Pane{pane = p0, direction = .Right, tab_id = mem_id}, AU_UI)
	testing.expectf(t, sp_r.ok, "split: %s", sp_r.error)
	p1 := sp_r.created_id
	testing.expect(t, run_command(Move_Tab{tab_id = sh_r.created_id, pane = p1, index = -1}, AU_UI).ok)
	testing.expect(t, run_command(Focus_Tab{tab_id = mem_id}, AU_UI).ok)
	testing.expect_value(t, hs.active_tab, mem_id)
	testing.expect_value(t, hs.focused_pane, p1)
	testing.expect_value(t, session_check(hs), "")

	rich_json := strings.clone(workspace_json())
	defer delete(rich_json)
	testing.expect(t, strings.contains(rich_json, `"kind":"atlas_view","view":"memory"`), rich_json)
	testing.expect(t, strings.contains(rich_json, `"panes":{`), rich_json)
	testing.expect(t, strings.contains(rich_json, `"drawer_open":true`), rich_json)

	// Reset and restore from rich_json
	for s in state.open_sessions do for tab in s.tabs do drop_term(tab.id)
	state = State{}
	persist = Persist{}
	persist_init(e.dir)

	err := workspace_restore(rich_json)
	testing.expect_value(t, err, "")
	hs2 := home_session()
	if !testing.expect(t, hs2 != nil) do return
	testing.expect_value(t, hs2.pi_session_id, hid)
	testing.expect_value(t, state.current_session, hs2.id)
	testing.expect(t, state.home_open)
	testing.expect_value(t, len(hs2.tabs), 6) // 4 pinned + 1 shell + 1 editor
	testing.expect_value(t, session_pinned_count(hs2), 4)
	testing.expect_value(t, len(hs2.panes), 2)
	testing.expect_value(t, session_check(hs2), "")

	// Active tab is preserved as Memory (NOT clobbered back to Chat tabs[0]!)
	mem2 := home_view_tab(.Memory)
	testing.expect(t, mem2 != nil && hs2.active_tab == mem2.id, "restored active_tab preserved as Memory")
	testing.expect(t, hs2.focused_pane == mem2.pane && mem2.pane != hs2.tabs[0].pane, "Memory restored in second pane with focus")
	// Verify dynamic Shell and Editor tabs came back
	found_sh, found_ed := false, false
	for tab in hs2.tabs {
		if _, ok := tab.kind.(Shell_Tab); ok && tab.pane == mem2.pane do found_sh = true
		if et, ok := tab.kind.(Editor_Tab); ok && et.path == sample && ed_id != 0 do found_ed = true
	}
	testing.expect(t, found_sh, "dynamic Shell_Tab restored into second pane")
	testing.expect(t, found_ed, "dynamic Editor_Tab restored")
}

// 7. Non-user callers (.Mod, project .Panel) cannot focus/start/manipulate Atlas, and non-user
// callers (.Control, .Mod, .Panel) cannot steal focus away from Atlas while the user views it.
@(test)
atlas_unified_caller_gates_and_no_focus_steal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	proj_dir := fmt.aprintf("%s/proj", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id
	proj_sess := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	ps := find_session(proj_sess)
	if !testing.expect(t, ps != nil) do return
	proj_tab := ps.tabs[0].id

	// Restore Atlas in .Not_Started state without focusing it
	r_res := run_command(Restore_Session{pi_session_id = "atlas-gate-1", home = true}, {kind = .Internal})
	testing.expectf(t, r_res.ok, "restore home: %s", r_res.error)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	ht := &hs.tabs[0]
	testing.expect_value(t, ht.status, Tab_Status.Not_Started)
	testing.expect_value(t, state.current_session, proj_sess)

	// .Mod with Focus + Run_Process cannot focus/start/split/open tabs on Atlas
	mod := Caller{kind = .Mod, mod_id = "test-mod", mod_caps = {.Focus, .Run_Process}}
	r1 := run_command(Focus_Session{session = hs.id}, mod)
	testing.expect(t, !r1.ok, "Mod must not focus Atlas")
	testing.expect_value(t, ht.status, Tab_Status.Not_Started)
	testing.expect_value(t, state.current_session, proj_sess)

	r2 := run_command(Focus_Tab{tab_id = ht.id}, mod)
	testing.expect(t, !r2.ok, "Mod must not focus Atlas tab")
	testing.expect_value(t, ht.status, Tab_Status.Not_Started)

	r3 := run_command(Split_Pane{pane = hs.panes[0].id, direction = .Right}, mod)
	testing.expect(t, !r3.ok, "Mod must not split Atlas pane")

	r4 := run_command(New_Shell_Tab{session = hs.id}, mod)
	testing.expect(t, !r4.ok, "Mod must not open shell tab in Atlas")

	r5 := run_command(New_Claude_Tab{session = hs.id, harness = .Claude}, mod)
	testing.expect(t, !r5.ok, "Mod must not open Claude tab in Atlas")

	// Project .Panel cannot focus Atlas session or tab
	panel := Caller{kind = .Panel, tab_id = proj_tab}
	testing.expect(t, !run_command(Focus_Session{session = hs.id}, panel).ok, "Panel must not focus Atlas")
	testing.expect(t, !run_command(Focus_Tab{tab_id = ht.id}, panel).ok, "Panel must not focus Atlas tab")
	testing.expect_value(t, ht.status, Tab_Status.Not_Started)

	// User opens Atlas -> Atlas becomes current_session and home_open == true
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	hs = home_session()
	testing.expect_value(t, state.current_session, hs.id)
	testing.expect(t, state.home_open)

	// While user is in Atlas, .Control (including home_bound Atlas itself) calling Focus_Session
	// or New_Chat must NOT steal current_session away from Atlas; updates last_non_home_session!
	atlas_ctl := Caller{kind = .Control, tab_id = hs.tabs[0].id}
	testing.expect(t, run_command(Focus_Session{session = proj_sess}, atlas_ctl).ok)
	testing.expect_value(t, state.current_session, hs.id)
	testing.expect(t, state.home_open)
	testing.expect_value(t, state.last_non_home_session, proj_sess)

	nc := run_command(New_Chat{project_id = pid}, atlas_ctl)
	testing.expectf(t, nc.ok && nc.created_id != 0, "Atlas control New_Chat: %s", nc.error)
	testing.expect_value(t, state.current_session, hs.id)
	testing.expect(t, state.home_open)
	testing.expect_value(t, state.last_non_home_session, nc.created_id)
}

// 8. home_files_dir() is NOT in fs_base_roots() for mods/control/panel/script; local UI has full
// access, paired web has read-only access to <data>/atlas and cannot write ATLAS.md.
@(test)
atlas_unified_fs_root_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return

	atlas_dir := fmt.aprintf("%s/atlas", e.dir)
	defer delete(atlas_dir)
	os.make_directory_all(atlas_dir)
	atlas_md := fmt.aprintf("%s/ATLAS.md", atlas_dir)
	defer delete(atlas_md)
	_ = os.write_entire_file(atlas_md, transmute([]u8)string("# Atlas\n"))

	// .Control and .Mod cannot access <data>/atlas/ATLAS.md via fs_check / file write commands
	_, _, ctl_err := fs_check(atlas_md, Caller{kind = .Control})
	testing.expect_value(t, ctl_err, FS_NOT_IN_PROJECT)

	mod_fw := Caller{kind = .Mod, mod_id = "evil-mod", mod_caps = {.File_Write, .Read_State}}
	r_cf := run_command(Create_File{path = fmt.tprintf("%s/pwn.md", atlas_dir)}, mod_fw)
	testing.expect_value(t, r_cf.error, FS_NOT_IN_PROJECT)
	r_rn := run_command(Rename_Path{from = atlas_md, to = fmt.tprintf("%s/OLD.md", atlas_dir)}, mod_fw)
	testing.expect_value(t, r_rn.error, FS_NOT_IN_PROJECT)
	r_dl := run_command(Delete_Path{path = atlas_md, confirm = "auto"}, mod_fw)
	testing.expect_value(t, r_dl.error, FS_NOT_IN_PROJECT)
	r_cp := run_command(Fs_Copy{from = atlas_md, to = fmt.tprintf("%s/copy.md", atlas_dir)}, mod_fw)
	testing.expect_value(t, r_cp.error, FS_NOT_IN_PROJECT)

	// Local UI can list_dir and open a shell in home_files_dir()
	r_ld := run_command(List_Dir{path = atlas_dir}, AU_UI)
	testing.expectf(t, r_ld.ok, "local UI list_dir in atlas_dir: %s", r_ld.error)
	r_sh := run_command(New_Shell_Tab{session = hs.id, cwd = atlas_dir}, AU_UI)
	testing.expectf(t, r_sh.ok, "local UI New_Shell_Tab in atlas_dir: %s", r_sh.error)

	// Paired web user can list_dir in <data>/atlas
	web := Caller{kind = .UI, web = true}
	r_wld := run_command(List_Dir{path = atlas_dir}, web)
	testing.expectf(t, r_wld.ok, "web list_dir in atlas_dir: %s", r_wld.error)

	// With home_dir configured: .Mod STILL gets FS_NOT_IN_PROJECT on home_dir/foo.md
	main_dir := fmt.aprintf("%s/main-desk", e.dir)
	defer delete(main_dir)
	os.make_directory_all(main_dir)
	foo_md := fmt.aprintf("%s/foo.md", main_dir)
	defer delete(foo_md)
	_ = os.write_entire_file(foo_md, transmute([]u8)string("hi\n"))
	testing.expect(t, run_command(Set_Home_Dir{path = main_dir}, AU_UI).ok)
	r_mcf := run_command(Create_File{path = fmt.tprintf("%s/bar.md", main_dir)}, mod_fw)
	testing.expect_value(t, r_mcf.error, FS_NOT_IN_PROJECT)
	r_mfs := run_command(Delete_Path{path = foo_md, confirm = "auto"}, mod_fw)
	testing.expect_value(t, r_mfs.error, FS_NOT_IN_PROJECT)
}

// 9. Dynamic tabs in Atlas participate in needing_you / fleet_tally / Next_Needing_You, while
// Atlas's main Pi_Tab uses state.agent.unread ONLY (never tab.unseen or needing_you).
@(test)
atlas_unified_needing_you_and_no_dual_unread :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	proj_dir := fmt.aprintf("%s/proj", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id
	proj_sess := run_command(New_Chat{project_id = pid}, AU_UI).created_id

	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	hs := home_session()
	if !testing.expect(t, hs != nil) do return
	main_tab_id := hs.tabs[0].id

	r_cl := run_command(New_Claude_Tab{session = hs.id, harness = .Claude}, AU_UI)
	testing.expectf(t, r_cl.ok, "New_Claude_Tab in Atlas: %s", r_cl.error)
	cl_tab_id := r_cl.created_id

	// Switch away from Atlas to proj_sess
	testing.expect(t, run_command(Focus_Session{session = proj_sess}, AU_UI).ok)
	testing.expect_value(t, state.current_session, proj_sess)

	// Atlas main Pi_Tab Working -> Idle off-screen increments state.agent.unread ONLY (no tab.unseen, no needing_you)
	hs = home_session()
	state.agent.unread = 0
	testing.expect(t, run_command(Pi_Status_Update{tab_id = main_tab_id, agent = .Working}, {kind = .Panel, tab_id = main_tab_id}).ok)
	testing.expect(t, run_command(Pi_Status_Update{tab_id = main_tab_id, agent = .Idle}, {kind = .Panel, tab_id = main_tab_id}).ok)
	testing.expect_value(t, state.agent.unread, 1)
	testing.expect(t, !hs.tabs[0].unseen, "Atlas main Chat tab must not set tab.unseen")
	testing.expect_value(t, len(needing_you()), 0)
	testing.expect_value(t, fleet_tally().unseen, 0)

	// Dynamic Agent_Tab inside Atlas waiting -> appears in needing_you, fleet_tally, and Next_Needing_You focuses it!
	_, cl_tab, _ := find_tab(cl_tab_id)
	if !testing.expect(t, cl_tab != nil) do return
	cl_tab.waiting = true
	cl_tab.prog.state = .Blocked
	cl_tab.prog.kind = .Permission
	list := needing_you()
	testing.expect_value(t, len(list), 1)
	if len(list) == 1 {
		testing.expect_value(t, list[0].session.id, hs.id)
		testing.expect_value(t, list[0].tier, NEED_WAITING)
	}
	testing.expect_value(t, fleet_tally().waiting, 1)

	r_nny := run_command(Next_Needing_You{}, AU_UI)
	testing.expectf(t, r_nny.ok, "Next_Needing_You: %s", r_nny.error)
	testing.expect_value(t, state.current_session, hs.id)
	testing.expect_value(t, hs.active_tab, cl_tab_id)

	// Next must reveal the waiting project, not just focus it behind a menu link.
	project := &find_session(proj_sess).tabs[0]
	project.waiting, project.prog.state, project.prog.kind = true, .Blocked, .Permission
	testing.expect(t, run_command(Set_Focus{widget = "atlas"}, AU_UI).ok)
	state.layout.left_tab = .Files
	testing.expect(t, run_command(Next_Needing_You{}, AU_UI).ok)
	testing.expect_value(t, state.current_session, proj_sess)
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
}

// 10. last_non_home_session clears when entering Atlas from Deck (0), and persists across restart.
@(test)
atlas_unified_last_non_home_deck_and_persist :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t)
	defer au_teardown(&e)

	proj_dir := fmt.aprintf("%s/proj", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id

	// Create two sessions A and B with session files on disk so workspace_json keeps them
	sess_a := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	sess_b := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	sa := find_session(sess_a)
	sb := find_session(sess_b)
	if !testing.expect(t, sa != nil && sb != nil) do return
	sa.restored = true
	sb.restored = true

	// A -> Atlas -> B -> Deck (0) -> Atlas -> Set_Home{open=false} MUST land on Deck (0), NOT stale A!
	testing.expect(t, run_command(Focus_Session{session = sess_a}, AU_UI).ok)
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect_value(t, state.last_non_home_session, sess_a)
	testing.expect(t, run_command(Focus_Session{session = sess_b}, AU_UI).ok)
	testing.expect(t, run_command(Show_No_Session{}, AU_UI).ok)
	testing.expect_value(t, state.current_session, u64(0))
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect_value(t, state.last_non_home_session, u64(0))
	testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
	testing.expect_value(t, state.current_session, u64(0))

	// A -> Atlas -> save workspace_json -> restore -> Set_Home{open=false} MUST land back on A!
	testing.expect(t, run_command(Focus_Session{session = sess_a}, AU_UI).ok)
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect_value(t, state.last_non_home_session, sess_a)
	sa_pi_id := strings.clone(find_session(sess_a).pi_session_id)
	defer delete(sa_pi_id)

	saved_json := strings.clone(workspace_json())
	defer delete(saved_json)

	for s in state.open_sessions do for tab in s.tabs do drop_term(tab.id)
	state = State{}
	persist = Persist{}
	persist_init(e.dir)

	err := workspace_restore(saved_json)
	testing.expect_value(t, err, "")
	testing.expect(t, state.home_open && state.current_session == state.home, "Atlas restored on screen")
	testing.expect(t, run_command(Set_Home{open = false}, AU_UI).ok)
	cur_s := cur()
	testing.expect(t, cur_s != nil && cur_s.pi_session_id == sa_pi_id, "leaving Atlas after restart returns to A")
}

// 11. Table-driven security matrix: every untrusted caller (.Mod, outside .Panel, home_bound .Control)
// across every session/tab/pane command targeting Atlas (both while user is in project B and while
// cur == Atlas with session/pane == 0), plus Next_Needing_You filtering and Set_Unread refusal.
@(test)
atlas_unified_security_matrix_and_quiet_home_opens :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	e := au_setup(t, with_tab_host = true)
	defer au_teardown(&e)

	proj_dir := fmt.aprintf("%s/proj-b", e.dir)
	defer delete(proj_dir)
	os.make_directory_all(proj_dir)
	pid := run_command(Add_Project{cwd = proj_dir}, AU_UI).created_id
	proj_sess := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	ps := find_session(proj_sess)
	if !testing.expect(t, ps != nil) do return
	proj_tab := ps.tabs[0].id

	// Sample files inside Atlas's folder and project B's folder
	atlas_dir := fmt.aprintf("%s/main", e.dir)
	defer delete(atlas_dir)
	os.make_directory_all(atlas_dir)
	txt_file := fmt.aprintf("%s/sample.txt", atlas_dir)
	defer delete(txt_file)
	md_file := fmt.aprintf("%s/notes.md", atlas_dir)
	defer delete(md_file)
	_ = os.write_entire_file(txt_file, transmute([]u8)string("hello\n"))
	_ = os.write_entire_file(md_file, transmute([]u8)string("# notes\n"))
	testing.expect(t, run_command(Set_Home_Dir{path = atlas_dir}, AU_UI).ok)

	// Restore Atlas in .Not_Started state with an extra restored .Not_Started shell tab too,
	// so we verify non-user callers NEVER start ANY restored tab in Atlas.
	r_res := run_command(Restore_Session{
		pi_session_id = "atlas-matrix-1",
		home          = true,
		tabs          = {{kind = .Shell, title = "restored-sh"}},
	}, {kind = .Internal})
	testing.expectf(t, r_res.ok, "restore home: %s", r_res.error)
	hs := home_session()
	if !testing.expect(t, hs != nil && len(hs.tabs) == 5) do return
	ht_id := hs.tabs[0].id
	restored_sh_id := hs.tabs[4].id
	hp0 := hs.panes[0].id
	testing.expect_value(t, hs.tabs[0].status, Tab_Status.Not_Started)
	testing.expect_value(t, hs.tabs[4].status, Tab_Status.Not_Started)
	testing.expect_value(t, state.current_session, proj_sess)

	mod_all := Caller{kind = .Mod, mod_id = "matrix-mod", mod_caps = {.Focus, .Run_Process, .Network, .File_Write}}
	outside_panel := Caller{kind = .Panel, tab_id = proj_tab}
	unbound_ctl := Caller{kind = .Control}
	home_ctl := Caller{kind = .Control, tab_id = ht_id}

	// (A) User is in project B: .Mod, outside .Panel, and unbound .Control MUST be refused on EVERY
	// Atlas-targeting command; current_session stays on project B and NO Atlas tab starts.
	explicit_cmds := []Command{
		Focus_Session{session = hs.id},
		Focus_Tab{tab_id = ht_id},
		New_Shell_Tab{session = hs.id},
		New_Claude_Tab{session = hs.id, harness = .Claude},
		Open_File{path = txt_file, session = hs.id},
		Markdown_Open{path = md_file, session = hs.id},
		Show_File{path = txt_file, session = hs.id},
		Browser_Open{session = hs.id, url = "https://example.com"},
		Changes_Open{session = hs.id},
		New_App_Tab{session = hs.id, argv = {"/bin/echo", "hi"}},
		Split_Pane{pane = hp0, direction = .Right},
		Focus_Pane{pane = hp0},
		Move_Tab{tab_id = restored_sh_id, pane = hp0, index = 7},
		Equalize_Panes{session = hs.id},
		Zoom_Pane{pane = hp0},
	}
	for caller_case in ([]struct{ name: string, caller: Caller }{
		{"mod", mod_all},
		{"outside_panel", outside_panel},
		{"unbound_ctl", unbound_ctl},
	}) {
		for cmd in explicit_cmds {
			r := run_command(cmd, caller_case.caller)
			testing.expectf(t, !r.ok, "%s must be refused for %s on Atlas (got ok)", caller_case.name, command_type(cmd))
			testing.expect_value(t, state.current_session, proj_sess)
			testing.expect(t, !state.home_open)
			testing.expect_value(t, hs.tabs[0].status, Tab_Status.Not_Started)
			testing.expect_value(t, hs.tabs[4].status, Tab_Status.Not_Started)
		}
	}

	// (B) Atlas's own home_bound .Control while user is in project B:
	// - Focus / shell / claude / pane commands on Atlas are REFUSED and never steal focus or start Atlas.
	home_ctl_refused := []Command{
		Focus_Session{session = hs.id},
		Focus_Tab{tab_id = ht_id},
		New_Shell_Tab{session = hs.id},
		New_Claude_Tab{session = hs.id, harness = .Claude},
		Split_Pane{pane = hp0, direction = .Right},
		Focus_Pane{pane = hp0},
		Move_Tab{tab_id = restored_sh_id, pane = hp0, index = 7},
		Equalize_Panes{session = hs.id},
		Zoom_Pane{pane = hp0},
	}
	for cmd in home_ctl_refused {
		r := run_command(cmd, home_ctl)
		testing.expectf(t, !r.ok, "home_bound ctl must be refused for %s on Atlas", command_type(cmd))
		testing.expect_value(t, state.current_session, proj_sess)
		testing.expect_value(t, hs.tabs[0].status, Tab_Status.Not_Started)
		testing.expect_value(t, hs.tabs[4].status, Tab_Status.Not_Started)
	}

	// - Content opens (Show_File, Open_File, Markdown_Open, Browser_Open, New_App_Tab) with no session
	//   open quietly INSIDE Atlas WITHOUT hijacking current_session away from project B!
	quiet_cmds := []Command{
		Show_File{path = txt_file},
		Open_File{path = txt_file},
		Markdown_Open{path = md_file},
		Browser_Open{url = "https://example.com"},
		New_App_Tab{argv = {"/bin/echo", "hi"}},
	}
	for cmd in quiet_cmds {
		r := run_command(cmd, home_ctl)
		testing.expectf(t, r.ok && r.created_id != 0, "home_bound ctl quiet %s: %s", command_type(cmd), r.error)
		tab_s, _, _ := find_tab(r.created_id)
		testing.expectf(t, tab_s != nil && tab_s.id == hs.id, "home_bound ctl %s opened in Atlas", command_type(cmd))
		testing.expect_value(t, state.current_session, proj_sess)
		testing.expect(t, !state.home_open)
		testing.expect_value(t, hs.tabs[0].status, Tab_Status.Not_Started)
		testing.expect_value(t, hs.tabs[4].status, Tab_Status.Not_Started)
	}

	// (C) User switches into Atlas (cur() == Atlas): .Mod, outside .Panel, and unbound .Control
	// calling session=0 / pane=0 / Show_No_Session MUST be refused and leave Atlas on screen!
	testing.expect(t, run_command(Set_Home{open = true}, AU_UI).ok)
	testing.expect_value(t, state.current_session, hs.id)
	implicit_cmds := []Command{
		Show_No_Session{},
		Open_File{path = txt_file},
		Markdown_Open{path = md_file},
		Changes_Open{},
		New_App_Tab{argv = {"/bin/echo", "hi"}},
		Split_Pane{pane = 0, direction = .Right},
		Focus_Pane{direction = "next"},
		Equalize_Panes{session = 0},
		Zoom_Pane{pane = 0},
	}
	for caller_case in ([]struct{ name: string, caller: Caller }{
		{"mod", mod_all},
		{"outside_panel", outside_panel},
		{"unbound_ctl", unbound_ctl},
	}) {
		for cmd in implicit_cmds {
			r := run_command(cmd, caller_case.caller)
			testing.expectf(t, !r.ok, "%s implicit %s with cur=Atlas must be refused", caller_case.name, command_type(cmd))
			testing.expect_value(t, state.current_session, hs.id)
			testing.expect(t, state.home_open)
		}
	}
	// home_bound .Control also cannot hide Atlas via Show_No_Session
	testing.expect(t, !run_command(Show_No_Session{}, home_ctl).ok, "home_bound ctl cannot Show_No_Session on Atlas")
	testing.expect_value(t, state.current_session, hs.id)

	// (D) Next_Needing_You for .Mod skips Atlas's dynamic waiting tab BEFORE choosing,
	// and cleanly jumps to the next eligible project session instead of returning HOME_CALLER_REFUSED.
	proj_sess2 := run_command(New_Chat{project_id = pid}, AU_UI).created_id
	testing.expect(t, run_command(Focus_Session{session = proj_sess}, AU_UI).ok)
	hs = home_session()
	_, sh_tab, _ := find_tab(restored_sh_id)
	if !testing.expect(t, sh_tab != nil) do return
	sh_tab.waiting = true
	sh_tab.prog.state = .Blocked
	sh_tab.prog.kind = .Permission
	sh_tab.status_since = time.Time{_nsec = 100} // earlier than proj_sess2 so Atlas sorts FIRST in needing_you!
	ps2 := find_session(proj_sess2)
	ps2.tabs[0].waiting = true
	ps2.tabs[0].prog.state = .Blocked
	ps2.tabs[0].prog.kind = .Permission
	ps2.tabs[0].status_since = time.Time{_nsec = 200}

	r_mod_nny := run_command(Next_Needing_You{}, mod_all)
	testing.expectf(t, r_mod_nny.ok, "Mod Next_Needing_You skips Atlas cleanly: %s", r_mod_nny.error)
	testing.expect_value(t, state.current_session, proj_sess2)

	// (E) Set_Unread on Atlas's pi_session_id or main Chat tab returns HOME_NOT_A_SESSION,
	// while Set_Unread on a dynamic terminal tab in Atlas still succeeds.
	testing.expect_value(t, run_command(Set_Unread{pi_session_id = hs.pi_session_id, unread = true}, AU_UI).error, HOME_NOT_A_SESSION)
	testing.expect_value(t, run_command(Set_Unread{tab_id = ht_id, unread = true}, AU_UI).error, HOME_NOT_A_SESSION)
	r_dyn_unread := run_command(Set_Unread{tab_id = restored_sh_id, unread = true}, AU_UI)
	testing.expectf(t, r_dyn_unread.ok, "Set_Unread on dynamic Atlas shell tab: %s", r_dyn_unread.error)
	testing.expect(t, sh_tab.unseen)
}

// 12. Source-scan guard: audited session/tab/pane resolver files route through caller_target_*
// rather than bypassing Atlas caller gating with unguarded find_session/find_tab/pane_find calls.
@(test)
atlas_unified_source_scan_no_unguarded_resolvers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	wd, _ := os.get_working_directory(context.temp_allocator)
	read_src :: proc(t: ^testing.T, wd, rel: string) -> string {
		path := fmt.tprintf("%s/%s", wd, rel)
		data, err := os.read_entire_file(path, context.temp_allocator)
		testing.expectf(t, err == nil, "read %s", path)
		return string(data)
	}
	section :: proc(src, start_marker, end_marker: string) -> string {
		i := strings.index(src, start_marker)
		if i < 0 do return ""
		rest := src[i:]
		if end_marker != "" {
			if j := strings.index(rest, end_marker); j >= 0 do return rest[:j]
		}
		return rest
	}
	// show_file.odin, changes.odin, app_tab_core.odin must not call raw find_session( anywhere
	for rel in ([]string{"src/core/show_file.odin", "src/core/changes.odin", "src/core/app_tab_core.odin"}) {
		src := read_src(t, wd, rel)
		testing.expectf(t, !strings.contains(src, "find_session("), "%s must use caller_target_session instead of raw find_session(", rel)
	}
	// panes_commands.odin's panes_apply must not call raw find_session(, find_tab(, or pane_find(
	panes_src := read_src(t, wd, "src/core/panes_commands.odin")
	panes_apply_src := section(panes_src, "panes_apply :: proc", "// The open session holding pane")
	testing.expect(t, panes_apply_src != "", "located panes_apply")
	for bad in ([]string{"find_session(", "find_tab(", "pane_find("}) {
		testing.expectf(t, !strings.contains(panes_apply_src, bad), "panes_apply must not call raw %s", bad)
	}
	// tabhost_route.odin's resolvers & tab_host_apply must not bypass caller_target_*
	thr_src := read_src(t, wd, "src/core/tabhost_route.odin")
	for check in ([]struct{ name, start, end: string }{
		{"tab_host_apply", "tab_host_apply :: proc", "browser_open_tab :: proc"},
		{"browser_open_session", "browser_open_session :: proc", "browser_file_check :: proc"},
		{"app_target", "app_target :: proc", "app_new_resolve :: proc"},
		{"file_open_target", "file_open_target :: proc", "no_session_for_file :: proc"},
	}) {
		body := section(thr_src, check.start, check.end)
		testing.expectf(t, body != "", "located %s", check.name)
		for bad in ([]string{"find_session(c.", "find_session(session)", "find_tab(c.", "find_tab(tab_id)"}) {
			testing.expectf(t, !strings.contains(body, bad), "tabhost_route %s must not call raw %s", check.name, bad)
		}
	}
}
