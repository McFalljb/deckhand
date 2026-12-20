package core

// Core-side integration tests for staging (claude_staged_plugin_dir, skill_export_dir_atomic,
// trusted roots, remove_tree). Pure FD-pinned staging tests live in src/fsio/stage_test.odin.

import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "../fsio"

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
		fsio.test_after_fstat = proc(path: string) {
			if path == "SKILL.md" do tk_write(fmt.tprintf("%s/taken/winner", home_root), "winner")
		}
		defer fsio.test_after_fstat = nil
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
