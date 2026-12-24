package core

// The Files tab through the command layer: the tree model (lazy listings,
// folders first in natural order, expand/collapse, ignored and dotfiles,
// git codes), virtualisation bounds, preview tabs, and file commands seen
// by the tree (rename, delete with confirmation, outside changes). No
// window: the session is made by hand, as in editor_test.odin.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"

// A clean State with one open session in a fresh temp folder that is also a
// project. Returns the folder (real path).
@(private = "file")
fsetup :: proc() -> string {
	context.allocator = runtime.heap_allocator()
	context.allocator = tk_reset()
	files_refresh()
	files_state_gen += 1
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-files-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir := fs_real(made, context.allocator)
	ensure(strings.contains(dir, "/deckhand-files-test-") && os.is_directory(dir), "files tests: no temp folder")
	append(&state.projects, Project{id = new_id(), cwd = dir, label = "proj"})
	s := Open_Session{id = new_id(), pi_session_id = strings.clone("f-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	fs_trash_fn = proc(path: string) -> bool {return os.rename(path, fmt.tprintf("%s.trashed", path)) == nil}
	return dir
}

@(private = "file")
fwrite :: proc(dir, name, text: string) {
	p, _ := filepath.join({dir, name}, context.temp_allocator)
	os.make_directory_all(filepath.dir(p))
	_ = os.write_entire_file(p, transmute([]u8)text)
}

@(private = "file")
tree :: proc() -> string {return files_rows_text(files_rows(files_root()))}

@(private = "file")
wait_git :: proc() {
	for _ in 0 ..< 1000 {
		inbox_drain()
		busy := false
		for s in fs_model.status do if s.loading do busy = true
		if !busy do return
		time.sleep(5 * time.Millisecond)
	}
}

@(private = "file")
age_fs_timers :: proc(by: time.Duration) {
	for &s in fs_model.status do if s.started != {} do s.started = time.tick_add(s.started, -by)
	for _, &fl in fs_model.files do if fl.last != {} do fl.last = time.tick_add(fl.last, -by)
}

@(test)
files_tree_sort_expand_collapse :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a10.txt", "")
	fwrite(dir, "a2.txt", "")
	fwrite(dir, "B.txt", "")
	fwrite(dir, ".env.example", "")
	fwrite(dir, "zdir/inner/deep.txt", "")
	fwrite(dir, "Adir/x.txt", "")
	testing.expect_value(t, files_root(), dir)
	// folders first, then natural, case-insensitive order; dotfiles listed
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// expand (relative to the session's folder), twice is a no-op
	r := run_command(Files_Expand{path = "zdir", expanded = true}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, run_command(Files_Expand{path = "zdir", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, run_command(Files_Expand{path = "zdir/inner", expanded = true}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir/\n  inner/\n    deep.txt\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// collapsing a parent keeps the child's state for next time
	testing.expect(t, run_command(Files_Expand{path = "zdir", expanded = false}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	testing.expect(t, run_command(Files_Expand{path = "zdir", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, strings.contains(tree(), "    deep.txt"))
	// state: per root, relative paths
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.root"), dir)
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.dirs.#"), "2")
	// collapse all
	testing.expect(t, run_command(Files_Collapse_All{root = dir}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// reveal: the folders above open, the row is selected
	testing.expect(t, run_command(Files_Reveal{path = "zdir/inner/deep.txt"}, {kind = .Script}).ok)
	testing.expect(t, strings.contains(tree(), "    deep.txt"))
	testing.expect_value(t, files_ui.cursor, fmt.tprintf("%s/zdir/inner/deep.txt", dir))
	// refused: a file, outside every project, .git
	testing.expect_value(t, run_command(Files_Expand{path = "a2.txt", expanded = true}, {kind = .Script}).error, "not a folder")
	testing.expect_value(t, run_command(Files_Expand{path = "/tmp", expanded = true}, {kind = .Script}).error, "only inside a project folder")
	// the left tab
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, {kind = .Script}).ok)
	testing.expect_value(t, json_path(state_json(), "layout.left_tab"), "files")
	// natural order
	testing.expect(t, fs_name_less("a2", "a10") && !fs_name_less("a10", "a2"))
	testing.expect(t, fs_name_less("file", "File2") && fs_name_less("x01", "x2") && fs_name_less("Abc", "abd"))
}

@(test)
files_tree_git_ignored_and_changes :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := git_run(dir, "init", "-q"); !ok do return // no git: nothing to check
	fwrite(dir, ".gitignore", "node_modules/\n*.log\n")
	fwrite(dir, "mod.txt", "one\n")
	fwrite(dir, "same.txt", "x\n")
	fwrite(dir, "src/a.c", "int a;\n")
	git_run(dir, "add", ".")
	git_run(dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "x")
	fwrite(dir, "mod.txt", "two\n")
	fwrite(dir, "new.txt", "")
	fwrite(dir, "staged.txt", "")
	git_run(dir, "add", "staged.txt")
	fwrite(dir, "debug.log", "")
	fwrite(dir, "node_modules/pkg/index.js", "")
	rows := files_rows(dir)
	wait_git()
	code :: proc(rows: []Files_Row, name: string) -> string {
		for r in rows do if r.name == name do return files_git_letter(fs_git_code_cached(r.path, r.kind == .Dir), r.kind == .Dir)
		return "<none>"
	}
	ignored :: proc(rows: []Files_Row, name: string) -> bool {
		for r in rows do if r.name == name do return r.ignored
		return false
	}
	rows = files_rows(dir)
	testing.expect_value(t, code(rows, "mod.txt"), "M")
	testing.expect_value(t, code(rows, "new.txt"), "U")
	testing.expect_value(t, code(rows, "staged.txt"), "A")
	testing.expect_value(t, code(rows, "same.txt"), "")
	testing.expect_value(t, code(rows, "src"), "")
	// ignored entries are listed, marked; .git is not
	testing.expect(t, ignored(rows, "node_modules") && ignored(rows, "debug.log") && !ignored(rows, "src"))
	testing.expect(t, !strings.contains(files_rows_text(rows), ".git\n"))
	// inside an ignored folder everything is ignored (git is not asked)
	testing.expect(t, run_command(Files_Expand{path = "node_modules", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, run_command(Files_Expand{path = "node_modules/pkg", expanded = true}, {kind = .Script}).ok)
	rows = files_rows(dir)
	testing.expect(t, ignored(rows, "pkg") && ignored(rows, "index.js"))
	// a changed file in an expanded folder marks the folder's git code
	fwrite(dir, "src/a.c", "int b;\n")
	fs_model_changed(fmt.tprintf("%s/src/a.c", dir)) // as the watcher reports it
	testing.expect(t, run_command(Files_Expand{path = "src", expanded = true}, {kind = .Script}).ok)
	rows = files_rows(dir)
	code(rows, "src") // drawing a row asks for a fresh status (a worker; runs are FS_STATUS_GAP apart)
	wait_git()
	age_fs_timers(FS_STATUS_GAP + time.Millisecond)
	fs_model_tick()
	wait_git()
	testing.expect_value(t, code(rows, "src"), "•")
	testing.expect_value(t, code(rows, "a.c"), "M")
	// a file made outside shows up once the watcher reports it; expansion stays
	fwrite(dir, "src/b.c", "")
	before := files_rows_text(files_rows(dir))
	testing.expect(t, !strings.contains(before, "b.c"))
	fs_model_changed(fmt.tprintf("%s/src/b.c", dir))
	after := files_rows_text(files_rows(dir))
	testing.expect(t, strings.contains(after, "  b.c\n"), after)
	testing.expect(t, strings.contains(after, "src/\n"), after)
	// list_dir over the wire: ignored only when asked
	r := run_command(List_Dir{path = ".", ignored = true}, {kind = .Script})
	testing.expect(t, r.ok && strings.contains(r.data, `"name":"debug.log","kind":"file","ignored":true`), r.data)
	r = run_command(List_Dir{path = "."}, {kind = .Script})
	testing.expect(t, r.ok && !strings.contains(r.data, "debug.log"), r.data)
}

@(test)
files_rename_and_delete_through_commands :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "d/old.txt", "x")
	testing.expect(t, run_command(Files_Expand{path = "d", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  old.txt\n")
	// new file and folder (the tree's buttons): seen at once
	testing.expect(t, run_command(Create_File{path = fmt.tprintf("%s/d/new.txt", dir)}, {kind = .UI}).ok)
	testing.expect(t, run_command(Create_Dir{path = fmt.tprintf("%s/d/sub", dir)}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  old.txt\n")
	// rename (the inline field): the row follows
	testing.expect(t, run_command(Rename_Path{from = "d/old.txt", to = "d/renamed.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  renamed.txt\n")
	// delete asks the user first, then goes to the Trash (a fake here)
	r := run_command(Delete_Path{path = fmt.tprintf("%s/d/new.txt", dir)}, {kind = .UI})
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  renamed.txt\n")
	tok := state.pending_confirmations[0].token
	testing.expect(t, run_command(Delete_Path{path = fmt.tprintf("%s/d/new.txt", dir), confirm = tok}, {kind = .UI}).ok)
	testing.expect(t, os.exists(fmt.tprintf("%s/d/new.txt.trashed", dir)))
	testing.expect(t, strings.contains(tree(), "new.txt.trashed")) // the fake trash renames in place
	testing.expect(t, !strings.contains(tree(), "  new.txt\n"))
	// renaming a folder that is expanded: it stays open under its new name, and so does the selection
	files_select(fmt.tprintf("%s/d/sub", dir))
	testing.expect(t, run_command(Rename_Path{from = "d", to = "e"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "e/\n  sub\n  new.txt.trashed\n  renamed.txt\n")
	testing.expect_value(t, files_ui.cursor, fmt.tprintf("%s/e/sub", dir))
}

@(test)
files_preview_tabs :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a.txt", "a\n")
	fwrite(dir, "b.txt", "b\n")
	fwrite(dir, "c.txt", "c\n")
	s := &state.open_sessions[0]
	preview :: proc(s: ^Open_Session, i: int) -> bool {return i < len(s.tabs) && s.tabs[i].kind.(Editor_Tab).preview}
	// a single click: a preview tab
	ra := run_command(Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, ra.ok, ra.error)
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect(t, preview(s, 1))
	testing.expect_value(t, json_path(state_json(), "open_sessions.0.tabs.1.preview"), "true")
	// the next preview replaces it, in the same place
	rb := run_command(Open_File{path = "b.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect_value(t, s.tabs[1].title, "b.txt")
	testing.expect_value(t, s.active_tab, rb.created_id)
	testing.expect(t, ra.created_id not_in tk_win.views)
	// a preview of a file already open only focuses it
	testing.expect_value(t, run_command(Open_File{path = "b.txt", preview = true}, {kind = .UI}).created_id, rb.created_id)
	// the user edited it: the window keeps the tab
	tk_window_dirty(rb.created_id, fmt.tprintf("%s/b.txt", dir))
	testing.expect(t, run_command(Keep_Tab{tab_id = rb.created_id}, {kind = .UI}).ok)
	testing.expect(t, !preview(s, 1))
	// now a preview opens beside it
	rc := run_command(Open_File{path = "c.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 3)
	testing.expect(t, preview(s, 2))
	// double-click / Enter (open for good) keeps the preview tab
	testing.expect_value(t, run_command(Open_File{path = "c.txt"}, {kind = .UI}).created_id, rc.created_id)
	testing.expect(t, !preview(s, 2))
	// keep_tab
	rd := run_command(Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, preview(s, 3))
	testing.expect(t, run_command(Keep_Tab{tab_id = rd.created_id}, {kind = .Script}).ok)
	testing.expect(t, !preview(s, 3))
	testing.expect_value(t, run_command(Keep_Tab{tab_id = s.tabs[0].id}, {kind = .Script}).error, "no such editor tab")
}

@(test)
files_virtualisation_bounds :: proc(t: ^testing.T) {
	// 10,000 rows of 24 px in a 600 px list: 26 rows laid out at most
	first, last, sc := files_visible(10_000, 0, 600, 24)
	testing.expect_value(t, first, 0)
	testing.expect_value(t, last, 26)
	testing.expect_value(t, sc, 0)
	first, last, sc = files_visible(10_000, 120_000, 600, 24)
	testing.expect_value(t, first, 5000)
	testing.expect_value(t, last, 5026)
	// past the end: clamped so the last row sits at the bottom
	first, last, sc = files_visible(10_000, 1e9, 600, 24)
	testing.expect_value(t, sc, f32(10_000 * 24 - 600))
	testing.expect_value(t, last, 10_000)
	testing.expect(t, last - first <= 26)
	// fewer rows than the list holds: no scrolling
	first, last, sc = files_visible(5, 300, 600, 24)
	testing.expect_value(t, first, 0)
	testing.expect_value(t, last, 5)
	testing.expect_value(t, sc, 0)
	first, last, _ = files_visible(0, 0, 600, 24)
	testing.expect_value(t, last, 0)
}

@(test)
files_big_folder :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	os.make_directory_all(fmt.tprintf("%s/big", dir))
	for i in 0 ..< 10_000 {
		f, err := os.open(fmt.tprintf("%s/big/f%d.txt", dir, i), {.Write, .Create}, os.Permissions_Default_File)
		if err == nil do os.close(f)
	}
	t0 := time.tick_now()
	testing.expect(t, run_command(Files_Expand{path = "big", expanded = true}, {kind = .Script}).ok)
	rows := files_rows(dir)
	ms := time.duration_milliseconds(time.tick_since(t0))
	testing.expect_value(t, len(rows), 10_001)
	testing.expect_value(t, rows[1].name, "f0.txt")
	testing.expect_value(t, rows[3].name, "f2.txt") // natural order
	testing.expect_value(t, rows[10_000].name, "f9999.txt")
	// rows are cached: asking again returns the cached slice without relisting or rebuilding
	relists0 := fs_stats.relists
	builds0 := tree_view().builds
	t1 := time.tick_now()
	rows2 := files_rows(dir)
	again := time.duration_milliseconds(time.tick_since(t1))
	fmt.printf("files_big_folder: 10k entries listed and laid out flat in %.1f ms, cached %.3f ms\n", ms, again)
	testing.expect_value(t, fs_stats.relists, relists0)
	testing.expect_value(t, tree_view().builds, builds0)
	testing.expect(t, len(rows2) == len(rows) && raw_data(rows2) == raw_data(rows), "cached rows slice reused")
}

@(test)
files_expansion_is_saved :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a/b/c.txt", "")
	fwrite(dir, "gone/x.txt", "")
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, {kind = .UI}).ok)
	testing.expect(t, run_command(Files_Reveal{path = "a/b/c.txt"}, {kind = .UI}).ok)
	testing.expect(t, run_command(Files_Expand{path = "gone", expanded = true}, {kind = .UI}).ok)
	testing.expect(t, run_command(Set_Files_Filter{text = "c"}, {kind = .UI}).ok)
	text := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(text, `"left_tab":"files"`), text)
	testing.expect(t, !strings.contains(text, `"filter"`), "the filter is not saved")
	os.remove(fmt.tprintf("%s/gone/x.txt", dir))
	os.remove(fmt.tprintf("%s/gone", dir))
	// a fresh start with the same project: the tab and the folders come back (gone ones dropped)
	state = State{layout = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT}}
	testing.expect_value(t, workspace_restore(text), "")
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.root"), dir)
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.dirs.#"), "2")
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.dirs.0"), "a")
	testing.expect_value(t, json_path(state_json(), "files.expanded.0.dirs.1"), "a/b")
}

// FSEvents flags as the watcher reports them
@(private = "file")
FSE_MODIFIED :: u32(0x1000 | 0x10000) // ItemModified | ItemIsFile
@(private = "file")
FSE_CREATED :: u32(0x100 | 0x10000) // ItemCreated | ItemIsFile

@(private = "file")
git_commit_all :: proc(dir: string) -> bool {
	if _, ok := git_run(dir, "init", "-q"); !ok do return false
	git_run(dir, "add", ".")
	git_run(dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "x")
	return true
}

@(test)
files_burst_content_changes_do_not_relist :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "src/a.c", "int a;\n")
	testing.expect(t, run_command(Files_Expand{path = "src", expanded = true}, {kind = .Script}).ok)
	files_rows(dir)
	base := fs_stats.relists
	// a build rewriting a file 50 times: the folder's entries did not change
	for _ in 0 ..< 50 {
		fs_model_changed(fmt.tprintf("%s/src/a.c", dir), FSE_MODIFIED)
		files_rows(dir)
	}
	testing.expectf(t, fs_stats.relists == base, "content changes relisted %d times", fs_stats.relists - base)
	// a new file is a change of entries: listed again, once
	fwrite(dir, "src/b.c", "")
	fs_model_changed(fmt.tprintf("%s/src/b.c", dir), FSE_CREATED)
	testing.expect(t, strings.contains(files_rows_text(files_rows(dir)), "  b.c\n"))
	testing.expect_value(t, fs_stats.relists, base + 1)
}

@(test)
files_burst_git_status_is_rate_limited :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, ".gitignore", "node_modules/\n")
	fwrite(dir, "a.c", "int a;\n")
	fwrite(dir, "node_modules/x.js", "")
	if !git_commit_all(dir) do return
	a := fmt.tprintf("%s/a.c", dir)
	files_rows(dir) // registers the repository, lists node_modules as ignored
	wait_git()
	base := fs_stats.status_runs
	// a repository that keeps changing: git status is not restarted back to back
	for i in 0 ..< 30 {
		fwrite(dir, "a.c", fmt.tprintf("int a%d;\n", i))
		fs_model_changed(a, FSE_MODIFIED)
		fs_git_code_cached(a, false) // a draw asks for the codes
		wait_git()
	}
	testing.expectf(t, fs_stats.status_runs - base <= 1, "git status ran %d times for 30 quick changes", fs_stats.status_runs - base)
	// later, the held-back run happens: the codes catch up
	age_fs_timers(FS_STATUS_GAP + time.Millisecond)
	fs_model_tick()
	wait_git()
	testing.expect_value(t, fs_git_code_cached(a, false), " M")
	// changes under .git/objects or in an ignored folder do not make the status stale
	age_fs_timers(FS_STATUS_GAP + time.Millisecond)
	fs_model_tick()
	wait_git()
	runs := fs_stats.status_runs
	fs_model_changed(fmt.tprintf("%s/.git/objects/ab/cdef", dir), FSE_CREATED)
	fs_model_changed(fmt.tprintf("%s/node_modules/x.js", dir), FSE_MODIFIED)
	fs_git_code_cached(a, false)
	wait_git()
	testing.expect_value(t, fs_stats.status_runs, runs)
}

@(test)
files_burst_file_list_refreshes_off_the_main_thread :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "src/a.c", "")
	if !git_commit_all(dir) do return
	testing.expect(t, run_command(Set_Files_Filter{text = ".c"}, {kind = .UI}).ok)
	files_rows(dir)
	base := fs_stats.list_runs_sync
	// new files during a build: the list is kept, no git ls-files on the main thread
	for i in 0 ..< 20 {
		fwrite(dir, fmt.tprintf("src/f%d.c", i), "")
		fs_model_changed(fmt.tprintf("%s/src/f%d.c", dir, i), FSE_CREATED)
		files_rows(dir)
	}
	testing.expectf(t, fs_stats.list_runs_sync == base, "git ls-files ran %d times on the main thread", fs_stats.list_runs_sync - base)
	testing.expect(t, len(fs_project_files(dir)) > 0, "the old list stays meanwhile")
	// at most about once a second, on a worker: then the new files show
	// (earlier tests' folders may still have stale lists; only this folder's refresh is counted)
	for root, &fl in fs_model.files do if root != dir do fl.stale = false
	age_fs_timers(FS_LIST_GAP + time.Millisecond)
	async := fs_stats.list_runs_async
	fs_model_tick()
	for _ in 0 ..< 1000 {
		inbox_drain()
		if !fs_list_loading(dir) do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, fs_stats.list_runs_async, async + 1)
	testing.expect(t, strings.contains(files_rows_text(files_rows(dir)), "src/f19.c"), files_rows_text(files_rows(dir)))
}

// A symlink to a folder is a folder in the tree and opens in place, wherever
// it points: outside the project (its own entries show under the link), or
// inside it (the link opens, not the folder it points at).
@(test)
files_symlinked_folders_open :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "real/r.txt", "")
	out := fmt.tprintf("%s-outside", dir)
	fwrite(out, "o.txt", "")
	defer os.remove_all(out)
	testing.expect(t, os.symlink(out, fmt.tprintf("%s/out-link", dir)) == nil)
	testing.expect(t, os.symlink(fmt.tprintf("%s/real", dir), fmt.tprintf("%s/in-link", dir)) == nil)
	testing.expect_value(t, tree(), "in-link\nout-link\nreal\n")
	r := run_command(Files_Expand{path = "out-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link\nout-link/\n  o.txt\nreal\n")
	testing.expect(t, files_is_open(fmt.tprintf("%s/out-link", dir)))
	r = run_command(Files_Expand{path = "in-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nout-link/\n  o.txt\nreal\n")
	testing.expect(t, files_is_open(fmt.tprintf("%s/in-link", dir)) && !files_is_open(fmt.tprintf("%s/real", dir)))
	// and closes again
	testing.expect(t, run_command(Files_Expand{path = "out-link", expanded = false}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nout-link\nreal\n")
}

// A folder of the tree that is itself a known folder (another project, or
// a session's worktree inside this project) opens like any other, and so
// do the folders below it.
@(test)
files_nested_project_folders_open :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "sub/inner/x.txt", "")
	append(&state.projects, Project{id = new_id(), cwd = strings.clone(fmt.tprintf("%s/sub", dir)), label = "sub"})
	testing.expect_value(t, tree(), "sub\n")
	r := run_command(Files_Expand{path = "sub", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "sub/\n  inner\n")
	testing.expect(t, files_is_open(fmt.tprintf("%s/sub", dir)))
	r = run_command(Files_Expand{path = "sub/inner", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "sub/\n  inner/\n    x.txt\n")
	testing.expect(t, files_is_open(fmt.tprintf("%s/sub/inner", dir)))
	// reveal opens the folders above, nested known folder included (sub's own
	// "inner" closed too, so only reveal can open it)
	testing.expect(t, run_command(Files_Expand{path = "sub/inner", expanded = false}, {kind = .UI}).ok)
	testing.expect(t, run_command(Files_Collapse_All{root = dir}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "sub\n")
	testing.expect(t, run_command(Files_Reveal{path = "sub/inner/x.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "sub/\n  inner/\n    x.txt\n")
}

// A folder that cannot be listed never looks empty: its open row is
// followed by a row that says why, and Retry lists it again.
@(test)
files_unlistable_folder_says_why :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "locked/secret.txt", "")
	locked := fmt.tprintf("%s/locked", dir)
	testing.expect(t, os.chmod(locked, {}) == nil)
	defer os.chmod(locked, os.Permissions_Default_Directory)
	r := run_command(Files_Expand{path = "locked", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	rows := files_rows(dir)
	testing.expect_value(t, len(rows), 2)
	if len(rows) == 2 {
		testing.expect_value(t, rows[1].depth, 1)
		testing.expect(t, strings.contains(rows[1].error, "ermission denied"), rows[1].error)
		testing.expect_value(t, rows[1].path, locked)
	}
	testing.expect_value(t, tree(), "locked/\n  ! Can't open: permission denied\n")
	// fixed outside, then Retry: listed again
	testing.expect(t, os.chmod(locked, os.Permissions_Default_Directory) == nil)
	files_retry(locked)
	testing.expect_value(t, tree(), "locked/\n  secret.txt\n")
}

// The listing message for an opendir error: macOS privacy (EPERM) points at
// System Settings; other errors say what they are.
@(test)
files_list_error_messages :: proc(t: ^testing.T) {
	testing.expect(t, strings.contains(fs_list_error_text(.EPERM), "Privacy & Security"))
	testing.expect_value(t, fs_list_error_text(.EACCES), "Can't open: permission denied")
	testing.expect(t, strings.has_prefix(fs_list_error_text(.ENOTDIR), "Can't open: "))
}

// A folder that can be read but not searched (r--): its names list even
// though no entry can be stat'ed (os.read_all_directory gives up on the
// first entry it cannot stat, so one bad entry emptied the whole folder).
@(test)
files_listing_survives_entries_that_cannot_be_statted :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "ronly/a.txt", "")
	fwrite(dir, "ronly/d/x.txt", "")
	ronly := fmt.tprintf("%s/ronly", dir)
	testing.expect(t, os.chmod(ronly, {.Read_User}) == nil)
	defer os.chmod(ronly, os.Permissions_Default_Directory)
	entries, err := fs_read_dir(ronly)
	testing.expect_value(t, err, "")
	testing.expect_value(t, len(entries), 2)
	if len(entries) == 2 {
		testing.expect_value(t, entries[0].name, "d")
		testing.expect_value(t, entries[0].kind, Fs_Kind.Dir)
		testing.expect_value(t, entries[1].name, "a.txt")
	}
}

// A project that is not a repository, with folders that are their own
// repositories (and one that is not): every one of them opens, and so do
// the folders below them. The same inside a project that is a repository.
@(test)
files_nested_repositories_open :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "golf/src/main.c", "")
	fwrite(dir, "handmade/code/h.c", "")
	fwrite(dir, "plain/p.txt", "")
	for r in ([]string{"golf", "handmade"}) {
		if _, ok := git_run(fmt.tprintf("%s/%s", dir, r), "init", "-q"); !ok do return // no git
	}
	testing.expect_value(t, tree(), "golf\nhandmade\nplain\n")
	for name in ([]string{"golf", "handmade", "plain"}) {
		r := run_command(Files_Expand{path = name, expanded = true}, {kind = .UI})
		testing.expect(t, r.ok, r.error)
	}
	testing.expect_value(t, tree(), "golf/\n  src\nhandmade/\n  code\nplain/\n  p.txt\n")
	testing.expect(t, run_command(Files_Expand{path = "golf/src", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "golf/\n  src/\n    main.c\nhandmade/\n  code\nplain/\n  p.txt\n")
	// the project itself a repository too
	if _, ok := git_run(dir, "init", "-q"); !ok do return
	files_refresh()
	testing.expect(t, strings.contains(tree(), "handmade/\n  code\n"), tree())
}

// A symlinked folder open in place is listed again when something changes
// in it: the change is reported by its real path.
@(test)
files_symlinked_folder_follows_changes :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "real/r.txt", "")
	testing.expect(t, os.symlink(fmt.tprintf("%s/real", dir), fmt.tprintf("%s/in-link", dir)) == nil)
	testing.expect(t, run_command(Files_Expand{path = "in-link", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nreal\n")
	r := run_command(Create_File{path = fmt.tprintf("%s/in-link/x.txt", dir)}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\n  x.txt\nreal\n")
}

// Only the user's own clicks open a symlinked folder that leads out of the
// project; the control socket and scripts keep the real-path boundary.
@(test)
files_expand_through_links_is_ui_only :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	out := fmt.tprintf("%s-outside", dir)
	fwrite(out, "o.txt", "")
	defer os.remove_all(out)
	testing.expect(t, os.symlink(out, fmt.tprintf("%s/out-link", dir)) == nil)
	testing.expect_value(t, run_command(Files_Expand{path = "out-link", expanded = true}, {kind = .Control}).error, "only inside a project folder")
	testing.expect_value(t, run_command(Files_Expand{path = "out-link", expanded = true}, {kind = .Script}).error, "only inside a project folder")
	testing.expect_value(t, tree(), "out-link\n")
	r := run_command(Files_Expand{path = "out-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "out-link/\n  o.txt\n")
}

// list_dir (agents) names the folder it could not list, in plain words;
// the Files tab's row and the window's Explorer have the user-facing wording.
@(test)
files_list_dir_error_names_the_path :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "locked/s.txt", "")
	locked := fmt.tprintf("%s/locked", dir)
	testing.expect(t, os.chmod(locked, {}) == nil)
	defer os.chmod(locked, os.Permissions_Default_Directory)
	_, err := fs_list_json("locked", {kind = .Script})
	testing.expect(t, strings.contains(err, locked) && strings.contains(err, "ermission denied"), err)
	testing.expect(t, !strings.contains(err, "Can't open"), err)
	_, shown := fs_list_json("locked", {kind = .UI})
	testing.expect_value(t, shown, "Can't open: permission denied")
}

// The header's eye: ignored files show dimmed by default; hidden, they leave the tree and the
// selection (nothing the user cannot see is trashed or moved), and the choice is saved.
@(test)
files_hide_ignored_rows_and_selection :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := git_run(dir, "init", "-q"); !ok do return // no git: nothing to check
	fwrite(dir, ".gitignore", "build/\n*.log\n")
	fwrite(dir, "a.txt", "")
	fwrite(dir, "debug.log", "")
	fwrite(dir, "build/out.bin", "")
	testing.expect(t, run_command(Files_Expand{path = "build", expanded = true}, {kind = .UI}).ok)
	files_rows(dir)
	wait_git() // which rows are ignored is git's answer
	testing.expect_value(t, tree(), "build/\n  out.bin\n.gitignore\na.txt\ndebug.log\n") // shown by default
	testing.expect(t, !state.files.hide_ignored)
	// a selection holding shown and ignored rows, the cursor on an ignored one
	v := tree_view()
	a, log, out := fmt.tprintf("%s/a.txt", dir), fmt.tprintf("%s/debug.log", dir), fmt.tprintf("%s/build/out.bin", dir)
	files_select_in(v, out)
	files_sel_set(v, {a, log, out})
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	testing.expect(t, state.files.hide_ignored)
	testing.expect_value(t, tree(), ".gitignore\na.txt\n")
	testing.expect(t, files_sel_has(v, a), "a shown row stays selected")
	testing.expect(t, !files_sel_has(v, log) && !files_sel_has(v, out), "hidden rows leave the selection")
	testing.expect(t, v.cursor != out && v.cursor != log && v.anchor != out, v.cursor)
	sel := files_sel_paths(v, files_rows(dir))
	testing.expect(t, len(sel) == 1 && sel[0] == a)
	// saved, and in get_state
	testing.expect_value(t, json_path(state_json(), "files.hide_ignored"), "true")
	saved := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(saved, `"hide_ignored":true`), "saved")
	// the window's replica gets it
	rep: State
	testing.expect_value(t, replica_apply(&rep, state_full_json(&state)), "")
	testing.expect(t, rep.files.hide_ignored, "replicated")
	replica_free(&rep, runtime.heap_allocator())
	// shown again: dimmed rows back, the folder still open
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = false}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "build/\n  out.bin\n.gitignore\na.txt\ndebug.log\n")
	// the window's own preference (scripts, agents and browsers are refused: tests/authority/matrix.golden)
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	// and restored from the saved workspace
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = false}, {kind = .UI}).ok)
	testing.expect_value(t, workspace_restore(saved), "")
	testing.expect(t, state.files.hide_ignored, "restored")
	state.files.hide_ignored = false
}

// "N more…" counts only rows that would show: hidden ignored entries are not in it.
@(test)
files_hide_ignored_more_count :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := git_run(dir, "init", "-q"); !ok do return
	defer state.files.hide_ignored = false
	dir_max := FILES_DIR_MAX
	when TEST_HOOKS {
		test_files_dir_max = 50
		defer test_files_dir_max = 0
		dir_max = 50
	}
	fwrite(dir, ".gitignore", "*.log\n")
	for i in 0 ..< dir_max + 5 do fwrite(dir, fmt.tprintf("big/f%05d.txt", i), "")
	for i in 0 ..< 7 do fwrite(dir, fmt.tprintf("big/z%d.log", i), "")
	testing.expect(t, run_command(Files_Expand{path = "big", expanded = true}, {kind = .UI}).ok)
	more :: proc(rows: []Files_Row) -> int {
		for r in rows do if r.more > 0 do return r.more
		return 0
	}
	testing.expect_value(t, more(files_rows(dir)), 5 + 7) // shown: the .log files are rows
	testing.expect(t, run_command(Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	testing.expect_value(t, more(files_rows(dir)), 5)
}

// An explicit workspace must never turn into a registered project, a shared
// filesystem root, or an agent session. Promotion is the existing Add Project.
@(test)
files_open_workspace :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects = {}
	state.open_sessions, state.current_session = {}, 0
	me := Caller{kind = .UI}
	open :: proc(path: string, caller: Caller) -> Result {
		cmd, why := parse_command(fmt.tprintf(`{{"type":"open_workspace","path":%q}}`, path), context.temp_allocator)
		if why != "" do return {error = why}
		return run_command(cmd, caller)
	}
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Script}, {kind = .Control}}) {
		testing.expect(t, !open(dir, caller).ok)
	}
	for path in ([]string{"/", os.get_env("HOME", context.temp_allocator), "relative", fmt.tprintf("%s/missing", dir)}) do testing.expect(t, !open(path, me).ok)
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions)
	for i in 0 ..< 14 {
		root := fmt.tprintf("%s/test-%d", dir, i)
		fwrite(root, "example.txt", "Hello")
		if r := open(root, me); !testing.expect(t, r.ok, r.error) do return
		testing.expect_value(t, uv_files_root(&state), root)
		testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	}
	root := fmt.tprintf("%s/test-5", dir)
	path := fmt.tprintf("%s/example.txt", root)
	r := open(path, me)
	if !testing.expect(t, r.ok && cur() != nil, r.error) do return
	testing.expect_value(t, len(state.projects), 0)
	testing.expect_value(t, cur().agent, Session_Agent.Files)
	testing.expect_value(t, cur().project_id, u64(0))
	testing.expect_value(t, cur().cwd, root)
	testing.expect_value(t, len(cur().tabs), 1)
	testing.expect(t, open(root, me).ok)
	testing.expect_value(t, len(cur().tabs), 1)
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Script}}) {
		_, _, err := fs_check(path, caller)
		testing.expect(t, err != "")
	}
	_, _, err := fs_check(path, me)
	testing.expect_value(t, err, "")
	sessions, _ := ui_view_json(&state, "sessions", {})
	testing.expect_value(t, json_path(sessions, "open.#"), "0")
	for web in ([]bool{false, true}) {
		ws, _ := ui_view_json(&state, "workspaces", {web = web})
		testing.expect_value(t, json_path(ws, "recent_folders.#"), "12")
		testing.expect_value(t, json_path(ws, "recent_folders.0.label"), "test-5")
		testing.expect_value(t, strings.contains(ws, root), !web)
	}
	saved := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, run_command(Add_Project{cwd = root}, me).ok)
	testing.expect_value(t, len(state.projects), 1)
	testing.expect_value(t, cur().project_id, state.projects[0].id)
	ws, _ := ui_view_json(&state, "workspaces", {})
	testing.expect_value(t, json_path(ws, "recent_folders.#"), "11")
	state = {}
	testing.expect_value(t, workspace_restore(saved), "")
	files_workspace_check()
	ws, _ = ui_view_json(&state, "workspaces", {})
	testing.expect_value(t, json_path(ws, "recent_folders.#"), "12")
	testing.expect_value(t, json_path(ws, "recent_folders.0.path"), root)
	testing.expect_value(t, len(state.projects), 0)
}

@(test)
files_project_tabs :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "draft.txt", "draft")
	agent := cur().active_tab
	me := Caller{kind = .UI}
	testing.expect(t, run_command(Set_Files_Filter{text = "needle"}, me).ok)
	for tab in ([]string{"files", "jobs", "tools", "project_settings", "files", "sessions"}) {
		cmd, why := parse_command(fmt.tprintf(`{{"type":"set_left_tab","tab":%q,"keep_layout":true}}`, tab), context.temp_allocator)
		if !testing.expect_value(t, why, "") do return
		testing.expect(t, run_command(cmd, me).ok)
		testing.expect_value(t, state.files.filter, "needle")
		testing.expect_value(t, json_path(state_json(), "layout.left_tab"), tab)
	}
	opened := run_command(Open_File{path = "draft.txt"}, me)
	if !testing.expect(t, opened.ok, opened.error) do return
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
	for tab in ([]Left_Tab{.Sessions, .Files, .Tools, .Jobs, .Sessions}) {
		testing.expect(t, run_command(Set_Left_Tab{tab = tab}, me).ok)
		testing.expect_value(t, cur().active_tab, tab == .Sessions ? agent : opened.created_id)
		if tab == .Sessions {
			status, _ := ui_view_json(&state, "status", {})
			testing.expect_value(t, json_path(status, "active_tab"), fmt.tprint(agent))
			strip := pane_strip(cur(), focused_pane())
			testing.expect(t, len(strip) == 1 && strip[0] == agent)
		}
	}
}

// The picker, Quick Open and a Finder drop all send open_workspace. The
// deepest project owns an alias when the current session does not hold it.
@(test)
files_workspace_in_project :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	me := Caller{kind = .UI}
	session, project := state.current_session, cur().project_id
	agent := cur().active_tab
	root := fmt.tprintf("%s/inner", dir)
	alias := fmt.tprintf("%s/alias", dir)
	fwrite(root, "src/lib/main.c", "hello")
	testing.expect(t, os.symlink(root, alias) == nil)
	for nested in ([]bool{false, true}) {
		if nested {
			r := run_command(Add_Project{cwd = root}, me)
			if !testing.expect(t, r.ok, r.error) do return
			project = r.created_id
		}
		for suffix in ([]string{"/src/lib", "/src/lib/main.c"}) {
			if nested do testing.expect(t, run_command(Show_No_Session{}, me).ok)
			else do testing.expect(t, run_command(Focus_Session{session = session}, me).ok)
			r := run_command(Open_Workspace{path = fmt.tprintf("%s%s", alias, suffix)}, me)
			if !testing.expect(t, r.ok, r.error) do return
			testing.expect_value(t, state.layout.left_tab, Left_Tab.Files)
			testing.expect_value(t, state.selected_project, project)
			testing.expect_value(t, len(state.files.recent_folders), 0)
			testing.expect_value(t, files_workspace(&state), "")
			if !nested do testing.expect_value(t, state.current_session, session)
			if suffix == "/src/lib" do continue
			if !testing.expect(t, cur() != nil) do return
			testing.expect_value(t, cur().project_id, project)
			testing.expect_value(t, cur().active_tab, r.created_id)
			if nested {
				testing.expect_value(t, cur().agent, Session_Agent.Files)
				files := state.current_session
				testing.expect(t, run_command(Show_No_Session{}, me).ok)
				testing.expect(t, run_command(Open_Workspace{path = alias}, me).ok)
				testing.expect_value(t, state.current_session, files)
			} else {
				testing.expect(t, run_command(Set_Left_Tab{tab = .Sessions}, me).ok)
				testing.expect_value(t, cur().active_tab, agent)
			}
		}
	}
}

@(test)
files_workspace_promotion :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	for caller in ([]Caller{{kind = .Internal}, {kind = .Script}, {kind = .UI}}) {
		dir := fsetup()
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		fwrite(dir, "draft.txt", "draft")
		path := fmt.tprintf("%s/draft.txt", dir)
		me := Caller{kind = .UI}
		first := run_command(Open_Workspace{path = path}, me)
		if !testing.expect(t, first.ok, first.error) do return
		for _ in 0 ..< 2 {
			added := run_command(Add_Project{cwd = dir}, caller)
			if !testing.expect(t, added.ok, added.error) do return
			testing.expect_value(t, len(state.files.recent_folders), 0)
			testing.expect_value(t, cur().project_id, added.created_id)
			testing.expect_value(t, run_command(Open_Workspace{path = path}, me).created_id, first.created_id)
			testing.expect_value(t, len(state.open_sessions), 1)
		}
	}
}

// The current session wins (including a sibling checkout), then the deepest
// project, then off-screen Home. Only an unclaimed open can add a recent.
@(test)
files_workspace_owners :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	tk_env(t, "DECKHAND_CMD", "/usr/bin/false")
	dir := tk_dir(t, "owner")
	tk_env(t, "HOME", dir)
	tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/p/pi", dir))
	tk_home(t, dir)
	Screen :: enum {None, Worktree, Home, Ad_Hoc, Files, Other_Project, No_Home, Empty}
	Owner :: enum {Current, Project, Home, Fallback, Refused}
	Branch :: enum {Stay, Select_Current, Show_Home, Legacy, Select_Project, Already_Selected, Existing_Files, Empty_Project, New_Folder, Reuse_Folder, Remember_Back, Keep_Back, Document, Folder, Refused}
	hits: [Branch]int
	paths := []string{"p/src", "work/src", "atlas/log", "notes/today", "a/sub", "elsewhere/example", "p/.env.example",
	                 ".ssh/x", "p/pi/auth.json", "other/.env.example", "p/sub/nested", "trees/checkout/src", "other/.npmrc", "q/src"}
	for screen in Screen do for rel in paths do for file in ([]bool{false, true}) {
		tk_reset()
		project, inner, other := new_id(), new_id(), new_id()
		append(&state.projects, Project{id = project, label = "P", cwd = fmt.tprintf("%s/p", dir)})
		append(&state.projects, Project{id = inner, cwd = fmt.tprintf("%s/p/sub", dir)})
		append(&state.projects, Project{id = other, label = "Q", cwd = fmt.tprintf("%s/q", dir)})
		state.selected_project = project
		append(&state.files.checkouts, Files_Checkout{base = state.projects[0].cwd, path = fmt.tprintf("%s/trees/checkout", dir)})
		state.settings.home_dir = fmt.tprintf("%s/notes", dir)
		session := Open_Session{id = new_id(), project_id = project, cwd = fmt.tprintf("%s/work", dir)}
		if screen == .Other_Project do session.project_id, session.cwd = other, state.projects[2].cwd
		append(&session.tabs, Tab{id = new_id(), kind = Pi_Tab{}, status = .Exited})
		session.active_tab = session.tabs[0].id
		append(&state.open_sessions, session)

		home := Open_Session{id = new_id(), home = true, cwd = fmt.tprintf("%s/home", dir)}
		append(&home.tabs, Tab{id = new_id(), kind = Pi_Tab{}, status = .Running})
		home.active_tab = home.tabs[0].id
		if screen != .No_Home && screen != .Empty {
			append(&state.open_sessions, home)
			state.home = home.id
		}
		// Opening the folder itself must reuse its Files session even
		// before the file router has a document to dispatch.
		a := fmt.tprintf("%s/%s", dir, file ? "a" : "a/sub")
		ids := [Screen]u64{.None = 0, .Worktree = session.id, .Home = home.id, .Ad_Hoc = new_id(), .Files = new_id(),
		                   .Other_Project = session.id, .No_Home = session.id, .Empty = 0}
		for id in ([]u64{ids[.Ad_Hoc], ids[.Files]}) {
			s := Open_Session{id = id, agent = .Files, cwd = id == ids[.Ad_Hoc] ? a : state.projects[0].cwd, project_id = id == ids[.Ad_Hoc] ? 0 : project}
			append(&s.tabs, Tab{id = new_id(), kind = Editor_Tab{path = fmt.tprintf("%s/old", s.cwd)}})
			s.active_tab = s.tabs[0].id
			append(&state.open_sessions, s)
		}
		if screen == .Empty do state.open_sessions = {}
		state.current_session, state.home_open = ids[screen], screen == .Home
		// A standalone parent must not capture a registered child in Open_File.
		if screen == .None && rel == "trees/checkout/src" {
			remember_workspace(fmt.tprintf("%s/trees", dir))
			state.files.standalone = true
		}
		recent := len(state.files.recent_folders)
		for &s in state.open_sessions do session_panes_init(&s)
		path := fmt.tprintf("%s/%s", dir, rel)
		if file do fwrite(dir, rel, "example")
		else do os.make_directory_all(path)
		defer os.remove(path)
		// Reference twin uses only fixture membership, never filesystem predicates.
		in_p := strings.has_prefix(rel, "p/") || rel == "trees/checkout/src"
		in_home := rel == "atlas/log" || rel == "notes/today"
		held := ((screen == .Worktree || screen == .No_Home) && (in_p || rel == "work/src")) || (screen == .Files && in_p) ||
		        (screen == .Home && in_home) || (screen == .Ad_Hoc && rel == "a/sub") || (screen == .Other_Project && rel == "q/src")
		legacy := screen == .No_Home && in_home && file
		owner: Owner = held || legacy ? .Current : in_p || rel == "q/src" ? .Project : in_home && state.home != 0 ? .Home : .Fallback
		if rel == ".ssh/x" || rel == "p/pi/auth.json" || (rel == "other/.npmrc" && !file) do owner = .Refused
		before := owner == .Refused ? state_full_json(&state) : ""
		r := run_command(Open_Workspace{path = path}, {kind = .UI})
		msg := fmt.tprintf("%v %s file=%v: want %v (%s)", screen, rel, file, owner, r.error)
		if owner == .Refused {
			hits[.Refused] += 1
			testing.expect(t, !r.ok && state_full_json(&state) == before, msg)
			continue
		}
		// Atlas has no IDE: its document shows on its page (Sessions); a folder browses in Files
		atlas_doc := file && (owner == .Home || (owner == .Current && screen == .Home))
		if !testing.expect(t, r.ok && state.layout.left_tab == (atlas_doc ? .Sessions : .Files), msg) do continue
		testing.expect(t, len(state.files.recent_folders) == recent + (owner == .Fallback ? 1 : 0), msg)
		s := cur()
		hits[file ? .Document : .Folder] += 1
		if file do testing.expect(t, s != nil && s.active_tab == r.created_id && r.created_id != 0, msg)
		if screen == .No_Home || screen == .Empty do testing.expect(t, state.home == 0, msg)
		switch owner {
		case .Current:
			hits[legacy ? .Legacy : screen == .Other_Project ? .Select_Current : .Stay] += 1
			testing.expect(t, state.current_session == ids[screen] && state.selected_project == (screen == .Other_Project ? other : project), msg)
		case .Home:
			hits[.Show_Home] += 1
			testing.expect(t, state.current_session == home.id && state.home_open, msg)
		case .Project:
			want := rel == "p/sub/nested" ? inner : rel == "q/src" ? other : project
			hits[want == project ? .Already_Selected : .Select_Project] += 1
			testing.expect(t, state.selected_project == want, msg)
			if !file {
				existing := want == project && screen != .Empty
				hits[existing ? .Existing_Files : .Empty_Project] += 1
				testing.expect(t, state.current_session == (existing ? ids[.Files] : 0), msg)
			} else do testing.expect(t, s != nil && s.project_id == want && s.agent == .Files, msg)
		case .Fallback:
			reuse := screen != .Empty && rel == "a/sub"
			hits[reuse ? .Reuse_Folder : .New_Folder] += 1
			hits[screen == .Ad_Hoc ? .Keep_Back : .Remember_Back] += 1
			testing.expect(t, state.files.back_session == (screen == .Ad_Hoc ? 0 : ids[screen]), msg)
			testing.expect(t, files_workspace(&state) == (file ? filepath.dir(path) : path), msg)
			if reuse do testing.expect(t, state.current_session == ids[.Ad_Hoc], msg)
		case .Refused: unreachable()
		}
	}
	for n, branch in hits do testing.expectf(t, n > 0, "unvisited routing branch: %v", branch)
}

@(test)
files_workspace_promote_tree :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	me := Caller{kind = .UI}
	root := fmt.tprintf("%s/x", dir)
	outside := fmt.tprintf("%s/xyz", dir)
	os.make_directory_all(outside)
	for rel in ([]string{"src/a.c", "docs/readme.txt"}) do fwrite(root, rel, "example")
	os.make_directory_all(fmt.tprintf("%s/a/b", root))
	remember_workspace(fmt.tprintf("%s/disconnected", root), missing = true)
	for path in ([]string{outside, fmt.tprintf("%s/src/a.c", root), fmt.tprintf("%s/docs/readme.txt", root), fmt.tprintf("%s/a/b", root)}) {
		r := run_command(Open_Workspace{path = path}, me)
		if !testing.expect(t, r.ok, r.error) do return
	}
	testing.expect(t, state.files.standalone && len(state.open_sessions) == 2 && len(state.files.recent_folders) == 5)
	added := run_command(Add_Project{cwd = root}, {kind = .UI, hub = true})
	if !testing.expect(t, added.ok, added.error) do return
	testing.expect(t, !state.files.standalone && len(state.files.missing_folders) == 0)
	testing.expect(t, len(state.files.recent_folders) == 1 && state.files.recent_folders[0] == outside)
	for s in state.open_sessions do testing.expect_value(t, s.project_id, added.created_id)
	testing.expect(t, run_command(Focus_Session{session = state.open_sessions[0].id}, me).ok)
	saved := strings.clone(workspace_json(), context.temp_allocator)
	// The per-session restore bound applies to the combined tabs, not each source.
	for _ in 1 ..< FILES_TABS_MAX {
		pane_add_tab(&state.open_sessions[1], Tab{id = new_id(), kind = Editor_Tab{path = fmt.tprintf("%s/docs/readme.txt", root)}})
	}
	large := strings.clone(workspace_json(), context.temp_allocator)
	state = {}
	testing.expect_value(t, workspace_restore(saved), "")
	files_workspace_check()
	if !testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 2) do return
	s := &state.open_sessions[0]
	for tab, i in s.tabs {
		et, ok := tab.kind.(Editor_Tab)
		testing.expect(t, ok && et.path == fmt.tprintf("%s/%s", root, i == 0 ? "src/a.c" : "docs/readme.txt"))
	}
	testing.expect_value(t, s.active_tab, s.tabs[0].id)
	state = {}
	testing.expect_value(t, workspace_restore(large), "")
	files_workspace_check()
	testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == FILES_TABS_MAX)
}

// While the project is marked missing, its returning folder can be opened
// locally. The next scan must adopt it, whether discovered or kept by hand.
@(test)
files_workspace_reappears :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	for listed in ([]bool{false, true}) {
		dir := fsetup()
		tk_env(t, "HOME", dir)
		tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", dir))
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		root := fmt.tprintf("%s/repo", dir)
		added := run_command(Add_Project{cwd = root})
		if !testing.expect(t, added.ok && state.projects[0].missing, added.error) do return
		remember_workspace(fmt.tprintf("%s/offline", root), missing = true)
		fwrite(root, "src/a.txt", "draft")
		opened := run_command(Open_Workspace{path = fmt.tprintf("%s/src/a.txt", root)}, {kind = .UI})
		if !testing.expect(t, opened.ok && files_ad_hoc(cur()), opened.error) do return
		if listed do fwrite(pi_store_dir(root), "session.jsonl", fmt.tprintf(`{{"type":"session","id":"test","cwd":%q}}` + "\n", root))
		rescan_now(claude = false)
		files_workspace_check()
		p := find_project(added.created_id)
		testing.expect(t, p != nil && !p.missing && (p.dir != "") == listed)
		testing.expect(t, cur().project_id == added.created_id && cur().active_tab == opened.created_id)
		testing.expect(t, len(state.files.recent_folders) == 0 && len(state.files.missing_folders) == 0)
	}
}

// A vanished checkout can lose its project id entirely. A file opened before
// rediscovery still belongs to the checkout, including after a restart.
@(test)
files_workspace_rediscovered :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	for forgotten in ([]bool{false, true}) {
		dir := fsetup()
		tk_env(t, "HOME", dir)
		tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", dir))
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		root := fmt.tprintf("%s/repo", dir)
		path := fmt.tprintf("%s/src/a.txt", root)
		if forgotten {
			ui := Caller{kind = .UI}
			testing.expect(t, run_command(Add_Project{cwd = root}, {kind = .Internal}).ok) // (the user's must be there)
			r := run_command(Projects_Forget_Missing{}, ui)
			testing.expect(t, r.ok && json_path(r.data, "removed") == "1", r.error)
		} else {
			fwrite(pi_store_dir(root), "session.jsonl", fmt.tprintf(`{{"type":"session","id":"test","cwd":%q}}` + "\n", root))
		}
		rescan_now(claude = false)
		for p in state.projects do testing.expect(t, p.cwd != root)
		fwrite(root, "src/a.txt", "draft")
		opened := run_command(Open_Workspace{path = path}, {kind = .UI})
		if !testing.expect(t, opened.ok && files_ad_hoc(cur()), opened.error) do return
		rescan_now(claude = false)
		if !testing.expect(t, !files_ad_hoc(cur()) && cur().active_tab == opened.created_id, "rescan adopts the open file") do return
		for restart in ([]bool{false, true}) {
			if restart {
				saved := strings.clone(workspace_json(), context.temp_allocator)
				state = {}
				rescan_now(claude = false)
				testing.expect_value(t, workspace_restore(saved), "")
			}
			files_workspace_check()
			if !testing.expect(t, len(state.files.recent_folders) == 0 && len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 1) do return
			s := &state.open_sessions[0]
			p := find_project(s.project_id)
			et, editor := s.tabs[0].kind.(Editor_Tab)
			testing.expect(t, p != nil && p.cwd == root && p.by_hand == forgotten && editor && et.path == path)
		}
	}
}

// One step of a filter over 100,000 files ranks some of them, never all at once.
@(test)
files_filter_steps :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.layout.left_tab = .Files
	paths := make([]string, 100_000, context.temp_allocator)
	for &path, i in paths do path = fmt.tprintf("src/project/%d/workspace/feature_%d.odin", i%100, i)
	fs_model.files[root] = File_List{list = paths, revision = 1}
	defer delete_key(&fs_model.files, root)
	query := "workspace"
	v: Files_View
	defer files_view_free(&v)
	testing.expect(t, files_filter_step(&v, root, query))
	testing.expect(t, len(v.filter.hits) > 0 && !v.filter.done && v.filter.next < len(paths))
}

// On the live native frame thread (app_frames_called != 0), a cold folder must not run
// synchronous fs_read_dir: files_rows returns empty with files_root_loading(dir) == true,
// and once the worker finishes via inbox_drain, the next files_rows returns the entries.
@(test)
files_cold_dir_async_on_frame_thread :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "alpha.txt", "a")
	fwrite(dir, "beta.txt", "b")
	files_refresh()
	saved_frames := app_frames_called
	defer app_frames_called = saved_frames
	app_frames_called = 1

	rows0 := files_rows(dir, web = false)
	testing.expect_value(t, len(rows0), 0)
	testing.expect(t, files_root_loading(dir), "cold folder reports loading while worker runs")

	// Wait for the worker's File_List_Done to arrive on the inbox and run files_listing_done().
	deadline := time.tick_add(time.tick_now(), 2 * time.Second)
	for files_listing != nil && time.tick_diff(time.tick_now(), deadline) > 0 {
		inbox_drain()
		time.sleep(2 * time.Millisecond)
	}
	inbox_drain()
	testing.expect(t, !files_root_loading(dir), "loading clears once worker finishes")
	rows1 := files_rows(dir, web = false)
	testing.expect_value(t, len(rows1), 2)
}

// An IDE-only folder owns its documents, not a project or an agent. Going
// offline for two saves must be indistinguishable from reopening straight away.
@(test)
files_workspace_restore :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	root := fmt.tprintf("%s/Sketch", dir)
	away := fmt.tprintf("%s/offline", dir)
	folder := fmt.tprintf("%s/src", root)
	a, b := fmt.tprintf("%s/a.txt", folder), fmt.tprintf("%s/b.md", root)
	fwrite(root, "src/a.txt", "a")
	fwrite(root, "b.md", "# b")
	me := Caller{kind = .UI}
	for cmd in ([]Command{Open_Workspace{path = root}, Files_Expand{path = folder, expanded = true}, Open_File{path = a}, Markdown_Open{path = b}}) {
		r := run_command(cmd, me)
		if !testing.expectf(t, r.ok, "%s: %s", command_type(cmd), r.error) do return
	}
	s := cur()
	if !testing.expect(t, s != nil && len(s.tabs) == 2) do return
	r := run_command(Split_Pane{pane = s.ide.focused_pane, direction = .Down, tab_id = s.tabs[1].id}, me)
	if !testing.expect(t, r.ok, r.error) do return
	saved := strings.clone(workspace_json(), context.temp_allocator)
	for offline in ([]bool{false, true}) {
		data := saved
		if offline {
			assert(os.rename(root, away) == nil)
			for _ in 0 ..< 2 {
				state = {}
				testing.expect_value(t, workspace_restore(data), "")
				testing.expect(t, len(state.files.missing_folders) == 1 && len(state.open_sessions) == 0)
				testing.expect(t, !run_command(Open_Workspace{path = root}, me).ok)
				data = strings.clone(workspace_json(), context.temp_allocator)
			}
			assert(os.rename(away, root) == nil)
		} else {
			state = {}
			testing.expect_value(t, workspace_restore(data), "")
		}
		testing.expect(t, run_command(Open_Workspace{path = root}, me).ok)
		files_workspace_check()
		s = cur()
		if !testing.expectf(t, files_ad_hoc(s) && len(s.tabs) == 2 && len(state.projects) == 0, "restore both documents, offline=%v", offline) do continue
		et, editor := s.tabs[0].kind.(Editor_Tab)
		mt, markdown := s.tabs[1].kind.(Markdown_Tab)
		testing.expect(t, editor && et.path == a && markdown && mt.path == b)
		testing.expect(t, len(s.ide.panes) == 2 && s.ide.nodes[s.ide.root].dir == .Down && s.tabs[0].pane != s.tabs[1].pane)
		testing.expect(t, s.active_tab == s.tabs[1].id && s.ide.focused_pane == s.tabs[1].pane)
		testing.expect(t, files_is_open(folder) && len(state.files.missing_folders) == 0)
		added := run_command(Add_Project{cwd = root}, me)
		testing.expect(t, added.ok && s.project_id == added.created_id && len(state.files.recent_folders) == 0)
		project := strings.clone(workspace_json(), context.temp_allocator)
		state = {}
		testing.expect_value(t, workspace_restore(project), "")
		testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].ide.panes) == 2 && len(state.open_sessions[0].tabs) == 2)
	}
	// An existing workspace has just paths and a project without ide_panes.
	state = {}
	legacy := fmt.tprintf(`{{"v":1,"files":{{"recent_folders":[%q]}},"projects":[{{"cwd":%q}}],"files_sessions":[{{"project":%q,"tabs":[{{"kind":"editor","path":%q}}]}}]}}`, away, root, root, a)
	testing.expect_value(t, workspace_restore(legacy), "")
	testing.expect(t, len(state.files.recent_folders) == 1 && len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 1)
}

@(test)
files_workspace_forget :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	fwrite(root, "src/a.txt", "a")
	me := Caller{kind = .UI}
	assert(run_command(Open_Workspace{path = root}, me).ok)
	assert(run_command(Files_Expand{path = fmt.tprintf("%s/src", root), expanded = true}, me).ok)
	r := run_command(Open_File{path = fmt.tprintf("%s/src/a.txt", root)}, me)
	if !testing.expect(t, r.ok, r.error) do return
	tk_window_dirty(r.created_id, fmt.tprintf("%s/src/a.txt", root))
	cmd, why := parse_command(fmt.tprintf(`{{"type":"forget_workspace","path":%q}}`, root), context.temp_allocator)
	if !testing.expect_value(t, why, "") do return
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Control}}) {
		testing.expect(t, !run_command(cmd, caller).ok && len(state.files.recent_folders) == 1)
	}
	testing.expect(t, run_command(cmd, me).ok)
	_, kept, _ := find_tab(r.created_id)
	testing.expect(t, kept != nil && r.created_id in tk_win.dirty, "the unsaved tab stays")
	saved := strings.clone(workspace_json(), context.temp_allocator)
	testing.expect(t, !strings.contains(saved, root))
	state = {}
	testing.expect_value(t, workspace_restore(saved), "")
	testing.expect(t, len(state.files.recent_folders) == 0 && len(state.files.expanded) == 0)
	testing.expect(t, run_command(Open_Workspace{path = root}, me).ok && cur() == nil)
}
