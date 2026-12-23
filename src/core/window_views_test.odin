package core

// The tab view requests (window_hooks.odin, tab_views.odin): the core keeps the tab records and
// tells the window when one appears or goes (window.request); the window reports its buffers and
// sheets (its facts), and with no window the answers are the safe ones (nothing unsaved, nothing
// holds the quit).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(private = "file")
wv_reset :: proc() -> (session: u64, dir: string) {
	context.allocator = tk_reset()
	dir = fmt.aprintf("build/test-data/window-views-%d", os.get_pid())
	os.remove_all(dir)
	os.make_directory_all(dir)
	_ = os.write_entire_file(strings.concatenate({dir, "/notes.txt"}, context.temp_allocator), transmute([]u8)string("one\ntwo\nthree\n"))
	s := Open_Session{id = new_id(), pi_session_id = "pi-wv", cwd = fs_real(dir)}
	append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return s.id, dir
}

// A window: it is asked for the record's view at the line, and to drop it with the tab.
@(test)
window_views_app_window_makes_the_editor :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, dir := wv_reset()
	defer os.remove_all(dir)
	r := run_command(Show_File{path = "notes.txt", line = 3}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, tk_win.views[r.created_id].line, 3)
	if dirty, dknown := window_tab_dirty(r.created_id); true do testing.expect(t, !dirty && dknown)
	n, known := window_unsaved_files()
	testing.expect(t, n == 0 && known)
	run_command(Close_Tab{tab_id = r.created_id}, {kind = .Internal})
	testing.expect(t, r.created_id not_in tk_win.views)
}

// No window: the tab record still opens, the queries say nothing is held, unsaved files are not
// known (never "none": a quit or a clean up asks or refuses), and what only the window can do is
// refused.
@(test)
window_views_no_window :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	saved := window
	defer window = saved
	tk_window_off()
	window = {}
	session, dir := wv_reset()
	defer os.remove_all(dir)
	r := run_command(Show_File{path = "notes.txt"}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	_, tab, _ := find_tab(r.created_id)
	testing.expect(t, tab != nil)
	testing.expect(t, len(tk_win.views) == 0)
	if dirty, dknown := window_tab_dirty(r.created_id); true do testing.expect(t, !dirty && !dknown, "no window: not known")
	_, known := window_unsaved_files()
	testing.expect(t, !known, "no window: not known")
	_, known = window_unsaved_files(dir)
	testing.expect(t, !known)
	testing.expect(t, !window_job_sheet_open())
	testing.expect(t, !window_job_sheet_holds_quit())
	testing.expect(t, !window_job_sheet_saved("x", ""))
	testing.expect_value(t, window_dpi(), f32(0))
	_, ok := window_setup_state()
	testing.expect(t, !ok)
	js := run_command(Job_Sheet{open = true}, {kind = .UI})
	testing.expect_value(t, js.error, "no window")
	tl := run_command(Terminal_Link{tab_id = find_session(session).tabs[0].id, url = "https://example.com"}, {kind = .UI})
	testing.expect_value(t, json_path(tl.data, "code"), "no_window") // the user's ⌘-click needs the window
	// closing works without a window too
	c := run_command(Close_Tab{tab_id = r.created_id}, {kind = .Internal})
	testing.expect(t, c.ok, c.error)
}

@(test)
window_views_job_sheet :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	_, dir := wv_reset()
	defer os.remove_all(dir)
	prev := state.settings.home_dir
	defer state.settings.home_dir = prev
	state.settings.home_dir = fs_real(dir)
	cmd := Job_Sheet{open = true, for_project = "atlas"}
	for from in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		testing.expect(t, !run_command(cmd, from).ok && !tk_win.job_sheet, "nonlocal caller cannot open the local sheet")
	}
	r := run_command(cmd, {kind = .UI})
	testing.expectf(t, r.ok && r.data == "" && state.layout.left_tab == .Jobs, "local job_sheet opens Jobs: %s", r.error)
	testing.expect(t, tk_win.job_sheet)
	testing.expect(t, run_command(Job_Sheet{}, {kind = .UI}).ok && !tk_win.job_sheet)
}
