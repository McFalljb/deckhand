#+build darwin
package main

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

import "core"

// The file watcher on 40 project folders under launchd's soft limit of 256 descriptors: it
// starts, and takes few descriptors (kFSEventStreamCreateFlagWatchRoot took about a dozen per
// folder, one per part of its path, and failed with EMFILE from about 20 folders).
@(test)
watch_many_folders_under_256 :: proc(t: ^testing.T) {
	rl: posix.rlimit
	testing.expect_value(t, posix.getrlimit(.NOFILE, &rl), posix.result.OK)
	orig := rl
	defer posix.setrlimit(.NOFILE, &orig)
	rl.rlim_cur = 256
	testing.expect_value(t, posix.setrlimit(.NOFILE, &rl), posix.result.OK)
	base := test_dir("watch-many")
	defer delete(base)
	deep := fmt.tprintf("%s/a/b/c/d/e/f", base)
	folders := make([]string, 40, context.temp_allocator)
	for i in 0 ..< len(folders) {
		folders[i] = fmt.tprintf("%s/project-%d", deep, i)
		os.make_directory_all(folders[i])
	}
	before := open_fds()
	ok := fs_watch_set(folders, proc "c" (path: cstring, flags: u32) {})
	after := open_fds()
	defer fs_watch_set(nil, nil)
	testing.expect(t, ok, "the watcher started on 40 folders")
	testing.expectf(t, after - before < 40, "descriptors: %d before, %d after", before, after)
}

@(private = "file")
open_fds :: proc() -> int {
	n := 0
	for fd in 0 ..< 1024 do if posix.fcntl(posix.FD(fd), .GETFD) != -1 do n += 1
	return n
}

// The window's soft open-file limit is raised at start: to the hard one, at most FD_SOFT_MAX;
// never lowered.
@(test)
fd_soft_limit_wanted :: proc(t: ^testing.T) {
	testing.expect_value(t, fd_soft_wanted(256, 1 << 62), u64(FD_SOFT_MAX))
	testing.expect_value(t, fd_soft_wanted(256, 4096), u64(4096))
	testing.expect_value(t, fd_soft_wanted(20000, 1 << 62), u64(20000))
}

// Without WatchRoot, a watched folder that is renamed away (or replaced) is still reported, as
// RootChanged, by the stat of each watched folder (watch_roots_check).
@(test)
watch_root_moved_is_reported :: proc(t: ^testing.T) {
	base := test_dir("watch-root")
	defer delete(base)
	dir := fmt.tprintf("%s/proj", base)
	os.make_directory_all(dir)
	// Neither the watched set nor the queued event may retain the caller's allocator.
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	caller := context.allocator
	context.allocator = mem.tracking_allocator(&track)
	saved := watch_folders_for_test(dir)
	defer {
		watch_folders_for_test(saved)
		watch_pending_clear_for_test()
	}
	testing.expect_value(t, len(watched_folders()), 1)
	testing.expect(t, os.rename(dir, fmt.tprintf("%s/proj-moved", base)) == nil)
	watch_roots_check(time.tick_add(time.tick_now(), 3 * WATCH_ROOTS_EVERY))
	context.allocator = caller
	testing.expect_value(t, len(track.allocation_map), 0)
	paths, flags := watch_pending_for_test()
	found := false
	for p, i in paths do if p == dir && flags[i] & FSE_ROOT_CHANGED != 0 do found = true
	testing.expectf(t, found, "RootChanged for %s: %v", dir, paths)
}

// A watcher that fails waits out its backoff: no retry before retry_at, exactly one after it, and
// a success resets the backoff. Its failures are logged once, then at most once a minute.
@(test)
watch_failure_backs_off :: proc(t: ^testing.T) {
	@(static) sets, fails: int
	sets, fails = 0, 1000
	saved_hook := watch_set_hook
	defer watch_set_hook = saved_hook
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		sets += 1
		return sets > fails
	}
	saved_log := window_log
	window_log = {}
	defer {
		core.log_file_close(&window_log)
		window_log = saved_log
	}
	base := test_dir("watch-backoff")
	defer delete(base)
	path := fmt.tprintf("%s/window.log", base)
	testing.expect(t, core.log_file_open(&window_log, path))
	dir := test_dir("watch-backoff-proj")
	defer delete(dir)
	saved := watch_folders_for_test(dir) // the first try: fails
	defer {
		watch_set_hook = saved_hook
		watch_folders_for_test(saved)
		watch_pending_clear_for_test()
	}
	testing.expect_value(t, sets, 1)
	t0 := time.tick_now()
	for i in 1 ..= 9 do watch_sync(time.tick_add(t0, time.Duration(i) * 100 * time.Millisecond))
	testing.expect_value(t, sets, 1) // within the first second: no retry, however often it syncs
	watch_sync(time.tick_add(t0, WATCH_RETRY_FIRST + 50 * time.Millisecond))
	testing.expect_value(t, sets, 2) // past it: exactly one
	watch_sync(time.tick_add(t0, WATCH_RETRY_FIRST + 60 * time.Millisecond))
	testing.expect_value(t, sets, 2)
	// many more failures within the minute: the log has one line for them, not one each
	at := time.tick_add(t0, 10 * time.Second)
	for _ in 0 ..< 20 {
		watch_sync(at)
		at = time.tick_add(at, watch_retry_for_test() + time.Millisecond)
		if time.tick_diff(t0, at) > 50 * time.Second do break
	}
	b, _ := os.read_entire_file(path, context.temp_allocator)
	lines := strings.count(string(b), "file watcher: FSEvents could not watch")
	testing.expectf(t, lines >= 1 && lines <= 2, "failure lines in a minute: %d\n%s", lines, string(b))
	fails = sets // the next one works
	watch_sync(time.tick_add(at, WATCH_RETRY_MAX + time.Second))
	testing.expect_value(t, watch_retry_for_test(), time.Duration(0))
}

// client_live_mirror gates watch_sync on state.live.watch changes and retry backoff expiry:
// unchanged frames do not call watch_sync, watch list updates sync once, and a failed watch
// retries once retry_at expires.
@(test)
client_live_mirror_gates_watch_sync :: proc(t: ^testing.T) {
	@(static) sets: int
	@(static) allow: bool
	sets, allow = 0, true
	saved_hook := watch_set_hook
	saved_replica := core.replica_process
	saved_live_watch := state.live.watch
	saved_folders := watch_folders_for_test("")
	client_live_watch_reset()
	defer {
		watch_set_hook = saved_hook
		core.replica_process = saved_replica
		state.live.watch = saved_live_watch
		client_live_watch_reset()
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		sets += 1
		return allow
	}
	core.replica_process = true
	dir_a := test_dir("live-watch-a")
	dir_b := test_dir("live-watch-b")
	defer delete(dir_a)
	defer delete(dir_b)

	// Unchanged empty watch list: watch_sync is not called.
	state.live.watch = nil
	t0 := time.tick_now()
	runs0 := watch_sync_runs_for_test
	client_live_mirror(t0)
	client_live_mirror(time.tick_add(t0, 16 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0)

	// Watch list changes: watch_sync runs once, then stays idle on subsequent frames.
	w1 := []string{dir_a}
	state.live.watch = w1
	client_live_mirror(time.tick_add(t0, 32 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 1)
	testing.expect_value(t, sets, 1)
	for i in 1 ..= 5 {
		client_live_mirror(time.tick_add(t0, time.Duration(32 + i * 16) * time.Millisecond))
	}
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 1)
	testing.expect_value(t, sets, 1)

	// Watch list changes again while watch_set_hook fails: backoff suppresses retries
	// before retry_at, then client_live_mirror retries once retry_at expires.
	allow = false
	w2 := []string{dir_a, dir_b}
	state.live.watch = w2
	t1 := time.tick_add(t0, 200 * time.Millisecond)
	client_live_mirror(t1)
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
	testing.expect_value(t, sets, 2)
	testing.expect_value(t, watch_retry_for_test(), WATCH_RETRY_FIRST)

	// Before retry_at: watch_sync is not called at all.
	client_live_mirror(time.tick_add(t1, WATCH_RETRY_FIRST / 2))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
	testing.expect_value(t, sets, 2)

	// At/past retry_at: watch_sync runs and succeeds, clearing backoff.
	allow = true
	client_live_mirror(time.tick_add(t1, WATCH_RETRY_FIRST + time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 3)
	testing.expect_value(t, sets, 3)
	testing.expect_value(t, watch_retry_for_test(), time.Duration(0))

	// After recovery, unchanged frames stay idle.
	client_live_mirror(time.tick_add(t1, WATCH_RETRY_FIRST + 50 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 3)

	// During a pi restart a Watch_Sync request can see no running tabs between
	// frames. The next frame sees the original folders again and must re-arm them.
	state.live.watch = nil
	watch_sync()
	testing.expect_value(t, len(watched_folders()), 0)
	state.live.watch = w2
	client_live_mirror()
	testing.expect_value(t, len(watched_folders()), 2)
}

// A failed watcher whose wanted set later returns to what is already watched (e.g. empty after
// live.watch clears) clears retry_at in the `same` branch so client_live_mirror does not spin
// calling watch_sync every frame past retry_at.
@(test)
watch_sync_same_clears_retry_backoff :: proc(t: ^testing.T) {
	@(static) sets: int
	sets = 0
	saved_hook := watch_set_hook
	saved_replica := core.replica_process
	saved_live_watch := state.live.watch
	saved_folders := watch_folders_for_test("")
	client_live_watch_reset()
	defer {
		watch_set_hook = saved_hook
		core.replica_process = saved_replica
		state.live.watch = saved_live_watch
		client_live_watch_reset()
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		sets += 1
		return false
	}
	core.replica_process = true
	dir_a := test_dir("live-watch-same-clear")
	defer delete(dir_a)

	t0 := time.tick_now()
	w1 := []string{dir_a}
	state.live.watch = w1
	runs0 := watch_sync_runs_for_test
	client_live_mirror(t0)
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 1)
	testing.expect_value(t, sets, 1)
	testing.expect_value(t, watch_retry_for_test(), WATCH_RETRY_FIRST)

	// Clear live.watch back to empty (matches watch.last_set == empty) and advance past retry_at:
	// watch_sync runs once on the change, clears retry_at in `same`, and subsequent frames stay idle.
	state.live.watch = nil
	t1 := time.tick_add(t0, WATCH_RETRY_FIRST + time.Second)
	client_live_mirror(t1)
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
	testing.expect_value(t, watch_retry_for_test(), time.Duration(0))
	testing.expect(t, !watch_retry_due(time.tick_add(t1, time.Second)))

	for i in 1 ..= 5 {
		client_live_mirror(time.tick_add(t1, time.Duration(i * 16) * time.Millisecond))
	}
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
	testing.expect_value(t, sets, 1)
}

// Adding or removing a local project triggers watch_sync on the next client_live_mirror call
// when a file tab is open, then settles back to zero watch_sync calls on idle frames.
@(test)
client_live_mirror_resyncs_on_local_root_change :: proc(t: ^testing.T) {
	saved_hook := watch_set_hook
	saved_replica := core.replica_process
	saved_live_watch := state.live.watch
	saved_folders := watch_folders_for_test("")
	saved_editors, saved_projects := editors, state.projects
	editors, state.projects = {}, {}
	client_live_watch_reset()
	tab_id := u64(987654321)
	ed := new(Editor)
	defer {
		delete(editors)
		free(ed)
		delete(state.projects)
		editors, state.projects = saved_editors, saved_projects
		watch_set_hook = saved_hook
		core.replica_process = saved_replica
		state.live.watch = saved_live_watch
		client_live_watch_reset()
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		return true
	}
	core.replica_process = true
	state.live.watch = nil

	proj_dir := test_dir("live-root-change")
	defer delete(proj_dir)
	ed.view = .File
	ed.path = fmt.tprintf("%s/main.odin", proj_dir)
	editors[tab_id] = ed

	// First call records the baseline root signature; unchanged frames stay idle.
	t0 := time.tick_now()
	runs0 := watch_sync_runs_for_test
	client_live_mirror(t0)
	client_live_mirror(time.tick_add(t0, 16 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0)

	// Adding a local project triggers one watch_sync, then idle frames stay at 0 calls.
	append(&state.projects, core.Project{id = core.new_id(), group = .Projects, cwd = proj_dir})
	client_live_mirror(time.tick_add(t0, 32 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 1)
	testing.expect_value(t, len(watched_folders()), 1)
	for i in 1 ..= 5 {
		client_live_mirror(time.tick_add(t0, time.Duration(32 + i * 16) * time.Millisecond))
	}
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 1)

	// Removing the local project triggers one watch_sync, then idle frames stay at 0 calls.
	pop(&state.projects)
	client_live_mirror(time.tick_add(t0, 200 * time.Millisecond))
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
	testing.expect_value(t, len(watched_folders()), 0)
	for i in 1 ..= 5 {
		client_live_mirror(time.tick_add(t0, time.Duration(200 + i * 16) * time.Millisecond))
	}
	testing.expect_value(t, watch_sync_runs_for_test, runs0 + 2)
}

// P1 #1: In single-process (!client_separate()) mode, editor_tick() draining FSEvents
// paths invalidates library_store (.Instructions, .Profiles_Global, .Watch_Dirs) and
// skills_snapshot just like separate-core Fs_Changed does.
@(test)
editor_tick_in_process_invalidates_library_store :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	@(static) captured_cb: proc "c" (path: cstring, flags: u32)
	captured_cb = nil
	saved_hook := watch_set_hook
	saved_folders := watch_folders_for_test("")
	saved_home_dir := state.settings.home_dir
	saved_replica := core.replica_process
	defer {
		state.settings.home_dir = saved_home_dir
		core.replica_process = saved_replica
		core.library_store_reset()
		core.skills_snapshot_invalidate()
		watch_set_hook = saved_hook
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		captured_cb = cb
		return true
	}
	core.replica_process = false
	testing.expect(t, !client_separate(), "test runs in single-process mode")

	base := test_dir("inproc-fsev-lib")
	defer delete(base)
	notes := fmt.tprintf("%s/notes", base)
	inst_dir := fmt.tprintf("%s/instructions", notes)
	agents_dir := fmt.tprintf("%s/agents", inst_dir)
	sk_dir := fmt.tprintf("%s/skills/inproc-sk", notes)
	for d in ([]string{agents_dir, sk_dir}) do os.make_directory_all(d)
	agents_md := fmt.tprintf("%s/AGENTS.md", inst_dir)
	prof_md := fmt.tprintf("%s/inproc-bot.md", agents_dir)
	sk_md := fmt.tprintf("%s/SKILL.md", sk_dir)
	testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)string("- v1 inproc\n")), nil)
	testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)string("---\nname: inproc-sk\ndescription: v1 skill desc\n---\nBody.\n")), nil)

	state.settings.home_dir = notes
	core.library_store_reset()
	core.skills_snapshot_invalidate()

	// Single-process editor_tick() must automatically register <notes>/{instructions,skills}
	// with FSEvents without any manual watch_folders_for_test call.
	editor_tick()
	testing.expect(t, captured_cb != nil, "editor_tick automatically registered FSEvents callback")
	has_inst_watch := false
	has_sk_watch := false
	for wf in watched_folders() {
		if wf == core.fs_real(inst_dir) do has_inst_watch = true
		if wf == core.fs_real(fmt.tprintf("%s/skills", notes)) do has_sk_watch = true
	}
	testing.expect(t, has_inst_watch && has_sk_watch, "editor_tick automatically watched managed library dirs")

	// Warm .Instructions, .Profiles_Global, .Watch_Dirs, and skills_snapshot.
	tf1, ok1, _ := core.library_instructions_file("AGENTS.md")
	testing.expect(t, ok1 && strings.contains(tf1.text, "v1 inproc"))
	testing.expect_value(t, len(core.library_subagent_custom_profiles()), 0)
	_ = core.library_store_watch_dirs()
	r_sk1 := core.run_command(core.Skill_List{}, {kind = .UI})
	defer delete(r_sk1.data)
	testing.expect(t, r_sk1.ok && strings.contains(r_sk1.data, "v1 skill desc"), r_sk1.data)
	wd_loads_before := core.library_store_stats().loads[.Watch_Dirs]

	// Write external edits directly to disk.
	testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)string("- v2 external\n")), nil)
	testing.expect_value(t, os.write_entire_file(prof_md, transmute([]u8)string("---\ndescription: Inproc Bot\n---\nBody.\n")), nil)
	testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)string("---\nname: inproc-sk\ndescription: v2 skill desc\n---\nBody.\n")), nil)

	// Queue FSEvents via the captured callback and drain through editor_tick().
	for p in ([]string{agents_md, prof_md, inst_dir, sk_md}) {
		captured_cb(strings.clone_to_cstring(p, context.temp_allocator), 0)
	}
	editor_tick()

	tf2, ok2, _ := core.library_instructions_file("AGENTS.md")
	testing.expect(t, ok2 && strings.contains(tf2.text, "v2 external"), tf2.text)
	profs := core.library_subagent_custom_profiles()
	testing.expect(t, len(profs) == 1 && profs[0].slug == "inproc-bot", "editor_tick invalidated global profiles")
	_ = core.library_store_watch_dirs()
	testing.expect(t, core.library_store_stats().loads[.Watch_Dirs] > wd_loads_before, "editor_tick invalidated watch dirs")
	r_sk2 := core.run_command(core.Skill_List{}, {kind = .UI})
	defer delete(r_sk2.data)
	testing.expect(t, r_sk2.ok && strings.contains(r_sk2.data, "v2 skill desc"), r_sk2.data)
	testing.expect_value(t, core.library_store_check(), "")
}

// Unified FS-event and watch-dir core seam (Step 3 PR 3.2): both in-process mode
// (core.core_note_fs_events + core.core_watch_dirs) and separate-core mode
// (core.Fs_Changed command + state.live.watch via core.core_watch_dirs) run the exact
// same core invalidation and watch-dir computation without drift.
@(test)
watch_unified_core_fs_events_inproc_and_separate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home_dir := state.settings.home_dir
	saved_replica := core.replica_process
	saved_live_watch := state.live.watch
	saved_hook := watch_set_hook
	saved_folders := watch_folders_for_test("")
	client_live_watch_reset()
	defer {
		state.settings.home_dir = saved_home_dir
		core.replica_process = saved_replica
		state.live.watch = saved_live_watch
		core.library_store_reset()
		core.skills_snapshot_invalidate()
		watch_set_hook = saved_hook
		client_live_watch_reset()
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}
	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		return true
	}

	base := test_dir("unified-fsev")
	defer delete(base)
	notes := fmt.tprintf("%s/notes", base)
	inst_dir := fmt.tprintf("%s/instructions", notes)
	sk_dir := fmt.tprintf("%s/skills/uni-sk", notes)
	for d in ([]string{inst_dir, sk_dir}) do os.make_directory_all(d)
	agents_md := fmt.tprintf("%s/AGENTS.md", inst_dir)
	sk_md := fmt.tprintf("%s/SKILL.md", sk_dir)
	testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)string("- v0\n")), nil)
	testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)string("---\nname: uni-sk\ndescription: v0 desc\n---\nBody.\n")), nil)
	state.settings.home_dir = notes
	core.library_store_reset()
	core.skills_snapshot_invalidate()

	// 1. In-process core_watch_dirs() returns managed library dirs; separate-core replica
	//    returns state.live.watch through the exact same entry point.
	core.replica_process = false
	inproc_dirs := core.core_watch_dirs()
	real_inst := core.fs_real(inst_dir)
	real_skills := core.fs_real(fmt.tprintf("%s/skills", notes))
	has_i, has_s := false, false
	for d in inproc_dirs {
		if d == real_inst do has_i = true
		if d == real_skills do has_s = true
	}
	testing.expect(t, has_i && has_s, "in-process core_watch_dirs includes notes instructions and skills")

	core.replica_process = true
	sep_watch := []string{real_inst, real_skills}
	state.live.watch = sep_watch
	sep_dirs := core.core_watch_dirs()
	testing.expect_value(t, len(sep_dirs), 2)
	testing.expect(t, sep_dirs[0] == real_inst && sep_dirs[1] == real_skills, "separate-core core_watch_dirs mirrors state.live.watch")
	client_live_mirror()
	testing.expect_value(t, len(watched_folders()), 2)

	// 2. Separate-core Fs_Changed command and in-process core_note_fs_events both route
	//    through the single core entry point and produce identical invalidations.
	core.replica_process = false
	for mode in ([]string{"inproc", "separate_cmd"}) {
		want_inst := fmt.tprintf("- %s update\n", mode)
		want_sk := fmt.tprintf("%s skill desc", mode)
		// Warm both slots.
		_, _, _ = core.library_instructions_file("AGENTS.md")
		r0 := core.run_command(core.Skill_List{}, {kind = .UI})
		delete(r0.data)

		testing.expect_value(t, os.write_entire_file(agents_md, transmute([]u8)want_inst), nil)
		testing.expect_value(t, os.write_entire_file(sk_md, transmute([]u8)fmt.tprintf("---\nname: uni-sk\ndescription: %s\n---\nBody.\n", want_sk)), nil)

		ev_paths := []string{agents_md, sk_md}
		ev_flags := []u32{0, 0}
		if mode == "inproc" {
			core.core_note_fs_events(ev_paths, ev_flags)
		} else {
			r_fc := core.run_command(core.Fs_Changed{paths = ev_paths, flags = ev_flags}, {kind = .Internal})
			testing.expect(t, r_fc.ok, r_fc.error)
		}

		tf, ok_tf, _ := core.library_instructions_file("AGENTS.md")
		testing.expectf(t, ok_tf && tf.text == want_inst, "%s: expected %q, got %q", mode, want_inst, tf.text)
		r_sk := core.run_command(core.Skill_List{}, {kind = .UI})
		defer delete(r_sk.data)
		testing.expectf(t, r_sk.ok && strings.contains(r_sk.data, want_sk), "%s: %s", mode, r_sk.data)
	}
	testing.expect_value(t, core.library_store_check(), "")
}

// Watch-install & retry-backoff reconciliation for discovery (Step 3 PR 3.2 pivot):
// 1. Real macOS fs_watch_set succeeds when watching a nonexistent harness subdir whose parent exists.
// 2. Newly installed discovery watch roots in watch_sync() emit FSE_WATCH_INSTALLED, reconciling
//    edits made during the dh_fsw_set SinceNow install window in one pass (no infinite rescan loop).
// 3. Recovery from watch_sync() retry backoff reconciles edits missed during the outage.
// 4. Separate-core Fs_Changed command with FSE_WATCH_INSTALLED behaves identically.
@(test)
watch_sync_reconciles_discovery_install_and_retry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	@(static) allow_watch: bool
	allow_watch = true
	saved_hook := watch_set_hook
	saved_folders := watch_folders_for_test("")
	saved_replica := core.replica_process
	saved_home := os.get_env("HOME", runtime.heap_allocator())
	saved_left_tab := state.layout.left_tab
	saved_focus := state.focus_widget
	saved_sel_proj := state.selected_project
	saved_projects := state.projects
	state.projects = {}
	client_live_watch_reset()
	core.discovery_reset()
	defer {
		delete(state.projects)
		state.projects = saved_projects
		state.layout.left_tab = saved_left_tab
		state.focus_widget = saved_focus
		state.selected_project = saved_sel_proj
		if saved_home != "" do os.set_env("HOME", saved_home)
		delete(saved_home, runtime.heap_allocator())
		core.replica_process = saved_replica
		core.discovery_reset()
		watch_set_hook = saved_hook
		client_live_watch_reset()
		watch_folders_for_test(saved_folders)
		watch_pending_clear_for_test()
	}

	base := test_dir("watch-disc-reconcile")
	defer delete(base)
	home := fmt.tprintf("%s/home", base)
	proj := fmt.tprintf("%s/proj", base)
	os.make_directory_all(home)
	os.make_directory_all(proj)

	// 1. Verify real macOS fs_watch_set accepts a nonexistent harness subdir (e.g. ~/.copilot) whose parent exists.
	missing_copilot := fmt.tprintf("%s/.copilot", core.fs_real(home))
	testing.expect(t, fs_watch_set([]string{core.fs_real(proj), missing_copilot}, proc "c" (path: cstring, flags: u32) {}), "fs_watch_set accepts nonexistent harness subdir")
	fs_watch_set(nil, nil)

	watch_set_hook = proc(folders: []string, cb: proc "c" (path: cstring, flags: u32)) -> bool {
		return allow_watch
	}
	core.replica_process = false
	os.set_env("HOME", home)
	append(&state.projects, core.Project{id = 42, name = "proj", cwd = proj})
	claude_md := fmt.tprintf("%s/CLAUDE.md", proj)
	testing.expect_value(t, os.write_entire_file(claude_md, transmute([]u8)string("# v1 initial\n")), nil)

	// Open .Tools and let initial discovery scan finish BEFORE watch_sync() runs.
	state.layout.left_tab = .Tools
	state.focus_widget = ""
	state.selected_project = 42
	core.discovery_want(proj, view_driven = true)
	testing.expect(t, core.discovery_flush_for_test(), "initial scan settled")

	// 2. Simulate an edit racing BEFORE watch_sync() installs FSEvents (SinceNow window!).
	V2_RACED :: "# v2 raced before watch_sync\n"
	testing.expect_value(t, os.write_entire_file(claude_md, transmute([]u8)string(V2_RACED)), nil)

	// editor_tick() runs watch_sync() -> installs discovery watch dirs -> queues FSE_WATCH_INSTALLED
	// -> drains through core_note_fs_events -> triggers ONE reconcile rescan!
	editor_tick()
	testing.expect(t, core.discovery_flush_for_test(), "install reconcile scan settled")
	_, ws_files, have_ws := core.discovery_cached_instructions(proj, true)
	testing.expect(t, have_ws, "workspace cached after install reconcile")
	saw_v2 := false
	for wf in ws_files do if wf.source.path == claude_md && wf.source.text == V2_RACED do saw_v2 = true
	testing.expect(t, saw_v2, "watch_sync FSE_WATCH_INSTALLED reconciled raced edit")

	// Subsequent idle editor_tick() frames MUST NOT re-trigger discovery (zero infinite rescan loop!).
	scans_settled := core.discovery_stats().scans
	for _ in 0 ..< 5 do editor_tick()
	testing.expect_value(t, core.discovery_stats().scans, scans_settled)

	// 3. Retry-backoff recovery: fail a watch_sync, edit CLAUDE.md during the outage, then recover.
	allow_watch = false
	extra_dir := fmt.tprintf("%s/extra", base)
	os.make_directory_all(extra_dir)
	t0 := time.tick_now()
	watch_folder(extra_dir) // fails -> enters backoff, watch.last_set cleared
	testing.expect(t, watch_retry_for_test() > 0, "watch entered retry backoff")

	V3_OUTAGE :: "# v3 edited during watch retry outage\n"
	testing.expect_value(t, os.write_entire_file(claude_md, transmute([]u8)string(V3_OUTAGE)), nil)
	allow_watch = true
	watch_sync(time.tick_add(t0, WATCH_RETRY_FIRST + 50 * time.Millisecond)) // recovers -> queues FSE_WATCH_INSTALLED
	testing.expect_value(t, watch_retry_for_test(), time.Duration(0))
	editor_tick()
	testing.expect(t, core.discovery_flush_for_test(), "retry recovery reconcile settled")
	_, ws_rec, _ := core.discovery_cached_instructions(proj, true)
	saw_v3 := false
	for wf in ws_rec do if wf.source.path == claude_md && wf.source.text == V3_OUTAGE do saw_v3 = true
	testing.expect(t, saw_v3, "watch retry recovery reconciled outage edit")

	// 4. Separate-core Fs_Changed command with FSE_WATCH_INSTALLED reconciles identically.
	V4_SEP :: "# v4 separate-core Fs_Changed watch install\n"
	testing.expect_value(t, os.write_entire_file(claude_md, transmute([]u8)string(V4_SEP)), nil)
	r_fc := core.run_command(core.Fs_Changed{
		paths = []string{core.fs_real(proj)},
		flags = []u32{core.FSE_WATCH_INSTALLED},
	}, {kind = .Internal})
	testing.expect(t, r_fc.ok, r_fc.error)
	testing.expect(t, core.discovery_flush_for_test(), "separate-core Fs_Changed reconcile settled")
	_, ws_sep, _ := core.discovery_cached_instructions(proj, true)
	saw_v4 := false
	for wf in ws_sep do if wf.source.path == claude_md && wf.source.text == V4_SEP do saw_v4 = true
	testing.expect(t, saw_v4, "separate-core Fs_Changed FSE_WATCH_INSTALLED reconciled edit")
	testing.expect_value(t, core.discovery_check(), "")
}
