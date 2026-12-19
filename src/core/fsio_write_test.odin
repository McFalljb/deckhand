package core

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
fw_perm_bits :: proc(path: string) -> (posix.mode_t, bool) {
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) != .OK do return {}, false
	return st.st_mode & (posix.S_IRWXU | posix.S_IRWXG | posix.S_IRWXO), true
}

@(private = "file")
fw_count_tmp :: proc(dir: string) -> int {
	ents, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return -1
	n := 0
	for e in ents do if strings.contains(e.name, ".tmp-") do n += 1
	return n
}

@(test)
fsio_write_basic_and_overwrite :: proc(t: ^testing.T) {
	dir := tk_dir(t, "fw-basic")
	path := fmt.tprintf("%s/state.json", dir)

	// Basic write + default 0600 mode
	err, errno := fsio_write_atomic_string(path, "first payload\n")
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	raw, rerr := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr == nil && string(raw) == "first payload\n")
	mode, mok := fw_perm_bits(path)
	testing.expect(t, mok)
	testing.expect_value(t, mode, posix.mode_t{.IRUSR, .IWUSR})
	testing.expect_value(t, fw_count_tmp(dir), 0)

	// Overwrite existing regular file (atomic replace: new inode, new bytes, no leftover temps)
	st1: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st1) == .OK)
	big := strings.repeat("abcdefgh01234567", 4096, context.temp_allocator)
	err, errno = fsio_write_atomic_string(path, big, {dot_prefix = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	raw2, rerr2 := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr2 == nil && string(raw2) == big)
	st2: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st2) == .OK)
	testing.expect(t, st2.st_ino != st1.st_ino, "atomic rename replaces with a new inode")
	testing.expect_value(t, fw_count_tmp(dir), 0)
	testing.expect_value(t, fw_count_tmp(filepath.dir(dir)), 0)

	// dot_prefix must place the temp file inside the target directory, never its parent:
	// writing into a writable child under a read-only (0500) parent must succeed.
	ro_parent := fmt.tprintf("%s/ro-parent", dir)
	child_dir := fmt.tprintf("%s/child", ro_parent)
	testing.expect(t, os.make_directory_all(child_dir) == nil)
	cro := strings.clone_to_cstring(ro_parent, context.temp_allocator)
	testing.expect(t, posix.chmod(cro, {.IRUSR, .IXUSR}) == .OK)
	defer posix.chmod(cro, posix.S_IRWXU)
	child_file := fmt.tprintf("%s/mod-state.json", child_dir)
	err, errno = fsio_write_atomic_string(child_file, `{"ok":true}`, {dot_prefix = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	testing.expect_value(t, fw_count_tmp(child_dir), 0)
	testing.expect_value(t, fw_count_tmp(ro_parent), 0)

	// Empty payload works too
	err, errno = fsio_write_atomic(path, nil)
	testing.expect_value(t, err, Fsio_Write_Error.None)
	raw3, rerr3 := os.read_entire_file(path, context.temp_allocator)
	testing.expect(t, rerr3 == nil && len(raw3) == 0)

	// Empty path refused
	err, errno = fsio_write_atomic_string("", "x")
	testing.expect_value(t, err, Fsio_Write_Error.Open_Failed)
	testing.expect_value(t, errno, posix.Errno.EINVAL)
}

@(test)
fsio_write_permissions_and_force_chmod :: proc(t: ^testing.T) {
	dir := tk_dir(t, "fw-perms")

	// Tight umask (0077) must not narrow explicit custom modes because fchmod runs before rename.
	old_umask := posix.umask(posix.S_IRWXG | posix.S_IRWXO)
	defer posix.umask(old_umask)

	p644 := fmt.tprintf("%s/public.txt", dir)
	want644 :: posix.mode_t{.IRUSR, .IWUSR, .IRGRP, .IROTH}
	err, errno := fsio_write_atomic_string(p644, "hello", {mode = want644})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	got, ok := fw_perm_bits(p644)
	testing.expect(t, ok)
	testing.expect_value(t, got, want644)

	p755 := fmt.tprintf("%s/tool.sh", dir)
	want755 :: posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH}
	err, errno = fsio_write_atomic_string(p755, "#!/bin/sh\n", {mode = want755, force_chmod = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	got, ok = fw_perm_bits(p755)
	testing.expect(t, ok)
	testing.expect_value(t, got, want755)

	// Mask .IWUSR (0277) so open(..., 0600) creates 0400 and only force_chmod restores 0600.
	posix.umask(posix.mode_t{.IWUSR} | posix.S_IRWXG | posix.S_IRWXO)
	p400 := fmt.tprintf("%s/no-force.txt", dir)
	err, errno = fsio_write_atomic_string(p400, "masked")
	testing.expect_value(t, err, Fsio_Write_Error.None)
	got, ok = fw_perm_bits(p400)
	testing.expect(t, ok)
	testing.expect_value(t, got, posix.mode_t{.IRUSR})

	p600 := fmt.tprintf("%s/secret.txt", dir)
	want600 :: posix.mode_t{.IRUSR, .IWUSR}
	err, errno = fsio_write_atomic_string(p600, "secret", {mode = want600, force_chmod = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	got, ok = fw_perm_bits(p600)
	testing.expect(t, ok)
	testing.expect_value(t, got, want600)
}

@(test)
fsio_write_check_target_regular_refuses_symlink :: proc(t: ^testing.T) {
	dir := tk_dir(t, "fw-symlink")
	real_target := fmt.tprintf("%s/real.txt", dir)
	link_path := fmt.tprintf("%s/link.txt", dir)
	subdir := fmt.tprintf("%s/subdir", dir)
	testing.expect(t, os.make_directory(subdir) == nil)
	testing.expect(t, tk_write(real_target, "original"))
	testing.expect(t, os.symlink(real_target, link_path) == nil)

	// Refuses symlink target and leaves both symlink and target untouched.
	err, _ := fsio_write_atomic_string(link_path, "overwritten", {check_target_regular = true})
	testing.expect_value(t, err, Fsio_Write_Error.Target_Not_Regular)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(link_path, context.temp_allocator), &st) == .OK && posix.S_ISLNK(st.st_mode), "symlink must remain intact")
	raw, rerr := os.read_entire_file(real_target, context.temp_allocator)
	testing.expect(t, rerr == nil && string(raw) == "original", "symlink target must remain untouched")
	testing.expect_value(t, fw_count_tmp(dir), 0)

	// Refuses directory target too.
	err, _ = fsio_write_atomic_string(subdir, "nope", {check_target_regular = true})
	testing.expect_value(t, err, Fsio_Write_Error.Target_Not_Regular)
	testing.expect_value(t, fw_count_tmp(dir), 0)

	// Existing regular file succeeds under check_target_regular = true.
	err, _ = fsio_write_atomic_string(real_target, "updated", {check_target_regular = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	raw2, rerr2 := os.read_entire_file(real_target, context.temp_allocator)
	testing.expect(t, rerr2 == nil && string(raw2) == "updated")
}

@(test)
fsio_write_mkdir_and_cleanup_on_failure :: proc(t: ^testing.T) {
	dir := tk_dir(t, "fw-mkdir")
	nested := fmt.tprintf("%s/a/b/c/file.json", dir)

	// Without mkdir, missing parent fails cleanly with Open_Failed.
	err, errno := fsio_write_atomic_string(nested, "v1")
	testing.expect_value(t, err, Fsio_Write_Error.Open_Failed)
	testing.expect_value(t, errno, posix.Errno.ENOENT)

	// With mkdir=true, creates missing parents with 0700 and writes file.
	err, errno = fsio_write_atomic_string(nested, "v2", {mkdir = true})
	testing.expect_value(t, err, Fsio_Write_Error.None)
	testing.expect_value(t, errno, posix.Errno.NONE)
	raw, rerr := os.read_entire_file(nested, context.temp_allocator)
	testing.expect(t, rerr == nil && string(raw) == "v2")
	dmode, dok := fw_perm_bits(filepath.dir(nested))
	testing.expect(t, dok)
	testing.expect_value(t, dmode, posix.S_IRWXU)

	// Parent is a regular file: fails with Mkdir_Failed and leaves file untouched.
	err, _ = fsio_write_atomic_string(fmt.tprintf("%s/child", nested), "bad", {mkdir = true})
	testing.expect_value(t, err, Fsio_Write_Error.Mkdir_Failed)
	raw_after, _ := os.read_entire_file(nested, context.temp_allocator)
	testing.expect_value(t, string(raw_after), "v2")

	// Missing subdir under a read-only ancestor (0500) must report EACCES, not ENOENT.
	ro_parent := fmt.tprintf("%s/ro-ancestor", dir)
	testing.expect(t, os.make_directory(ro_parent) == nil)
	ro_c := strings.clone_to_cstring(ro_parent, context.temp_allocator)
	testing.expect(t, posix.chmod(ro_c, posix.mode_t{.IRUSR, .IXUSR}) == .OK)
	defer posix.chmod(ro_c, posix.S_IRWXU)
	err, errno = fsio_write_atomic_string(fmt.tprintf("%s/sub/file.json", ro_parent), "nope", {mkdir = true})
	testing.expect_value(t, err, Fsio_Write_Error.Mkdir_Failed)
	testing.expect_value(t, errno, posix.Errno.EACCES)

	// Rename over an existing directory fails after creating/syncing temp file and unlinks temp file.
	target_dir := fmt.tprintf("%s/as-dir", dir)
	testing.expect(t, os.make_directory(target_dir) == nil)
	for dot in ([2]bool{false, true}) {
		err, errno = fsio_write_atomic_string(target_dir, "cannot rename over dir", {dot_prefix = dot})
		testing.expect_value(t, err, Fsio_Write_Error.Rename_Failed)
		testing.expect(t, errno != .NONE)
		testing.expect_value(t, fw_count_tmp(dir), 0)
	}
}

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
