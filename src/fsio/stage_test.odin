package fsio

// Pure unit tests for stage.odin and trash_rename_*.odin: FD-pinned walks,
// symlink refusal, remove_tree_at, stage_publish_dir racing publishers,
// macOS /tmp alias handling, and rename_exclusive_at.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {
	@(private = "file")
	is_symlink :: proc(path: string) -> bool {
		_, link, _ := lstat_raw(path)
		return link
	}

	@(test)
	stage_walk_and_remove :: proc(t: ^testing.T) {
		root := test_dir(t, "stage-walk")
		outside := fmt.tprintf("%s/outside", root)
		marker := fmt.tprintf("%s/nested/marker", outside)
		testing.expect(t, test_write(marker, "untouched"))
		link := fmt.tprintf("%s/link", root)
		testing.expect(t, posix.symlink(fmt.ctprintf("%s", outside), fmt.ctprintf("%s", link)) == .OK)
		for path in ([]string{link, fmt.tprintf("%s/nested", link), fmt.tprintf("%s/../outside", link), "relative"}) {
			fd := open_dir_nofollow(path, true)
			testing.expectf(t, fd < 0, "refuse %s", path)
			if fd >= 0 do posix.close(fd)
		}
		parent := open_dir_nofollow(root)
		if !testing.expect(t, parent >= 0) do return
		defer posix.close(parent)
		testing.expect(t, test_write(fmt.tprintf("%s/cache/sub/file", root), "data"))
		testing.expect(t, posix.symlink(fmt.ctprintf("%s", outside), fmt.ctprintf("%s/cache/sub/link", root)) == .OK)
		remove_tree_at(parent, "outside/nested")
		remove_tree_at(parent, "cache")
		remove_tree_at(parent, "link")
		testing.expect(t, !os.exists(fmt.tprintf("%s/cache", root)) && !is_symlink(link) && os.exists(marker))
	}

	@(test)
	stage_rejects_extra_and_nested_links :: proc(t: ^testing.T) {
		root := test_dir(t, "stage-links")
		fd := open_dir_nofollow(root)
		if !testing.expect(t, fd >= 0) do return
		defer posix.close(fd)
		f := Stage_File{"bin/tool", "expected", true}
		tree := make(Stage_Tree, context.temp_allocator)
		tree["bin"], tree[f.rel] = nil, &f
		hash := "1234567890abcdef"
		testing.expect_value(t, stage_publish_dir(fd, hash, tree, stage_matches), hash)
		bin := fmt.tprintf("%s/%s/bin", root, hash)
		other := fmt.tprintf("%s/other", root)
		testing.expect(t, os.rename(bin, other) == nil && posix.symlink(fmt.ctprintf("%s", other), fmt.ctprintf("%s", bin)) == .OK)
		testing.expect(t, !stage_verify_dir(fd, hash, tree, stage_matches))
		testing.expect(t, os.remove(bin) == nil && os.rename(other, bin) == nil)
		testing.expect(t, stage_verify_dir(fd, hash, tree, stage_matches))
		testing.expect(t, test_write(fmt.tprintf("%s/extra", bin), "unexpected"))
		testing.expect(t, !stage_verify_dir(fd, hash, tree, stage_matches))
	}

	@(test)
	stage_racing_publisher :: proc(t: ^testing.T) {
		// Install a competing winner after the miss but before the exclusive
		// rename. The winner must survive even when its bytes do not match.
		winner :: proc(fd: posix.FD, tree: Stage_Tree) -> bool {
			if !stage_matches(fd, tree) do return false
			path := fd_real_path(fd)
			if !strings.has_prefix(filepath.base(path), ".tmp-") do return true
			return test_write(fmt.tprintf("%s/1234567890abcdef/tool", filepath.dir(path)), "winner")
		}
		for data in ([]string{"winner", "different"}) {
			root := test_dir(t, "stage-race")
			fd := open_dir_nofollow(root)
			if !testing.expect(t, fd >= 0) do return
			defer posix.close(fd)
			f := Stage_File{"tool", data, false}
			tree := make(Stage_Tree, context.temp_allocator)
			tree[f.rel] = &f
			hash := "1234567890abcdef"
			name := stage_publish_dir(fd, hash, tree, winner)
			testing.expect_value(t, name == hash, data == "winner")
			testing.expect(t, stage_verify_dir(fd, name, tree, stage_matches))
			got, _ := os.read_entire_file(fmt.tprintf("%s/%s/tool", root, hash), context.temp_allocator)
			testing.expect_value(t, string(got), "winner")
			entries, _ := os.read_all_directory_by_path(root, context.temp_allocator)
			testing.expect_value(t, len(entries), name == hash ? 1 : 2)
		}
	}

	@(test)
	stage_system_temp_alias :: proc(t: ^testing.T) {
		// Keep the spelling that mkdtemp returns: test_dir resolves /tmp first.
		tmpl := fmt.ctprintf("/tmp/dh-stage-XXXXXX")
		made := posix.mkdtemp(([^]u8)(tmpl))
		if !testing.expect(t, made != nil) do return
		defer posix.rmdir(tmpl)
		fd := open_dir_nofollow(string(made))
		if !testing.expect(t, fd >= 0) do return
		defer posix.close(fd)
		testing.expect_value(t, fd_real_path(fd), test_real(string(made)))
	}

	@(test)
	rename_exclusive_refuses_overwrite :: proc(t: ^testing.T) {
		root := test_dir(t, "rename-excl")
		a := fmt.tprintf("%s/a.txt", root)
		b := fmt.tprintf("%s/b.txt", root)
		c := fmt.tprintf("%s/c.txt", root)
		testing.expect(t, test_write(a, "from-a"))
		testing.expect(t, test_write(b, "existing-b"))

		fd := open_dir_nofollow(root)
		if !testing.expect(t, fd >= 0) do return
		defer posix.close(fd)

		testing.expect_value(t, rename_exclusive_at(fd, "a.txt", "b.txt"), Trash_Rename.Exists)
		testing.expect_value(t, rename_exclusive_at(fd, "a.txt", "c.txt"), Trash_Rename.Ok)
		got_b, _ := read_text(b, {max_bytes = 64})
		got_c, _ := read_text(c, {max_bytes = 64})
		testing.expect_value(t, got_b, "existing-b")
		testing.expect_value(t, got_c, "from-a")

		// trash_rename refuses overwrite too.
		testing.expect_value(t, trash_rename(strings.clone_to_cstring(c, context.temp_allocator), strings.clone_to_cstring(b, context.temp_allocator)), Trash_Rename.Exists)
	}
}
