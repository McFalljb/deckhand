package core

// frame_io.odin: the no-I/O check for the window's frame and the core's tick (#635), report only
// for now, and the stall harness the control plane's background indexes are tested with.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:thread"
import "core:time"

when TEST_HOOKS {
	// A filesystem call counts only in a scope, once per call, by its site (and part); scopes nest.
	// A stalled prefix holds its folder and what is below it, nothing else, until the wait has
	// passed or a release from another thread ends it.
	@(test)
	frame_io_counts_and_stalls :: proc(t: ^testing.T) {
		frame_io_take()
		at :: proc(path: string) {_ = fio(path)}
		at("/outside")
		testing.expect_value(t, frame_io_take().calls, 0)
		{
			frame_io_scope("outer")
			at("/a")
			{
				frame_io_scope("inner")
				frame_io_part("p")
				at("/b")
				_ = fio_c("/c")
			}
			at("/d")
		}
		at("/outside")
		f := frame_io_take()
		testing.expect_value(t, f.depth, 0)
		testing.expect_value(t, f.calls, 4)
		testing.expect_value(t, f.n, 3) // at's site outside the part, at's in it, fio_c's
		testing.expect(t, f.sites[0].loc.procedure == "at" && f.sites[0].part == "" && f.sites[0].calls == 2)
		testing.expect(t, f.sites[1].loc.procedure == "at" && f.sites[1].part == "p" && f.sites[1].calls == 1)
		testing.expect(t, f.sites[2].loc.procedure == "frame_io_counts_and_stalls" && f.sites[2].part == "p")

		dir := tk_dir(t, "frame-io")
		wait :: 100 * time.Millisecond
		frame_io_stall_set(dir, wait)
		start := time.tick_now()
		at(fmt.tprintf("%s/below", dir))
		at(dir)
		testing.expect(t, time.tick_since(start) >= 2 * wait, "each call on the prefix waits")
		at(fmt.tprintf("%sx", dir)) // a sibling with the same leading bytes
		at("/elsewhere")
		testing.expect_value(t, frame_io_stall_release(), 2)
		at(dir)
		testing.expect_value(t, frame_io_stall_hits(), 2) // released: no wait

		frame_io_stall_set(dir, time.Minute)
		releaser := thread.create_and_start(proc() {
			// only once the call waits: a release before it would end nothing
			for start := time.tick_now(); frame_io_stall_hits() == 0 && time.tick_since(start) < 30 * time.Second; do time.sleep(time.Millisecond)
			frame_io_stall_release()
		})
		defer thread.destroy(releaser)
		start = time.tick_now()
		at(dir)
		thread.join(releaser)
		testing.expect(t, time.tick_since(start) < 30 * time.Second, "a release ends a wait")
		testing.expect_value(t, frame_io_stall_release(), 1) // the one that waited, since the set
	}

	// The baseline (#635): a switch to another project reads it on the window's frame, so a slow
	// folder holds the frame for every read. Today that is true; the control plane's background
	// indexes make the frame not wait, and the check then refuses any read here (frame_io.odin).
	// FRAME_IO_REPORT=1 prints what the frame read for a switch, Atlas and the Tools page.
	@(test)
	frame_io_baseline_project_switch :: proc(t: ^testing.T) {
		context.allocator = tk_detached(t)
		ui_window_view_free()
		discovery_reset()
		defer {
			ui_window_view_free()
			discovery_reset()
		}
		home := tk_dir(t, "frame-io-switch")
		tk_env(t, "HOME", home)
		tk_env(t, "DECKHAND_DATA_DIR", fmt.tprintf("%s/data", home))
		tk_env(t, "PATH", "/usr/bin:/bin")
		for name, id in ([]string{"a", "b"}) {
			dir := fmt.aprintf("%s/projects/%s", home, name)
			for file in ([]string{"AGENTS.md", ".github/copilot-instructions.md", ".github/instructions/x.instructions.md", ".claude/skills/s/SKILL.md", ".claude/agents/r.md"}) {
				testing.expect(t, tk_write(fmt.tprintf("%s/%s", dir, file), "---\nname: s\ndescription: d\n---\nbody\n"))
			}
			append(&state.projects, Project{id = u64(id + 1), group = .Projects, cwd = dir, label = strings.clone(name)})
		}
		report := os.get_env("FRAME_IO_REPORT", context.temp_allocator) != ""
		show :: proc(what: string, f: Frame_Io) {
			f := f
			fmt.eprintfln("frame_io %s: %d calls at %d sites", what, f.calls, f.n)
			for x in f.sites[:f.n] do fmt.eprintfln("  %4d  %-14s %s (%s:%d)", x.calls, x.part, x.loc.procedure, x.loc.file_path[strings.last_index_byte(x.loc.file_path, '/') + 1:], x.loc.line)
		}

		state.selected_project = 1
		ui_window_view()
		f := frame_io_take()
		testing.expect(t, f.calls > 0, "today the frame reads the stores")
		// counted on the window's own path too, not only in the gather's scope (ui_supervisor_cp)
		window_side := 0
		for x in f.sites[:f.n] do if x.part == "worktrees, changes" do window_side += x.calls
		testing.expect(t, window_side > 0, "the window's frame has a scope of its own")
		if report do show("first view (project a)", f)

		wait :: 10 * time.Millisecond
		frame_io_stall_set(state.projects[1].cwd, wait)
		state.selected_project = 2
		start := time.tick_now()
		ui_window_view()
		took := time.tick_since(start)
		hits := frame_io_stall_release()
		f = frame_io_take()
		testing.expectf(t, hits > 0 && took >= time.Duration(hits) * wait, "today the frame waits for the stalled project: %d waits, %v", hits, took)
		testing.expect(t, f.calls > 0)
		if report {
			show("switch to project b", f)
			fmt.eprintfln("frame_io switch to a stalled project b: %v for %d waits of %v", took, hits, wait)
		}

		state.selected_project = 0
		ui_window_view()
		f = frame_io_take()
		if report do show("switch to Atlas (no project)", f)
		ui_control_plane_bump(UI_CP_ATLAS_PARTS)
		ui_window_view()
		f = frame_io_take()
		if report do show("Atlas's lists moved", f)
		state.layout.left_tab = .Tools
		state.selected_project = 1
		ui_window_view()
		f = frame_io_take()
		if report do show("Tools open (project a)", f)
		ui_window_view()
		f = frame_io_take()
		if report do show("again, nothing moved", f)
		// nothing moved (no poke, no file snapshot here): the parts as they were (the files root is
		// still resolved on every view); there is no timer
		for x in f.sites[:f.n] do testing.expectf(t, x.part == "worktrees, changes", "%s read again", x.loc.procedure)
	}
}
