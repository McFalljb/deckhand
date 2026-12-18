package main

// The Files tab through the command layer: the tree model (lazy listings,
// folders first in natural order, expand/collapse, ignored and dotfiles,
// git codes), virtualisation bounds, preview tabs, and file commands seen
// by the tree (rename, delete with confirmation, outside changes). No
// window: the session is made by hand, as in editor_test.odin.

import "base:runtime"
import "core:fmt"
import "core:encoding/json"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

// A clean State with one open session in a fresh temp folder that is also a
// project. Returns the folder (real path).
@(private = "file")
fsetup :: proc() -> string {
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	context.allocator = tk_window_reset()
	core.files_refresh()
	core.files_state_gen += 1
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	made := fmt.tprintf("%s/deckhand-files-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(made)
	dir := core.fs_real(made, context.allocator)
	ensure(strings.contains(dir, "/deckhand-files-test-") && os.is_directory(dir), "files tests: no temp folder")
	append(&state.projects, core.Project{id = core.new_id(), cwd = dir, label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("f-1"), project_id = state.projects[0].id, cwd = dir}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	core.fs_trash_fn = proc(path: string) -> bool {return os.rename(path, fmt.tprintf("%s.trashed", path)) == nil}
	return dir
}

@(private = "file")
fwrite :: proc(dir, name, text: string) {
	p, _ := filepath.join({dir, name}, context.temp_allocator)
	os.make_directory_all(filepath.dir(p))
	_ = os.write_entire_file(p, transmute([]u8)text)
}

@(private = "file")
tree :: proc() -> string {return core.files_rows_text(core.files_rows(core.files_root()))}

@(private = "file")
wait_git :: proc() {
	for _ in 0 ..< 1000 {
		core.inbox_drain()
		busy := false
		for s in core.fs_model.status do if s.loading do busy = true
		if !busy do return
		time.sleep(5 * time.Millisecond)
	}
}

@(private = "file")
age_fs_timers :: proc(by: time.Duration) {
	for &s in core.fs_model.status do if s.started != {} do s.started = time.tick_add(s.started, -by)
	for _, &fl in core.fs_model.files do if fl.last != {} do fl.last = time.tick_add(fl.last, -by)
}

@(test)
files_tree_sort_expand_collapse :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a10.txt", "")
	fwrite(dir, "a2.txt", "")
	fwrite(dir, "B.txt", "")
	fwrite(dir, ".env.example", "")
	fwrite(dir, "zdir/inner/deep.txt", "")
	fwrite(dir, "Adir/x.txt", "")
	testing.expect_value(t, core.files_root(), dir)
	// folders first, then natural, case-insensitive order; dotfiles listed
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// expand (relative to the session's folder), twice is a no-op
	r := core.run_command(core.Files_Expand{path = "zdir", expanded = true}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.run_command(core.Files_Expand{path = "zdir", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, core.run_command(core.Files_Expand{path = "zdir/inner", expanded = true}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir/\n  inner/\n    deep.txt\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// collapsing a parent keeps the child's state for next time
	testing.expect(t, core.run_command(core.Files_Expand{path = "zdir", expanded = false}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	testing.expect(t, core.run_command(core.Files_Expand{path = "zdir", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, strings.contains(tree(), "    deep.txt"))
	// state: per root, relative paths
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.root"), dir)
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.dirs.#"), "2")
	// collapse all
	testing.expect(t, core.run_command(core.Files_Collapse_All{root = dir}, {kind = .Script}).ok)
	testing.expect_value(t, tree(), "Adir\nzdir\n.env.example\na2.txt\na10.txt\nB.txt\n")
	// reveal: the folders above open, the row is selected
	testing.expect(t, core.run_command(core.Files_Reveal{path = "zdir/inner/deep.txt"}, {kind = .Script}).ok)
	testing.expect(t, strings.contains(tree(), "    deep.txt"))
	testing.expect_value(t, core.files_ui.cursor, fmt.tprintf("%s/zdir/inner/deep.txt", dir))
	// refused: a file, outside every project, .git
	testing.expect_value(t, core.run_command(core.Files_Expand{path = "a2.txt", expanded = true}, {kind = .Script}).error, "not a folder")
	testing.expect_value(t, core.run_command(core.Files_Expand{path = "/tmp", expanded = true}, {kind = .Script}).error, "only inside a project folder")
	// the left tab
	testing.expect(t, core.run_command(core.Set_Left_Tab{tab = .Files}, {kind = .Script}).ok)
	testing.expect_value(t, core.json_path(core.state_json(), "layout.left_tab"), "files")
	// natural order
	testing.expect(t, core.fs_name_less("a2", "a10") && !core.fs_name_less("a10", "a2"))
	testing.expect(t, core.fs_name_less("file", "File2") && core.fs_name_less("x01", "x2") && core.fs_name_less("Abc", "abd"))
}

@(test)
files_tree_git_ignored_and_changes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := core.git_run(dir, "init", "-q"); !ok do return // no git: nothing to check
	fwrite(dir, ".gitignore", "node_modules/\n*.log\n")
	fwrite(dir, "mod.txt", "one\n")
	fwrite(dir, "same.txt", "x\n")
	fwrite(dir, "src/a.c", "int a;\n")
	core.git_run(dir, "add", ".")
	core.git_run(dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "x")
	fwrite(dir, "mod.txt", "two\n")
	fwrite(dir, "new.txt", "")
	fwrite(dir, "staged.txt", "")
	core.git_run(dir, "add", "staged.txt")
	fwrite(dir, "debug.log", "")
	fwrite(dir, "node_modules/pkg/index.js", "")
	rows := core.files_rows(dir)
	wait_git()
	code :: proc(rows: []core.Files_Row, name: string) -> string {
		for r in rows do if r.name == name do return core.files_git_letter(core.fs_git_code_cached(r.path, r.kind == .Dir), r.kind == .Dir)
		return "<none>"
	}
	ignored :: proc(rows: []core.Files_Row, name: string) -> bool {
		for r in rows do if r.name == name do return r.ignored
		return false
	}
	rows = core.files_rows(dir)
	testing.expect_value(t, code(rows, "mod.txt"), "M")
	testing.expect_value(t, code(rows, "new.txt"), "U")
	testing.expect_value(t, code(rows, "staged.txt"), "A")
	testing.expect_value(t, code(rows, "same.txt"), "")
	testing.expect_value(t, code(rows, "src"), "")
	// ignored entries are listed, marked; .git is not
	testing.expect(t, ignored(rows, "node_modules") && ignored(rows, "debug.log") && !ignored(rows, "src"))
	testing.expect(t, !strings.contains(core.files_rows_text(rows), ".git\n"))
	// inside an ignored folder everything is ignored (git is not asked)
	testing.expect(t, core.run_command(core.Files_Expand{path = "node_modules", expanded = true}, {kind = .Script}).ok)
	testing.expect(t, core.run_command(core.Files_Expand{path = "node_modules/pkg", expanded = true}, {kind = .Script}).ok)
	rows = core.files_rows(dir)
	testing.expect(t, ignored(rows, "pkg") && ignored(rows, "index.js"))
	// a changed file in an expanded folder marks the folder's git code
	fwrite(dir, "src/a.c", "int b;\n")
	core.fs_model_changed(fmt.tprintf("%s/src/a.c", dir)) // as the watcher reports it
	testing.expect(t, core.run_command(core.Files_Expand{path = "src", expanded = true}, {kind = .Script}).ok)
	rows = core.files_rows(dir)
	code(rows, "src") // drawing a row asks for a fresh status (a worker; runs are FS_STATUS_GAP apart)
	wait_git()
	age_fs_timers(core.FS_STATUS_GAP + time.Millisecond)
	core.fs_model_tick()
	wait_git()
	testing.expect_value(t, code(rows, "src"), "•")
	testing.expect_value(t, code(rows, "a.c"), "M")
	// a file made outside shows up once the watcher reports it; expansion stays
	fwrite(dir, "src/b.c", "")
	before := core.files_rows_text(core.files_rows(dir))
	testing.expect(t, !strings.contains(before, "b.c"))
	core.fs_model_changed(fmt.tprintf("%s/src/b.c", dir))
	after := core.files_rows_text(core.files_rows(dir))
	testing.expect(t, strings.contains(after, "  b.c\n"), after)
	testing.expect(t, strings.contains(after, "src/\n"), after)
	// list_dir over the wire: ignored only when asked
	r := core.run_command(core.List_Dir{path = ".", ignored = true}, {kind = .Script})
	testing.expect(t, r.ok && strings.contains(r.data, `"name":"debug.log","kind":"file","ignored":true`), r.data)
	r = core.run_command(core.List_Dir{path = "."}, {kind = .Script})
	testing.expect(t, r.ok && !strings.contains(r.data, "debug.log"), r.data)
}

@(test)
files_rename_and_delete_through_commands :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "d/old.txt", "x")
	testing.expect(t, core.run_command(core.Files_Expand{path = "d", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  old.txt\n")
	// new file and folder (the tree's buttons): seen at once
	testing.expect(t, core.run_command(core.Create_File{path = fmt.tprintf("%s/d/new.txt", dir)}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Create_Dir{path = fmt.tprintf("%s/d/sub", dir)}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  old.txt\n")
	// rename (the inline field): the row follows
	testing.expect(t, core.run_command(core.Rename_Path{from = "d/old.txt", to = "d/renamed.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  renamed.txt\n")
	// delete asks the user first, then goes to the Trash (a fake here)
	r := core.run_command(core.Delete_Path{path = fmt.tprintf("%s/d/new.txt", dir)}, {kind = .UI})
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expect_value(t, tree(), "d/\n  sub\n  new.txt\n  renamed.txt\n")
	tok := state.pending_confirmations[0].token
	testing.expect(t, core.run_command(core.Delete_Path{path = fmt.tprintf("%s/d/new.txt", dir), confirm = tok}, {kind = .UI}).ok)
	testing.expect(t, os.exists(fmt.tprintf("%s/d/new.txt.trashed", dir)))
	testing.expect(t, strings.contains(tree(), "new.txt.trashed")) // the fake trash renames in place
	testing.expect(t, !strings.contains(tree(), "  new.txt\n"))
	// renaming a folder that is expanded: it stays open under its new name, and so does the selection
	core.files_select(fmt.tprintf("%s/d/sub", dir))
	testing.expect(t, core.run_command(core.Rename_Path{from = "d", to = "e"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "e/\n  sub\n  new.txt.trashed\n  renamed.txt\n")
	testing.expect_value(t, core.files_ui.cursor, fmt.tprintf("%s/e/sub", dir))
}

@(test)
files_preview_tabs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a.txt", "a\n")
	fwrite(dir, "b.txt", "b\n")
	fwrite(dir, "c.txt", "c\n")
	s := &state.open_sessions[0]
	preview :: proc(s: ^core.Open_Session, i: int) -> bool {return i < len(s.tabs) && s.tabs[i].kind.(core.Editor_Tab).preview}
	// a single click: a preview tab
	ra := core.run_command(core.Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, ra.ok, ra.error)
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect(t, preview(s, 1))
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.1.preview"), "true")
	// the next preview replaces it, in the same place
	rb := core.run_command(core.Open_File{path = "b.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 2)
	testing.expect_value(t, s.tabs[1].title, "b.txt")
	testing.expect_value(t, s.active_tab, rb.created_id)
	testing.expect(t, editor_of(ra.created_id) == nil)
	// a preview of a file already open only focuses it
	testing.expect_value(t, core.run_command(core.Open_File{path = "b.txt", preview = true}, {kind = .UI}).created_id, rb.created_id)
	// editing keeps it (editor_tick turns an edited preview into a tab)
	e := editor_of(rb.created_id)
	ed_insert(e, "x")
	client_test_facts() // the buffer's unsaved change, as the window reports it (client.odin)
	// as a window process with a separate core would: sent to the core, not run on its replica
	runs := core.replica_core_runs
	core.replica_process = true
	editor_keep_edited_previews()
	core.replica_process = false
	testing.expect_value(t, core.replica_core_runs, runs)
	testing.expect(t, preview(s, 1), "not kept on the replica")
	core.inbox_drain()
	testing.expect(t, !preview(s, 1))
	// now a preview opens beside it
	rc := core.run_command(core.Open_File{path = "c.txt", preview = true}, {kind = .UI})
	testing.expect_value(t, len(s.tabs), 3)
	testing.expect(t, preview(s, 2))
	// double-click / Enter (open for good) keeps the preview tab
	testing.expect_value(t, core.run_command(core.Open_File{path = "c.txt"}, {kind = .UI}).created_id, rc.created_id)
	testing.expect(t, !preview(s, 2))
	// keep_tab
	rd := core.run_command(core.Open_File{path = "a.txt", preview = true}, {kind = .UI})
	testing.expect(t, preview(s, 3))
	testing.expect(t, core.run_command(core.Keep_Tab{tab_id = rd.created_id}, {kind = .Script}).ok)
	testing.expect(t, !preview(s, 3))
	testing.expect_value(t, core.run_command(core.Keep_Tab{tab_id = s.tabs[0].id}, {kind = .Script}).error, "no such editor tab")
}

// Keep_Tab for edited previews, per tab (#116): two at once are each sent once, not every frame;
// one still a preview after KEEP_RESEND (the send was lost: a separate core was down) is sent
// again; a kept one is forgotten, so a later preview with its id would be sent at once.
@(test)
files_keep_previews_per_tab :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	keep_previews_due({}, time.tick_now()) // nothing remembered from another test
	ids :: proc(a: []u64) -> string {return fmt.tprint(a)}
	t0 := time.tick_now()
	testing.expect_value(t, ids(keep_previews_due({7, 9}, t0)), "[7, 9]")
	for i in 1 ..< 5 do testing.expect_value(t, ids(keep_previews_due({7, 9}, time.tick_add(t0, time.Duration(i) * 100 * time.Millisecond))), "[]")
	// 9 was kept; 7's send was lost: past KEEP_RESEND, 7 again
	testing.expect_value(t, ids(keep_previews_due({7}, time.tick_add(t0, KEEP_RESEND))), "[7]")
	testing.expect_value(t, ids(keep_previews_due({7}, time.tick_add(t0, KEEP_RESEND + 100 * time.Millisecond))), "[]")
	testing.expect_value(t, ids(keep_previews_due({7, 9}, time.tick_add(t0, KEEP_RESEND + 200 * time.Millisecond))), "[9]")
	keep_previews_due({}, t0)
}

@(test)
files_virtualisation_bounds :: proc(t: ^testing.T) {
	// 10,000 rows of 24 px in a 600 px list: 26 rows laid out at most
	first, last, sc := core.files_visible(10_000, 0, 600, 24)
	testing.expect_value(t, first, 0)
	testing.expect_value(t, last, 26)
	testing.expect_value(t, sc, 0)
	first, last, sc = core.files_visible(10_000, 120_000, 600, 24)
	testing.expect_value(t, first, 5000)
	testing.expect_value(t, last, 5026)
	// past the end: clamped so the last row sits at the bottom
	first, last, sc = core.files_visible(10_000, 1e9, 600, 24)
	testing.expect_value(t, sc, f32(10_000 * 24 - 600))
	testing.expect_value(t, last, 10_000)
	testing.expect(t, last - first <= 26)
	// fewer rows than the list holds: no scrolling
	first, last, sc = core.files_visible(5, 300, 600, 24)
	testing.expect_value(t, first, 0)
	testing.expect_value(t, last, 5)
	testing.expect_value(t, sc, 0)
	first, last, _ = core.files_visible(0, 0, 600, 24)
	testing.expect_value(t, last, 0)
}

@(test)
files_big_folder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	os.make_directory_all(fmt.tprintf("%s/big", dir))
	for i in 0 ..< 10_000 {
		f, err := os.open(fmt.tprintf("%s/big/f%d.txt", dir, i), {.Write, .Create}, os.Permissions_Default_File)
		if err == nil do os.close(f)
	}
	t0 := time.tick_now()
	testing.expect(t, core.run_command(core.Files_Expand{path = "big", expanded = true}, {kind = .Script}).ok)
	rows := core.files_rows(dir)
	ms := time.duration_milliseconds(time.tick_since(t0))
	testing.expect_value(t, len(rows), 10_001)
	testing.expect_value(t, rows[1].name, "f0.txt")
	testing.expect_value(t, rows[3].name, "f2.txt") // natural order
	testing.expect_value(t, rows[10_000].name, "f9999.txt")
	// rows are cached: asking again returns the cached slice without relisting or rebuilding
	relists0 := core.fs_stats.relists
	builds0 := core.tree_view().builds
	t1 := time.tick_now()
	rows2 := core.files_rows(dir)
	again := time.duration_milliseconds(time.tick_since(t1))
	fmt.printf("files_big_folder: 10k entries listed and laid out flat in %.1f ms, cached %.3f ms\n", ms, again)
	testing.expect_value(t, core.fs_stats.relists, relists0)
	testing.expect_value(t, core.tree_view().builds, builds0)
	testing.expect(t, len(rows2) == len(rows) && raw_data(rows2) == raw_data(rows), "cached rows slice reused")
}

@(test)
files_expansion_is_saved :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "a/b/c.txt", "")
	fwrite(dir, "gone/x.txt", "")
	testing.expect(t, core.run_command(core.Set_Left_Tab{tab = .Files}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Files_Reveal{path = "a/b/c.txt"}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Files_Expand{path = "gone", expanded = true}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Set_Files_Filter{text = "c"}, {kind = .UI}).ok)
	text := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(text, `"left_tab":"files"`), text)
	testing.expect(t, !strings.contains(text, `"filter"`), "the filter is not saved")
	os.remove(fmt.tprintf("%s/gone/x.txt", dir))
	os.remove(fmt.tprintf("%s/gone", dir))
	// a fresh start with the same project: the tab and the folders come back (gone ones dropped)
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}}
	testing.expect_value(t, core.workspace_restore(text), "")
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Files)
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.root"), dir)
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.dirs.#"), "2")
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.dirs.0"), "a")
	testing.expect_value(t, core.json_path(core.state_json(), "files.expanded.0.dirs.1"), "a/b")
}

// FSEvents flags as the watcher reports them
@(private = "file")
FSE_MODIFIED :: u32(0x1000 | 0x10000) // ItemModified | ItemIsFile
@(private = "file")
FSE_CREATED :: u32(0x100 | 0x10000) // ItemCreated | ItemIsFile

@(private = "file")
git_commit_all :: proc(dir: string) -> bool {
	if _, ok := core.git_run(dir, "init", "-q"); !ok do return false
	core.git_run(dir, "add", ".")
	core.git_run(dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "commit", "-qm", "x")
	return true
}

@(test)
files_burst_content_changes_do_not_relist :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "src/a.c", "int a;\n")
	testing.expect(t, core.run_command(core.Files_Expand{path = "src", expanded = true}, {kind = .Script}).ok)
	core.files_rows(dir)
	base := core.fs_stats.relists
	// a build rewriting a file 50 times: the folder's entries did not change
	for _ in 0 ..< 50 {
		core.fs_model_changed(fmt.tprintf("%s/src/a.c", dir), FSE_MODIFIED)
		core.files_rows(dir)
	}
	testing.expectf(t, core.fs_stats.relists == base, "content changes relisted %d times", core.fs_stats.relists - base)
	// a new file is a change of entries: listed again, once
	fwrite(dir, "src/b.c", "")
	core.fs_model_changed(fmt.tprintf("%s/src/b.c", dir), FSE_CREATED)
	testing.expect(t, strings.contains(core.files_rows_text(core.files_rows(dir)), "  b.c\n"))
	testing.expect_value(t, core.fs_stats.relists, base + 1)
}

@(test)
files_burst_git_status_is_rate_limited :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, ".gitignore", "node_modules/\n")
	fwrite(dir, "a.c", "int a;\n")
	fwrite(dir, "node_modules/x.js", "")
	if !git_commit_all(dir) do return
	a := fmt.tprintf("%s/a.c", dir)
	core.files_rows(dir) // registers the repository, lists node_modules as ignored
	wait_git()
	base := core.fs_stats.status_runs
	// a repository that keeps changing: git status is not restarted back to back
	for i in 0 ..< 30 {
		fwrite(dir, "a.c", fmt.tprintf("int a%d;\n", i))
		core.fs_model_changed(a, FSE_MODIFIED)
		core.fs_git_code_cached(a, false) // a draw asks for the codes
		wait_git()
	}
	testing.expectf(t, core.fs_stats.status_runs - base <= 1, "git status ran %d times for 30 quick changes", core.fs_stats.status_runs - base)
	// later, the held-back run happens: the codes catch up
	age_fs_timers(core.FS_STATUS_GAP + time.Millisecond)
	core.fs_model_tick()
	wait_git()
	testing.expect_value(t, core.fs_git_code_cached(a, false), " M")
	// changes under .git/objects or in an ignored folder do not make the status stale
	age_fs_timers(core.FS_STATUS_GAP + time.Millisecond)
	core.fs_model_tick()
	wait_git()
	runs := core.fs_stats.status_runs
	core.fs_model_changed(fmt.tprintf("%s/.git/objects/ab/cdef", dir), FSE_CREATED)
	core.fs_model_changed(fmt.tprintf("%s/node_modules/x.js", dir), FSE_MODIFIED)
	core.fs_git_code_cached(a, false)
	wait_git()
	testing.expect_value(t, core.fs_stats.status_runs, runs)
}

@(test)
files_burst_file_list_refreshes_off_the_main_thread :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "src/a.c", "")
	if !git_commit_all(dir) do return
	testing.expect(t, core.run_command(core.Set_Files_Filter{text = ".c"}, {kind = .UI}).ok)
	core.files_rows(dir)
	base := core.fs_stats.list_runs_sync
	// new files during a build: the list is kept, no git ls-files on the main thread
	for i in 0 ..< 20 {
		fwrite(dir, fmt.tprintf("src/f%d.c", i), "")
		core.fs_model_changed(fmt.tprintf("%s/src/f%d.c", dir, i), FSE_CREATED)
		core.files_rows(dir)
	}
	testing.expectf(t, core.fs_stats.list_runs_sync == base, "git ls-files ran %d times on the main thread", core.fs_stats.list_runs_sync - base)
	testing.expect(t, len(core.fs_project_files(dir)) > 0, "the old list stays meanwhile")
	// at most about once a second, on a worker: then the new files show
	// (earlier tests' folders may still have stale lists; only this folder's refresh is counted)
	for root, &fl in core.fs_model.files do if root != dir do fl.stale = false
	age_fs_timers(core.FS_LIST_GAP + time.Millisecond)
	async := core.fs_stats.list_runs_async
	core.fs_model_tick()
	for _ in 0 ..< 1000 {
		core.inbox_drain()
		if !core.fs_list_loading(dir) do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, core.fs_stats.list_runs_async, async + 1)
	testing.expect(t, strings.contains(core.files_rows_text(core.files_rows(dir)), "src/f19.c"), core.files_rows_text(core.files_rows(dir)))
}

// A symlink to a folder is a folder in the tree and opens in place, wherever
// it points: outside the project (its own entries show under the link), or
// inside it (the link opens, not the folder it points at).
@(test)
files_symlinked_folders_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "real/r.txt", "")
	out := fmt.tprintf("%s-outside", dir)
	fwrite(out, "o.txt", "")
	defer os.remove_all(out)
	testing.expect(t, os.symlink(out, fmt.tprintf("%s/out-link", dir)) == nil)
	testing.expect(t, os.symlink(fmt.tprintf("%s/real", dir), fmt.tprintf("%s/in-link", dir)) == nil)
	testing.expect_value(t, tree(), "in-link\nout-link\nreal\n")
	r := core.run_command(core.Files_Expand{path = "out-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link\nout-link/\n  o.txt\nreal\n")
	testing.expect(t, core.files_is_open(fmt.tprintf("%s/out-link", dir)))
	r = core.run_command(core.Files_Expand{path = "in-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nout-link/\n  o.txt\nreal\n")
	testing.expect(t, core.files_is_open(fmt.tprintf("%s/in-link", dir)) && !core.files_is_open(fmt.tprintf("%s/real", dir)))
	// and closes again
	testing.expect(t, core.run_command(core.Files_Expand{path = "out-link", expanded = false}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nout-link\nreal\n")
}

// A folder of the tree that is itself a known folder (another project, or
// a session's worktree inside this project) opens like any other, and so
// do the folders below it.
@(test)
files_nested_project_folders_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "sub/inner/x.txt", "")
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(fmt.tprintf("%s/sub", dir)), label = "sub"})
	testing.expect_value(t, tree(), "sub\n")
	r := core.run_command(core.Files_Expand{path = "sub", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "sub/\n  inner\n")
	testing.expect(t, core.files_is_open(fmt.tprintf("%s/sub", dir)))
	r = core.run_command(core.Files_Expand{path = "sub/inner", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "sub/\n  inner/\n    x.txt\n")
	testing.expect(t, core.files_is_open(fmt.tprintf("%s/sub/inner", dir)))
	// reveal opens the folders above, nested known folder included (sub's own
	// "inner" closed too, so only reveal can open it)
	testing.expect(t, core.run_command(core.Files_Expand{path = "sub/inner", expanded = false}, {kind = .UI}).ok)
	testing.expect(t, core.run_command(core.Files_Collapse_All{root = dir}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "sub\n")
	testing.expect(t, core.run_command(core.Files_Reveal{path = "sub/inner/x.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "sub/\n  inner/\n    x.txt\n")
}

// A folder that cannot be listed never looks empty: its open row is
// followed by a row that says why, and Retry lists it again.
@(test)
files_unlistable_folder_says_why :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "locked/secret.txt", "")
	locked := fmt.tprintf("%s/locked", dir)
	testing.expect(t, os.chmod(locked, {}) == nil)
	defer os.chmod(locked, os.Permissions_Default_Directory)
	r := core.run_command(core.Files_Expand{path = "locked", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	rows := core.files_rows(dir)
	testing.expect_value(t, len(rows), 2)
	if len(rows) == 2 {
		testing.expect_value(t, rows[1].depth, 1)
		testing.expect(t, strings.contains(rows[1].error, "ermission denied"), rows[1].error)
		testing.expect_value(t, rows[1].path, locked)
	}
	testing.expect_value(t, tree(), "locked/\n  ! Can't open: permission denied\n")
	// fixed outside, then Retry: listed again
	testing.expect(t, os.chmod(locked, os.Permissions_Default_Directory) == nil)
	core.files_retry(locked)
	testing.expect_value(t, tree(), "locked/\n  secret.txt\n")
}

// The listing message for an opendir error: macOS privacy (EPERM) points at
// System Settings; other errors say what they are.
@(test)
files_list_error_messages :: proc(t: ^testing.T) {
	testing.expect(t, strings.contains(core.fs_list_error_text(.EPERM), "Privacy & Security"))
	testing.expect_value(t, core.fs_list_error_text(.EACCES), "Can't open: permission denied")
	testing.expect(t, strings.has_prefix(core.fs_list_error_text(.ENOTDIR), "Can't open: "))
}

// A folder that can be read but not searched (r--): its names list even
// though no entry can be stat'ed (os.read_all_directory gives up on the
// first entry it cannot stat, so one bad entry emptied the whole folder).
@(test)
files_listing_survives_entries_that_cannot_be_statted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "ronly/a.txt", "")
	fwrite(dir, "ronly/d/x.txt", "")
	ronly := fmt.tprintf("%s/ronly", dir)
	testing.expect(t, os.chmod(ronly, {.Read_User}) == nil)
	defer os.chmod(ronly, os.Permissions_Default_Directory)
	entries, err := core.fs_read_dir(ronly)
	testing.expect_value(t, err, "")
	testing.expect_value(t, len(entries), 2)
	if len(entries) == 2 {
		testing.expect_value(t, entries[0].name, "d")
		testing.expect_value(t, entries[0].kind, core.Fs_Kind.Dir)
		testing.expect_value(t, entries[1].name, "a.txt")
	}
}

// A project that is not a repository, with folders that are their own
// repositories (and one that is not): every one of them opens, and so do
// the folders below them. The same inside a project that is a repository.
@(test)
files_nested_repositories_open :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "golf/src/main.c", "")
	fwrite(dir, "handmade/code/h.c", "")
	fwrite(dir, "plain/p.txt", "")
	for r in ([]string{"golf", "handmade"}) {
		if _, ok := core.git_run(fmt.tprintf("%s/%s", dir, r), "init", "-q"); !ok do return // no git
	}
	testing.expect_value(t, tree(), "golf\nhandmade\nplain\n")
	for name in ([]string{"golf", "handmade", "plain"}) {
		r := core.run_command(core.Files_Expand{path = name, expanded = true}, {kind = .UI})
		testing.expect(t, r.ok, r.error)
	}
	testing.expect_value(t, tree(), "golf/\n  src\nhandmade/\n  code\nplain/\n  p.txt\n")
	testing.expect(t, core.run_command(core.Files_Expand{path = "golf/src", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "golf/\n  src/\n    main.c\nhandmade/\n  code\nplain/\n  p.txt\n")
	// the project itself a repository too
	if _, ok := core.git_run(dir, "init", "-q"); !ok do return
	core.files_refresh()
	testing.expect(t, strings.contains(tree(), "handmade/\n  code\n"), tree())
}

// A symlinked folder open in place is listed again when something changes
// in it: the change is reported by its real path.
@(test)
files_symlinked_folder_follows_changes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "real/r.txt", "")
	testing.expect(t, os.symlink(fmt.tprintf("%s/real", dir), fmt.tprintf("%s/in-link", dir)) == nil)
	testing.expect(t, core.run_command(core.Files_Expand{path = "in-link", expanded = true}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\nreal\n")
	r := core.run_command(core.Create_File{path = fmt.tprintf("%s/in-link/x.txt", dir)}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "in-link/\n  r.txt\n  x.txt\nreal\n")
}

// Only the user's own clicks open a symlinked folder that leads out of the
// project; the control socket and scripts keep the real-path boundary.
@(test)
files_expand_through_links_is_ui_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	out := fmt.tprintf("%s-outside", dir)
	fwrite(out, "o.txt", "")
	defer os.remove_all(out)
	testing.expect(t, os.symlink(out, fmt.tprintf("%s/out-link", dir)) == nil)
	testing.expect_value(t, core.run_command(core.Files_Expand{path = "out-link", expanded = true}, {kind = .Control}).error, "only inside a project folder")
	testing.expect_value(t, core.run_command(core.Files_Expand{path = "out-link", expanded = true}, {kind = .Script}).error, "only inside a project folder")
	testing.expect_value(t, tree(), "out-link\n")
	r := core.run_command(core.Files_Expand{path = "out-link", expanded = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tree(), "out-link/\n  o.txt\n")
}

// list_dir (agents) names the folder it could not list, in plain words;
// the Files tab's row has the user-facing wording.
@(test)
files_list_dir_error_names_the_path :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "locked/s.txt", "")
	locked := fmt.tprintf("%s/locked", dir)
	testing.expect(t, os.chmod(locked, {}) == nil)
	defer os.chmod(locked, os.Permissions_Default_Directory)
	_, err := core.fs_list_json("locked", {kind = .Script})
	testing.expect(t, strings.contains(err, locked) && strings.contains(err, "ermission denied"), err)
	testing.expect(t, !strings.contains(err, "Can't open"), err)
}

@(private = "file")
copied_text: string

// The header's eye: ignored files show dimmed by default; hidden, they leave the tree and the
// selection (nothing the user cannot see is trashed or moved), and the choice is saved.
@(test)
files_hide_ignored_rows_and_selection :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := core.git_run(dir, "init", "-q"); !ok do return // no git: nothing to check
	fwrite(dir, ".gitignore", "build/\n*.log\n")
	fwrite(dir, "a.txt", "")
	fwrite(dir, "debug.log", "")
	fwrite(dir, "build/out.bin", "")
	testing.expect(t, core.run_command(core.Files_Expand{path = "build", expanded = true}, {kind = .UI}).ok)
	core.files_rows(dir)
	wait_git() // which rows are ignored is git's answer
	testing.expect_value(t, tree(), "build/\n  out.bin\n.gitignore\na.txt\ndebug.log\n") // shown by default
	testing.expect(t, !state.files.hide_ignored)
	// a selection holding shown and ignored rows, the cursor on an ignored one
	v := core.tree_view()
	a, log, out := fmt.tprintf("%s/a.txt", dir), fmt.tprintf("%s/debug.log", dir), fmt.tprintf("%s/build/out.bin", dir)
	core.files_select_in(v, out)
	core.files_sel_set(v, {a, log, out})
	testing.expect(t, core.run_command(core.Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	testing.expect(t, state.files.hide_ignored)
	testing.expect_value(t, tree(), ".gitignore\na.txt\n")
	testing.expect(t, core.files_sel_has(v, a), "a shown row stays selected")
	testing.expect(t, !core.files_sel_has(v, log) && !core.files_sel_has(v, out), "hidden rows leave the selection")
	testing.expect(t, v.cursor != out && v.cursor != log && v.anchor != out, v.cursor)
	sel := core.files_sel_paths(v, core.files_rows(dir))
	testing.expect(t, len(sel) == 1 && sel[0] == a)
	// saved, and in get_state
	testing.expect_value(t, core.json_path(core.state_json(), "files.hide_ignored"), "true")
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(saved, `"hide_ignored":true`), "saved")
	// the window's replica gets it
	rep: core.State
	testing.expect_value(t, core.replica_apply(&rep, core.state_full_json(state)), "")
	testing.expect(t, rep.files.hide_ignored, "replicated")
	core.replica_free(&rep, runtime.heap_allocator())
	// shown again: dimmed rows back, the folder still open
	testing.expect(t, core.run_command(core.Set_Files_Hide_Ignored{hide = false}, {kind = .UI}).ok)
	testing.expect_value(t, tree(), "build/\n  out.bin\n.gitignore\na.txt\ndebug.log\n")
	// the window's own preference (scripts, agents and browsers are refused: tests/authority/matrix.golden)
	testing.expect(t, core.run_command(core.Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	// and restored from the saved workspace
	testing.expect(t, core.run_command(core.Set_Files_Hide_Ignored{hide = false}, {kind = .UI}).ok)
	testing.expect_value(t, core.workspace_restore(saved), "")
	testing.expect(t, state.files.hide_ignored, "restored")
	state.files.hide_ignored = false
}

// "N more…" counts only rows that would show: hidden ignored entries are not in it.
@(test)
files_hide_ignored_more_count :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	if _, ok := core.git_run(dir, "init", "-q"); !ok do return
	defer state.files.hide_ignored = false
	dir_max := core.FILES_DIR_MAX
	when core.TEST_HOOKS {
		core.test_files_dir_max = 50
		defer core.test_files_dir_max = 0
		dir_max = 50
	}
	fwrite(dir, ".gitignore", "*.log\n")
	for i in 0 ..< dir_max + 5 do fwrite(dir, fmt.tprintf("big/f%05d.txt", i), "")
	for i in 0 ..< 7 do fwrite(dir, fmt.tprintf("big/z%d.log", i), "")
	testing.expect(t, core.run_command(core.Files_Expand{path = "big", expanded = true}, {kind = .UI}).ok)
	more :: proc(rows: []core.Files_Row) -> int {
		for r in rows do if r.more > 0 do return r.more
		return 0
	}
	testing.expect_value(t, more(core.files_rows(dir)), 5 + 7) // shown: the .log files are rows
	testing.expect(t, core.run_command(core.Set_Files_Hide_Ignored{hide = true}, {kind = .UI}).ok)
	testing.expect_value(t, more(core.files_rows(dir)), 5)
}

// An explicit workspace must never turn into a registered project, a shared
// filesystem root, or an agent session. Promotion is the existing Add Project.
@(test)
files_open_workspace :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects = {}
	state.open_sessions, state.current_session = {}, 0
	me := core.Caller{kind = .UI}
	open :: proc(path: string, caller: core.Caller) -> core.Result {
		cmd, why := core.parse_command(fmt.tprintf(`{{"type":"open_workspace","path":%q}}`, path), context.temp_allocator)
		if why != "" do return {error = why}
		return core.run_command(cmd, caller)
	}
	for caller in ([]core.Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Script}, {kind = .Control}}) {
		testing.expect(t, !open(dir, caller).ok)
	}
	for path in ([]string{"/", os.get_env("HOME", context.temp_allocator), "relative", fmt.tprintf("%s/missing", dir)}) do testing.expect(t, !open(path, me).ok)
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Sessions)
	for i in 0 ..< 14 {
		root := fmt.tprintf("%s/test-%d", dir, i)
		fwrite(root, "example.txt", "Hello")
		if r := open(root, me); !testing.expect(t, r.ok, r.error) do return
		testing.expect_value(t, core.uv_files_root(state), root)
		testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Files)
	}
	root := fmt.tprintf("%s/test-5", dir)
	path := fmt.tprintf("%s/example.txt", root)
	r := open(path, me)
	if !testing.expect(t, r.ok && core.cur() != nil, r.error) do return
	testing.expect_value(t, len(state.projects), 0)
	testing.expect_value(t, core.cur().agent, core.Session_Agent.Files)
	testing.expect_value(t, core.cur().project_id, u64(0))
	testing.expect_value(t, core.cur().cwd, root)
	testing.expect_value(t, len(core.cur().tabs), 1)
	testing.expect(t, open(root, me).ok)
	testing.expect_value(t, len(core.cur().tabs), 1)
	for caller in ([]core.Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Script}}) {
		_, _, err := core.fs_check(path, caller)
		testing.expect(t, err != "")
	}
	_, _, err := core.fs_check(path, me)
	testing.expect_value(t, err, "")
	sessions, _ := core.ui_view_json(state, "sessions", {})
	testing.expect_value(t, core.json_path(sessions, "open.#"), "0")
	for web in ([]bool{false, true}) {
		ws, _ := core.ui_view_json(state, "workspaces", {web = web})
		testing.expect_value(t, core.json_path(ws, "recent_folders.#"), "12")
		testing.expect_value(t, core.json_path(ws, "recent_folders.0.label"), "test-5")
		testing.expect_value(t, strings.contains(ws, root), !web)
	}
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, core.run_command(core.Add_Project{cwd = root}, me).ok)
	testing.expect_value(t, len(state.projects), 1)
	testing.expect_value(t, core.cur().project_id, state.projects[0].id)
	ws, _ := core.ui_view_json(state, "workspaces", {})
	testing.expect_value(t, core.json_path(ws, "recent_folders.#"), "11")
	state^ = {}
	testing.expect_value(t, core.workspace_restore(saved), "")
	core.files_workspace_check()
	ws, _ = core.ui_view_json(state, "workspaces", {})
	testing.expect_value(t, core.json_path(ws, "recent_folders.#"), "12")
	testing.expect_value(t, core.json_path(ws, "recent_folders.0.path"), root)
	testing.expect_value(t, len(state.projects), 0)
}

@(test)
files_project_tabs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "draft.txt", "draft")
	agent := core.cur().active_tab
	me := core.Caller{kind = .UI}
	testing.expect(t, core.run_command(core.Set_Files_Filter{text = "needle"}, me).ok)
	for tab in ([]string{"files", "jobs", "tools", "project_settings", "files", "sessions"}) {
		cmd, why := core.parse_command(fmt.tprintf(`{{"type":"set_left_tab","tab":%q,"keep_layout":true}}`, tab), context.temp_allocator)
		if !testing.expect_value(t, why, "") do return
		testing.expect(t, core.run_command(cmd, me).ok)
		testing.expect_value(t, state.files.filter, "needle")
		testing.expect_value(t, core.json_path(core.state_json(), "layout.left_tab"), tab)
	}
	opened := core.run_command(core.Open_File{path = "draft.txt"}, me)
	if !testing.expect(t, opened.ok, opened.error) do return
	testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Files)
	for tab in ([]core.Left_Tab{.Sessions, .Files, .Tools, .Jobs, .Sessions}) {
		testing.expect(t, core.run_command(core.Set_Left_Tab{tab = tab}, me).ok)
		testing.expect_value(t, core.cur().active_tab, tab == .Sessions ? agent : opened.created_id)
		if tab == .Sessions {
			status, _ := core.ui_view_json(state, "status", {})
			testing.expect_value(t, core.json_path(status, "active_tab"), fmt.tprint(agent))
			strip := core.pane_strip(core.cur(), core.focused_pane())
			testing.expect(t, len(strip) == 1 && strip[0] == agent)
		}
	}
}

// The picker, Quick Open and a Finder drop all send open_workspace. The
// deepest project owns an alias when the current session does not hold it.
@(test)
files_workspace_in_project :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	me := core.Caller{kind = .UI}
	session, project := state.current_session, core.cur().project_id
	agent := core.cur().active_tab
	root := fmt.tprintf("%s/inner", dir)
	alias := fmt.tprintf("%s/alias", dir)
	fwrite(root, "src/lib/main.c", "hello")
	testing.expect(t, os.symlink(root, alias) == nil)
	for nested in ([]bool{false, true}) {
		if nested {
			r := core.run_command(core.Add_Project{cwd = root}, me)
			if !testing.expect(t, r.ok, r.error) do return
			project = r.created_id
		}
		for suffix in ([]string{"/src/lib", "/src/lib/main.c"}) {
			if nested do testing.expect(t, core.run_command(core.Show_No_Session{}, me).ok)
			else do testing.expect(t, core.run_command(core.Focus_Session{session = session}, me).ok)
			r := core.run_command(core.Open_Workspace{path = fmt.tprintf("%s%s", alias, suffix)}, me)
			if !testing.expect(t, r.ok, r.error) do return
			testing.expect_value(t, state.layout.left_tab, core.Left_Tab.Files)
			testing.expect_value(t, state.selected_project, project)
			testing.expect_value(t, len(state.files.recent_folders), 0)
			testing.expect_value(t, core.files_workspace(state), "")
			if !nested do testing.expect_value(t, state.current_session, session)
			if suffix == "/src/lib" do continue
			if !testing.expect(t, core.cur() != nil) do return
			testing.expect_value(t, core.cur().project_id, project)
			testing.expect_value(t, core.cur().active_tab, r.created_id)
			if nested {
				testing.expect_value(t, core.cur().agent, core.Session_Agent.Files)
				files := state.current_session
				testing.expect(t, core.run_command(core.Show_No_Session{}, me).ok)
				testing.expect(t, core.run_command(core.Open_Workspace{path = alias}, me).ok)
				testing.expect_value(t, state.current_session, files)
			} else {
				testing.expect(t, core.run_command(core.Set_Left_Tab{tab = .Sessions}, me).ok)
				testing.expect_value(t, core.cur().active_tab, agent)
			}
		}
	}
}

@(test)
files_workspace_promotion :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for caller in ([]core.Caller{{kind = .Internal}, {kind = .Script}, {kind = .UI}}) {
		dir := fsetup()
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		fwrite(dir, "draft.txt", "draft")
		path := fmt.tprintf("%s/draft.txt", dir)
		me := core.Caller{kind = .UI}
		first := core.run_command(core.Open_Workspace{path = path}, me)
		if !testing.expect(t, first.ok, first.error) do return
		for _ in 0 ..< 2 {
			added := core.run_command(core.Add_Project{cwd = dir}, caller)
			if !testing.expect(t, added.ok, added.error) do return
			testing.expect_value(t, len(state.files.recent_folders), 0)
			testing.expect_value(t, core.cur().project_id, added.created_id)
			testing.expect_value(t, core.run_command(core.Open_Workspace{path = path}, me).created_id, first.created_id)
			testing.expect_value(t, len(state.open_sessions), 1)
		}
	}
}

// The current session wins (including a sibling checkout), then the deepest
// project, then off-screen Home. Only an unclaimed open can add a recent.
@(test)
files_workspace_owners :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	core.tk_env(t, "DECKHAND_CMD", "/usr/bin/false")
	dir := core.tk_dir(t, "owner")
	core.tk_env(t, "HOME", dir)
	core.tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/p/pi", dir))
	core.tk_home(t, dir)
	Screen :: enum {None, Worktree, Home, Ad_Hoc, Files, Other_Project, No_Home, Empty}
	Owner :: enum {Current, Project, Home, Fallback, Refused}
	Branch :: enum {Stay, Select_Current, Show_Home, Legacy, Select_Project, Already_Selected, Existing_Files, Empty_Project, New_Folder, Reuse_Folder, Remember_Back, Keep_Back, Document, Folder, Refused}
	hits: [Branch]int
	paths := []string{"p/src", "work/src", "atlas/log", "notes/today", "a/sub", "elsewhere/example", "p/.env.example",
	                 ".ssh/x", "p/pi/auth.json", "other/.env.example", "p/sub/nested", "trees/checkout/src", "other/.npmrc", "q/src"}
	for screen in Screen do for rel in paths do for file in ([]bool{false, true}) {
		tk_window_reset()
		project, inner, other := core.new_id(), core.new_id(), core.new_id()
		append(&state.projects, core.Project{id = project, label = "P", cwd = fmt.tprintf("%s/p", dir)})
		append(&state.projects, core.Project{id = inner, cwd = fmt.tprintf("%s/p/sub", dir)})
		append(&state.projects, core.Project{id = other, label = "Q", cwd = fmt.tprintf("%s/q", dir)})
		state.selected_project = project
		append(&state.files.checkouts, core.Files_Checkout{base = state.projects[0].cwd, path = fmt.tprintf("%s/trees/checkout", dir)})
		state.settings.folders[.Sessions] = fmt.tprintf("%s/notes/sessions", dir)
		session := core.Open_Session{id = core.new_id(), project_id = project, cwd = fmt.tprintf("%s/work", dir)}
		if screen == .Other_Project do session.project_id, session.cwd = other, state.projects[2].cwd
		append(&session.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, status = .Exited})
		session.active_tab = session.tabs[0].id
		append(&state.open_sessions, session)

		home := core.Open_Session{id = core.new_id(), home = true, cwd = fmt.tprintf("%s/home", dir)}
		append(&home.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, status = .Running})
		home.active_tab = home.tabs[0].id
		if screen != .No_Home && screen != .Empty {
			append(&state.open_sessions, home)
			state.home = home.id
		}
		// Opening the folder itself must reuse its Files session even
		// before the file router has a document to dispatch.
		a := fmt.tprintf("%s/%s", dir, file ? "a" : "a/sub")
		ids := [Screen]u64{.None = 0, .Worktree = session.id, .Home = home.id, .Ad_Hoc = core.new_id(), .Files = core.new_id(),
		                   .Other_Project = session.id, .No_Home = session.id, .Empty = 0}
		for id in ([]u64{ids[.Ad_Hoc], ids[.Files]}) {
			s := core.Open_Session{id = id, agent = .Files, cwd = id == ids[.Ad_Hoc] ? a : state.projects[0].cwd, project_id = id == ids[.Ad_Hoc] ? 0 : project}
			append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Editor_Tab{path = fmt.tprintf("%s/old", s.cwd)}})
			s.active_tab = s.tabs[0].id
			append(&state.open_sessions, s)
		}
		if screen == .Empty do state.open_sessions = {}
		state.current_session, state.home_open = ids[screen], screen == .Home
		// A standalone parent must not capture a registered child in Open_File.
		if screen == .None && rel == "trees/checkout/src" {
			core.remember_workspace(fmt.tprintf("%s/trees", dir))
			state.files.standalone = true
		}
		recent := len(state.files.recent_folders)
		for &s in state.open_sessions do core.session_panes_init(&s)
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
		before := owner == .Refused ? core.state_full_json(state) : ""
		r := core.run_command(core.Open_Workspace{path = path}, {kind = .UI})
		msg := fmt.tprintf("%v %s file=%v: want %v (%s)", screen, rel, file, owner, r.error)
		if owner == .Refused {
			hits[.Refused] += 1
			testing.expect(t, !r.ok && core.state_full_json(state) == before, msg)
			continue
		}
		// Atlas has no IDE: its document shows on its page (Sessions); a folder browses in Files
		atlas_doc := file && (owner == .Home || (owner == .Current && screen == .Home))
		if !testing.expect(t, r.ok && state.layout.left_tab == (atlas_doc ? .Sessions : .Files), msg) do continue
		testing.expect(t, len(state.files.recent_folders) == recent + (owner == .Fallback ? 1 : 0), msg)
		s := core.cur()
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
			testing.expect(t, core.files_workspace(state) == (file ? filepath.dir(path) : path), msg)
			if reuse do testing.expect(t, state.current_session == ids[.Ad_Hoc], msg)
		case .Refused: unreachable()
		}
	}
	for n, branch in hits do testing.expectf(t, n > 0, "unvisited routing branch: %v", branch)
}

@(test)
files_workspace_promote_tree :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	me := core.Caller{kind = .UI}
	root := fmt.tprintf("%s/x", dir)
	outside := fmt.tprintf("%s/xyz", dir)
	os.make_directory_all(outside)
	for rel in ([]string{"src/a.c", "docs/readme.txt"}) do fwrite(root, rel, "example")
	os.make_directory_all(fmt.tprintf("%s/a/b", root))
	core.remember_workspace(fmt.tprintf("%s/disconnected", root), missing = true)
	for path in ([]string{outside, fmt.tprintf("%s/src/a.c", root), fmt.tprintf("%s/docs/readme.txt", root), fmt.tprintf("%s/a/b", root)}) {
		r := core.run_command(core.Open_Workspace{path = path}, me)
		if !testing.expect(t, r.ok, r.error) do return
	}
	testing.expect(t, state.files.standalone && len(state.open_sessions) == 2 && len(state.files.recent_folders) == 5)
	added := core.run_command(core.Add_Project{cwd = root}, {kind = .UI, hub = true})
	if !testing.expect(t, added.ok, added.error) do return
	testing.expect(t, !state.files.standalone && len(state.files.missing_folders) == 0)
	testing.expect(t, len(state.files.recent_folders) == 1 && state.files.recent_folders[0] == outside)
	for s in state.open_sessions do testing.expect_value(t, s.project_id, added.created_id)
	testing.expect(t, core.run_command(core.Focus_Session{session = state.open_sessions[0].id}, me).ok)
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	// The per-session restore bound applies to the combined tabs, not each source.
	for _ in 1 ..< core.FILES_TABS_MAX {
		core.pane_add_tab(&state.open_sessions[1], core.Tab{id = core.new_id(), kind = core.Editor_Tab{path = fmt.tprintf("%s/docs/readme.txt", root)}})
	}
	large := strings.clone(core.workspace_json(), context.temp_allocator)
	state^ = {}
	testing.expect_value(t, core.workspace_restore(saved), "")
	core.files_workspace_check()
	if !testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 2) do return
	s := &state.open_sessions[0]
	for tab, i in s.tabs {
		et, ok := tab.kind.(core.Editor_Tab)
		testing.expect(t, ok && et.path == fmt.tprintf("%s/%s", root, i == 0 ? "src/a.c" : "docs/readme.txt"))
	}
	testing.expect_value(t, s.active_tab, s.tabs[0].id)
	state^ = {}
	testing.expect_value(t, core.workspace_restore(large), "")
	core.files_workspace_check()
	testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == core.FILES_TABS_MAX)
}

// While the project is marked missing, its returning folder can be opened
// locally. The next scan must adopt it, whether discovered or kept by hand.
@(test)
files_workspace_reappears :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for listed in ([]bool{false, true}) {
		dir := fsetup()
		core.tk_env(t, "HOME", dir)
		core.tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", dir))
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		root := fmt.tprintf("%s/repo", dir)
		added := core.run_command(core.Add_Project{cwd = root})
		if !testing.expect(t, added.ok && state.projects[0].missing, added.error) do return
		core.remember_workspace(fmt.tprintf("%s/offline", root), missing = true)
		fwrite(root, "src/a.txt", "draft")
		opened := core.run_command(core.Open_Workspace{path = fmt.tprintf("%s/src/a.txt", root)}, {kind = .UI})
		if !testing.expect(t, opened.ok && core.files_ad_hoc(core.cur()), opened.error) do return
		if listed do fwrite(core.pi_store_dir(root), "session.jsonl", fmt.tprintf(`{{"type":"session","id":"test","cwd":%q}}` + "\n", root))
		core.rescan_now(claude = false)
		core.files_workspace_check()
		p := core.find_project(added.created_id)
		testing.expect(t, p != nil && !p.missing && (p.dir != "") == listed)
		testing.expect(t, core.cur().project_id == added.created_id && core.cur().active_tab == opened.created_id)
		testing.expect(t, len(state.files.recent_folders) == 0 && len(state.files.missing_folders) == 0)
	}
}

// A vanished checkout can lose its project id entirely. A file opened before
// rediscovery still belongs to the checkout, including after a restart.
@(test)
files_workspace_rediscovered :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	for forgotten in ([]bool{false, true}) {
		dir := fsetup()
		core.tk_env(t, "HOME", dir)
		core.tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/pi", dir))
		state.projects, state.open_sessions, state.current_session = {}, {}, 0
		root := fmt.tprintf("%s/repo", dir)
		path := fmt.tprintf("%s/src/a.txt", root)
		if forgotten {
			ui := core.Caller{kind = .UI}
			testing.expect(t, core.run_command(core.Add_Project{cwd = root}, ui).ok)
			r := core.run_command(core.Projects_Forget_Missing{}, ui)
			testing.expect(t, r.ok && core.json_path(r.data, "removed") == "1", r.error)
		} else {
			fwrite(core.pi_store_dir(root), "session.jsonl", fmt.tprintf(`{{"type":"session","id":"test","cwd":%q}}` + "\n", root))
		}
		core.rescan_now(claude = false)
		for p in state.projects do testing.expect(t, p.cwd != root)
		fwrite(root, "src/a.txt", "draft")
		opened := core.run_command(core.Open_Workspace{path = path}, {kind = .UI})
		if !testing.expect(t, opened.ok && core.files_ad_hoc(core.cur()), opened.error) do return
		core.rescan_now(claude = false)
		if !testing.expect(t, !core.files_ad_hoc(core.cur()) && core.cur().active_tab == opened.created_id, "rescan adopts the open file") do return
		for restart in ([]bool{false, true}) {
			if restart {
				saved := strings.clone(core.workspace_json(), context.temp_allocator)
				state^ = {}
				core.rescan_now(claude = false)
				testing.expect_value(t, core.workspace_restore(saved), "")
			}
			core.files_workspace_check()
			if !testing.expect(t, len(state.files.recent_folders) == 0 && len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 1) do return
			s := &state.open_sessions[0]
			p := core.find_project(s.project_id)
			et, editor := s.tabs[0].kind.(core.Editor_Tab)
			testing.expect(t, p != nil && p.cwd == root && p.by_hand == forgotten && editor && et.path == path)
		}
	}
}

// A row resolves in the displayed tree, not against the session's active file.
// Undo must use the actual completed path and never re-stamp an edited copy.
@(test)
explorer_row_actions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	defer toast_clear()
	state.layout.left_tab = .Files
	core.session_panes_init(core.cur())
	fwrite(dir, "folder/a.txt", "a")
	assert(core.run_command(core.Files_Expand{path = "folder", expanded = true}, {kind = .Script}).ok)
	file := fmt.tprintf("%s/folder/a.txt", dir)
	testing.expect(t, core.files_batch_paths(dir, {file}, 0) && !core.files_batch_paths(dir, {file, file}, 0), "one visible row, never repeated")
	b: UI_Host_Bridge
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ok := ui_bridge_init(&b, {ui_dir = #directory + "/../ui", run = proc(cmd: core.Command) -> core.Result {
		#partial switch x in cmd {
		case core.Send_Text:
			assert(x.generated && x.tab_id == core.session_work_tab(core.cur()).id)
			return core.fail(x.text) // intercept before the terminal
		case core.New_Shell_Tab:
			assert(x.cwd == fmt.tprintf("%s/folder", core.cur().cwd) && x.session == state.current_session)
			return core.fail("shell intercepted")
		case core.Open_File: return core.run_command(core.Show_File{path = x.path}, {kind = .UI})
		}
		return core.run_command(cmd, {kind = .UI})
	}})
	if !testing.expect(t, ok) do return
	defer ui_bridge_destroy(&b)
	args := make(json.Object, context.temp_allocator)
	args["path"] = json.String(file)
	{
		args := make(json.Object, context.temp_allocator)
		tab := core.session_work_tab(core.cur())
		before := tab^
		defer tab^ = before
		paths := make(json.Array, context.temp_allocator)
		append(&paths, json.String(file), json.String(filepath.dir(file)))
		args["paths"] = paths
		args["tab_id"] = json.Integer(tab.id)
		testing.expect(t, ui_bridge_native(&b, "explorer_insert", args) != "", "no exited prompt")
		tab.status, tab.has_term = .Running, true
		testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), fmt.tprintf("'%s' '%s/folder' ", file, dir))
		args["relative"] = json.Boolean(true)
		for kind in ([]core.Tab_Kind{core.Pi_Tab{}, core.Claude_Tab{}, core.Claude_Tab{harness = .Codex}, core.Shell_Tab{}}) {
			tab.kind = kind
			_, shell := kind.(core.Shell_Tab)
			testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), shell ? "'folder/a.txt' 'folder' " : "folder/a.txt folder ")
		}
		args["tab_id"] = json.Integer(0)
		testing.expect_value(t, ui_bridge_native(&b, "explorer_insert", args), "Focus a local terminal or agent again")
	}
	testing.expect_value(t, ui_bridge_native(&b, "explorer_open_terminal", args), "shell intercepted")
	// A checkout override must not open a terminal in the owning session.
	session := core.cur()
	old_cwd := session.cwd
	session.cwd = filepath.dir(dir)
	core.files_checkout_set(session.cwd, dir)
	testing.expect(t, ui_bridge_native(&b, "explorer_open_terminal", args) != "shell intercepted", "sibling checkout cannot launch a terminal")
	core.files_checkout_drop(0)
	session.cwd = old_cwd
	fwrite(dir, "first.txt", "first")
	assert(core.run_command(core.Show_File{path = "first.txt"}, {kind = .UI}).ok)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_open_side", args), "")
	testing.expect(t, len(core.cur().ide.panes) == 2 && len(core.cur().panes) == 1 && len(core.cur().tabs) == 3, "show the file on the right")
	state.layout.left_tab = .Files
	for &tab in core.cur().tabs do if et, is := &tab.kind.(core.Editor_Tab); is do et.preview = true
	view, _ := core.ui_view_json(state, "files", {}, &core.Ui_Control_Plane{explorer = true})
	testing.expect(t, core.json_path(view, "visible.1.preview_tab") == fmt.tprintf("%d", core.cur().active_tab) && core.json_path(view, "visible.0.preview_tab") == "<missing>", "only the matching preview has a handle")
	name := fmt.tprintf("%s/new", dir)
	to := fmt.tprintf("%s/renamed", dir)
	for cmd in ([]core.Command{core.Create_Dir{path = name}, core.Rename_Path{from = name, to = to}}) {
		ok, why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = core.command_type(cmd), args = core.command_wire_json(cmd)})
		testing.expect(t, ok, why)
	}
	if !testing.expect_value(t, len(b.explorer_undo.ops), 2) do return
	testing.expect(t, b.explorer_undo.ops[0].kind == .Create && b.explorer_undo.ops[1].kind == .Move)
	args["serial"] = json.Integer(b.explorer_undo.ops[1].serial)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_undo", args), "")
	testing.expect(t, os.is_dir(name) && !os.exists(to))
	fwrite(dir, "new/changed", "kept")
	args["serial"] = json.Integer(b.explorer_undo.ops[0].serial)
	testing.expect(t, ui_bridge_native(&b, "explorer_undo", args) != "" && os.is_dir(name), "never remove a non-empty new directory")
	// One drag is one undo record, even when it moves several rows.
	fwrite(dir, "one", "one")
	fwrite(dir, "two", "two")
	core.files_refresh()
	paths := make(json.Array, context.temp_allocator)
	for name in ([]string{"one", "two"}) do append(&paths, json.String(fmt.tprintf("%s/%s", dir, name)))
	args["paths"] = paths
	args["dir"] = json.String(fmt.tprintf("%s/folder", dir))
	testing.expect_value(t, ui_bridge_native(&b, "explorer_move", args), "")
	if !testing.expect(t, len(b.explorer_undo.ops) == 1 && len(b.explorer_undo.ops[0].items) == 2) do return
	for path in paths do testing.expect(t, !os.exists(string(path.(json.String))))
	args["serial"] = json.Integer(b.explorer_undo.ops[0].serial)
	testing.expect_value(t, ui_bridge_native(&b, "explorer_undo", args), "")
	for path in paths do testing.expect(t, os.exists(string(path.(json.String))))
	// Two Finder sources with the same name: the first is uniquely named by
	// the worker. Only its own Finished event can advance the copy queue.
	args["dir"] = json.String(dir)
	clear(&paths)
	append(&paths, json.String("/outside/a"), json.String("/else/a"))
	args["paths"] = paths
	testing.expect_value(t, ui_bridge_native(&b, "explorer_import", args), "")
	if !testing.expect_value(t, len(b.copies.items), 2) do return
	for it in b.copies.items do testing.expect(t, it.unique && it.to == fmt.tprintf("%s/a", dir))
	b.copies.request = 31
	fwrite(dir, "a copy", "first")
	result := core.Result{ok = true, data = fmt.tprintf(`{{"path":"%s/a copy"}}`, dir)}
	ui_bridge_finished(core.Finished_Event{request_id = 30, result = result})
	testing.expect(t, b.copies.done == 0 && len(b.explorer_undo.ops) == 0)
	ui_bridge_finished(core.Finished_Event{request_id = 31, result = result})
	fwrite(dir, "a copy", "user edited this")
	b.copies.request = 32
	ui_bridge_finished(core.Finished_Event{request_id = 32, result = core.fail("refused")})
	if !testing.expect_value(t, len(b.explorer_undo.ops), 1) do return
	u := b.explorer_undo.ops[0]
	testing.expect(t, u.kind == .Copy && len(u.items) == 1 && u.items[0].path == fmt.tprintf("%s/a copy", dir))
	testing.expect(t, core.files_undo_check(u, dir) != "", "an edit before the second result protects the first copy")
}

// A burst must schedule just its final query, not scan on every field change.
@(test)
explorer_filter_burst :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.layout.left_tab = .Files
	paths := make([]string, 100_000, context.temp_allocator)
	for &path, i in paths do path = fmt.tprintf("src/project/%d/workspace/feature_%d.odin", i%100, i)
	core.fs_model.files[root] = core.File_List{list = paths, revision = 1}
	defer delete_key(&core.fs_model.files, root)
	b := UI_Host_Bridge{}
	b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
	query := "workspace"
	start := time.tick_now()
	for i in 1 ..= len(query) {
		ok, why := ui_bridge_dispatch(&b, {route = .Command, trust = .Bundled, kind = .Core, action_id = "set_files_filter", args = fmt.tprintf(`{{"text":"%s"}}`, query[:i])})
		testing.expect(t, ok, why)
		ui_bridge_filter_tick(&b)
	}
	fmt.printf("100k burst: %.4f ms/key, filter before pause %q\n", time.duration_milliseconds(time.tick_since(start))/f64(len(query)), state.files.filter)
	testing.expect_value(t, state.files.filter, "")
	b.filter_timer.at._nsec -= i64(100 * time.Millisecond)
	ui_bridge_filter_tick(&b)
	testing.expect_value(t, state.files.filter, query)
	v: core.Files_View
	defer core.files_view_free(&v)
	first := time.tick_now()
	testing.expect(t, core.files_filter_step(&v, root, query))
	fmt.printf("100k first ranked slice: %.4f ms plus 100 ms debounce; %d ranked paths\n", time.duration_milliseconds(time.tick_since(first)), len(v.filter.hits))
	testing.expect(t, len(v.filter.hits) > 0 && !v.filter.done && v.filter.next < len(paths))
}

@(test)
explorer_filter_enter :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	fwrite(root, "domain.txt", "shallow")
	fwrite(root, "src/main", "best")
	assert(core.run_command(core.Set_Left_Tab{tab = .Files}, {kind = .UI}).ok)
	paths := []string{"domain.txt", "src/main"}
	core.fs_model.files[root] = core.File_List{list = paths, revision = 1}
	defer delete_key(&core.fs_model.files, root)
	defer core.quick_open_clear(&core.files_ui.filter)
	b := UI_Host_Bridge{}
	b.cfg.platform = "macos"
	b.cfg.run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, {kind = .UI})}
	b.pending = make([dynamic]UI_Bridge_Event)
	defer delete(b.pending)
	defer delete(b.result_json)
	defer core.files_filter_delay(&b.filter_timer)
	old := ui_bridge_live
	ui_bridge_live = &b
	defer ui_bridge_live = old
	ok, why := ui_bridge_dispatch(&b, {route = .Command, trust = .Bundled, kind = .Core, action_id = "set_files_filter", args = `{"text":"main"}`})
	testing.expect(t, ok, why)
	testing.expect_value(t, state.files.filter, "")
	args := make(json.Object, context.temp_allocator)
	args["text"] = json.String("main")
	testing.expect_value(t, ui_bridge_native(&b, "explorer_filter_submit", args), "")
	if !testing.expect_value(t, state.files.filter, "main") do return
	for _ in 0 ..< 3 {
		core.files_filter_step(&core.files_ui, root, state.files.filter)
		ui_bridge_filter_tick(&b)
	}
	testing.expect_value(t, core.active_tab().title, "main")
	testing.expect_value(t, len(core.cur().tabs), 2)
}

// On the live native frame thread (app_frames_called != 0), a cold folder must not run
// synchronous fs_read_dir: files_rows returns empty with files_root_loading(dir) == true,
// and once the worker finishes via inbox_drain, the next files_rows returns the entries.
@(test)
files_cold_dir_async_on_frame_thread :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	fwrite(dir, "alpha.txt", "a")
	fwrite(dir, "beta.txt", "b")
	core.files_refresh()
	saved_frames := core.app_frames_called
	defer core.app_frames_called = saved_frames
	core.app_frames_called = 1

	rows0 := core.files_rows(dir, web = false)
	testing.expect_value(t, len(rows0), 0)
	testing.expect(t, core.files_root_loading(dir), "cold folder reports loading while worker runs")

	// Wait for the worker's File_List_Done to arrive on the inbox and run files_listing_done().
	deadline := time.tick_add(time.tick_now(), 2 * time.Second)
	for core.files_listing != nil && time.tick_diff(time.tick_now(), deadline) > 0 {
		core.inbox_drain()
		time.sleep(2 * time.Millisecond)
	}
	core.inbox_drain()
	testing.expect(t, !core.files_root_loading(dir), "loading clears once worker finishes")
	rows1 := core.files_rows(dir, web = false)
	testing.expect_value(t, len(rows1), 2)
}

// An IDE-only folder owns its documents, not a project or an agent. Going
// offline for two saves must be indistinguishable from reopening straight away.
@(test)
files_workspace_restore :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	root := fmt.tprintf("%s/Sketch", dir)
	away := fmt.tprintf("%s/offline", dir)
	folder := fmt.tprintf("%s/src", root)
	a, b := fmt.tprintf("%s/a.txt", folder), fmt.tprintf("%s/b.md", root)
	fwrite(root, "src/a.txt", "a")
	fwrite(root, "b.md", "# b")
	me := core.Caller{kind = .UI}
	for cmd in ([]core.Command{core.Open_Workspace{path = root}, core.Files_Expand{path = folder, expanded = true}, core.Open_File{path = a}, core.Markdown_Open{path = b}}) {
		r := core.run_command(cmd, me)
		if !testing.expectf(t, r.ok, "%s: %s", core.command_type(cmd), r.error) do return
	}
	s := core.cur()
	if !testing.expect(t, s != nil && len(s.tabs) == 2) do return
	r := core.run_command(core.Split_Pane{pane = s.ide.focused_pane, direction = .Down, tab_id = s.tabs[1].id}, me)
	if !testing.expect(t, r.ok, r.error) do return
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	for offline in ([]bool{false, true}) {
		data := saved
		if offline {
			assert(os.rename(root, away) == nil)
			for _ in 0 ..< 2 {
				state^ = {}
				testing.expect_value(t, core.workspace_restore(data), "")
				testing.expect(t, len(state.files.missing_folders) == 1 && len(state.open_sessions) == 0)
				testing.expect(t, !core.run_command(core.Open_Workspace{path = root}, me).ok)
				data = strings.clone(core.workspace_json(), context.temp_allocator)
			}
			assert(os.rename(away, root) == nil)
		} else {
			state^ = {}
			testing.expect_value(t, core.workspace_restore(data), "")
		}
		testing.expect(t, core.run_command(core.Open_Workspace{path = root}, me).ok)
		core.files_workspace_check()
		s = core.cur()
		if !testing.expectf(t, core.files_ad_hoc(s) && len(s.tabs) == 2 && len(state.projects) == 0, "restore both documents, offline=%v", offline) do continue
		et, editor := s.tabs[0].kind.(core.Editor_Tab)
		mt, markdown := s.tabs[1].kind.(core.Markdown_Tab)
		testing.expect(t, editor && et.path == a && markdown && mt.path == b)
		testing.expect(t, len(s.ide.panes) == 2 && s.ide.nodes[s.ide.root].dir == .Down && s.tabs[0].pane != s.tabs[1].pane)
		testing.expect(t, s.active_tab == s.tabs[1].id && s.ide.focused_pane == s.tabs[1].pane)
		testing.expect(t, core.files_is_open(folder) && len(state.files.missing_folders) == 0)
		added := core.run_command(core.Add_Project{cwd = root}, me)
		testing.expect(t, added.ok && s.project_id == added.created_id && len(state.files.recent_folders) == 0)
		project := strings.clone(core.workspace_json(), context.temp_allocator)
		state^ = {}
		testing.expect_value(t, core.workspace_restore(project), "")
		testing.expect(t, len(state.open_sessions) == 1 && len(state.open_sessions[0].ide.panes) == 2 && len(state.open_sessions[0].tabs) == 2)
	}
	// An existing workspace has just paths and a project without ide_panes.
	state^ = {}
	legacy := fmt.tprintf(`{{"v":1,"files":{{"recent_folders":[%q]}},"projects":[{{"cwd":%q}}],"files_sessions":[{{"project":%q,"tabs":[{{"kind":"editor","path":%q}}]}}]}}`, away, root, root, a)
	testing.expect_value(t, core.workspace_restore(legacy), "")
	testing.expect(t, len(state.files.recent_folders) == 1 && len(state.open_sessions) == 1 && len(state.open_sessions[0].tabs) == 1)
}

@(test)
files_workspace_forget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := fsetup()
	state.projects, state.open_sessions, state.current_session = {}, {}, 0
	fwrite(root, "src/a.txt", "a")
	me := core.Caller{kind = .UI}
	assert(core.run_command(core.Open_Workspace{path = root}, me).ok)
	assert(core.run_command(core.Files_Expand{path = fmt.tprintf("%s/src", root), expanded = true}, me).ok)
	r := core.run_command(core.Open_File{path = fmt.tprintf("%s/src/a.txt", root)}, me)
	if !testing.expect(t, r.ok, r.error) do return
	e := editor_of(r.created_id)
	ed_insert(e, "draft")
	cmd, why := core.parse_command(fmt.tprintf(`{{"type":"forget_workspace","path":%q}}`, root), context.temp_allocator)
	if !testing.expect_value(t, why, "") do return
	for caller in ([]core.Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}, {kind = .Control}}) {
		testing.expect(t, !core.run_command(cmd, caller).ok && len(state.files.recent_folders) == 1)
	}
	testing.expect(t, core.run_command(cmd, me).ok)
	testing.expect(t, editor_of(r.created_id) == e && editor_dirty(e) && tb_text(&e.buf, context.temp_allocator) == "drafta")
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, !strings.contains(saved, root))
	state^ = {}
	testing.expect_value(t, core.workspace_restore(saved), "")
	testing.expect(t, len(state.files.recent_folders) == 0 && len(state.files.expanded) == 0)
	testing.expect(t, core.run_command(core.Open_Workspace{path = root}, me).ok && core.cur() == nil)
}
