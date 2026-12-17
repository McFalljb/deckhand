package core

// A tidy project list (Settings.tidy_off turns all three rules off; on by
// default). Runs after every scan and when pins, hidden items, hand-added
// projects or the setting change. Nothing on disk is touched; the user's hidden list
// is never written.
//
// Also when a project is shown or hidden otherwise (a session opened or
// closed): nesting reads what is shown.
//
// 1. Temp folders: a project whose cwd is in a temp folder ($TMPDIR and its
//    real path, /tmp, /private/tmp, /var/folders, /private/var/folders) is
//    hidden ("temp") unless pinned, open or waiting. Show hidden lists it;
//    filter text that matches it finds it (a missing one too); so does
//    the palette.
// 2. Rows nest; sessions never move. Every session belongs to exactly the
//    folder it was run in: a project row lists only its own sessions.
//    - A git repository's root or worktree (.git folder or file), a project
//      added by hand and a pinned one are always top-level rows.
//    - Group rows: two or more other listed folders, not hidden, whose folder is not a
//      listed project (and not home or /) show inside a group row for that
//      folder (~/code/projects/_scratch: its name, a count, no
//      sessions).
//    - One rule places every other row, folder or group: under the row
//      above it (whole path components: /a/foo is not in /a/foobar), the
//      deepest of a listed project that is shown (hidden ones are skipped;
//      never home or /) and a group row's folder; top-level with none.
//      A folder: nested under the project (`parent`) or in the group
//      (`group_dir`; _scratch/run-1/gpt when run-1 has no sessions). A
//      group row: under the project (`group_in`: _scratch under
//      ~/code/projects when that is listed) or inside the other group
//      row (`group_up`: _scratch/run-1 inside _scratch).
//    Parent and group rows start collapsed; their fold state is saved per
//    path (Sidebar.expanded). The filter expands rows to show its matches;
//    the selected project's row is always reachable.
// 3. Missing folders: a project whose folder is gone is hidden ("folder
//    missing") unless pinned, open or waiting; back when the folder is
//    (the next scan sees it). A derived reason, never the user's hidden.
//
// Remove missing projects (projects_forget_missing) goes further: those
// projects leave the list (Settings.forgotten_projects; Show hidden does not
// list them) until their folder is back. It deletes nothing on disk.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"

// Why a project row is hidden (Show hidden shows it with this tag).
Hide_Reason :: enum {
	None,
	User, // hidden by the user (state.sidebar.hidden_projects)
	Temp, // rule 1
	Missing, // rule 3
}

HIDE_REASON_NAMES := [Hide_Reason]string {
	.None    = "",
	.User    = "user",
	.Temp    = "temp",
	.Missing = "missing",
}

// The row tag of a hidden project.
HIDE_REASON_TAGS := [Hide_Reason]string {
	.None    = "",
	.User    = "hidden",
	.Temp    = "temp",
	.Missing = "folder missing",
}

// Tests of other things keep a flat list (their fixtures are sibling
// folders in $TMPDIR, which would make a group row); the tree tests clear it.
nesting_off_for_tests: bool

// Tests set this instead of the system's temp folders (their fixtures live
// in $TMPDIR); nil = the system's.
temp_roots_override: []string

// The temp folders (temp allocator).
temp_roots :: proc() -> []string {
	if temp_roots_override != nil do return temp_roots_override
	// Scenes (a script running) whose fake HOME sits in /tmp, for a short
	// path, name the temp folders instead: DECKHAND_TEMP_ROOTS, ':'-separated
	// (empty pieces dropped: "" would make every path temp).
	if autotest_active {
		named := make([dynamic]string, context.temp_allocator)
		for r in strings.split(hook_env(.Temp_Roots), ":", context.temp_allocator) do if r != "" do append(&named, r)
		if len(named) > 0 do return named[:]
	}
	out := make([dynamic]string, context.temp_allocator)
	if t := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"); t != "" {
		append(&out, t)
		if r := real_path(t); r != t do append(&out, r)
	}
	append(&out, "/tmp", "/private/tmp", "/var/folders", "/private/var/folders")
	return out[:]
}

// Whether path is root or inside it, by whole path components.
path_within :: proc(path, root: string) -> bool {
	r := strings.trim_right(root, "/")
	if r == "" do return strings.has_prefix(path, "/") // root is "/"
	if !strings.has_prefix(path, r) do return false
	return len(path) == len(r) || path[len(r)] == '/'
}

is_temp_path :: proc(path: string, roots: []string) -> bool {
	for r in roots do if path_within(path, r) do return true
	return false
}

// A repository's root or a worktree (.git is a folder or a file).
is_repo_root :: proc(cwd: string) -> bool {
	p, _ := filepath.join({cwd, ".git"}, context.temp_allocator)
	return os.exists(p)
}

// Whether a session of the project is open.
project_open :: proc(snapshot: ^State, id: u64) -> bool {
	for &s in snapshot.open_sessions do if !s.home && s.project_id == id do return true
	return false
}

// Why a project row is hidden; .None = shown. Pinned or open beat the
// automatic reasons (waiting work: sidebar_projects).
project_hide_reason :: proc(p: Project, snapshot: ^State = nil) -> Hide_Reason {
	s := snapshot != nil ? snapshot : &state
	if list_index(s.sidebar.hidden_projects[:], p.cwd) >= 0 do return .User
	if s.settings.tidy_off || !(p.temp || p.missing) do return .None
	if list_index(s.sidebar.pinned_projects[:], p.cwd) >= 0 || project_open(s, p.id) do return .None
	return p.temp ? .Temp : .Missing
}

// Snapshot eligibility only. Waiting work belongs to an open session.
// The command rechecks the folder and waiting status before removing anything.
project_forget_candidate :: proc(s: ^State, p: Project) -> bool {
	return p.group == .Projects && p.machine == 0 && p.cwd != "" &&
	       list_index(s.sidebar.pinned_projects[:], p.cwd) < 0 && !project_open(s, p.id)
}

// Remove missing projects: the forgettable projects (cwds: only those; empty: all) leave the list
// and are remembered in Settings.forgotten_projects, so a rescan leaves them out too while the
// folder is missing (projects_drop_forgotten).
projects_forget_missing :: proc(cwds: []string) -> (Result, bool) {
	removed := 0
	forgotten := make(map[string]bool, context.temp_allocator)
	for i := len(state.projects) - 1; i >= 0; i -= 1 {
		p := state.projects[i]
		if !project_forget_candidate(&state, p) || os.is_dir(p.cwd) || project_status(p.id) == .Waiting do continue
		if len(cwds) > 0 && !slice.contains(cwds, p.cwd) do continue
		if forgotten_index(p.cwd) < 0 do append(&state.settings.forgotten_projects, Forgotten_Project{cwd = strings.clone(p.cwd), name = strings.clone(p.name), by_hand = p.by_hand, added = p.added})
		forgotten[p.cwd] = true
		ordered_remove(&state.projects, i)
		removed += 1
	}
	if removed > 0 do project_harness_forget(forgotten)
	if removed > 0 && find_project(state.selected_project) == nil {
		// the selected one went: the first project's sessions instead (as apply_scan)
		state.selected_project = 0
		clear(&state.sessions)
		for q in state.projects do if q.group == .Projects && q.machine == 0 {
			state.selected_project = q.id
			if q.dir != "" do scan_sessions(q)
			break
		}
		claude_disk_rescan()
	}
	return {ok = true, data = fmt.tprintf(`{{"ok":true,"removed":%d}}`, removed)}, removed > 0
}

// After a scan (apply_scan) or a restore: forgotten projects whose folder is back are no longer
// forgotten and are listed as they were: the scan's row (it found sessions there) gets the user's
// name, by_hand and added; one it did not find comes back when added by hand or named (as apply_scan
// keeps such a row). The rest stay out of the list while their folder is missing (one with an open
// tab stays). New strings are context.allocator's (the list's).
projects_drop_forgotten :: proc(list: ^[dynamic]Project) {
	fp := &state.settings.forgotten_projects
	for i := len(fp) - 1; i >= 0; i -= 1 {
		f := fp[i]
		if !os.is_dir(f.cwd) do continue
		row: ^Project
		for &p in list do if p.group == .Projects && p.machine == 0 && p.cwd == f.cwd {
			row = &p
			break
		}
		if row != nil {
			if row.name == "" && f.name != "" do row.name = strings.clone(f.name)
			if f.by_hand do row.by_hand = true
			if row.added == {} do row.added = f.added
		} else if f.by_hand || f.name != "" {
			cwd := strings.clone(f.cwd)
			inject_at(list, 0, Project{id = new_id(), cwd = cwd, label = short_label(cwd), name = strings.clone(f.name), added = f.added, by_hand = f.by_hand, repo = is_repo_root(cwd)})
		}
		forgotten_project_free(f)
		ordered_remove(fp, i)
	}
	if len(fp) == 0 do return
	for i := len(list) - 1; i >= 0; i -= 1 {
		p := list[i]
		if p.group != .Projects || p.machine != 0 || forgotten_index(p.cwd) < 0 || os.is_dir(p.cwd) || project_open(&state, p.id) do continue
		ordered_remove(list, i)
	}
}

// Where cwd is in Settings.forgotten_projects; -1 = not there.
forgotten_index :: proc(cwd: string) -> int {
	for f, i in state.settings.forgotten_projects do if f.cwd == cwd do return i
	return -1
}

forgotten_project_free :: proc(f: Forgotten_Project) {
	delete(f.cwd)
	delete(f.name)
}

// The folder holding path: a slice of it ("/a/b" -> "/a"; "/a" -> "/").
parent_dir :: proc(path: string) -> string {
	p := strings.trim_right(path, "/")
	i := strings.last_index_byte(p, '/')
	if i <= 0 do return "/"
	return p[:i]
}

// Which projects are shown when the rules last ran (tidy_shown_sig): nesting
// skips hidden rows, so a project shown or hidden by something else (a
// session opened or closed: run_command) runs them again.
tidy_shown: u64

// A hash of the projects' ids and whether each is shown.
tidy_shown_sig :: proc() -> u64 {
	h: u64 = 0xcbf29ce484222325
	for p in state.projects {
		if p.group != .Projects do continue
		h = (h ~ (p.id << 1 | u64(project_hide_reason(p) == .None))) * 0x100000001b3
	}
	return h
}

// Applies the rules to state.projects: temp, parent, group_dir (see the
// top of the file). The selected project's sessions are not touched: every
// project lists only its own.
projects_tidy :: proc() {
	on := !state.settings.tidy_off
	roots := temp_roots()
	for &p in state.projects {
		p.parent, p.group_dir, p.group_in, p.group_up = 0, "", 0, ""
		p.temp = on && p.group == .Projects && p.machine == 0 && is_temp_path(p.cwd, roots)
	}
	tidy_shown = tidy_shown_sig()
	if !on || nesting_off_for_tests do return
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	home_real := home != "" ? real_path(home) : ""
	never :: proc(dir, home, home_real: string) -> bool {
		d := strings.trim_right(dir, "/")
		return d == "" || d == home || d == home_real
	}
	// a nestable row: not a repository, not added by hand, not pinned
	nestable :: proc(p: Project) -> bool {
		return p.group == .Projects && p.machine == 0 && !p.repo && !p.by_hand && project_pinned(p) < 0 // another machine's: its own rows
	}
	listed :: proc(dir: string) -> bool {
		for q in state.projects do if q.group == .Projects && q.machine == 0 && q.cwd == dir do return true
		return false
	}
	// group rows first: 2+ nestable listed folders that are not hidden, in a
	// folder that is no project (a hidden one joins a group that exists)
	groups := make([dynamic]string, context.temp_allocator)
	for &p in state.projects {
		if !nestable(p) do continue
		d := parent_dir(p.cwd)
		if never(d, home, home_real) || listed(d) do continue
		n := 0
		for q in state.projects do if nestable(q) && parent_dir(q.cwd) == d && project_hide_reason(q) == .None do n += 1 // shown ones only
		if n < 2 do continue
		p.group_dir = d
		if !slice.contains(groups[:], d) do append(&groups, d)
	}
	// the row above a path: the deepest of a listed project that is shown
	// (hidden ones are skipped; never home or /) and a group row's folder;
	// (-1, "") = none (top level)
	above :: proc(path: string, groups: []string, home, home_real: string) -> (proj: int, group: string) {
		proj = -1
		for q, j in state.projects {
			if q.group != .Projects || q.machine != 0 || q.cwd == path || !path_within(path, q.cwd) || never(q.cwd, home, home_real) || project_hide_reason(q) != .None do continue
			if proj < 0 || len(q.cwd) > len(state.projects[proj].cwd) do proj = j
		}
		for g in groups do if g != path && path_within(path, g) && len(g) > len(group) do group = g
		if group != "" && proj >= 0 && len(state.projects[proj].cwd) > len(group) do group = ""
		if group != "" do proj = -1
		return
	}
	// every other nestable folder: under the row above it (in a group: a
	// folder of the group's that has no row, _scratch/run-1/gpt)
	for &p in state.projects {
		if !nestable(p) || p.group_dir != "" do continue
		j, group := above(p.cwd, groups[:], home, home_real)
		if group != "" do p.group_dir = group
		else if j >= 0 do p.parent = state.projects[j].id
	}
	// a group row: under the row above its folder (a project, or another
	// group row: _scratch/run-1 inside _scratch); its members carry it
	for d in groups {
		j, group := above(d, groups[:], home, home_real)
		for &p in state.projects do if p.group_dir == d {
			p.group_up = group
			p.group_in = j >= 0 ? state.projects[j].id : 0
		}
	}
}
