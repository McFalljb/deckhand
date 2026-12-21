package core

// The tidy project list (project_tidy.odin): temp folders, subfolders folded
// into their project, missing folders. A fake pi store under a fake HOME.
// Same rules as core_test.odin (one thread, harmless processes).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

NO_TEMP_ROOTS := [1]string{"/pd-tests-no-temp-root"}

@(private = "file")
tt_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_reset()
	home_root = ""
	temp_roots_override = NO_TEMP_ROOTS[:]
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

// One session of `cwd` in the fake store (the folder is made unless `gone`).
@(private = "file")
tt_session :: proc(home, cwd, id: string, minute: int, age: time.Duration, gone := false) {
	if !gone do os.make_directory_all(cwd)
	name, _ := strings.replace_all(strings.trim_prefix(cwd, "/"), "/", "-", context.temp_allocator)
	dir := fmt.tprintf("%s/.pi/agent/sessions/--%s--", home, name)
	os.make_directory_all(dir)
	path := fmt.tprintf("%s/2026-10-30T10-%02d-00-000Z_%s.jsonl", dir, minute, id)
	text := fmt.tprintf(`{{"type":"session","version":3,"id":"%s","cwd":"%s"}}`+"\n"+`{{"type":"message","message":{{"role":"user","content":"%s"}}}}`+"\n", id, cwd, id)
	_ = os.write_entire_file(path, transmute([]u8)text)
	t := time.time_add(time.now(), -age)
	os.change_times(path, t, t)
}

@(private = "file")
tt_git :: proc(cwd: string, file := false) {
	p := fmt.tprintf("%s/.git", cwd)
	if file do _ = os.write_entire_file(p, transmute([]u8)string("gitdir: /elsewhere\n")) // a worktree
	else do os.make_directory_all(p)
}

// The project rows as folder names (base of cwd), in order.
@(private = "file")
tt_rows :: proc() -> string {
	b := strings.builder_make(context.temp_allocator)
	for r, i in sidebar_projects() {
		if i > 0 do strings.write_string(&b, ",")
		for _ in 0 ..< r.depth do strings.write_string(&b, "+")
		if r.project == nil do fmt.sbprintf(&b, "%s/(%d)", r.name, r.kids) // a group row
		else do strings.write_string(&b, project_display(r.project^))
	}
	return strings.to_string(b)
}

@(private = "file")
tt_project :: proc(cwd: string) -> ^Project {
	for &p in state.projects do if p.group == .Projects && p.cwd == cwd do return &p
	return nil
}

@(private = "file")
tt_reason :: proc(cwd: string) -> Hide_Reason {
	for r in sidebar_projects() do if r.project != nil && r.project.cwd == cwd do return r.reason
	return .None
}

@(test)
tidy_paths :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	// whole path components
	testing.expect(t, path_within("/a/foo", "/a/foo"))
	testing.expect(t, path_within("/a/foo/b", "/a/foo"))
	testing.expect(t, path_within("/a/foo/b", "/a/foo/"))
	testing.expect(t, !path_within("/a/foobar", "/a/foo"))
	testing.expect(t, !path_within("/a", "/a/foo"))
	testing.expect(t, path_within("/x", "/"))
	testing.expect_value(t, parent_dir("/a/foo/gpt-C"), "/a/foo")
	testing.expect_value(t, parent_dir("/a"), "/")
	// the system's temp folders, $TMPDIR by its real path too
	base := tk_dir(t, "pd-tidy-tmpdir")
	real := fmt.tprintf("%s/real-tmp", base)
	link := fmt.tprintf("%s/link-tmp", base)
	os.make_directory_all(real)
	posix.symlink(strings.clone_to_cstring(real, context.temp_allocator), strings.clone_to_cstring(link, context.temp_allocator))
	old := strings.clone(os.get_env("TMPDIR", context.temp_allocator), context.temp_allocator)
	defer os.set_env("TMPDIR", old)
	os.set_env("TMPDIR", fmt.tprintf("%s/", link))
	temp_roots_override = nil
	defer temp_roots_override = NO_TEMP_ROOTS[:]
	roots := temp_roots()
	testing.expect(t, is_temp_path(fmt.tprintf("%s/run-1", link), roots), "$TMPDIR as set")
	testing.expect(t, is_temp_path(fmt.tprintf("%s/run-1", real), roots), "$TMPDIR's real path")
	// (unless TMPDIR is itself inside a system temp root: /var/folders, or /tmp as tests/unit.py sets it)
	in_root := false
	for r in ([]string{"/private/var/folders", "/var/folders", "/private/tmp/", "/tmp/"}) do in_root ||= strings.has_prefix(base, r)
	testing.expect(t, !is_temp_path(fmt.tprintf("%s/other", base), roots) || in_root, "a sibling only by a system temp root")
	for p in ([]string{"/tmp", "/tmp/x", "/private/tmp/y", "/var/folders/ab/cd/T/z", "/private/var/folders/ab"}) do testing.expectf(t, is_temp_path(p, roots), "temp: %s", p)
	// /tmp is a symlink on macOS: pi records the real path, also temp
	testing.expect(t, is_temp_path(fmt.tprintf("%s/run-1", real_path("/tmp")), roots), "the real /tmp")
	for p in ([]string{"/tmpx", "/Users/me/tmp", "/var/foldersx/a", "/private/var/db"}) do testing.expectf(t, !is_temp_path(p, roots), "not temp: %s", p)
}

// Rules 1 and 3: temp and missing folders are hidden (a reason, not the
// user's hidden list) unless pinned or open; Show hidden and the filter
// show them; a folder that comes back shows again.
@(test)
tidy_hiding :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	home := tk_dir(t, "pd-tidy-home")
	os.set_env("HOME", home)
	// Keep random ancestors out of the fuzzy label, but make the label match both leaf names.
	w := fmt.tprintf("%s/r-u-n-x-y-z-u-n-p-l-u-g-g-e-d", home)
	tmp := fmt.tprintf("%s/tmp", w)
	roots := []string{tmp}
	temp_roots_override = roots
	defer temp_roots_override = NO_TEMP_ROOTS[:]
	tt_session(home, fmt.tprintf("%s/run-xyz", tmp), "t-1", 1, time.Hour)
	tt_session(home, fmt.tprintf("%s/run-abc", tmp), "t-2", 2, time.Hour)
	gone := fmt.tprintf("%s/unplugged", w)
	// Keep the user's explicit entry for recovery, but never import a dead
	// worktree just because a harness still has a transcript there.
	tt_session(home, gone, "m-1", 1, time.Hour)
	testing.expect(t, run_command(Add_Project{cwd = gone}, {kind = .UI}).ok)
	os.remove(gone)
	stale := fmt.tprintf("%s/deleted-worktree", w)
	tt_session(home, stale, "m-2", 1, time.Hour, gone = true)
	tt_session(home, fmt.tprintf("%s/kept", w), "k-1", 1, 2 * time.Hour)
	rescan_now()
	testing.expect(t, tt_project(stale) == nil, "no project for an orphan transcript")
	for web in ([]bool{false, true}) {
		view, _ := ui_view_json(&state, "workspaces", {web = web})
		testing.expect(t, !strings.contains(view, "deleted-worktree") && !strings.contains(view, "unplugged"), "no disabled rows in the desk")
		jobs, _ := ui_view_json(&state, "jobs", {web = web})
		testing.expect(t, !strings.contains(jobs, "unplugged"), "a retained missing project is not a job owner choice")
		testing.expect(t, strings.contains(view, `"tidied":true`), "all project pickers can distinguish temporary folders")
		testing.expect_value(t, json_path(view, "can_forget_missing") == "true", caller_may({kind = .UI, web = web}, Projects_Forget_Missing{}))
	}
	testing.expect_value(t, tt_rows(), "kept")
	testing.expect_value(t, len(state.sidebar.hidden_projects), 0) // never the user's list
	// Show hidden: all, with the reason
	run_command(Set_Filter{show_hidden = true})
	testing.expect_value(t, tt_reason(fmt.tprintf("%s/run-xyz", tmp)), Hide_Reason.Temp)
	testing.expect_value(t, tt_reason(gone), Hide_Reason.Missing)
	testing.expect_value(t, tt_reason(fmt.tprintf("%s/kept", w)), Hide_Reason.None)
	run_command(Set_Hidden{cwd = fmt.tprintf("%s/kept", w), hidden = true})
	testing.expect_value(t, tt_reason(fmt.tprintf("%s/kept", w)), Hide_Reason.User)
	run_command(Set_Hidden{cwd = fmt.tprintf("%s/kept", w), hidden = false})
	run_command(Set_Filter{show_hidden = false})
	// get_state says why
	b := strings.builder_make(context.temp_allocator)
	write_state(&b, state)
	js := strings.to_string(b)
	testing.expect(t, strings.contains(js, `"hidden_reason":"temp"`) && strings.contains(js, `"hidden_reason":"missing"`) && strings.contains(js, `"tidy_projects":true`), js)
	// Start at the unique HOME folder so a long TMPDIR can't push the partial names past FILTER_MAX.
	root := strings.trim_prefix(w, parent_dir(home))
	run_command(Set_Filter{text = fmt.tprintf("%s/tmp/run-x", root)})
	testing.expect_value(t, tt_rows(), "run-xyz")
	run_command(Set_Filter{text = fmt.tprintf("%s/unplug", root)})
	testing.expect_value(t, tt_rows(), "unplugged")
	run_command(Set_Filter{text = ""})
	// pinned shows
	run_command(Set_Pinned{cwd = gone, pinned = true}, {kind = .UI})
	testing.expect_value(t, tt_rows(), "unplugged,kept")
	run_command(Set_Pinned{cwd = gone, pinned = false}, {kind = .UI})
	// open shows (and so does waiting work, which is open)
	pt := tt_project(fmt.tprintf("%s/run-abc", tmp))
	r := run_command(Open_Session_Cmd{project_id = pt.id, pi_session_id = "t-2"}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, strings.contains(tt_rows(), "run-abc"), tt_rows())
	s := find_session(r.created_id)
	run_command(Pi_Status_Update{tab_id = s.tabs[0].id, agent = .Idle, waiting = true}, {kind = .Script})
	run_command(Set_Hidden{cwd = pt.cwd, hidden = true}, {kind = .Control})
	testing.expect(t, strings.contains(tt_rows(), "run-abc"), "waiting work shows")
	run_command(Set_Hidden{cwd = pt.cwd, hidden = false})
	cr := run_command(Close_Session{session = s.id}, {kind = .Internal})
	testing.expect(t, cr.ok && len(state.open_sessions) == 0, cr.error)
	testing.expect_value(t, tt_rows(), "kept")
	// the folder comes back (a drive mounted again): shown at the next scan
	os.make_directory_all(gone)
	rescan_now()
	testing.expect_value(t, tt_rows(), "unplugged,kept")
	os.remove(gone)
	rescan_now()
	testing.expect_value(t, tt_rows(), "kept")
	// off: all saved projects shown, still no orphan transcripts
	run_command(Set_Tidy_Projects{on = false}, {kind = .UI})
	testing.expect_value(t, len(sidebar_projects()), 4)
	os.make_directory_all(stale)
	rescan_now()
	testing.expect(t, tt_project(stale) != nil, "the transcript is rediscovered when its folder returns")
	os.remove(stale)
	rescan_now()
	testing.expect(t, tt_project(stale) == nil, "a rescan drops a vanished worktree")
	testing.expect(t, run_command(Projects_Forget_Missing{}, {kind = .UI}).ok)
	view, _ := ui_view_json(&state, "workspaces", {})
	testing.expect(t, json_path(view, "can_forget_missing") != "true", "orphan transcripts alone do not offer Forget missing")
	// A file at the old path is not the return of the forgotten folder.
	assert(os.write_entire_file(gone, []u8{1}) == nil)
	rescan_now()
	testing.expect(t, tt_project(gone) == nil && forgotten_index(gone) >= 0)
	os.remove(gone)
	// saved and restored (default on is not written)
	persist_init(w)
	text := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(text, `"tidy_projects":false`), text)
	run_command(Set_Tidy_Projects{on = true}, {kind = .UI})
	testing.expect(t, !strings.contains(workspace_json(), `"tidy_projects"`), "default not saved")
	testing.expect_value(t, workspace_restore(text), "")
	testing.expect(t, state.settings.tidy_off, "restored off")
}

// The Projects tree (rule 2): every session stays in the folder it was run
// in; repositories are top-level rows, other subfolders nest under the
// nearest listed project, siblings in an unlisted folder share a group row.
@(test)
tidy_tree :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	nesting_off_for_tests = false
	defer nesting_off_for_tests = true
	// Even with ~/w/... labels the filter searches the full cwd. Put both leaf names in HOME.
	home := tk_dir(t, "pd-tidy-home-YaK-ZuLu")
	os.set_env("HOME", home)
	w := fmt.tprintf("%s/w", home)
	// github/ with two repositories and two plain folders below it
	gh := fmt.tprintf("%s/a/github", w) // (github and projects in different folders: else a group row)
	tt_session(home, gh, "gh-1", 1, 5 * time.Hour)
	for r, i in ([]string{"project1", "project2"}) {
		tt_session(home, fmt.tprintf("%s/%s", gh, r), fmt.tprintf("r%d", i), 2 + i, time.Duration(i + 1) * time.Hour)
		tt_git(fmt.tprintf("%s/%s", gh, r), file = i == 1) // a worktree counts
	}
	tt_session(home, fmt.tprintf("%s/notes", gh), "n-1", 4, 3 * time.Hour)
	tt_session(home, fmt.tprintf("%s/notes/yak", gh), "nd-1", 5, 3 * time.Hour)
	// ~/workspace/projects: listed, repositories in it, and _scratch with 12 plain folders
	ws := fmt.tprintf("%s/b/projects", w)
	tt_session(home, ws, "ws-1", 1, 20 * time.Hour)
	tt_session(home, fmt.tprintf("%s/dataloader", ws), "bt-1", 1, 21 * time.Hour)
	tt_git(fmt.tprintf("%s/dataloader", ws))
	for i in 0 ..< 12 do tt_session(home, fmt.tprintf("%s/_scratch/ev-%02d", ws, i), fmt.tprintf("ev-%d", i), 1, time.Duration(30 + i) * time.Hour)
	tt_session(home, fmt.tprintf("%s/_scratch/ev-03/zulu", ws), "gc-1", 1, 30 * time.Hour)
	// a folder deeper in _scratch whose own folder has no sessions: in the group row (its nearest row), not under projects
	tt_session(home, fmt.tprintf("%s/_scratch/run-x/gpt-check", ws), "gx-1", 1, 45 * time.Hour)
	// home is never a parent nor a group
	tt_session(home, home, "h-1", 1, 50 * time.Hour)
	tt_session(home, fmt.tprintf("%s/scratch", home), "hs-1", 1, 51 * time.Hour)
	tt_session(home, fmt.tprintf("%s/notes2", home), "hn-1", 1, 52 * time.Hour)
	rescan_now()

	pg := tt_project(gh)
	p1, p2 := tt_project(fmt.tprintf("%s/project1", gh)), tt_project(fmt.tprintf("%s/project2", gh))
	notes := tt_project(fmt.tprintf("%s/notes", gh))
	testing.expect(t, p1.parent == 0 && p1.group_dir == "" && p2.parent == 0, "repositories are top-level")
	testing.expect_value(t, notes.parent, pg.id)
	testing.expect_value(t, tt_project(fmt.tprintf("%s/notes/yak", gh)).parent, notes.id)
	for c in ([]string{fmt.tprintf("%s/scratch", home), fmt.tprintf("%s/notes2", home)}) {
		q := tt_project(c)
		testing.expectf(t, q.parent == 0 && q.group_dir == "", "%s: home is never a parent or group", c)
	}
	ev := tt_project(fmt.tprintf("%s/_scratch/ev-03", ws))
	testing.expect_value(t, ev.group_dir, fmt.tprintf("%s/_scratch", ws))
	testing.expect_value(t, tt_project(fmt.tprintf("%s/_scratch/ev-03/zulu", ws)).parent, ev.id)
	gx := tt_project(fmt.tprintf("%s/_scratch/run-x/gpt-check", ws))
	testing.expect_value(t, gx.parent, u64(0))
	testing.expect_value(t, gx.group_dir, fmt.tprintf("%s/_scratch", ws))
	testing.expect_value(t, tt_project(fmt.tprintf("%s/dataloader", ws)).parent, u64(0))
	// collapsed: the _scratch group row is inside projects (its parent project), github with "1 folder", no nested rows shown
	testing.expect_value(t, tt_rows(), fmt.tprintf("project1,project2,github,projects,dataloader,%s,scratch,notes2", filepath.base(home)))

	// every session stays in its own folder
	testing.expect(t, run_command(Select_Project{project_id = pg.id}).ok)
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "gh-1")
	testing.expect(t, !strings.contains(tt_rows(), "+notes"), "selecting a parent leaves its rows collapsed")
	testing.expect(t, run_command(Select_Project{project_id = tt_project(ws).id}).ok)
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "ws-1")

	// open the parent row: its folder shows nested; the group opens too
	testing.expect(t, run_command(Set_Row_Expanded{path = gh, expanded = true}, {kind = .UI}).ok)
	testing.expect(t, strings.contains(tt_rows(), "github,+notes,"), tt_rows())
	testing.expect(t, run_command(Set_Row_Expanded{path = fmt.tprintf("%s/_scratch", ws), expanded = true}, {kind = .UI}).ok)
	testing.expect(t, !strings.contains(tt_rows(), "_scratch"), "projects is collapsed: its group row is inside")
	testing.expect(t, run_command(Set_Row_Expanded{path = ws, expanded = true}, {kind = .UI}).ok)
	testing.expect(t, strings.contains(tt_rows(), "projects,+_scratch/(13),++ev-00,++ev-01,++ev-02,++ev-03,++ev-04"), tt_rows())

	// a nested project: its own sessions; resume runs in exactly its folder
	testing.expect(t, run_command(Select_Project{project_id = notes.id}).ok)
	testing.expect_value(t, len(state.sessions), 1)
	out := fmt.aprintf("%s/args", w)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`echo "$* CWD=$(pwd)" > '%s'; exec sleep 30`, out))
	r := run_command(Open_Session_Cmd{project_id = notes.id, pi_session_id = "n-1"}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	args := ""
	for _ in 0 ..< 200 {
		if data, err := os.read_entire_file(out, context.temp_allocator); err == nil && len(data) > 0 {
			args = strings.trim_space(string(data))
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, strings.has_suffix(args, fmt.tprintf("CWD=%s", notes.cwd)), "pi args: %q", args)
	// the parent's id does not find it: sessions never move
	testing.expect_value(t, run_command(Open_Session_Cmd{project_id = pg.id, pi_session_id = "nd-1"}, {kind = .UI}).error, "no such session in this project")

	// get_state: parent and group_dir
	b := strings.builder_make(context.temp_allocator)
	write_state(&b, state)
	js := strings.to_string(b)
	testing.expect(t, strings.contains(js, fmt.tprintf(`"parent":%d`, pg.id)) && strings.contains(js, fmt.tprintf(`"group_dir":"%s/_scratch"`, ws)) && strings.contains(js, fmt.tprintf(`"group_in":%d`, tt_project(ws).id)), js)

	// fold state is saved per path, and comes back
	persist_init(w)
	text := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(text, fmt.tprintf(`"expanded":["%s","%s/_scratch","%s"]`, gh, ws, ws)), text)
	tt_reset()
	nesting_off_for_tests = false
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	testing.expect(t, strings.contains(tt_rows(), "github,+notes,") && strings.contains(tt_rows(), "projects,+_scratch/(13),") && strings.contains(tt_rows(), "++ev-11"), tt_rows())
	testing.expect(t, run_command(Select_Project{project_id = tt_project(ws).id}).ok) // (the selected row's parents stay open)
	testing.expect(t, run_command(Set_Row_Expanded{path = gh, expanded = false}, {kind = .UI}).ok)
	testing.expect(t, !strings.contains(tt_rows(), "+notes"), tt_rows())

	// the filter searches nested rows and opens the rows above a match
	parent := parent_dir(home) // keep the unique HOME folder, not the unbounded temp path
	run_command(Set_Filter{text = fmt.tprintf("%s/_scratch/ev-03/zulu", strings.trim_prefix(ws, parent))})
	testing.expect_value(t, tt_rows(), "projects,+_scratch/(1),++ev-03,+++zulu")
	run_command(Set_Filter{text = fmt.tprintf("%s/notes/yak", strings.trim_prefix(gh, parent))})
	testing.expect_value(t, tt_rows(), "github,+notes,++yak")
	run_command(Set_Filter{text = ""})

	// added by hand or pinned: top-level, also after a restart; a hidden parent is skipped
	notes = tt_project(fmt.tprintf("%s/notes", gh)) // (the restore made a new list)
	testing.expect(t, run_command(Add_Project{cwd = notes.cwd}, {kind = .UI}).ok)
	testing.expect_value(t, tt_project(notes.cwd).parent, u64(0))
	text = strings.clone(workspace_json(), context.temp_allocator)
	tt_reset()
	nesting_off_for_tests = false
	rescan_now()
	testing.expect_value(t, workspace_restore(text), "")
	notes = tt_project(fmt.tprintf("%s/notes", gh))
	testing.expect_value(t, notes.parent, u64(0))
	testing.expect_value(t, tt_project(fmt.tprintf("%s/notes/yak", gh)).parent, notes.id)
	testing.expect(t, run_command(Set_Hidden{cwd = notes.cwd, hidden = true}, {kind = .UI}).ok)
	testing.expect_value(t, tt_project(fmt.tprintf("%s/notes/yak", gh)).parent, tt_project(gh).id) // past the hidden one: the next shown row

	// off: a flat list
	testing.expect(t, run_command(Set_Tidy_Projects{on = false}, {kind = .UI}).ok)
	for p in state.projects do testing.expectf(t, p.parent == 0 && p.group_dir == "", "%s flat", p.cwd)
}

// A group inside another group's folder,
// one hidden-parent rule for folders and groups, "N folders" counts what a
// row holds, a hidden member joins an existing group.
@(test)
tidy_tree_review2 :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	nesting_off_for_tests = false
	defer nesting_off_for_tests = true
	home := tk_dir(t, "pd-tidy-home")
	os.set_env("HOME", home)
	w := fmt.tprintf("%s/w", home)
	tt_session(home, w, "w-1", 1, 1 * time.Hour)
	ev := fmt.tprintf("%s/_scratch", w)
	tt_session(home, fmt.tprintf("%s/a", ev), "a", 2, 2 * time.Hour)
	tt_session(home, fmt.tprintf("%s/b", ev), "b", 3, 3 * time.Hour)
	tt_session(home, fmt.tprintf("%s/c", ev), "c", 4, 10 * time.Hour)
	run1 := fmt.tprintf("%s/run-1", ev) // never run in
	tt_session(home, fmt.tprintf("%s/gpt", run1), "g", 4, 4 * time.Hour)
	tt_session(home, fmt.tprintf("%s/claude", run1), "cl", 5, 5 * time.Hour)
	h := fmt.tprintf("%s/h", w) // hidden by the user: a single folder and a group inside
	tt_session(home, h, "h", 6, 6 * time.Hour)
	tt_session(home, fmt.tprintf("%s/single", h), "s", 7, 7 * time.Hour)
	tt_session(home, fmt.tprintf("%s/grp/x", h), "x", 8, 8 * time.Hour)
	tt_session(home, fmt.tprintf("%s/grp/y", h), "y", 9, 9 * time.Hour)
	rescan_now()
	testing.expect(t, run_command(Set_Hidden{cwd = h, hidden = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Hidden{cwd = fmt.tprintf("%s/c", ev), hidden = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Row_Expanded{path = w, expanded = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Row_Expanded{path = ev, expanded = true}, {kind = .UI}).ok)
	wp := tt_project(w)

	// 4. a hidden member still joins a group that exists (a and b are shown)
	testing.expect_value(t, tt_project(fmt.tprintf("%s/c", ev)).group_dir, ev)

	// 1. the run-1 group is inside the _scratch group, not beside it
	g := tt_project(fmt.tprintf("%s/gpt", run1))
	testing.expect_value(t, g.group_dir, run1)
	testing.expect_value(t, g.group_up, ev)
	testing.expect_value(t, g.group_in, u64(0))
	b := strings.builder_make(context.temp_allocator)
	write_state(&b, state)
	testing.expect(t, strings.contains(strings.to_string(b), fmt.tprintf(`"group_up":"%s"`, ev)), "get_state: group_up")
	rows := tt_rows()
	testing.expectf(t, strings.has_prefix(rows, "w,+_scratch/(4),") && strings.contains(rows, ",++run-1/(2),"), "rows: %s", rows)

	// 2. one rule past a hidden parent: the single folder and the group both go under w
	testing.expect_value(t, tt_project(fmt.tprintf("%s/single", h)).parent, wp.id)
	testing.expect_value(t, tt_project(fmt.tprintf("%s/grp/x", h)).group_in, wp.id)

	// 3. "N folders": the folders a row holds, a group's members counted (not the group as one)
	for r in sidebar_projects() {
		if r.project != nil && r.project.cwd == w do testing.expectf(t, r.kids == 7, "w holds %d (a, b, gpt, claude, single, x, y)", r.kids)
	}
}

// Nesting follows what is shown: a temp parent that opens takes its open
// temp child under it; when it closes (hidden again), the child goes back to
// the top level, not left under a hidden row that shows only to hold it.
@(test)
tidy_tree_follows_open :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	nesting_off_for_tests = false
	defer nesting_off_for_tests = true
	home := tk_dir(t, "pd-tidy-home")
	os.set_env("HOME", home)
	w := tk_dir(t, "pd-tidy-w")
	tmp := fmt.tprintf("%s/tmp", w)
	temp_roots_override = []string{tmp}
	defer temp_roots_override = NO_TEMP_ROOTS[:]
	pd, cd := fmt.tprintf("%s/run-x", tmp), fmt.tprintf("%s/run-x/sub", tmp)
	tt_session(home, pd, "p-1", 1, time.Hour)
	tt_session(home, cd, "c-1", 2, time.Hour)
	tt_session(home, fmt.tprintf("%s/kept", w), "k-1", 1, 2 * time.Hour)
	rescan_now()
	testing.expect_value(t, tt_rows(), "kept")
	cr := run_command(Open_Session_Cmd{project_id = tt_project(cd).id, pi_session_id = "c-1"}, {kind = .UI})
	testing.expect(t, cr.ok, cr.error)
	testing.expect_value(t, tt_project(cd).parent, u64(0))
	pr := run_command(Open_Session_Cmd{project_id = tt_project(pd).id, pi_session_id = "p-1"}, {kind = .UI})
	testing.expect(t, pr.ok, pr.error)
	testing.expect_value(t, tt_project(cd).parent, tt_project(pd).id) // the parent shows: the child nests
	r := run_command(Close_Session{session = pr.created_id}, {kind = .Internal})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tt_project(cd).parent, u64(0)) // hidden again: back to the top level
	testing.expect(t, !strings.contains(tt_rows(), "run-x,"), tt_rows())
	testing.expect(t, strings.contains(tt_rows(), "sub"), tt_rows())
	run_command(Close_Session{session = cr.created_id}, {kind = .Internal})
	for _, x in terms do reader_stop_and_close(x)
}

// DECKHAND_TEMP_ROOTS names the temp folders only in script mode (autotest
// running), and an empty piece is no root (it would make every path temp).
@(test)
tidy_temp_roots_env :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	temp_roots_override = nil
	defer temp_roots_override = NO_TEMP_ROOTS[:]
	old_script := strings.clone(os.get_env("DECKHAND_SCRIPT", context.temp_allocator), context.temp_allocator)
	defer os.set_env("DECKHAND_SCRIPT", old_script)
	defer os.unset_env("DECKHAND_TEMP_ROOTS")
	was := autotest_active
	defer autotest_active = was
	os.set_env("DECKHAND_TEMP_ROOTS", "/pd-a::/pd-b:")
	// not running a script: the env var (even with DECKHAND_SCRIPT set) is ignored
	autotest_active = false
	os.set_env("DECKHAND_SCRIPT", "x.txt")
	testing.expect(t, slice.contains(temp_roots(), "/tmp"), "the system's roots")
	// running a script: just the named ones, no empty piece
	autotest_active = true
	roots := temp_roots()
	testing.expectf(t, len(roots) == 2 && roots[0] == "/pd-a" && roots[1] == "/pd-b", "roots %v", roots)
	testing.expect(t, !is_temp_path("/Users/x/proj", roots), "an empty piece is no root")
}

// A project keeps its short name while the only other project with the same folder name is hidden
// (its folder is gone); the path comes back when that one is shown.
@(test)
tidy_name_ignores_hidden :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	append(&state.projects, Project{id = 1, group = .Projects, cwd = "/w/projects/app", label = "~/projects/app"})
	append(&state.projects, Project{id = 2, group = .Projects, cwd = "/w/projects/tmp/app", label = "~/projects/tmp/app", missing = true})
	testing.expect_value(t, project_display(state.projects[0]), "app")
	state.projects[1].missing = false
	testing.expect_value(t, project_display(state.projects[0]), "~/projects/app")
}

// The picker uses the supplied snapshot, including when the only missing
// project gains or loses an open session without a project list change.
@(test)
tidy_forget_available :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = tt_reset()
	s := new(State, context.temp_allocator)
	cache: Ui_View_Cache
	defer ui_view_cache_free(&cache)
	append(&s.projects, Project{id = 1, group = .Projects, cwd = "/gone", missing = true})
	for pinned in ([]bool{false, true}) {
		if pinned do append(&s.sidebar.pinned_projects, "/gone")
		for open in ([]bool{false, true, false}) {
			clear(&s.open_sessions)
			if open do append(&s.open_sessions, Open_Session{id = 2, project_id = 1})
			view, _ := ui_view_json(s, "workspaces", {cache = &cache})
			testing.expect_value(t, json_path(view, "can_forget_missing") == "true", !pinned && !open)
		}
	}
}
