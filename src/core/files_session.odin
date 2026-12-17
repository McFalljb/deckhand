package core

// A project's Files session: the files the user opened in the project with no session of it on
// screen, as tabs, with no agent (Session_Agent.Files). Promotion can give one project several
// sessions; restore combines their tabs by project (read_files_sessions). Nothing runs in
// it (terminals, browser, app and agent tabs are refused: the session holder never holds one of
// its tabs), it has no main tab (any tab closes; the last one closes the session), and it is
// saved by the project's folder ("files_sessions", persist.odin) so its file tabs come back.
//
// Who makes one: only the user, at this window or in a paired browser's Files tree (the ui
// caller, never over a hub link); scripts, agents and other machines' cores keep the refusal
// (no_session_for_file). Opening goes by the file's project: a file of another project than the
// Files session on screen opens in that project's Files session (made if needed).

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:time"

Open_Workspace :: struct {path: string `cmd:"log=len,full"`}
Forget_Workspace :: struct {path: string `cmd:"log=len,full"`}
RECENT_FOLDERS_MAX :: 12
WORKSPACE_MISSING :: "This folder or file is missing. Reconnect the volume or choose another location."

// A folder only acquires a Files session when its first document opens. The
// session has no project id until the user explicitly promotes the folder.
files_ad_hoc :: proc(s: ^Open_Session) -> bool {
	return s != nil && s.agent == .Files && s.machine == 0 && s.project_id == 0
}

files_workspace :: proc(s: ^State) -> string {
	if s.current_session == 0 {
		if s.files.standalone && len(s.files.recent_folders) > 0 do return s.files.recent_folders[0]
	} else do for &os in s.open_sessions do if os.id == s.current_session && files_ad_hoc(&os) do return os.cwd
	return ""
}

workspace_resolve :: proc(path: string) -> (real: string, kind: Path_Kind, why: string) {
	if !filepath.is_abs(path) || one_line(path, context.temp_allocator) != path do return "", .Missing, "Choose an absolute folder or file path"
	incomplete := false
	real = fs_real_resolve(path, context.temp_allocator, &incomplete)
	if incomplete do return "", .Missing, "Cannot resolve the workspace path"
	kind = path_kind(real)
	if kind == .Other do return "", kind, "Choose a folder or regular file"
	return
}

// The current local session has first claim, even within a nested project.
file_owner :: proc(s: ^Open_Session, path: string) -> (^Open_Session, ^Project) {
	if s != nil && session_holds_file(s, path) do return s, nil
	return nil, file_project(path)
}

workspace_owner :: proc(real: string, kind: Path_Kind) -> (^Open_Session, ^Project) {
	cs := cur() // excludes sessions on other machines
	s, p := file_owner(cs, real)
	if s != nil || p != nil do return s, p
	if hs := home_session(); hs != nil {
		if session_holds_file(hs, real) do return hs, nil
	} else if kind == .File && cs != nil && home_holds_file(real) {
		// No Atlas session to show. Keep the legacy Open_File target.
		return cs, nil
	}
	return nil, nil
}

// Only unclaimed paths need a new local root. A filename is not a root.
workspace_path :: proc(real: string, kind: Path_Kind) -> (root, why: string) {
	root = kind == .File ? filepath.dir(real) : real
	home := os.get_env("HOME", context.temp_allocator)
	if root == "/" || (home != "" && within(fs_real(home), root)) do return "", "Choose a folder below your home folder or another workspace"
	if fs_credential_named(root) do return "", CREDENTIAL_REFUSED
	if err := account_holding_why(root); err != "" do return "", err
	if fs_credential_place(root) do return "", CREDENTIAL_PLACE_REFUSED
	if kind == .Missing do return root, WORKSPACE_MISSING
	return
}

// Command/test invariant, never run during a projection (file_project resolves paths).
files_workspace_check :: proc() {
	f := viewport_mac_files()
	assert(!quiet_home_focus)
	assert(!f.standalone || len(f.recent_folders) > 0)
	for root in f.recent_folders do assert(file_project(root) == nil)
	for root in f.missing_folders do assert(list_index(f.recent_folders[:], root) >= 0 && file_project(root) == nil)
	for &s in state.open_sessions do if files_ad_hoc(&s) do assert(file_project(s.cwd) == nil)
}

// A project may take ownership by registration, checkout selection or
// reappearing on disk. The checkout is shared; local history belongs to the Mac.
workspace_reconcile :: proc(p: ^Project) {
	mac := viewport_mac_files()
	root := fs_real(p.cwd)
	checkout := files_root_for(root)
	owns :: proc(path, root, checkout: string) -> bool {
		real := fs_real(path)
		return within(real, root) || within(real, checkout)
	}
	if mac.standalone && owns(mac.recent_folders[0], root, checkout) do mac.standalone = false
	#reverse for path in mac.recent_folders do if owns(path, root, checkout) do forget_workspace(path)
	for &s in state.open_sessions do if files_ad_hoc(&s) && owns(s.cwd, root, checkout) do s.project_id = p.id
}

forget_workspace :: proc(root: string, clear_tree := false) {
	f := viewport_mac_files()
	if clear_tree do for fr, i in f.expanded do if fr.root == root {
		for d in fr.dirs do delete(d)
		delete(fr.dirs)
		delete(fr.root)
		ordered_remove(&f.expanded, i)
		files_state_gen += 1
		break
	}
	if data, ok := persist.offline_files[root]; ok {
		delete_key(&persist.offline_files, root)
		delete(data)
	}
	list_remove(&f.missing_folders, root)
	list_remove(&f.recent_folders, root)
}

remember_workspace :: proc(root: string, missing := false) {
	f := viewport_mac_files()
	recent := &f.recent_folders
	forget_workspace(root)
	inject_at(recent, 0, strings.clone(root))
	if missing do append(&f.missing_folders, strings.clone(root))
	if len(recent) > RECENT_FOLDERS_MAX do forget_workspace(recent[RECENT_FOLDERS_MAX], clear_tree = true)
	assert(len(recent) <= RECENT_FOLDERS_MAX && recent[0] == root)
}

// Only the focus call is quiet. A late file reply carries its own bit;
// an explicit Open Atlas while it is pending can still start pi.
@(private)
quiet_home_focus: bool

@(private)
focus_file_session :: proc(id: u64, caller: Caller, quiet_home: bool, ide := true) -> bool {
	old := quiet_home_focus
	quiet_home_focus = quiet_home
	defer quiet_home_focus = old
	if !focus_session(id, caller) do return false
	reveal_tab_set(cur(), ide, caller) // the mode that shows the file's set (ide_tab)
	return true
}

open_workspace :: proc(c: Open_Workspace, caller: Caller, request_id: u64) -> (Result, bool) {
	real, kind, why := workspace_resolve(c.path)
	if why != "" do return fail(why), false
	s: ^Open_Session
	p: ^Project
	if kind != .Missing {
		if settings_credential(c.path) do return fail(CREDENTIAL_REFUSED), false
		if kind == .File && !tab_host_up() do return no_window(), false
		s, p = workspace_owner(real, kind)
	}
	quiet_home := s != nil && s.home
	if s == nil && p == nil {
		root, err := workspace_path(real, kind)
		if err != "" do return fail(err), false
		mac := viewport_mac_files()
		if !mac.standalone && !files_ad_hoc(cur()) do mac.back_session = state.current_session
		if data, ok := persist.offline_files[root]; ok do restore_offline_files(root, data)
		remember_workspace(root)
		files := files_session_of(0, root)
		focus_session(files != nil ? files.id : 0, caller)
		mac.standalone = files == nil
	} else if quiet_home && s.id != state.current_session {
		// If focus is refused, Open_File below still uses the current session.
		quiet_home = focus_file_session(s.id, caller, true)
	} else if s != nil && s.project_id != 0 && s.project_id != state.selected_project {
		if project := find_project(s.project_id); project != nil do select_project(project^)
	} else if p != nil {
		if p.id != state.selected_project do select_project(p^)
		viewport_mac_files().standalone = false
		if kind == .Dir {
			files := files_session_of(p.id)
			focus_session(files != nil ? files.id : 0, caller)
		}
	}
	state.focus_widget = ""
	// Atlas's own document opens on Atlas's page, in its strip (it has no IDE view: session_has_ide);
	// its folders still browse in the Files tree
	if s == nil || session_has_ide(s) || kind != .File do files_apply(Set_Left_Tab{tab = .Files, keep_layout = true}, caller)
	if kind == .File {
		r, _ := tab_host_apply(Open_File{path = real}, caller, request_id, quiet_home = quiet_home)
		return r, true
	}
	return {ok = true}, true
}

// Which the Files tree shows: what the user did last, showing a session (it shows that session's
// folder) or selecting a project in the sidebar (that project's, while a session of another
// project stays on screen). Seen from State as it changes (the current session and when it was
// last shown, the selected project), by this process alone: not in State, not on the wire, not
// saved; a relaunch starts on the session again.
@(private = "file")
files_follow: struct {
	session:    u64,
	shown_at:   i64,
	project:    u64,
	by_project: bool,
}

// The user clicked the selected project's row again (ui_sidebar.odin): the tree shows it, while
// a session of another project stays on screen. This window's alone, as files_follow.
files_tree_pick_project :: proc() {
	if cs := cur(); cs != nil do files_tree_follows_session(cs) // seen first, so this is the latest
	files_follow.by_project = true
}

// True: the Files tree shows cs's folder (cs on screen); false: the selected project's.
files_tree_follows_session :: proc(cs: ^Open_Session) -> bool {
	f := &files_follow
	if cs.id != f.session || cs.shown_at != f.shown_at {
		f.session, f.shown_at, f.project, f.by_project = cs.id, cs.shown_at, state.selected_project, false
	} else if state.selected_project != f.project {
		f.project, f.by_project = state.selected_project, true
	}
	if !f.by_project do return true
	p := find_project(state.selected_project)
	if p == nil || p.machine != 0 || p.group != .Projects do return true
	return cs.project_id == p.id // its own project: the session's folder (a worktree's checkout)
}

// The name the Files tab's header gives the folder it shows: its project's, as the sidebar names
// it, else the folder's.
files_tree_name :: proc() -> string {
	base := files_base()
	if base == "" do return ""
	if cs := cur(); cs != nil && cs.home && files_tree_follows_session(cs) {
		if hf := home_files_dir(); hf != "" && base == fs_real(hf) do return agent_name()
	}
	if p := file_project(strings.concatenate({base, "/x"}, context.temp_allocator)); p != nil do return project_display(p^)
	return filepath.base(base)
}

// At most this many Files sessions, and file tabs in each, come back from the saved workspace.
FILES_SESSIONS_MAX :: 64
FILES_TABS_MAX :: 64

// s holds file p: inside its folder, its project's, or the folder its project's Files tree shows
// (a checkout). A file a nested project or a worktree inside it also holds stays in s.
// For Atlas (s.home), files inside s.cwd, home_atlas_dir(), home_files_dir(), folder_of(.Atlas),
// or notes_root() also stay in Atlas.
session_holds_file :: proc(s: ^Open_Session, p: string) -> bool {
	rp := fs_real(p)
	if s.cwd != "" && within(rp, fs_real(s.cwd)) do return true // no folder: none of it
	if s.home && home_holds_file(rp) do return true
	if proj := find_project(s.project_id); proj != nil && proj.machine == 0 {
		root := fs_real(proj.cwd)
		if within(rp, root) || within(rp, files_root_for(root)) do return true
	}
	return false
}

@(private = "file")
home_holds_file :: proc(rp: string) -> bool {
	if ad := home_atlas_dir(); ad != "" && within(rp, fs_real(ad)) do return true
	if hf := home_files_dir(); hf != "" && within(rp, fs_real(hf)) do return true
	if fa := folder_of(.Atlas); fa != "" && within(rp, fs_real(fa)) do return true
	if nr := notes_root(); nr != "" && within(rp, fs_real(nr)) do return true
	return false
}

// The user's open may make a project's Files session.
files_session_may_create :: proc(caller: Caller) -> bool {
	return caller.kind == .UI && !caller_from_hub(caller)
}

// The local project a file is in: its folder, or the checkout its Files tree shows (the deepest
// project when they nest); nil = none (or a relative path).
file_project :: proc(path: string) -> ^Project {
	if !filepath.is_abs(path) do return nil
	rp := fs_real(path)
	best: ^Project
	best_n := 0
	for &p in state.projects {
		if p.group != .Projects || p.machine != 0 || p.missing do continue
		root := fs_real(p.cwd)
		at := within(rp, root) ? len(root) : 0
		if at == 0 do if co := files_root_for(root); co != root && within(rp, co) do at = len(co)
		if at > best_n do best, best_n = &p, at
	}
	return best
}

// The project's Files session, nil = none.
files_session_of :: proc(project_id: u64, folder := "") -> ^Open_Session {
	for &s in state.open_sessions do if s.agent == .Files && s.machine == 0 && s.project_id == project_id && (project_id != 0 || s.cwd == folder) do return &s
	return nil
}

// The project's Files session, made (empty, not current) when there is none.
files_session_ensure :: proc(p: ^Project) -> ^Open_Session {
	if s := files_session_of(p.id, p.cwd); s != nil do return s
	// no pane until its first tab (pane_add_tab makes it): a session without panes is whole
	s := Open_Session{id = new_id(), agent = .Files, project_id = p.id, cwd = strings.clone(p.cwd)}
	append(&state.open_sessions, s)
	files_made[s.id] = time.tick_now()
	res := &state.open_sessions[len(state.open_sessions) - 1]
	emit_session_opened(res)
	return res
}

// When each Files session was made or last given an open, until it has a tab (files_sessions_sweep),
// and the opens of each on their way to the window (an answer still to come).
@(private = "file")
files_made: map[u64]time.Tick
@(private = "file")
files_pending: map[u64]int

// An open of a file into s is on its way to the window (s a Files session): s is not closed or
// swept for being empty before its answer (files_open_end).
files_open_begin :: proc(s: ^Open_Session) {
	if s == nil || s.agent != .Files do return
	files_pending[s.id] += 1
	files_made[s.id] = time.tick_now()
}

// An open of a file into Files session id is on its way.
files_open_pending :: proc(id: u64) -> bool {return files_pending[id] > 0}

// Its answer came: true when no other open of that session is on its way.
files_open_end :: proc(id: u64) -> bool {
	n, ok := files_pending[id]
	if !ok do return true
	if n <= 1 {
		delete_key(&files_pending, id)
		return true
	}
	files_pending[id] = n - 1
	return false
}

FILES_SWEEP_AFTER :: 30 * time.Second

// A Files session made for a file the window never opened (its answer did not come: the window
// went, or the request was dropped) closes: one left without tabs a while after it was made.
// Run from the core's tick (core_loop.odin).
files_sessions_sweep :: proc(after := FILES_SWEEP_AFTER) {
	if len(files_made) == 0 do return
	gone := make([dynamic]u64, context.temp_allocator)
	empty := make([dynamic]u64, context.temp_allocator)
	for id, at in files_made {
		s := find_session(id)
		stale := time.tick_since(at) >= after
		if s == nil || stale do delete_key(&files_pending, id) // gone, or answers that never came (the window went): forgotten
		switch {
		case s == nil:          append(&gone, id)
		case len(s.tabs) > 0:   if !files_open_pending(id) do append(&gone, id) // its file came: nothing to sweep
		case stale:             append(&gone, id); append(&empty, id)
		}
	}
	for id in gone do delete_key(&files_made, id)
	for id in empty do if files_session_close_if_empty(id, {kind = .Internal}) do window_state_changed()
}

// Why s cannot hold what (a terminal, a browser tab, …): "" = it can (not a Files session).
files_only_refusal :: proc(s: ^Open_Session, what: string) -> string {
	if s == nil || s.agent != .Files do return ""
	name := "this project"
	if p := find_project(s.project_id); p != nil do name = project_display(p^) // as the sidebar names it
	return fmt.tprintf("Start a session in %s for %s", name, what)
}

// The session's main tab (pi's, or a Claude-only session's Claude tab: its first), 0 = none (a
// Files session's tabs are all files).
session_main_tab :: proc(s: ^Open_Session) -> u64 {
	if s == nil || s.agent == .Files || len(s.tabs) == 0 do return 0
	return s.tabs[0].id
}

// How many of s.tabs come before any other tab (the main tab stays first): 1, or 0 for a Files
// session.
session_main_count :: proc(s: ^Open_Session) -> int {
	return s.agent == .Files ? 0 : min(1, len(s.tabs))
}

// How many leading tabs of s are pinned (stay at the front of s.tabs, in order, and cannot be
// closed): counts leading t.pinned tabs, with minimum session_main_count(s).
session_pinned_count :: proc(s: ^Open_Session) -> int {
	if s == nil do return 0
	n := 0
	for t in s.tabs {
		if !t.pinned do break
		n += 1
	}
	return max(n, session_main_count(s))
}

// A saved file tab comes back when the normal open rules still allow it: a regular file, never an
// agent's sign-ins, inside the project (or the checkout its Files tree shows).
files_restore_ok :: proc(p: ^Project, path: string) -> bool {
	if !filepath.is_abs(path) || settings_credential(path) do return false
	if path_kind(path) != .File do return false
	rp := fs_real(path)
	if settings_credential(rp) do return false
	root := fs_real(p.cwd)
	return within(rp, root) || p.id != 0 && within(rp, files_root_for(root))
}

// One saved Files session back (persist.odin): its project's, with the tabs that still pass
// files_restore_ok, not started (they open when it is shown). nil = nothing came back.
files_session_restore :: proc(p: ^Project, tabs: []Restore_Tab, layout: Restore_Layout = {}) -> ^Open_Session {
	if p == nil || p.machine != 0 || files_session_of(p.id, p.cwd) != nil || !os.is_dir(p.cwd) do return nil
	keep := make([dynamic]Restore_Tab, context.temp_allocator)
	for rt in tabs {
		if rt.kind != .Editor && rt.kind != .Markdown do continue
		if files_restore_ok(p, rt.cwd) do append(&keep, rt)
	}
	if len(keep) == 0 do return nil
	s := Open_Session{id = new_id(), agent = .Files, project_id = p.id, cwd = strings.clone(p.cwd), restored = true}
	restore_tabs(&s, keep[:], ide_layout = layout)
	if len(s.tabs) == 0 {
		session_panes_free(&s)
		delete(s.tabs)
		delete(s.cwd)
		return nil
	}
	if s.active_tab == 0 do session_show_tab(&s, s.tabs[0].id)
	append(&state.open_sessions, s)
	res := &state.open_sessions[len(state.open_sessions) - 1]
	emit_session_opened(res)
	return res
}
