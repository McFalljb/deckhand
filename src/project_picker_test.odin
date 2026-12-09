package main

// The Settings project picker (ui_project_picker.odin) with the audit's fixture: 60 projects (a
// repository, 4 live worktrees of it, 35 deleted worktrees under deckhand-worktrees/, 20 other
// repositories) give 21 options, the repository named after its own folder with its worktrees
// folded in, no gone folder unless selected (then badged "missing"), sorted selected, focused,
// open, pinned, newest, name; searchable by name and path; never wider than the window.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(test)
project_picker_options_fold_sort_and_hide_missing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	core.inbox_drain()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.aprintf("%s/dh-pp-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	defer os.remove_all(base)
	os.make_directory_all(base)
	code := core.fs_real(base, context.allocator) // /tmp is a symlink on macOS: canonical paths are real ones
	code = fmt.aprintf("%s/code", code)
	main_repo := fmt.aprintf("%s/deckhand", code)
	os.make_directory_all(fmt.tprintf("%s/.git/worktrees", main_repo))
	pid: u64 = 1
	add :: proc(id: ^u64, cwd: string, missing: bool, newest_s: i64) {
		p := core.Project{id = id^, group = .Projects, cwd = strings.clone(cwd), label = strings.clone(cwd[strings.last_index_byte(cwd, '/') + 1:]), missing = missing}
		p.newest = time.Time{_nsec = newest_s * 1_000_000_000}
		append(&state.projects, p)
		id^ += 1
	}
	// a live worktree first: before, the folded entry took its name ("feature-0")
	for i in 0 ..< 4 {
		wt := fmt.aprintf("%s/deckhand-worktrees/feature-%d", code, i)
		gd := fmt.tprintf("%s/.git/worktrees/feature-%d", main_repo, i)
		os.make_directory_all(wt)
		os.make_directory_all(gd)
		_ = os.write_entire_file(fmt.tprintf("%s/.git", wt), transmute([]u8)fmt.tprintf("gitdir: %s\n", gd))
		_ = os.write_entire_file(fmt.tprintf("%s/commondir", gd), transmute([]u8)string("../..\n"))
		_ = os.write_entire_file(fmt.tprintf("%s/gitdir", gd), transmute([]u8)fmt.tprintf("%s/.git\n", wt))
		add(&pid, wt, false, 1_700_000_000 + i64(i))
	}
	add(&pid, main_repo, false, 1_690_000_100)
	for i in 0 ..< 35 do add(&pid, fmt.tprintf("%s/deckhand-worktrees/agent-task-%02d", code, i), true, 1_699_000_000 + i64(i))
	for i in 0 ..< 20 {
		r := fmt.aprintf("%s/repo-%02d", code, i)
		os.make_directory_all(fmt.tprintf("%s/.git", r))
		add(&pid, r, false, 1_695_000_000 + i64(i))
	}

	// nothing selected, no session: newest first, then by name
	opts := sp_project_options(nil)
	testing.expect_value(t, len(opts), 21)
	for o in opts {
		testing.expectf(t, !strings.contains(o.id, "-worktrees/"), "no worktree of its own: %s", o.id)
		testing.expectf(t, !strings.has_prefix(o.label, "feature-") && !strings.has_prefix(o.label, "agent-task"), "a repository's name: %s", o.label)
		testing.expectf(t, o.badge == "", "no gone folder: %s", o.id)
	}
	if len(opts) == 21 {
		testing.expect_value(t, opts[0].label, "deckhand") // newest: its worktrees' sessions count for it
		testing.expect_value(t, opts[0].id, main_repo)
		testing.expectf(t, strings.has_suffix(opts[0].detail, " · 4 worktrees"), "the worktrees folded in: %q", opts[0].detail)
		testing.expect_value(t, opts[1].label, "repo-19")
		testing.expect_value(t, opts[20].label, "repo-00")
		testing.expect(t, !strings.contains(opts[1].detail, "worktree"), "a plain repository: no count")
	}

	// selected (a gone worktree too), focused (the session's project), open, pinned
	gone := fmt.tprintf("%s/deckhand-worktrees/agent-task-03", code)
	repo_05 := fmt.tprintf("%s/repo-05", code)
	repo_07 := fmt.tprintf("%s/repo-07", code)
	repo_09 := fmt.tprintf("%s/repo-09", code)
	s := core.Open_Session{id = 10, project_id = 5 + 1 + 35 + 7, pi_session_id = strings.clone("s10"), cwd = strings.clone(repo_07), title = strings.clone("Work")} // repo-07: focused
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	state.current_session = 10
	o2 := core.Open_Session{id = 20, project_id = 5 + 1 + 35 + 9, pi_session_id = strings.clone("s20"), cwd = strings.clone(repo_09), title = strings.clone("Other")} // repo-09: open
	core.session_panes_init(&o2)
	append(&state.open_sessions, o2)
	append(&state.sidebar.pinned_projects, strings.clone(repo_05)) // repo-05: pinned
	testing.expect_value(t, core.settings_project_cwd(), repo_07)
	feature_1 := fmt.tprintf("%s/deckhand-worktrees/feature-1", code)
	opts = sp_project_options({gone, feature_1})
	testing.expect_value(t, len(opts), 22)
	if len(opts) == 22 {
		// selected first (by recency between them: the repository's worktrees are the newer)
		testing.expect_value(t, opts[0].id, main_repo) // a worktree selected: its repository checked
		testing.expect(t, opts[0].checked, "the repository checked")
		testing.expect_value(t, opts[1].id, gone)
		testing.expect_value(t, opts[1].badge, "missing")
		testing.expect(t, opts[1].checked, "the gone one stays checked")
		testing.expect_value(t, opts[1].label, "agent-task-03")
		testing.expect_value(t, opts[2].label, "repo-07") // focused
		testing.expect_value(t, opts[3].label, "repo-09") // open
		testing.expect_value(t, opts[4].label, "repo-05") // pinned
		testing.expect_value(t, opts[5].label, "repo-19") // then the newest
		for o, i in opts do if i != 1 do testing.expectf(t, o.badge == "", "only the gone one badged: %s", o.label)
	}
	// a selected folder Deckhand never listed and that is gone: shown and badged too
	opts = sp_project_options({fmt.tprintf("%s/never-seen", code)})
	testing.expect(t, len(opts) == 22 && opts[0].badge == "missing" && opts[0].label == "never-seen", "an unknown gone folder")

	// search by name and by path (the picker's own scoring)
	opts = sp_project_options(nil)
	finds :: proc(opts: []Picker_Option, q, label: string) -> bool {
		for o in opts do if o.label == label {
			_, _, _, ok := picker_score_option(q, o)
			return ok
		}
		return false
	}
	testing.expect(t, finds(opts, "deckhand", "deckhand"), "by name")
	testing.expect(t, finds(opts, fmt.tprintf("%s/repo-12", code), "repo-12"), "by its path")
	testing.expect(t, finds(opts, "~/", "repo-12") || finds(opts, code, "repo-12"), "by part of its path")
	testing.expect(t, !finds(opts, "zzzz-nothing", "repo-12"), "not by anything")

	// the picker: "All projects" for none, never wider than the window
	testing.expect_value(t, sp_project_picker_max_w(2560), f32(SP_PROJECT_PICKER_W))
	testing.expect_value(t, sp_project_picker_max_w(300), f32(300 - 2 * SP_3))
	win_w0 := ui_win_w
	defer ui_win_w = win_w0
	ui_win_w = 360
	applied := false
	sp_project_picker_open({10, 10, 80, 24}, {repo_05}, proc(ids: []string, ud: rawptr) {(^bool)(ud)^ = true}, user_data = &applied)
	testing.expect(t, picker.open, "open")
	testing.expect_value(t, len(picker.options), 21)
	testing.expect_value(t, picker.empty_all_label, "All projects")
	testing.expect(t, picker.max_w <= 360 - 2 * SP_3 && picker.min_w <= picker.max_w, "fits the window")
	testing.expect(t, picker.options[0].checked && picker.options[0].label == "repo-05", "selected first, checked")
	enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	picker_event(&enter) // Apply
	testing.expect(t, applied, "Apply calls back")
	if picker.open do picker_close(cancelled = true)
	clear(&state.sidebar.pinned_projects)
}
