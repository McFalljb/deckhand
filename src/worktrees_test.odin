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
