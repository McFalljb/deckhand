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

@(test)
fsio_stage_system_temp_alias :: proc(t: ^testing.T) {
	// Keep the spelling that mkdtemp returns: tk_dir resolves /tmp first.
	tmpl := fmt.ctprintf("/tmp/dh-stage-XXXXXX")
	made := posix.mkdtemp(([^]u8)(tmpl))
	if !testing.expect(t, made != nil) do return
	defer posix.rmdir(tmpl)
	fd := fsio_open_dir_nofollow(string(made))
	if !testing.expect(t, fd >= 0) do return
	defer posix.close(fd)
	testing.expect_value(t, fd_real_path(fd), fs_real(string(made)))
}

@(test)
fsio_stage_trusted_roots :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)
	e := ir_env_begin(t, "stage-roots")
	defer ir_env_end(&e)
	wd, _ := os.get_working_directory(context.temp_allocator)
	bundle := fmt.tprintf("%s/Deckhand.app", e.root)
	data := fmt.tprintf("%s/data-link", e.root)
	testing.expect(t, posix.symlink(fmt.ctprintf("%s/integrations/claude-code", wd), fmt.ctprintf("%s", bundle)) == .OK)
	testing.expect(t, posix.symlink(fmt.ctprintf("%s", e.data_root), fmt.ctprintf("%s", data)) == .OK)
	home_root = data
	notes := fmt.tprintf("%s/notes-link", e.root)
	testing.expect(t, posix.symlink(fmt.ctprintf("%s", e.notes), fmt.ctprintf("%s", notes)) == .OK)
	state.settings.home_dir = notes
	source := fmt.tprintf("%s/skills/sample", notes)
	testing.expect(t, tk_write(fmt.tprintf("%s/examples/a", source), "asset"))
	scan, scan_err := skill_scan_assets(source, staging = true)
	testing.expect(t, scan_err == "" && len(scan.files) == 1, scan_err)
	root := fmt.tprintf("%s/harness-skills", e.data_root)
	plugin := claude_staged_plugin_dir(bundle)
	testing.expect(t, strings.has_prefix(plugin, fmt.tprintf("%s/claude-deckhand/", root)) && os.is_file(fmt.tprintf("%s/hooks/hooks.json", plugin)))
	_, err := skills_sync_harnesses()
	testing.expect_value(t, err, "")
	pi := fmt.tprintf("%s/pi", root)
	md := fmt.tprintf("%s/sample/SKILL.md", pi)
	testing.expect(t, tk_write(md, "sample"))
	dirs := skills_launch_dirs_for("pi", e.proj_dir)
	testing.expect(t, len(dirs) == 1 && dirs[0] == pi)
	testing.expect(t, skill_withdraw_exports_locked("sample") && !os.exists(md))

	// Only the configured roots are trusted. Even a link inside the data
	// folder pointing at an otherwise valid tree must never be followed.
	outside := fmt.tprintf("%s/outside", e.root)
	testing.expect(t, tk_write(md, "keep"))
	testing.expect(t, os.rename(root, outside) == nil)
	testing.expect(t, posix.symlink(fmt.ctprintf("%s", outside), fmt.ctprintf("%s", root)) == .OK)
	testing.expect_value(t, claude_staged_plugin_dir(bundle), bundle)
	testing.expect(t, len(skills_launch_dirs_for("pi", e.proj_dir)) == 0)
	testing.expect(t, !skill_withdraw_exports_locked("sample") && os.exists(md))
}

when ODIN_TEST {
	@(test)
	fsio_stage_skill_publish_collision :: proc(t: ^testing.T) {
		root := tk_dir(t, "stage-collision")
		tk_home(t, root)
		// Claim the destination while the staged SKILL.md is being verified.
		fsio_test_after_fstat = proc(path: string) {
			if path == "SKILL.md" do tk_write(fmt.tprintf("%s/taken/winner", home_root), "winner")
		}
		defer fsio_test_after_fstat = nil
		ok, why := skill_export_dir_atomic(root, root, "taken", "sample", "", "user", nil)
		testing.expect(t, !ok && os.exists(fmt.tprintf("%s/taken/winner", root)))
		testing.expect(t, strings.contains(why, "destination already exists"), why)
	}
}

@(test)
fsio_stage_remove_tree_through_root_alias :: proc(t: ^testing.T) {
	base := tk_dir(t, "fsio-rm-alias")
	real_root := fmt.tprintf("%s/real", base)
	alias_root := fmt.tprintf("%s/alias", base)
	outside := fmt.tprintf("%s/outside.txt", base)
	testing.expect(t, tk_write(outside, "keep"))
	testing.expect(t, tk_write(fmt.tprintf("%s/victim/sub/a.txt", real_root), "gone"))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(outside, context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s/victim/link", real_root), context.temp_allocator)) == .OK)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_root, context.temp_allocator), strings.clone_to_cstring(alias_root, context.temp_allocator)) == .OK)

	remove_tree(fmt.tprintf("%s/victim", alias_root))
	testing.expect(t, !os.exists(fmt.tprintf("%s/victim", real_root)), "remove_tree must delete victim under symlinked parent alias")
	testing.expect(t, os.exists(outside), "remove_tree must never follow symlinks inside victim")
}
