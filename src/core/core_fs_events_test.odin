package core

// File-system events and the folders to watch (core_note_fs_events, core_watch_dirs), as a window in
// the core's process and one apart from it ask.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

// Unified FS-event and watch-dir core seam (Step 3 PR 3.2): both in-process mode
// (core_note_fs_events + core_watch_dirs) and separate-core mode
// (Fs_Changed command + state.live.watch via core_watch_dirs) run the exact
// same core invalidation and watch-dir computation without drift.
@(test)
core_fs_events_inproc_and_separate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home_dir := state.settings.home_dir
	saved_replica := replica_process
	saved_live_watch := state.live.watch
	defer {
		state.settings.home_dir = saved_home_dir
		replica_process = saved_replica
		state.live.watch = saved_live_watch
		library_store_reset()
		skills_snapshot_invalidate()
	}
	base := tk_dir(t, "unified-fsev")
	notes := fmt.tprintf("%s/notes", base)
	inst_dir := fmt.tprintf("%s/instructions", notes)
	sk_dir := fmt.tprintf("%s/skills/uni-sk", notes)
	for d in ([]string{inst_dir, sk_dir}) do os.make_directory_all(d)
	agents_md := fmt.tprintf("%s/AGENTS.md", inst_dir)
	sk_md := fmt.tprintf("%s/SKILL.md", sk_dir)
	testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)string("- v0\n")), nil)
	testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)string("---\nname: uni-sk\ndescription: v0 desc\n---\nBody.\n")), nil)
	state.settings.home_dir = notes
	library_store_reset()
	skills_snapshot_invalidate()

	// 1. In-process core_watch_dirs() returns managed library dirs; separate-core replica
	//    returns state.live.watch through the exact same entry point.
	replica_process = false
	inproc_dirs := core_watch_dirs()
	real_inst := fs_real(inst_dir)
	real_skills := fs_real(fmt.tprintf("%s/skills", notes))
	has_i, has_s := false, false
	for d in inproc_dirs {
		if d == real_inst do has_i = true
		if d == real_skills do has_s = true
	}
	testing.expect(t, has_i && has_s, "in-process core_watch_dirs includes notes instructions and skills")

	replica_process = true
	sep_watch := []string{real_inst, real_skills}
	state.live.watch = sep_watch
	sep_dirs := core_watch_dirs()
	testing.expect_value(t, len(sep_dirs), 2)
	testing.expect(t, sep_dirs[0] == real_inst && sep_dirs[1] == real_skills, "separate-core core_watch_dirs mirrors state.live.watch")

	// 2. Separate-core Fs_Changed command and in-process core_note_fs_events both route
	//    through the single core entry point and produce identical invalidations.
	replica_process = false
	for mode in ([]string{"inproc", "separate_cmd"}) {
		want_inst := fmt.tprintf("- %s update\n", mode)
		want_sk := fmt.tprintf("%s skill desc", mode)
		// Warm both slots.
		_, _, _ = library_instructions_file("AGENTS.md")
		r0 := run_command(Skill_List{}, {kind = .UI})
		delete(r0.data)

		testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)want_inst), nil)
		testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)fmt.tprintf("---\nname: uni-sk\ndescription: %s\n---\nBody.\n", want_sk)), nil)

		ev_paths := []string{agents_md, sk_md}
		ev_flags := []u32{0, 0}
		if mode == "inproc" {
			core_note_fs_events(ev_paths, ev_flags)
		} else {
			r_fc := run_command(Fs_Changed{paths = ev_paths, flags = ev_flags}, {kind = .Internal})
			testing.expect(t, r_fc.ok, r_fc.error)
		}

		tf, ok_tf, _ := library_instructions_file("AGENTS.md")
		testing.expectf(t, ok_tf && tf.text == want_inst, "%s: expected %q, got %q", mode, want_inst, tf.text)
		r_sk := run_command(Skill_List{}, {kind = .UI})
		defer delete(r_sk.data)
		testing.expectf(t, r_sk.ok && strings.contains(r_sk.data, want_sk), "%s: %s", mode, r_sk.data)
	}
	testing.expect_value(t, library_store_check(), "")
}

// A folder's watch was just installed (FSE_WATCH_INSTALLED): what changed in it before that has no
// event of its own, so discovery reads it again, told by a window in the core's process or, with
// Fs_Changed, by one apart from it. The flag is what says so: the same path without it is nothing.
@(test)
core_fs_events_watch_installed_reconciles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved := state
	defer {
		discovery_reset()
		state = saved
	}
	base := tk_dir(t, "fsev-install")
	tk_env(t, "HOME", fmt.tprintf("%s/home", base))
	proj := fmt.tprintf("%s/proj", base)
	claude_md := fmt.tprintf("%s/CLAUDE.md", proj)
	testing.expect(t, tk_write(claude_md, "# v1\n") && os.make_directory_all(fmt.tprintf("%s/home", base)) == nil)
	discovery_reset()
	state = State{}
	defer delete(state.projects)
	append(&state.projects, Project{id = 42, name = "proj", cwd = proj})
	state.layout.left_tab = .Tools
	state.selected_project = 42
	discovery_want(proj, view_driven = true)
	testing.expect(t, discovery_flush_for_test(), "the first scan settled")

	cached :: proc(proj, path: string) -> string {
		_, files, _ := discovery_cached_instructions(proj, true)
		for f in files do if f.source.path == path do return f.source.text
		return ""
	}
	testing.expect_value(t, cached(proj, claude_md), "# v1\n")
	for mode in ([]string{"inproc", "separate_cmd"}) {
		want := fmt.tprintf("# %s: edited before the watch was there\n", mode)
		before := cached(proj, claude_md)
		testing.expect_value(t, os.write_entire_file(claude_md, transmute([]u8)want), nil)
		for flag in ([]u32{0, FSE_WATCH_INSTALLED}) {
			paths, flags := []string{proj}, []u32{flag}
			if mode == "inproc" do core_note_fs_events(paths, flags)
			else {
				r := run_command(Fs_Changed{paths = paths, flags = flags}, {kind = .Internal})
				testing.expect(t, r.ok, r.error)
			}
			testing.expectf(t, discovery_flush_for_test(), "%s: settled", mode)
			got := cached(proj, claude_md)
			testing.expectf(t, got == (flag == 0 ? before : want), "%s, flags %x: %q", mode, flag, got)
		}
	}
	testing.expect_value(t, discovery_check(), "")
}
