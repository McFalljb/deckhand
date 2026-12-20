package core

// Core-side integration tests for fsio_write_atomic (fsnap_reading guard, fsnap_poke)
// and worktree backlink parity. Pure OS-level atomic write tests live in src/fsio/write_test.odin.

import "core:fmt"
import "core:os"
import "core:sys/posix"
import "core:testing"

@(test)
fsio_write_fsnap_guard_and_poke :: proc(t: ^testing.T) {
	dir := tk_dir(t, "fw-fsnap")
	path := fmt.tprintf("%s/out.json", dir)

	// Refuses writes while fsnap_reading is true.
	was_reading := fsnap_reading
	was_allow := fsio_write_allow_snapshot_return
	fsnap_reading = true
	fsio_write_allow_snapshot_return = true
	defer {
		fsnap_reading = was_reading
		fsio_write_allow_snapshot_return = was_allow
	}
	err, errno := fsio_write_atomic_string(path, "must not write")
	testing.expect_value(t, err, Fsio_Write_Error.In_Snapshot)
	testing.expect_value(t, errno, posix.Errno.NONE)
	testing.expect(t, !os.exists(path), "refused snapshot write must not create file")

	// Restoring fsnap_reading=false allows write and poke_fsnap bumps fsnap_moved().
	fsnap_reading = false
	before := fsnap_moved()
	err, errno = fsio_write_atomic_string(path, "ok", {poke_fsnap = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	testing.expect(t, fsnap_moved() > before, "poke_fsnap must advance fsnap_moved()")
}

@(test)
worktree_backlink_verification_parity :: proc(t: ^testing.T) {
	root := tk_dir(t, "wt-backlink")
	main_repo := fmt.tprintf("%s/main", root)
	wt_dir := fmt.tprintf("%s/wt-feat", root)
	wt_git_dir := fmt.tprintf("%s/.git/worktrees/wt-feat", main_repo)
	testing.expect(t, os.make_directory_all(wt_git_dir) == nil)
	testing.expect(t, os.make_directory_all(wt_dir) == nil)

	dotgit := fmt.tprintf("%s/.git", wt_dir)
	back_file := fmt.tprintf("%s/gitdir", wt_git_dir)
	commondir_file := fmt.tprintf("%s/commondir", wt_git_dir)
	testing.expect(t, tk_write(dotgit, fmt.tprintf("gitdir: %s\n", wt_git_dir)))
	testing.expect(t, tk_write(commondir_file, "../..\n"))
	testing.expect(t, tk_write(back_file, fmt.tprintf("%s\n", dotgit)))

	cd_real := scope_trim_path(fs_real(fmt.tprintf("%s/.git", main_repo)))
	gd_real := scope_trim_path(fs_real(wt_git_dir))
	wt_real := scope_trim_path(fs_real(wt_dir))

	// Valid bidirectional linked worktree: both scope_verify_worktree_backlink and subagent_git_repo_info agree.
	testing.expect(t, scope_verify_worktree_backlink(dotgit, gd_real, cd_real))
	has_git, repo_root, common_dir, is_wt := subagent_git_repo_info(wt_real)
	testing.expect(t, has_git && is_wt)
	testing.expect_value(t, repo_root, wt_real)
	testing.expect_value(t, common_dir, cd_real)

	// Relative backlink path in <gd_real>/gitdir also verifies.
	testing.expect(t, tk_write(back_file, "../../../../wt-feat/.git\n"))
	testing.expect(t, scope_verify_worktree_backlink(dotgit, gd_real, cd_real))
	_, _, common_rel, is_wt_rel := subagent_git_repo_info(wt_real)
	testing.expect(t, is_wt_rel && common_rel == cd_real)

	// Mismatched backlink (forged commondir): rejected by both.
	testing.expect(t, tk_write(back_file, fmt.tprintf("%s/elsewhere/.git\n", root)))
	testing.expect(t, !scope_verify_worktree_backlink(dotgit, gd_real, cd_real))
	_, _, common_bad, is_wt_bad := subagent_git_repo_info(wt_real)
	testing.expect(t, !is_wt_bad && common_bad == gd_real)

	// Symlinked gitdir backlink file: refused (lstat must see regular file).
	decoy := fmt.tprintf("%s/decoy", root)
	testing.expect(t, tk_write(decoy, fmt.tprintf("%s\n", dotgit)))
	os.remove(back_file)
	testing.expect(t, os.symlink(decoy, back_file) == nil)
	testing.expect(t, !scope_verify_worktree_backlink(dotgit, gd_real, cd_real))

	// Symlinked common dir: refused (lstat must see real dir).
	os.remove(back_file)
	testing.expect(t, tk_write(back_file, fmt.tprintf("%s\n", dotgit)))
	cd_link := fmt.tprintf("%s/cd-link", root)
	testing.expect(t, os.symlink(cd_real, cd_link) == nil)
	testing.expect(t, !scope_verify_worktree_backlink(dotgit, gd_real, cd_link))
}
