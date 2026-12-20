package main

// Worktrees and branches through the command layer (worktrees.odin): a temp
// repository with a fake HOME (never the user's git config or repos): the
// main checkout, a merged clean worktree, a dirty worktree ahead of main, a
// detached one, one whose folder is gone, branches without a worktree.
// The scan, detection from inside a worktree, files_set_root, clean up's
// refusals and its confirmation, worktree_session.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"

when ODIN_OS == .Darwin {
	foreign import wt_sys "system:System"
	@(default_calling_convention = "c")
	foreign wt_sys {
		@(link_name = "clonefile")
		wt_darwin_clonefile :: proc(src, dst: cstring, flags: u32) -> c.int ---
	}
}

@(private = "file")
wt_tmpl_root, wt_tmpl_linked: string

@(private = "file")
wt_clone_dir :: proc(src, dst: string) -> bool {
	when ODIN_OS == .Darwin {
		if wt_darwin_clonefile(strings.clone_to_cstring(src, context.temp_allocator), strings.clone_to_cstring(dst, context.temp_allocator), 0) == 0 do return true
		_, ok := core.run_bounded("", {"/bin/cp", "-pR", src, dst}, core.GIT_TIMEOUT)
		return ok
	} else {
		_, ok := core.run_bounded("", {"cp", "-a", src, dst}, core.GIT_TIMEOUT)
		return ok
	}
}

@(private = "file")
wt_ensure_template :: proc(t: ^testing.T) {
	if wt_tmpl_root != "" do return
	// Only immutable sources outlive this test, under the test process's private TMPDIR.
	if core.test_tmp_root == "" do testing.fail_now(t, "no test process temp folder")
	root := fmt.aprintf("%s/deckhand-wt-tmpl-%d", core.test_tmp_root, time.now()._nsec)
	linked := fmt.aprintf("%s-linked", root)
	main := fmt.tprintf("%s/proj", root)
	merged := fmt.tprintf("%s/proj-merged", root)
	dirty := fmt.tprintf("%s/proj-dirty", root)
	detached := fmt.tprintf("%s/proj-detached", root)
	gone := fmt.tprintf("%s/proj-gone", root)
	unmerged := fmt.tprintf("%s/proj-unmerged", root)
	if os.make_directory_all(main) != nil do testing.fail_now(t, main)
	wt_git(t, main, "init", "-q", "-b", "main")
	wt_write(t, fmt.tprintf("%s/a.txt", main), "a\n")
	wt_write(t, fmt.tprintf("%s/.gitignore", main), "node_modules/\ndist/\n.env*\n")
	wt_git(t, main, "add", ".")
	wt_git(t, main, "commit", "-qm", "init")
	wt_git(t, main, "worktree", "add", "-q", "-b", "merged-wt", merged)
	wt_git(t, main, "worktree", "add", "-q", "-b", "feature", dirty)
	wt_write(t, fmt.tprintf("%s/f.txt", dirty), "f\n")
	wt_git(t, dirty, "add", ".")
	wt_git(t, dirty, "commit", "-qm", "feature work")
	wt_write(t, fmt.tprintf("%s/a.txt", dirty), "changed\n") // dirty
	wt_write(t, fmt.tprintf("%s/new.txt", dirty), "untracked\n")
	// Most tests need real links but not the extra checkouts (each costs git
	// status on every scan, and a detached HEAD also costs git rev-list).
	if !wt_clone_dir(root, linked) do testing.fail_now(t, "copy linked worktree template")
	// a branch without a worktree, one commit ahead of main
	wt_git(t, main, "checkout", "-q", "-b", "topic")
	wt_write(t, fmt.tprintf("%s/t.txt", main), "t\n")
	wt_git(t, main, "add", ".")
	wt_git(t, main, "commit", "-qm", "topic work")
	wt_git(t, main, "checkout", "-q", "main")
	wt_git(t, main, "branch", "lonely") // merged, no worktree
	wt_git(t, main, "worktree", "add", "-q", "--detach", detached, "HEAD")
	wt_git(t, main, "worktree", "add", "-q", "-b", "gone-wt", gone)
	if os.remove_all(gone) != nil do testing.fail_now(t, gone)
	wt_git(t, main, "worktree", "add", "-q", "-b", "unmerged", unmerged)
	wt_write(t, fmt.tprintf("%s/u.txt", unmerged), "u\n")
	wt_git(t, unmerged, "add", ".")
	wt_git(t, unmerged, "commit", "-qm", "unmerged work")
	wt_tmpl_root, wt_tmpl_linked = root, linked
}

@(private = "file")
Wt_Fixture :: struct {
	root, main, merged, dirty, detached, gone, unmerged: string,
}

@(private = "file")
wt_git :: proc(t: ^testing.T, dir: string, args: ..string) {
	full := make([dynamic]string, context.temp_allocator)
	append(&full, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main")
	append(&full, ..args)
	_, ok := core.git_run(dir, ..full[:])
	if !ok do testing.fail_now(t, fmt.tprintf("git %v failed in %s", args, dir))
}

@(private = "file")
wt_write :: proc(t: ^testing.T, path, text: string) {
	if os.write_entire_file(path, transmute([]u8)text) != nil do testing.fail_now(t, path)
}

// A clean State with the repository as a project and an open session in
// the main checkout. ok = false without git.
@(private = "file")
wt_setup :: proc(t: ^testing.T, full := false) -> (f: Wt_Fixture, ok: bool) {
	// git_run uses posix_spawnp from the test process's cwd (git changes
	// directories later, with -C). Empty PATH entries also mean that cwd.
	path, set := os.lookup_env("PATH", context.temp_allocator)
	if !set do path = "/usr/bin:/bin"
	cwd, err := os.get_working_directory(context.temp_allocator)
	if err != nil do testing.fail_now(t, "cannot resolve PATH for git")
	for entry in strings.split(path == "" ? "." : path, ":", context.temp_allocator) {
		dir := strings.has_prefix(entry, "/") ? entry : fmt.tprintf("%s/%s", cwd, entry)
		if !core.exe_in(dir, "git") do continue
		ok = true
		break
	}
	if !ok do return f, false
	// Register cleanup before anything can fail, including a partial clone.
	parent := core.tk_dir(t, "deckhand-wt-test")
	core.tk_env(t, "HOME", parent)
	core.tk_env(t, "GIT_CONFIG_NOSYSTEM", "1")
	// A fake HOME alone doesn't stop inherited Git settings redirecting
	// writes outside the fixture. Dropping COUNT disables all key/value pairs.
	for name in ([]string{
		"GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_IMPLICIT_WORK_TREE", "GIT_INDEX_FILE",
		"GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_QUARANTINE_PATH",
		"GIT_SHALLOW_FILE", "GIT_GRAFT_FILE", "GIT_REPLACE_REF_BASE", "GIT_NO_REPLACE_OBJECTS",
		"GIT_NAMESPACE", "GIT_PREFIX", "GIT_INTERNAL_SUPER_PREFIX",
		"GIT_CONFIG", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM", "XDG_CONFIG_HOME",
		"GIT_CONFIG_COUNT", "GIT_CONFIG_PARAMETERS", "GIT_TEMPLATE_DIR", "GIT_EXEC_PATH",
	}) {
		core.tk_env_unset(t, name)
	}
	context.allocator = tk_window_reset()
	core.files_refresh()
	wt_ensure_template(t)
	f.root = fmt.aprintf("%s/repo", parent)
	if !wt_clone_dir(full ? wt_tmpl_root : wt_tmpl_linked, f.root) do testing.fail_now(t, "copy worktree fixture")
	if !strings.contains(f.root, "/deckhand-wt-test-") || !os.is_directory(f.root) do testing.fail_now(t, "worktree tests: no temp folder")
	home := fmt.tprintf("%s/home", f.root)
	if os.make_directory_all(home) != nil do testing.fail_now(t, home)
	os.set_env("HOME", home)
	f.main = fmt.aprintf("%s/proj", f.root)
	f.merged = fmt.aprintf("%s/proj-merged", f.root)
	f.dirty = fmt.aprintf("%s/proj-dirty", f.root)
	// Git stores absolute paths in two tiny files per linked checkout. Repoint
	// both to this test's private copy before running any commands in it.
	for name in ([]string{"proj-merged", "proj-dirty", "proj-detached", "proj-unmerged"}) {
		if !full && (name == "proj-detached" || name == "proj-unmerged") do continue
		wt_write(t, fmt.tprintf("%s/%s/.git", f.root, name), fmt.tprintf("gitdir: %s/.git/worktrees/%s\n", f.main, name))
		wt_write(t, fmt.tprintf("%s/.git/worktrees/%s/gitdir", f.main, name), fmt.tprintf("%s/%s/.git\n", f.root, name))
	}
	if full {
		f.detached = fmt.aprintf("%s/proj-detached", f.root)
		f.gone = fmt.aprintf("%s/proj-gone", f.root)
		f.unmerged = fmt.aprintf("%s/proj-unmerged", f.root)
		wt_write(t, fmt.tprintf("%s/.git/worktrees/proj-gone/gitdir", f.main), fmt.tprintf("%s/.git\n", f.gone))
	}
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(f.main), label = "proj"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("w-1"), project_id = state.projects[0].id, cwd = strings.clone(f.main)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return f, true
}

@(private = "file")
wt_teardown :: proc() {
	for _, t in core.terms {
		core.term_free(t)
		free(t)
	}
	clear(&core.terms)
}

// Scans the repository holding dir now (no gap) and waits for the result.
@(private = "file")
wt_scan_now :: proc(dir: string) -> ^core.Wt_Repo {
	if r := core.wt_repo_for(dir); r != nil {
		r.started = {}
		r.ok = false
	}
	r := core.wt_repo_for(dir)
	if r == nil do return nil
	for _ in 0 ..< 2000 {
		core.inbox_drain()
		if !r.loading && r.loaded do break
		time.sleep(5 * time.Millisecond)
	}
	return r
}

@(test)
wt_scan_lists_checkouts_and_branches :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return // no git here
	r := wt_scan_now(f.main)
	if !testing.expect(t, r != nil && r.loaded, "scanned") do return
	testing.expect_value(t, r.main, f.main)
	testing.expect_value(t, r.default_branch, "main")
	testing.expect_value(t, len(r.checkouts), 6)
	m := core.wt_checkout(r, f.main)
	if testing.expect(t, m != nil && m.main, "the main checkout") {
		testing.expect_value(t, r.checkouts[0].path, f.main) // first
		testing.expect_value(t, m.branch, "main")
		testing.expect_value(t, m.dirty, 0)
		testing.expect(t, !m.merged, "the default branch is not 'merged'")
	}
	mg := core.wt_checkout(r, f.merged)
	if testing.expect(t, mg != nil, "merged worktree") {
		testing.expect(t, mg.merged && mg.dirty == 0 && !mg.main, "merged and clean")
		testing.expect(t, core.wt_cleanable(r, mg^), "may be cleaned up")
	}
	d := core.wt_checkout(r, f.dirty)
	if testing.expect(t, d != nil, "dirty worktree") {
		testing.expect_value(t, d.branch, "feature")
		testing.expect_value(t, d.dirty, 2)
		testing.expect_value(t, d.ahead, 1)
		testing.expect_value(t, d.behind, 0)
		testing.expect(t, !d.merged && !core.wt_cleanable(r, d^), "not merged, not cleanable")
	}
	dt := core.wt_checkout(r, f.detached)
	if testing.expect(t, dt != nil, "detached worktree") {
		testing.expect(t, dt.detached && dt.branch == "", "detached")
		testing.expect(t, strings.has_prefix(core.wt_branch_label(dt^), "detached "), core.wt_branch_label(dt^))
		testing.expect_value(t, dt.ahead, 0)
		testing.expect(t, !core.wt_cleanable(r, dt^), "no branch: not cleanable")
	}
	g := core.wt_checkout(r, f.gone)
	if testing.expect(t, g != nil, "gone worktree") {
		testing.expect(t, g.missing && g.prunable, "missing and prunable")
		testing.expect(t, !core.wt_cleanable(r, g^), "not cleanable")
	}
	// branches without a worktree: topic (ahead, unmerged) and lonely (merged)
	topic, lonely: ^core.Wt_Branch
	for &b in r.branches {
		if b.name == "topic" do topic = &b
		if b.name == "lonely" do lonely = &b
	}
	if testing.expect(t, topic != nil && lonely != nil, "branches listed") {
		testing.expect(t, !topic.checkout && topic.ahead == 1 && !topic.merged, "topic: one ahead")
		testing.expect_value(t, topic.subject, "topic work")
		testing.expect(t, topic.date > 0, "a date")
		testing.expect(t, lonely.merged && !lonely.checkout, "lonely: merged")
	}
	// the command: read-only, for any caller; a pi tab only inside its own project
	res := core.run_command(core.List_Worktrees{}, {kind = .Script})
	testing.expect(t, res.ok, res.error)
	testing.expect_value(t, core.json_path(res.data, "worktrees.#"), "6")
	testing.expect_value(t, core.json_path(res.data, "worktrees.0.main"), "true")
	for i in 0 ..< 6 {
		path := core.json_path(res.data, fmt.tprintf("worktrees.%d.path", i))
		testing.expectf(t, core.json_path(res.data, fmt.tprintf("worktrees.%d.cleanable", i)) == (path == f.merged ? "true" : "<missing>"), "cleanable only for the merged one (%s)", path)
	}
	testing.expect_value(t, core.json_path(res.data, "default_branch"), "main")
	testing.expect_value(t, core.json_path(res.data, "loading"), "false")
	pan := core.run_command(core.List_Worktrees{path = f.main}, {kind = .Panel, tab_id = state.open_sessions[0].tabs[0].id})
	testing.expect(t, pan.ok, pan.error)
	testing.expect(t, !core.run_command(core.List_Worktrees{path = f.root}, {kind = .Script}).ok, "outside a project")
	// no change, inside the gap: no new scan
	runs := r.runs
	core.wt_repo_for(f.main)
	testing.expect_value(t, r.runs, runs)
	// a change under .git (HEAD, refs): scanned again when asked
	core.wt_path_changed(fmt.tprintf("%s/.git/refs/heads/topic", f.main))
	testing.expect(t, !r.ok, "a ref change makes it stale")
	wt_scan_now(f.main)
	testing.expect_value(t, r.runs, runs + 1)
	// a change in .git/objects is not one
	r.ok = true
	core.fs_model_changed(fmt.tprintf("%s/.git/objects/ab/cdef", f.main))
	testing.expect(t, r.ok, "objects: no rescan")
}

@(test)
wt_detected_from_inside_a_worktree :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return
	// the session runs in the dirty worktree (a project of its own)
	s := &state.open_sessions[0]
	delete(s.cwd)
	s.cwd = strings.clone(f.dirty)
	testing.expect_value(t, core.files_base(), f.dirty)
	w := core.wt_where(fmt.tprintf("%s", f.dirty))
	testing.expect(t, w.linked && w.top == f.dirty, "a linked worktree")
	testing.expect_value(t, w.common, core.wt_where(f.main).common)
	testing.expect(t, core.wt_checkout_err(f.dirty, f.main, listed = false) == "", "the main checkout is of the same repository")
	r := wt_scan_now(f.dirty)
	if !testing.expect(t, r != nil && r.loaded, "scanned") do return
	testing.expect_value(t, r.main, f.main)
	testing.expect_value(t, len(r.checkouts), 6)
	res := core.run_command(core.List_Worktrees{}, {kind = .Script})
	testing.expect(t, res.ok, res.error)
	testing.expect_value(t, core.json_path(res.data, "base"), f.dirty)
	testing.expect_value(t, core.json_path(res.data, "worktrees.0.path"), f.main)
	// a folder of a worktree: still its repository
	os.make_directory_all(fmt.tprintf("%s/sub", f.dirty))
	testing.expect_value(t, core.wt_where(fmt.tprintf("%s/sub", f.dirty)).top, f.dirty)
	// not a repository
	plain := fmt.tprintf("%s/plain", f.root)
	if os.make_directory_all(plain) != nil do testing.fail_now(t, plain)
	testing.expect_value(t, core.wt_where(plain).common, "")
}

@(test)
wt_files_set_root :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	testing.expect_value(t, core.files_root(), f.main)
	// a script before the scan: refused until git listed the worktrees
	testing.expect_value(t, core.run_command(core.Files_Set_Root{path = f.merged}, {kind = .Script}).error, "worktrees are being read: try again")
	wt_scan_now(f.main)
	r := core.run_command(core.Files_Set_Root{path = f.merged}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, core.files_root(), f.merged)
	testing.expect_value(t, core.json_path(core.state_json(), "files.checkouts.0.path"), f.merged)
	// its folder is a tree root now: folders open, files are made there
	os.make_directory_all(fmt.tprintf("%s/d", f.merged))
	testing.expect(t, core.run_command(core.Files_Expand{path = fmt.tprintf("%s/d", f.merged), expanded = true}, {kind = .Script}).ok)
	testing.expect(t, strings.contains(core.files_rows_text(core.files_rows(core.files_root())), "d/"))
	// refusals: not a checkout of this repository; a base that is not a project
	other := fmt.tprintf("%s/other", f.root)
	os.make_directory_all(other)
	wt_git(t, other, "init", "-q")
	testing.expect_value(t, core.run_command(core.Files_Set_Root{path = other}, {kind = .Script}).error, "not a checkout of the project's repository")
	testing.expect_value(t, core.run_command(core.Files_Set_Root{path = fmt.tprintf("%s/d", f.merged)}, {kind = .Script}).error, "not a checkout of the project's repository")
	testing.expect_value(t, core.run_command(core.Files_Set_Root{base = f.dirty, path = f.merged}, {kind = .Script}).error, "base must be a project or session folder")
	// back to the project's own folder
	testing.expect(t, core.run_command(core.Files_Set_Root{path = ""}, {kind = .Script}).ok)
	testing.expect_value(t, core.files_root(), f.main)
	testing.expect_value(t, core.json_path(core.state_json(), "files.checkouts.#"), "0")
	// saved and restored with the workspace
	core.run_command(core.Files_Set_Root{path = f.dirty}, {kind = .Script})
	saved := strings.clone(core.workspace_json(), context.temp_allocator)
	testing.expect(t, strings.contains(saved, `"checkouts"`), saved)
	// the folder goes: the tree shows the project again, and the scan drops the choice
	core.run_command(core.Files_Set_Root{path = f.merged}, {kind = .Script})
	os.remove_all(f.merged)
	testing.expect_value(t, core.files_root(), f.main)
	wt_git(t, f.main, "worktree", "prune")
	wt_scan_now(f.main)
	for c in state.files.checkouts do testing.expect(t, c.path != f.merged, "dropped")
	// a window process with a separate core: the choice is the core's State, so the scan asks the
	// core to drop it (Files_Set_Root back to the project) and leaves the replica alone
	testing.expect(t, core.run_command(core.Files_Set_Root{path = f.dirty}, {kind = .Script}).ok)
	os.remove_all(f.dirty)
	wt_git(t, f.main, "worktree", "prune")
	@(static) asked: string
	asked = ""
	core.replica_process = true
	core.files_root_reset_send = proc(base: string) {asked = strings.clone(base, context.temp_allocator)}
	runs := core.replica_core_runs
	wt_scan_now(f.main)
	core.replica_process = false
	core.files_root_reset_send = nil
	testing.expect_value(t, asked, f.main)
	testing.expect_value(t, core.json_path(core.state_json(), "files.checkouts.0.path"), f.dirty)
	when core.TEST_HOOKS do testing.expect_value(t, core.replica_core_runs, runs) // no State changed there
}

// Clean up as the user: sync refusals come back at once; git's checks run
// on a worker (pending), then the confirmation is parked or an error kept.
@(private = "file")
cleanup :: proc(path: string, token := "", hub := false) -> (err, summary, tok: string) {
	r := core.run_command(core.Worktree_Cleanup{path = path, confirm = token}, {kind = .UI, hub = hub})
	if !r.ok do return r.error, r.confirm_summary, r.confirm_token
	if !r.pending do return "", "", ""
	p := core.fs_real(path)
	for _ in 0 ..< 2000 {
		core.inbox_drain()
		if !core.wt_cleanup_busy(p) do break
		time.sleep(5 * time.Millisecond)
	}
	if e := core.wt_cleanup_error(p); e != "" do return e, "", ""
	for c in state.pending_confirmations do if wc, is := c.command.(core.Worktree_Cleanup); is && wc.path == p do return "needs_confirmation", c.summary, c.token
	return "", "", ""
}

// .User_Control worktree_cleanup refuses hubs; local non-job Control parks under Balanced
// (confirmable/cancellable only by local UI, never web or hub) and auto-runs under Free.
@(test)
wt_cleanup_hub :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return
	wt_scan_now(f.main)
	// Remote hub UI and hub Control are refused at the .User_Control gate.
	hub_ui := core.Caller{kind = .UI, hub = true}
	hub_ctl := core.Caller{kind = .Control, hub = true}
	testing.expect_value(t, core.run_command(core.Worktree_Cleanup{path = f.merged}, hub_ui).error, "not allowed for this caller")
	testing.expect_value(t, core.run_command(core.Worktree_Cleanup{path = f.merged}, hub_ctl).error, "not allowed for this caller")

	// Local UI parks and cannot be confirmed/cancelled by web or hub.
	for cancel in ([]bool{true, false}) {
		err, _, token := cleanup(f.merged, hub = false)
		if !testing.expect(t, err == "needs_confirmation" && token != "", "parked locally") do return
		web := core.Caller{kind = .UI, web = true}
		testing.expect(t, !core.run_command(core.Worktree_Cleanup{path = f.merged, confirm = token}, web).ok)
		testing.expect(t, !core.run_command(core.Cancel_Confirmation{token = token}, web).ok)
		testing.expect(t, !core.run_command(core.Cancel_Confirmation{token = token}, hub_ui).ok)
		if cancel {
			testing.expect(t, core.run_command(core.Cancel_Confirmation{token = token}, {kind = .UI}).ok)
		} else {
			e, _, _ := cleanup(f.merged, token, hub = false)
			testing.expect_value(t, e, "")
		}
		testing.expect(t, len(state.pending_confirmations) == 0 && os.is_dir(f.merged) == cancel)
	}
}

@(test)
wt_cleanup_refusals_and_confirmation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return
	wt_scan_now(f.main)
	// never for scripts, agents or pi tabs (tests/authority/matrix.golden)
	testing.expect(t, os.is_dir(f.merged), "still there")
	err :: proc(path: string) -> string {e, _, _ := cleanup(path); return e}
	testing.expect_value(t, err(f.main), "the main checkout is never removed")
	testing.expect_value(t, err(f.dirty), "it has changed or untracked files")
	testing.expect_value(t, err(f.unmerged), "unmerged is not merged into main")
	testing.expect_value(t, err(f.detached), "detached HEAD: no branch to delete")
	testing.expect_value(t, err(f.gone), "no such folder")
	testing.expect_value(t, err(fmt.tprintf("%s/home", f.root)), "not a git checkout")
	// a shell running in it
	s := &state.open_sessions[0]
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Shell_Tab{}, title = "shell 1", status = .Exited, cwd = strings.clone(f.merged)})
	testing.expect_value(t, err(f.merged), "a shell tab runs in it")
	pop(&s.tabs)
	testing.expect(t, len(state.pending_confirmations) == 0, "nothing parked by a refusal")
	// a reference-transaction hook never runs (core.hooksPath off for every git call)
	hooks := fmt.tprintf("%s/.git/hooks", f.main)
	os.make_directory_all(hooks)
	marker := fmt.tprintf("%s/hook-ran", f.root)
	wt_write(t, fmt.tprintf("%s/reference-transaction", hooks), fmt.tprintf("#!/bin/sh\ntouch '%s'\n", marker))
	if posix.chmod(fmt.ctprintf("%s/reference-transaction", hooks), {.IRUSR, .IWUSR, .IXUSR}) != .OK do testing.fail_now(t, "make hook executable")
	// ignored files go too: listed in the question
	os.make_directory_all(fmt.tprintf("%s/node_modules/pkg", f.merged))
	wt_write(t, fmt.tprintf("%s/node_modules/pkg/index.js", f.merged), "x")
	os.make_directory_all(fmt.tprintf("%s/dist", f.merged))
	wt_write(t, fmt.tprintf("%s/dist/app.js", f.merged), "x")
	// the user: the checks run on a worker (pending; the row shows it), then the confirmation bar asks
	pr := core.run_command(core.Worktree_Cleanup{path = f.merged}, {kind = .UI})
	testing.expect(t, pr.ok && pr.pending, "checked on a worker")
	testing.expect(t, core.wt_cleanup_busy(f.merged), "busy while git runs")
	for _ in 0 ..< 2000 {
		core.inbox_drain()
		if !core.wt_cleanup_busy(f.merged) do break
		time.sleep(5 * time.Millisecond)
	}
	e, summary, tok := cleanup(f.merged) // asked again: the same parked confirmation
	testing.expect_value(t, e, "needs_confirmation")
	testing.expect(t, strings.contains(summary, "Remove worktree") && strings.contains(summary, "merged-wt"), summary)
	testing.expect(t, strings.contains(summary, "2 ignored") && strings.contains(summary, "node_modules/") && strings.contains(summary, "dist/"), summary)
	testing.expect(t, os.is_dir(f.merged), "not before the confirmation")
	e2, _, _ := cleanup(f.merged, tok)
	testing.expect_value(t, e2, "")
	testing.expect(t, !os.exists(f.merged), "worktree removed")
	_, has := core.git_run(f.main, "show-ref", "--verify", "-q", "refs/heads/merged-wt")
	testing.expect(t, !has, "branch deleted")
	_, kept := core.git_run(f.main, "show-ref", "--verify", "-q", "refs/heads/feature")
	testing.expect(t, kept, "other branches kept")
	testing.expect(t, os.is_dir(f.dirty) && os.is_dir(f.unmerged), "other worktrees kept")
	testing.expect(t, !os.exists(marker), "no git hook ran")
}

@(test)
wt_cleanup_refuses_secrets_and_unsaved_edits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	wt_scan_now(f.main)
	err :: proc(path: string) -> string {e, _, _ := cleanup(path); return e}
	// an ignored .env: never deleted with the worktree
	wt_write(t, fmt.tprintf("%s/.env", f.merged), "TOKEN=dummy\n")
	e := err(f.merged)
	testing.expect(t, strings.contains(e, "secret"), e)
	if os.remove(fmt.tprintf("%s/.env", f.merged)) != nil do testing.fail_now(t, "remove ignored file")
	// also inside an ignored folder
	os.make_directory_all(fmt.tprintf("%s/dist/conf", f.merged))
	wt_write(t, fmt.tprintf("%s/dist/conf/.env.local", f.merged), "TOKEN=dummy\n")
	e = err(f.merged)
	testing.expect(t, strings.contains(e, "secret"), e)
	if os.remove_all(fmt.tprintf("%s/dist", f.merged)) != nil do testing.fail_now(t, "remove ignored folder")
	// an editor tab with unsaved changes under it
	testing.expect(t, core.run_command(core.Files_Set_Root{path = f.merged}, {kind = .UI}).ok)
	r := core.run_command(core.Open_File{path = fmt.tprintf("%s/a.txt", f.merged)}, {kind = .UI})
	if testing.expect(t, r.ok, r.error) {
		ed_insert(editor_of(r.created_id), "edit")
		testing.expect_value(t, err(f.merged), "an editor tab has unsaved changes in it")
	}
	testing.expect(t, os.is_dir(f.merged), "still there")
}

@(test)
wt_full_refs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return
	// a tag named like the default branch, at the unmerged branch's commit
	wt_git(t, f.main, "tag", "main", "unmerged")
	r := wt_scan_now(f.main)
	if c := core.wt_checkout(r, f.unmerged); testing.expect(t, c != nil) {
		testing.expect(t, !c.merged, "not merged into the branch main")
		testing.expect_value(t, c.ahead, 1)
	}
	e, _, _ := cleanup(f.unmerged)
	testing.expect_value(t, e, "unmerged is not merged into main")
}

@(test)
wt_crafted_git_file_is_not_a_checkout :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	wt_scan_now(f.main)
	// a folder whose .git file claims the merged worktree's gitdir
	fake := fmt.tprintf("%s/fake", f.root)
	os.make_directory_all(fake)
	wt_write(t, fmt.tprintf("%s/.git", fake), fmt.tprintf("gitdir: %s/.git/worktrees/proj-merged\n", f.main))
	testing.expect(t, !core.run_command(core.Files_Set_Root{path = fake}, {kind = .Script}).ok, "crafted .git file")
	testing.expect(t, !core.run_command(core.Files_Set_Root{path = fake}, {kind = .UI}).ok, "crafted .git file (user)")
	testing.expect(t, !core.run_command(core.New_Shell_Tab{session = state.open_sessions[0].id, cwd = fake}, {kind = .Script}).ok, "no shell there")
	testing.expect(t, !core.run_command(core.Reveal_In_Finder{path = fake}, {kind = .Script}).ok, "no reveal there")
	for r in core.fs_roots() do testing.expect(t, r != fake, "never a tree root")
	// a .git symlink to the project's .git
	link := fmt.tprintf("%s/link", f.root)
	os.make_directory_all(link)
	if posix.symlink(fmt.ctprintf("%s/.git", f.main), fmt.ctprintf("%s/.git", link)) != .OK do testing.fail_now(t, "symlink .git")
	testing.expect(t, !core.run_command(core.Files_Set_Root{path = link}, {kind = .Script}).ok, ".git symlink")
	// a worktree made after the last scan: a script waits for the scan to list it
	late := fmt.tprintf("%s/proj-late", f.root)
	wt_git(t, f.main, "worktree", "add", "-q", "-b", "late", late)
	testing.expect(t, !core.run_command(core.Files_Set_Root{path = late}, {kind = .Script}).ok, "not listed yet")
	wt_scan_now(f.main)
	r := core.run_command(core.Files_Set_Root{path = late}, {kind = .Script})
	testing.expect(t, r.ok, r.error)
}

@(test)
wt_list_from_a_pi_tab_is_its_own_project :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	pitab := state.open_sessions[0].tabs[0].id
	// another project's session is on screen
	other := fmt.tprintf("%s/other", f.root)
	os.make_directory_all(other)
	wt_git(t, other, "init", "-q")
	append(&state.projects, core.Project{id = core.new_id(), cwd = strings.clone(other), label = "other"})
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("o-1"), project_id = state.projects[1].id, cwd = strings.clone(other)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	wt_scan_now(f.main)
	r := core.run_command(core.List_Worktrees{}, {kind = .Panel, tab_id = pitab})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, core.json_path(r.data, "base"), f.main)
	testing.expect(t, !core.run_command(core.List_Worktrees{path = other}, {kind = .Panel, tab_id = pitab}).ok, "not another project")
}

@(test)
wt_restore_session_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	p := state.projects[0]
	r1 := core.run_command(core.Restore_Session{project_id = p.id, pi_session_id = "wt-s", cwd = f.dirty})
	testing.expect(t, r1.ok, r1.error)
	if s := core.find_session(r1.created_id); testing.expect(t, s != nil) do testing.expect_value(t, s.cwd, f.dirty)
	r2 := core.run_command(core.Restore_Session{project_id = p.id, pi_session_id = "wt-s", cwd = f.dirty})
	testing.expect(t, !r2.ok, "restored once")
}

@(test)
wt_session_in_a_worktree :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t, full = true)
	defer wt_teardown()
	if !ok do return
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 5")
	wt_scan_now(f.main)
	p := state.projects[0]
	testing.expect_value(t, core.run_command(core.Worktree_Session{project_id = p.id, path = fmt.tprintf("%s/home", f.root)}, {kind = .Script}).error, "not a checkout of the project's repository")
	r := core.run_command(core.Worktree_Session{project_id = p.id, path = f.dirty}, {kind = .Script})
	if !testing.expect(t, r.ok, r.error) do return
	s := core.find_session(r.created_id)
	if !testing.expect(t, s != nil, "opened") do return
	testing.expect_value(t, s.cwd, f.dirty)
	testing.expect_value(t, s.project_id, p.id)
	testing.expect(t, s.session_dir != "", "kept with the project's sessions")
	// a shell in a worktree outside the project folder, and Reveal there
	sh := core.run_command(core.New_Shell_Tab{session = state.open_sessions[0].id, cwd = f.unmerged}, {kind = .Script})
	testing.expect(t, sh.ok, sh.error)
	testing.expect(t, core.run_command(core.Reveal_In_Finder{path = f.unmerged}, {kind = .Script}).ok)
	testing.expect(t, !core.run_command(core.New_Shell_Tab{session = state.open_sessions[0].id, cwd = fmt.tprintf("%s/home", f.root)}, {kind = .Script}).ok, "not elsewhere")
}

// A worktree row's New session here, Claude Code picked: a Claude-only session of the project in a checkout
// outside the project folder (kept with its project's rows); elsewhere is refused.
@(test)
wt_claude_session_in_a_worktree :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CLAUDE_CMD", "sleep 5")
	wd, _ := os.get_working_directory(context.temp_allocator)
	core.tk_env(t, "DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	found := core.harness_found[.Claude]
	defer core.harness_found[.Claude] = found
	core.harness_found[.Claude] = .Yes
	wt_scan_now(f.main)
	p := state.projects[0]
	testing.expect(t, !core.run_command(core.New_Claude_Session{project_id = p.id, cwd = fmt.tprintf("%s/home", f.root), harness = .Claude}, {kind = .UI}).ok, "not elsewhere")
	r := core.run_command(core.New_Claude_Session{project_id = p.id, cwd = f.dirty, harness = .Claude}, {kind = .UI})
	if !testing.expect(t, r.ok, r.error) do return
	s := core.find_session(r.created_id)
	if !testing.expect(t, s != nil && s.agent == .Claude) do return
	testing.expect_value(t, s.project_id, p.id)
	testing.expect_value(t, s.tabs[0].cwd, f.dirty)
	// its history entry resumes there
	sid := "b1b1b1b1-0000-4000-8000-000000000001"
	testing.expect(t, core.run_command(core.Claude_Session_Report{tab_id = s.tabs[0].id, session_id = sid, source = "startup"}, {kind = .Script}).ok)
	rec, _ := core.agent_record(sid)
	if testing.expect(t, rec != nil) do testing.expect_value(t, rec.cwd, f.dirty)
	for _, tm in core.terms do core.reader_stop_and_close(tm)
}

// Selecting a checkout gives its project ownership of previously local files.
@(test)
wt_workspace_reconcile :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f, ok := wt_setup(t)
	defer wt_teardown()
	if !ok do return
	project := state.projects[0].id
	me := core.Caller{kind = .UI}
	os.make_directory_all(fmt.tprintf("%s/src", f.merged))
	path := fmt.tprintf("%s/src/draft.txt", f.merged)
	wt_write(t, path, "draft")
	r := core.run_command(core.Open_Workspace{path = path}, me)
	if !testing.expect(t, r.ok && core.files_ad_hoc(core.cur()), r.error) do return
	id := state.current_session
	core.remember_workspace(fmt.tprintf("%s/offline", f.merged), missing = true)
	testing.expect(t, core.run_command(core.Open_Workspace{path = f.merged}, me).ok && state.files.standalone)
	// The shared checkout can change while a phone is attached. The
	// promotion must update the parked Mac, not the phone's private slot.
	when core.TEST_HOOKS {
		phone := core.Window_Link{web = true, web_device = "phone"}
		previous := core.window_link_swap_for_test(&phone)
		key := core.web_device_key(phone.web_device)
		core.viewport_switch(key)
		r = core.run_command(core.Files_Set_Root{base = f.main, path = f.merged})
		testing.expect(t, !state.files.standalone && len(state.files.recent_folders) == 0)
		core.window_link_swap_for_test(previous)
		core.viewport_switch(0)
		core.viewport_drop(key)
	} else {
		r = core.run_command(core.Files_Set_Root{base = f.main, path = f.merged})
	}
	if !testing.expect(t, r.ok, r.error) do return
	testing.expect_value(t, core.find_session(id).project_id, project)
	testing.expect(t, !state.files.standalone && len(state.files.recent_folders) == 0 && len(state.files.missing_folders) == 0)
}
