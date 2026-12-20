package core

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(test)
fsio_stage_verified_plugin_cache :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	e := ir_env_begin(t, "stage-cache")
	defer ir_env_end(&e)
	wd, _ := os.get_working_directory(context.temp_allocator)
	bundle := fmt.tprintf("%s/integrations/claude-code", wd)
	first := claude_staged_plugin_dir(bundle)
	if !testing.expect(t, first != bundle && skill_is_proj_hash_dir(filepath.base(first))) do return
	testing.expect_value(t, claude_staged_plugin_dir(bundle), first)
	file := fmt.tprintf("%s/hooks/hooks.json", first)
	original, _ := os.read_entire_file(file, context.temp_allocator)
	testing.expect(t, tk_write(file, "corrupt"))
	old := claude_staged_gc_max_age_override
	claude_staged_gc_max_age_override = 0
	defer claude_staged_gc_max_age_override = old
	for linked in ([]bool{false, true}) {
		if linked {
			moved := fmt.tprintf("%s/occupied", e.root)
			testing.expect(t, os.rename(first, moved) == nil)
			testing.expect(t, posix.symlink(fmt.ctprintf("%s", moved), fmt.ctprintf("%s", first)) == .OK)
		}
		next := claude_staged_plugin_dir(bundle, 9876)
		defer subagent_staged_forget(.Claude, 9876)
		testing.expect(t, next != first && filepath.dir(next) == filepath.dir(first) && skill_is_proj_hash_dir(filepath.base(next)))
		fresh, _ := os.read_entire_file(fmt.tprintf("%s/hooks/hooks.json", next), context.temp_allocator)
		testing.expect_value(t, string(fresh), string(original))
		untouched, _ := os.read_entire_file(file, context.temp_allocator)
		testing.expect_value(t, string(untouched), "corrupt")
		testing.expect_value(t, memory_is_symlink_path(first), linked)
	}
}

@(test)
fsio_stage_walk_and_remove :: proc(t: ^testing.T) {
	root := tk_dir(t, "stage-walk")
	outside := fmt.tprintf("%s/outside", root)
	marker := fmt.tprintf("%s/nested/marker", outside)
	testing.expect(t, tk_write(marker, "untouched"))
	link := fmt.tprintf("%s/link", root)
	testing.expect(t, posix.symlink(fmt.ctprintf("%s", outside), fmt.ctprintf("%s", link)) == .OK)
	for path in ([]string{link, fmt.tprintf("%s/nested", link), fmt.tprintf("%s/../outside", link), "relative"}) {
		fd := fsio_open_dir_nofollow(path, true)
		testing.expectf(t, fd < 0, "refuse %s", path)
		if fd >= 0 do posix.close(fd)
	}
	parent := fsio_open_dir_nofollow(root)
	if !testing.expect(t, parent >= 0) do return
	defer posix.close(parent)
	testing.expect(t, tk_write(fmt.tprintf("%s/cache/sub/file", root), "data"))
	testing.expect(t, posix.symlink(fmt.ctprintf("%s", outside), fmt.ctprintf("%s/cache/sub/link", root)) == .OK)
	fsio_remove_tree_at(parent, "outside/nested")
	fsio_remove_tree_at(parent, "cache")
	fsio_remove_tree_at(parent, "link")
	testing.expect(t, !os.exists(fmt.tprintf("%s/cache", root)) && !memory_is_symlink_path(link) && os.exists(marker))
}

@(test)
fsio_stage_rejects_extra_and_nested_links :: proc(t: ^testing.T) {
	root := tk_dir(t, "stage-links")
	fd := fsio_open_dir_nofollow(root)
	if !testing.expect(t, fd >= 0) do return
	defer posix.close(fd)
	f := Fsio_Stage_File{"bin/tool", "expected", true}
	tree := make(Fsio_Stage_Tree, context.temp_allocator)
	tree["bin"], tree[f.rel] = nil, &f
	hash := "1234567890abcdef"
	testing.expect_value(t, fsio_stage_publish_dir(fd, hash, tree, fsio_stage_matches), hash)
	bin := fmt.tprintf("%s/%s/bin", root, hash)
	other := fmt.tprintf("%s/other", root)
	testing.expect(t, os.rename(bin, other) == nil && posix.symlink(fmt.ctprintf("%s", other), fmt.ctprintf("%s", bin)) == .OK)
	testing.expect(t, !fsio_stage_verify_dir(fd, hash, tree, fsio_stage_matches))
	testing.expect(t, os.remove(bin) == nil && os.rename(other, bin) == nil)
	testing.expect(t, fsio_stage_verify_dir(fd, hash, tree, fsio_stage_matches))
	testing.expect(t, tk_write(fmt.tprintf("%s/extra", bin), "unexpected"))
	testing.expect(t, !fsio_stage_verify_dir(fd, hash, tree, fsio_stage_matches))
}

@(test)
fsio_stage_racing_publisher :: proc(t: ^testing.T) {
	// Install a competing winner after the miss but before the exclusive
	// rename. The winner must survive even when its bytes do not match.
	winner :: proc(fd: posix.FD, tree: Fsio_Stage_Tree) -> bool {
		if !fsio_stage_matches(fd, tree) do return false
		path := fd_real_path(fd)
		if !strings.has_prefix(filepath.base(path), ".tmp-") do return true
		return tk_write(fmt.tprintf("%s/1234567890abcdef/tool", filepath.dir(path)), "winner")
	}
	for data in ([]string{"winner", "different"}) {
		root := tk_dir(t, "stage-race")
		fd := fsio_open_dir_nofollow(root)
		if !testing.expect(t, fd >= 0) do return
		defer posix.close(fd)
		f := Fsio_Stage_File{"tool", data, false}
		tree := make(Fsio_Stage_Tree, context.temp_allocator)
		tree[f.rel] = &f
		hash := "1234567890abcdef"
		name := fsio_stage_publish_dir(fd, hash, tree, winner)
		testing.expect_value(t, name == hash, data == "winner")
		testing.expect(t, fsio_stage_verify_dir(fd, name, tree, fsio_stage_matches))
		got, _ := os.read_entire_file(fmt.tprintf("%s/%s/tool", root, hash), context.temp_allocator)
		testing.expect_value(t, string(got), "winner")
		entries, _ := os.read_all_directory_by_path(root, context.temp_allocator)
		testing.expect_value(t, len(entries), name == hash ? 1 : 2)
	}
}
