package core

// The shared test kit: a temp folder and environment changes that end with the test
// (testing.cleanup runs them even when it fails), and the reset of the core's globals.
// The window's tests use it as core.tk_*.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"

// A new folder in the test process's TMPDIR (tmpdir_test.odin), private, symlinks resolved;
// removed when t ends. Lives as long as t.
tk_dir :: proc(t: ^testing.T, tag := "t") -> string {
	heap := runtime.heap_allocator()
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	tmpl := fmt.ctprintf("%s/%s-XXXXXX", base, tag)
	made := posix.mkdtemp(([^]u8)(tmpl))
	if made == nil do testing.fail_now(t, fmt.tprintf("mkdtemp %s: %v", tmpl, posix.errno()))
	real := fs_real(string(made))
	dir := strings.clone(real != "" ? real : string(made), heap)
	testing.cleanup(t, proc(p: rawptr) {
		dir := (^string)(p)
		os.remove_all(dir^)
		heap := runtime.heap_allocator()
		delete(dir^, heap)
		free(dir, heap)
	}, new_clone(dir, heap))
	return dir
}

// A new folder <TMPDIR>/<prefix>-<tag>-<ns>, symlinks resolved, in context.allocator; it stays until
// the test process's TMPDIR goes (tmpdir_test.odin). For a helper with no t (tk_dir's goes with t).
tk_temp :: proc(prefix, tag: string) -> string {
	d := fmt.aprintf("%s/%s-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), prefix, tag, time.now()._nsec)
	os.make_directory_all(d)
	buf: [posix.PATH_MAX]u8
	r := posix.realpath(strings.clone_to_cstring(d, context.temp_allocator), raw_data(buf[:]))
	return r != nil ? strings.clone(string(r)) : d
}

// Runs the terminals' upkeep (pump_all) until the tab's process is reported gone; false after ~5 s.
tk_wait_exited :: proc(tab_id: u64) -> bool {
	for _ in 0 ..< 500 {
		pump_all()
		if _, tab, _ := find_tab(tab_id); tab != nil && tab.status == .Exited do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

// home_root is path until t ends.
tk_home :: proc(t: ^testing.T, path: string) {
	tk_home_keep(t)
	home_root = path
}

// home_root as it is now comes back when t ends.
tk_home_keep :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(p: rawptr) {
		home_root = (^string)(p)^
		free(p, runtime.heap_allocator())
	}, new_clone(home_root, runtime.heap_allocator()))
}

// Writes text to path, making its folders first; false if it could not.
tk_write :: proc(path: string, text := "x") -> bool {
	if i := strings.last_index_byte(path, '/'); i > 0 do os.make_directory_all(path[:i])
	ok := os.write_entire_file(path, transmute([]u8)text) == nil
	if ok do library_store_note_path_changed(path, bump_cp = false, touch_skills = false)
	return ok
}

// Sets an environment variable until t ends.
tk_env :: proc(t: ^testing.T, name, value: string) {
	tk_env_keep(t, name)
	os.set_env(name, value)
}

// Unsets an environment variable until t ends.
tk_env_unset :: proc(t: ^testing.T, name: string) {
	tk_env_keep(t, name)
	os.unset_env(name)
}

// The variables as they are now (set or not) come back when t ends, whatever changes them.
tk_env_keep :: proc(t: ^testing.T, names: ..string) {
	for name in names do tk_env_keep_one(t, name)
}

@(private = "file")
Tk_Env :: struct {
	name, value: string,
	had:         bool,
}

@(private = "file")
tk_env_keep_one :: proc(t: ^testing.T, name: string) {
	heap := runtime.heap_allocator()
	e := new(Tk_Env, heap)
	e.name = strings.clone(name, heap)
	e.value, e.had = os.lookup_env(name, heap)
	testing.cleanup(t, proc(p: rawptr) {
		e := (^Tk_Env)(p)
		if e.had do os.set_env(e.name, e.value)
		else do os.unset_env(e.name)
		heap := runtime.heap_allocator()
		delete(e.name, heap)
		delete(e.value, heap)
		free(e, heap)
	}, e)
}

// tk_reset now, and an empty State again when t ends (after the test's own defers).
tk_state :: proc(t: ^testing.T) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) {state = State{}}, nil)
	return tk_reset()
}

// tk_state with no window attached, now and when t ends (after the state's reset).
tk_detached :: proc(t: ^testing.T) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) {core_detach_window()}, nil)
	a := tk_state(t)
	core_detach_window()
	return a
}

// The core's globals as a new process has them: no terminals, an empty inbox, a new State,
// nothing saved, a platform that does nothing. Returns the heap allocator, which State's strings
// use: `context.allocator = tk_reset()`.
tk_reset :: proc() -> runtime.Allocator {
	context.allocator = runtime.heap_allocator()
	for _, x in terms {
		term_free(x)
		free(x)
	}
	clear(&terms)
	inbox_drain()
	doc_service_reset() // the core's documents and working sets (doc_service.odin, workspace_id.odin)
	working_sets_reset()
	workspace_ids_reset()
	if viewport_live != 0 do core_detach_window()
	keys := make([dynamic]u64, context.temp_allocator)
	for k in viewports do append(&keys, k)
	for k in keys do viewport_drop(k)
	clear(&viewports)
	viewport_live, viewport_clock, viewer = 0, 0, &mac_runtime
	state = State {
		layout = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT},
	}
	persist = {}
	pane_centre = {} // not laid out (set centre)
	platform = {quit = proc() {}}
	return runtime.heap_allocator()
}

@(test)
tk_undoes_at_the_end :: proc(t: ^testing.T) {
	os.set_env("DECKHAND_TK_SET", "before")
	os.unset_env("DECKHAND_TK_UNSET")
	defer os.unset_env("DECKHAND_TK_SET")
	sub: testing.T
	dir := tk_dir(&sub, "tk")
	testing.expect(t, os.is_dir(dir) && dir == fs_real(dir), dir)
	tk_env(&sub, "DECKHAND_TK_SET", "one")
	tk_env(&sub, "DECKHAND_TK_SET", "two")
	tk_env(&sub, "DECKHAND_TK_UNSET", "x")
	tk_env_unset(&sub, "DECKHAND_TK_SET")
	_, set := os.lookup_env("DECKHAND_TK_SET", context.temp_allocator)
	testing.expect(t, !set)
	#reverse for c in sub.cleanups do c.procedure(c.user_data) // as the runner does when a test ends
	delete(sub.cleanups)
	testing.expect(t, !os.exists(dir), dir)
	testing.expect_value(t, os.get_env("DECKHAND_TK_SET", context.temp_allocator), "before")
	_, unset := os.lookup_env("DECKHAND_TK_UNSET", context.temp_allocator)
	testing.expect(t, !unset)
}

// Project 1 at cwd, and session 10 in it on screen with one exited shell tab (11): a desk the editor
// and the project search open files on. Strings from context.allocator.
tk_shell_session :: proc(cwd: string) {
	p := Project{id = 1, group = .Projects, cwd = strings.clone(cwd), label = strings.clone("proj")}
	append(&state.projects, p)
	state.selected_project = p.id
	s := Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone(cwd), title = strings.clone("Work")}
	append(&s.tabs, Tab{id = 11, kind = Shell_Tab{}, title = strings.clone("sh"), status = .Exited})
	s.active_tab = 11
	session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
}

@(private = "package")
ir_test_mu: sync.Mutex

// The Atlas fixtures change the same globals. Keep the lock until their cleanups run,
// even if a fatal assertion skips the rest of the test.
@(private = "package")
tk_atlas_lock :: proc(t: ^testing.T) -> runtime.Allocator {
	sync.lock(&ir_test_mu)
	testing.cleanup(t, proc(_: rawptr) {sync.unlock(&ir_test_mu)}, nil)
	return runtime.heap_allocator()
}

@(private = "package")
Tk_Atlas_Home :: struct {
	root, notes, data_root: string,
}

@(private = "package")
tk_atlas_dirs :: proc(t: ^testing.T, tag: string) -> Tk_Atlas_Home {
	root := tk_dir(t, tag)
	return {root, fmt.tprintf("%s/notes", root), fmt.tprintf("%s/data", root)}
}

// Save before switching homes; install the fresh State only after the suite's worker
// and ledger resets. Heap storage survives a change of temp allocator.
@(private = "package")
tk_atlas_keep_state :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(p: rawptr) {
		state = (^State)(p)^
		free(p, runtime.heap_allocator())
	}, new_clone(state, runtime.heap_allocator()))
}

@(private = "package")
tk_atlas_use :: proc(t: ^testing.T, home: Tk_Atlas_Home) {
	os.make_directory_all(home.data_root)
	tk_atlas_keep_state(t)
	tk_env(t, "DECKHAND_DATA_DIR", home.data_root)
	tk_home(t, home.data_root)
}

@(private = "package")
tk_atlas_state :: proc(notes: string) {
	state = State{}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true
}

@(private = "package")
tk_atlas_memory :: proc(home: Tk_Atlas_Home) {
	memory_sync_cooldown = 0
	memory_sync_reset()
	ledger_reset(home.data_root)
	tk_atlas_state(home.notes)
	state.settings.dial_atlas_skills = .Balanced
}
