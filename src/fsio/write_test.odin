package fsio

// Pure unit tests for write.odin: atomic create/overwrite, dot_prefix temp placement,
// permissions/force_chmod, check_target_regular symlink/dir refusal, mkdir + error cleanup.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {
	// Guards process-wide posix.umask mutations during parallel `odin test src/fsio` runs.
	@(private = "file")
	fw_umask_mu: sync.RW_Mutex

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
	write_basic_and_overwrite :: proc(t: ^testing.T) {
		sync.shared_guard(&fw_umask_mu)
		root := test_dir(t, "fw-basic")
		dir := fmt.tprintf("%s/sub", root)
		testing.expect(t, os.make_directory_all(dir) == nil)
		path := fmt.tprintf("%s/state.json", dir)

		// Basic write + default 0600 mode
		err, errno := write_text_atomic(path, "first payload\n")
		testing.expect_value(t, err, Write_Error.None)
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
		err, errno = write_text_atomic(path, big, {dot_prefix = true})
		testing.expect_value(t, err, Write_Error.None)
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
		err, errno = write_text_atomic(child_file, `{"ok":true}`, {dot_prefix = true})
		testing.expect_value(t, err, Write_Error.None)
		testing.expect_value(t, errno, posix.Errno.NONE)
		testing.expect_value(t, fw_count_tmp(child_dir), 0)
		testing.expect_value(t, fw_count_tmp(ro_parent), 0)

		// Empty payload works too
		err, errno = write_atomic(path, nil)
		testing.expect_value(t, err, Write_Error.None)
		raw3, rerr3 := os.read_entire_file(path, context.temp_allocator)
		testing.expect(t, rerr3 == nil && len(raw3) == 0)

		// Empty path refused
		err, errno = write_text_atomic("", "x")
		testing.expect_value(t, err, Write_Error.Open_Failed)
		testing.expect_value(t, errno, posix.Errno.EINVAL)
		testing.expect_value(t, write_error_string(.None, .NONE), "")
		testing.expect(t, write_error_string(.Open_Failed, .EINVAL) != "")
	}

	@(test)
	write_permissions_and_force_chmod :: proc(t: ^testing.T) {
		sync.guard(&fw_umask_mu)
		dir := test_dir(t, "fw-perms")

		// Tight umask (0077) must not narrow explicit custom modes because fchmod runs before rename.
		old_umask := posix.umask(posix.S_IRWXG | posix.S_IRWXO)
		defer posix.umask(old_umask)

		p644 := fmt.tprintf("%s/public.txt", dir)
		want644 :: posix.mode_t{.IRUSR, .IWUSR, .IRGRP, .IROTH}
		err, errno := write_text_atomic(p644, "hello", {mode = want644})
		testing.expect_value(t, err, Write_Error.None)
		testing.expect_value(t, errno, posix.Errno.NONE)
		got, ok := fw_perm_bits(p644)
		testing.expect(t, ok)
		testing.expect_value(t, got, want644)

		p755 := fmt.tprintf("%s/tool.sh", dir)
		want755 :: posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IXGRP, .IROTH, .IXOTH}
		err, errno = write_text_atomic(p755, "#!/bin/sh\n", {mode = want755, force_chmod = true})
		testing.expect_value(t, err, Write_Error.None)
		got, ok = fw_perm_bits(p755)
		testing.expect(t, ok)
		testing.expect_value(t, got, want755)

		// Mask .IWUSR (0277) so open(..., 0600) creates 0400 and only force_chmod restores 0600.
		posix.umask(posix.mode_t{.IWUSR} | posix.S_IRWXG | posix.S_IRWXO)
		p400 := fmt.tprintf("%s/no-force.txt", dir)
		err, errno = write_text_atomic(p400, "masked")
		testing.expect_value(t, err, Write_Error.None)
		got, ok = fw_perm_bits(p400)
		testing.expect(t, ok)
		testing.expect_value(t, got, posix.mode_t{.IRUSR})

		p600 := fmt.tprintf("%s/secret.txt", dir)
		want600 :: posix.mode_t{.IRUSR, .IWUSR}
		err, errno = write_text_atomic(p600, "secret", {mode = want600, force_chmod = true})
		testing.expect_value(t, err, Write_Error.None)
		got, ok = fw_perm_bits(p600)
		testing.expect(t, ok)
		testing.expect_value(t, got, want600)
	}

	@(test)
	write_check_target_regular_refuses_symlink :: proc(t: ^testing.T) {
		sync.shared_guard(&fw_umask_mu)
		dir := test_dir(t, "fw-symlink")
		real_target := fmt.tprintf("%s/real.txt", dir)
		link_path := fmt.tprintf("%s/link.txt", dir)
		subdir := fmt.tprintf("%s/subdir", dir)
		testing.expect(t, os.make_directory(subdir) == nil)
		testing.expect(t, test_write(real_target, "original"))
		testing.expect(t, os.symlink(real_target, link_path) == nil)

		// Refuses symlink target and leaves both symlink and target untouched.
		err, _ := write_text_atomic(link_path, "overwritten", {check_target_regular = true})
		testing.expect_value(t, err, Write_Error.Target_Not_Regular)
		st: posix.stat_t
		testing.expect(t, posix.lstat(strings.clone_to_cstring(link_path, context.temp_allocator), &st) == .OK && posix.S_ISLNK(st.st_mode), "symlink must remain intact")
		raw, rerr := os.read_entire_file(real_target, context.temp_allocator)
		testing.expect(t, rerr == nil && string(raw) == "original", "symlink target must remain untouched")
		testing.expect_value(t, fw_count_tmp(dir), 0)

		// Refuses directory target too.
		err, _ = write_text_atomic(subdir, "nope", {check_target_regular = true})
		testing.expect_value(t, err, Write_Error.Target_Not_Regular)
		testing.expect_value(t, fw_count_tmp(dir), 0)

		// Existing regular file succeeds under check_target_regular = true.
		err, _ = write_text_atomic(real_target, "updated", {check_target_regular = true})
		testing.expect_value(t, err, Write_Error.None)
		raw2, rerr2 := os.read_entire_file(real_target, context.temp_allocator)
		testing.expect(t, rerr2 == nil && string(raw2) == "updated")
	}

	@(test)
	write_mkdir_and_cleanup_on_failure :: proc(t: ^testing.T) {
		sync.shared_guard(&fw_umask_mu)
		dir := test_dir(t, "fw-mkdir")
		nested := fmt.tprintf("%s/a/b/c/file.json", dir)

		// Without mkdir, missing parent fails cleanly with Open_Failed.
		err, errno := write_text_atomic(nested, "v1")
		testing.expect_value(t, err, Write_Error.Open_Failed)
		testing.expect_value(t, errno, posix.Errno.ENOENT)

		// With mkdir=true, creates missing parents with 0700 and writes file.
		err, errno = write_text_atomic(nested, "v2", {mkdir = true})
		testing.expect_value(t, err, Write_Error.None)
		testing.expect_value(t, errno, posix.Errno.NONE)
		raw, rerr := os.read_entire_file(nested, context.temp_allocator)
		testing.expect(t, rerr == nil && string(raw) == "v2")
		dmode, dok := fw_perm_bits(filepath.dir(nested))
		testing.expect(t, dok)
		testing.expect_value(t, dmode, posix.S_IRWXU)

		// Parent is a regular file: fails with Mkdir_Failed and leaves file untouched.
		err, _ = write_text_atomic(fmt.tprintf("%s/child", nested), "bad", {mkdir = true})
		testing.expect_value(t, err, Write_Error.Mkdir_Failed)
		raw_after, _ := os.read_entire_file(nested, context.temp_allocator)
		testing.expect_value(t, string(raw_after), "v2")

		// Missing subdir under a read-only ancestor (0500) must report EACCES, not ENOENT.
		ro_parent := fmt.tprintf("%s/ro-ancestor", dir)
		testing.expect(t, os.make_directory(ro_parent) == nil)
		ro_c := strings.clone_to_cstring(ro_parent, context.temp_allocator)
		testing.expect(t, posix.chmod(ro_c, posix.mode_t{.IRUSR, .IXUSR}) == .OK)
		defer posix.chmod(ro_c, posix.S_IRWXU)
		err, errno = write_text_atomic(fmt.tprintf("%s/sub/file.json", ro_parent), "nope", {mkdir = true})
		testing.expect_value(t, err, Write_Error.Mkdir_Failed)
		testing.expect_value(t, errno, posix.Errno.EACCES)

		// Rename over an existing directory fails after creating/syncing temp file and unlinks temp file.
		target_dir := fmt.tprintf("%s/as-dir", dir)
		testing.expect(t, os.make_directory(target_dir) == nil)
		for dot in ([2]bool{false, true}) {
			err, errno = write_text_atomic(target_dir, "cannot rename over dir", {dot_prefix = dot})
			testing.expect_value(t, err, Write_Error.Rename_Failed)
			testing.expect(t, errno != .NONE)
			testing.expect_value(t, fw_count_tmp(dir), 0)
		}
	}
}
