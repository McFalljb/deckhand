package core

// fsnap.odin: the control plane's file snapshot (#635). The contracts, from
// docs/plans/state-model.md:
// - after passes, the instructions a supervisor gather builds from the snapshot are the ones it
//   builds from the disk (a reference twin), whatever the fixture holds;
// - a switch reads no file in the instructions part, even with every project path slow;
// - a miss makes the gather incomplete and keeps the last result; the next pass fills it;
// - a command's write pokes the thread, and the next gather shows it;
// - the snapshot never holds a credential's bytes; no cache keeps a miss; the gather never writes.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:log"
import "core:mem/virtual"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import jg "../jsonguard"

// odin check compiles this file too (build.sh's targets): its helpers are ODIN_TEST only
when ODIN_TEST {
	@(private = "file")
	SECRET :: "fsnap-secret-token-0123456789"

	@(private = "file")
	Fsnap_Fix :: struct {
		using ir: IR_Env,
		proj_b:   string,
		home_dir: string,
		pi_auth:  string,
	}

	// Two projects, a home with every harness's global instruction file, the shared instructions,
	// symlinks, a missing file and a pi credential hard-linked into a project's .github. The file
	// snapshot on (the thread starts with the first gather); all of it undone when t ends.
	@(private = "file")
	fsnap_fix :: proc(t: ^testing.T, tag: string) -> (f: Fsnap_Fix) {
		f.ir = ir_env_begin(t, tag)
		f.proj_b = fmt.tprintf("%s/proj-b", f.root)
		f.home_dir = fmt.tprintf("%s/home", f.root)
		append(&state.projects, Project{id = 43, name = "b", cwd = f.proj_b})
		pi := fmt.tprintf("%s/.pi/agent", f.home_dir)
		tk_env(t, "HOME", f.home_dir)
		tk_env(t, "PI_CODING_AGENT_DIR", pi)
		tk_env(t, "CLAUDE_CONFIG_DIR", fmt.tprintf("%s/.claude", f.home_dir))
		tk_env(t, "CODEX_HOME", fmt.tprintf("%s/.codex", f.home_dir))
		tk_env(t, "COPILOT_HOME", fmt.tprintf("%s/.copilot", f.home_dir))
		w08_reset(f.data_root)
		catalog_skill_source, catalog_native_sources = false, false
		customization_home_override = f.home_dir
		fsnap_on = true
		ui_cp_free()
		discovery_reset()
		testing.cleanup(t, proc(_: rawptr) {
			ui_cp_free()
			discovery_reset()
			fsnap_reset()
			fsnap_on = false
			customization_home_override = ""
			catalog_skill_source, catalog_native_sources = true, true
			w08_reset()
		}, nil)

		write :: proc(t: ^testing.T, path, text: string) {testing.expect(t, tk_write(path, text), path)}
		link :: proc(t: ^testing.T, target, path: string) {
			testing.expect(t, posix.symlink(strings.clone_to_cstring(target, context.temp_allocator), strings.clone_to_cstring(path, context.temp_allocator)) == .OK, path)
		}
		f.pi_auth = fmt.tprintf("%s/auth.json", pi)
		write(t, f.pi_auth, fmt.tprintf(`{"token":"%s"}`, SECRET))
		write(t, fmt.tprintf("%s/AGENTS.md", pi), "# pi global\n")
		write(t, fmt.tprintf("%s/.claude/CLAUDE.md", f.home_dir), "# claude global\n")
		write(t, fmt.tprintf("%s/.codex/AGENTS.md", f.home_dir), "# codex global\n")
		write(t, fmt.tprintf("%s/.copilot/copilot-instructions.md", f.home_dir), "# copilot global\n")
		write(t, fmt.tprintf("%s/.gemini/GEMINI.md", f.home_dir), "# gemini global\n")
		idir := fmt.tprintf("%s/instructions", f.notes)
		write(t, fmt.tprintf("%s/AGENTS.md", idir), "- shared rule\n")
		write(t, fmt.tprintf("%s/CLAUDE.md", idir), "- claude addition\n")
		write(t, fmt.tprintf("%s/overrides.json", idir), `{"codex":"replace"}`)
		// project a: its own files, a symlinked CLAUDE.md (refused by the O_NOFOLLOW read), Copilot's
		// files with a symlink among them, and the credential under a name Copilot would read
		write(t, fmt.tprintf("%s/AGENTS.md", f.proj_dir), "# project a\n")
		link(t, fmt.tprintf("%s/AGENTS.md", f.proj_dir), fmt.tprintf("%s/CLAUDE.md", f.proj_dir))
		gh := fmt.tprintf("%s/.github", f.proj_dir)
		write(t, fmt.tprintf("%s/copilot-instructions.md", gh), "# copilot a\n")
		write(t, fmt.tprintf("%s/instructions/style.instructions.md", gh), "# style a\n")
		write(t, fmt.tprintf("%s/instructions/deep/more.instructions.md", gh), "# more a\n")
		link(t, fmt.tprintf("%s/instructions/style.instructions.md", gh), fmt.tprintf("%s/instructions/alias.instructions.md", gh))
		testing.expect(t, posix.link(strings.clone_to_cstring(f.pi_auth, context.temp_allocator), fmt.ctprintf("%s/instructions/leak.instructions.md", gh)) == .OK, "a hard link")
		// project b: AGENTS.md only (no CLAUDE.md, no .github)
		write(t, fmt.tprintf("%s/AGENTS.md", f.proj_b), "# project b\n")
		return
	}

	// What the instructions part put in cp, as JSON (the plans, their layers and evidence, the modes).
	@(private = "file")
	fsnap_instructions :: proc(cp: ^Ui_Control_Plane) -> string {
		Part :: struct {
			present:     [2]bool,
			shared_path: string,
			plans:       []Ui_Cp_Plan,
			unsupported: []string,
			modes:       [dynamic]string,
		}
		p := Part{cp.project_files_present, cp.shared_path, cp.plans, cp.unsupported, make([dynamic]string, context.temp_allocator)}
		for h in cp.harnesses do append(&p.modes, h.instruction_mode)
		out, err := json.marshal(p, {}, context.temp_allocator)
		assert(err == nil)
		return string(out)
	}

	// The instructions the gather builds from the disk now (no snapshot), for focus.
	@(private = "file")
	fsnap_disk_twin :: proc(focus: u64) -> string {
		fsnap_on = false
		defer fsnap_on = true
		state.selected_project = focus
		cp := ui_control_plane_gather(atlas = false, settings = false)
		return fsnap_instructions(&cp)
	}

	// Every part the supervisor gathered, as JSON (what differs by design left out: its generation,
	// the window-only fields).
	@(private = "file")
	fsnap_cp_json :: proc(cp: Ui_Control_Plane) -> string {
		cp := cp
		cp.tools_generation, cp.worktrees, cp.changes, cp.changes_view, cp.jobs = 0, nil, nil, nil, nil
		if !ui_cp_wants_settings() do ui_cp_apply_settings(&cp, {}) // the last view's, kept while none shows them
		return fmt.tprintf("%v", cp)
	}

	// The same parts from the disk (no snapshot), with the view as state has it now.
	@(private = "file")
	fsnap_disk_cp :: proc() -> string {
		fsnap_on = false
		defer fsnap_on = true
		project, _ := ui_control_plane_focus(&state)
		cp := ui_control_plane_gather(atlas = true, settings = false)
		cp.assignments = ui_cp_wants_assignments()
		if ui_cp_wants_settings() do ui_cp_apply_settings(&cp, ui_control_plane_gather_settings(project))
		cp.undo_change, cp.undo_area, cp.undo_project = ui_control_plane_undo.change_id, ui_control_plane_undo.area, ui_control_plane_undo.project_id
		return fsnap_cp_json(cp)
	}

	// The window's view until its gather (and any triggered discovery) completed from the snapshot (false: not within ~10 s).
	@(private = "file")
	fsnap_settle :: proc() -> bool {
		for start := time.tick_now(); time.tick_since(start) < 10 * time.Second; {
			ui_window_view()
			if !ui_cp_live.cp_waiting && !discovery_busy() && !ui_cp_snapshot_due() do return true
			for !ui_cp_snapshot_due() && (ui_cp_live.cp_waiting || discovery_busy()) && time.tick_since(start) < 10 * time.Second do time.sleep(time.Millisecond)
		}
		return false
	}

	// The views the frame test and the twin go through: a project, another, Atlas (none), and the
	// Tools page (the Settings inventory) on the first.
	@(private = "file")
	FSNAP_VIEWS :: [?]struct {
		name:  string,
		focus: u64,
		tab:   Left_Tab,
	}{{"project a", 42, .Sessions}, {"a switch to project b", 43, .Sessions}, {"Atlas (no project)", 0, .Sessions}, {"Tools open (project a)", 42, .Tools}}

	@(private = "file")
	fsnap_view :: proc(focus: u64, tab: Left_Tab) {
		state.selected_project, state.layout.left_tab = focus, tab
	}

	// A pass begun after now has been published (the poke gate; false: not within ~10 s).
	@(private = "file")
	fsnap_after_now :: proc() -> bool {
		fsnap_poke()
		for start := time.tick_now(); !fsnap_ready(); {
			if time.tick_since(start) > 10 * time.Second do return false
			time.sleep(time.Millisecond)
		}
		return true
	}

	@(private = "file")
	fsnap_layer_digest :: proc(cp: ^Ui_Control_Plane, harness: string, kind: Instruction_Layer_Kind) -> (digest: string, found: bool) {
		for p in cp.plans do if p.plan.harness == harness do for l in p.plan.layers do if l.kind == kind do return strings.clone(l.digest, context.temp_allocator), true
		return "", false
	}

	// The reference twin: from the snapshot, the instructions part builds what it builds from the
	// disk, for each focus (a project, another, none), and the misses on the way left no trace.
	@(test)
	fsnap_gather_twin :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-twin")
		// the fixture's home, then the accounts' own paths (claude_accounts, pi_agent_dir,
		// copilot_home: the fake HOME's, through the environment)
		for home in ([]string{f.home_dir, ""}) {
			customization_home_override = home
			claude_marks_forget()
			ui_control_plane_bump(UI_CP_STORES_PARTS) // what the gather reads moved
			for v in FSNAP_VIEWS {
				fsnap_view(v.focus, v.tab)
				testing.expectf(t, fsnap_settle(), "%s (home %q): the gather completes", v.name, home) // first: every cache cold
				got := fsnap_cp_json(ui_cp_live.cp)
				want := fsnap_disk_cp()
				testing.expectf(t, got == want, "%s (home %q): from the snapshot\n%s\nfrom the disk\n%s", v.name, home, got, want)
				testing.expect_value(t, fsnap_check(), "")
			}
		}
		customization_home_override = f.home_dir
		discovery_run_sync_for_test(f.proj_dir)
		c := fsnap_counts()
		testing.expect(t, c.incomplete > 0 && c.misses > 0, "sometimes: a gather missed and was dropped")
		testing.expect(t, c.reads > 0 && c.lists > 0, "sometimes: the thread read and listed")
		// the fixture is what the twin covers: a project's natives (after discovery), a symlink refused, the credential
		disk := fsnap_disk_twin(42)
		for want in ([]string{"style.instructions.md", "more.instructions.md", f.proj_dir}) do testing.expectf(t, strings.contains(disk, want), "the fixture reaches %s", want)
		testing.expect(t, !strings.contains(disk, "leak.instructions.md"), "the credential is refused on the disk too")
	}

	// The frame reads no file for a switch, Atlas or the Tools page, with every path of the fixture
	// slow: the snapshot answers all of it (a file call there fails the test: frame_io.odin). The
	// baseline (no snapshot) is frame_io_baseline_project_switch's; FRAME_IO_REPORT=1 prints both.
	// This is also the fallback: a window whose core does not send its control plane (an older core,
	// no FEATURE_CONTROL_PLANE) gathers its own in its frame, still from its snapshot.
	@(test)
	fsnap_frame_reads_no_disk :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-frame")
		report := os.get_env("FRAME_IO_REPORT", context.temp_allocator) != ""
		show :: proc(what: string, f: Frame_Io) {
			f := f
			fmt.eprintfln("frame_io %s: %d calls at %d sites", what, f.calls, f.n)
			for x in f.sites[:f.n] do fmt.eprintfln("  %4d  %-18s %s (%s:%d)", x.calls, x.part, x.loc.procedure, x.loc.file_path[strings.last_index_byte(x.loc.file_path, '/') + 1:], x.loc.line)
		}
		want: [len(FSNAP_VIEWS)]string
		for v in FSNAP_VIEWS {
			fsnap_view(v.focus, v.tab)
			testing.expectf(t, fsnap_settle(), "%s: settles", v.name) // first: every cache cold (+ discovery on Tools)
		}
		for v, i in FSNAP_VIEWS {
			fsnap_view(v.focus, v.tab)
			testing.expectf(t, fsnap_settle(), "%s: warm settles", v.name)
			want[i] = fsnap_disk_cp()
		}
		fsnap_view(42, .Sessions)
		testing.expect(t, fsnap_settle())
		frame_io_take()
		frame_io_stall_set(f.root, 10 * time.Millisecond) // every project, the notes, the data and the home
		views := FSNAP_VIEWS
		for v, i in views[1:] {
			fsnap_view(v.focus, v.tab)
			gathers := ui_cp_live.gathers
			ui_window_view()
			a := frame_io_take()
			testing.expectf(t, !replica_cp_fed && ui_cp_live.gathers > gathers, "%s: the frame gathered (no core's control plane)", v.name)
			testing.expectf(t, a.calls == 0, "%s: %d file calls", v.name, a.calls)
			testing.expectf(t, !ui_cp_live.cp_waiting, "%s: whole from the snapshot", v.name)
			testing.expectf(t, fsnap_cp_json(ui_cp_live.cp) == want[i + 1], "%s: what the disk holds", v.name)
			if report do show(fmt.tprintf("%s, with the snapshot", v.name), a)
		}
		frame_io_stall_release()
	}

	// A window fed by its core (FEATURE_CONTROL_PLANE): the control_plane section the core encodes,
	// decoded on the replica's own path, projects every view as the core's own gather does (a
	// reference twin: each focus, and the Tools page's assignments), and the window's frame then
	// gathers nothing and reads no file, with every path slow.
	@(test)
	fsnap_window_view_is_the_cores :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-section")
		catalog_native_sources = true // tools with assignments: the Tools page's workspace indices
		heap := runtime.heap_allocator()
		testing.cleanup(t, proc(_: rawptr) {
			replica_cp_fed = false
			wire_free(&replica_cp, type_info_of(Ui_Control_Plane), runtime.heap_allocator())
		}, nil)
		assigned := 0
		for v in FSNAP_VIEWS {
			fsnap_view(v.focus, v.tab)
			replica_cp_fed = false // the core's own gather, as a browser's views have it
			testing.expectf(t, fsnap_settle(), "%s: the core's gather completes", v.name)
			core_view := ui_window_view()
			want: [len(UI_VIEW_SELECTORS)]string
			for sel, i in UI_VIEW_SELECTORS do want[i], _ = ui_view_json(&state, sel, {}, &core_view)
			section, _ := jg.parse_string(ui_cp_section(), .JSON, true, context.temp_allocator)
			wire_read_budget(ui_cp_section(), READ_BUDGET_MAX) // replica_apply's, for its message
			replica_cp_take(section, heap) // the window reads it (state_read.odin)
			testing.expectf(t, replica_cp_fed, "%s: the window takes the core's section", v.name)
			ui_cp_free() // the core's own gone (one process here): the window must show the section's
			frame_io_take()
			frame_io_stall_set(f.root, 10 * time.Millisecond)
			ui_control_plane_input_moved() // what a gathering frame would read again
			gathers := ui_cp_live.gathers
			got := ui_window_view()
			testing.expectf(t, ui_cp_live.gathers == gathers, "%s: the window's frame gathers nothing", v.name)
			testing.expectf(t, frame_io_take().calls == 0, "%s: the window's frame reads no file", v.name)
			frame_io_stall_release()
			for &x in got.tools do assigned += len(x.projects)
			for sel, i in UI_VIEW_SELECTORS {
				text, _ := ui_view_json(&state, sel, {}, &got)
				testing.expectf(t, text == want[i], "%s, %s: the core's\n%s\nthe window's\n%s", v.name, sel, want[i], text)
			}
		}
		testing.expect(t, assigned > 0, "sometimes: a tool's workspace assignments went over the wire")
	}

	// A miss is never "absent": a gather that asks for a file the snapshot does not hold yet is
	// dropped (the last result stays), and the next pass brings the file.
	@(test)
	fsnap_miss_then_next_pass :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-miss")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		last := ui_cp_live.cp.atlas.memory.capacities.user_used
		missed := fsnap_counts().incomplete
		fresh := fmt.tprintf("%s/USER.md", memory_store_dir())
		FRESH_BODY :: "- fsnap miss test\n"
		testing.expect(t, tk_write(fresh, FRESH_BODY))
		testing.expect(t, fsnap_next_pass(), "a pass begun after the write sees the file appear")
		ui_window_view() // no timer: the snapshot moved
		testing.expect(t, ui_cp_live.cp_waiting, "the new file is a miss: the gather is dropped")
		testing.expect_value(t, ui_cp_live.cp.atlas.memory.capacities.user_used, last)
		testing.expect(t, fsnap_settle())
		testing.expect(t, fsnap_counts().incomplete > missed, "sometimes: the incomplete path ran")
		testing.expect_value(t, ui_cp_live.cp.atlas.memory.capacities.user_used, len(FRESH_BODY))
		testing.expect(t, fsnap_cp_json(ui_cp_live.cp) == fsnap_disk_cp())
	}

	// A switch to a project never seen: each gather reveals the next layer of its files
	// (.github, instructions, their folders, the files), each miss wakes the thread at once, so it
	// completes in a few passes the misses woke, not FSNAP_EVERY's timer. Meanwhile it shows nothing of
	// the last project, and the frame reads no file with every path slow.
	@(test)
	fsnap_switch_to_unseen_project :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-unseen")
		c := fmt.tprintf("%s/proj-c", f.root)
		append(&state.projects, Project{id = 44, name = "c", cwd = c})
		for p in ([]string{"AGENTS.md", ".github/copilot-instructions.md", ".github/instructions/top.instructions.md", ".github/instructions/x/y/deep.instructions.md"}) {
			testing.expect(t, tk_write(fmt.tprintf("%s/%s", c, p), "# c\n"))
		}
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		a := fmt.tprintf("%s/", f.proj_dir)
		testing.expect(t, strings.contains(fsnap_instructions(&ui_cp_live.cp), a), "project a's files show")
		before := fsnap_counts()
		frame_io_take()
		frame_io_stall_set(c, time.Millisecond) // every path of c (the thread's passes too)
		state.selected_project = 44
		start := time.tick_now()
		gathers := 0
		for time.tick_since(start) < 10 * time.Second {
			ui_window_view()
			gathers += 1
			testing.expect(t, !strings.contains(fsnap_instructions(&ui_cp_live.cp), a), "never project a's files under c")
			if !ui_cp_live.cp_waiting do break
			for !ui_cp_snapshot_due() && time.tick_since(start) < 10 * time.Second do time.sleep(time.Millisecond)
		}
		frame_io_stall_release()
		testing.expect_value(t, frame_io_take().calls, 0)
		testing.expect(t, !ui_cp_live.cp_waiting, "the switch completes")
		testing.expect(t, fsnap_instructions(&ui_cp_live.cp) == fsnap_disk_twin(44), "with what the disk holds")
		after := fsnap_counts()
		n := after.passes - before.passes
		testing.expectf(t, gathers > 1 && n <= 12, "a few passes: %d (%d gathers)", n, gathers)
		// back to back: each miss woke the thread; at most one pass was FSNAP_EVERY's (no clock bound)
		testing.expectf(t, after.timed - before.timed <= 1, "woken, not timed: %d of %d passes timed", after.timed - before.timed, n)
	}

	// While the gather waits for the snapshot (the thread held), the views are not due on every
	// tick and frame; once the snapshot is ready, they are.
	@(test)
	fsnap_waiting_is_not_due :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-due")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		frame_io_stall_set(f.root, 200 * time.Millisecond) // the thread's next pass is held
		ui_control_plane_bump(UI_CP_STORES_PARTS) // a command: the gather waits for the pass after it
		ui_window_view() // the stores wait for the pass that answers the poke
		due := 0
		for _ in 0 ..< 5 do if ui_cp_snapshot_due() do due += 1
		testing.expect_value(t, due, 0)
		frame_io_stall_release()
		for start := time.tick_now(); !fsnap_ready(); {
			if time.tick_since(start) > 10 * time.Second do break
			time.sleep(time.Millisecond)
		}
		testing.expect(t, ui_cp_snapshot_due(), "the snapshot is ready: due")
	}

	// A file rewritten in place with its size and mtime kept (cp -p, touch -r): its ctime moves,
	// so the snapshot reads it again.
	@(test)
	fsnap_rewrite_in_place :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-ctime")
		agents := fmt.tprintf("%s/AGENTS.md", f.proj_dir)
		mtime := time.Time{_nsec = 1_700_000_000 * 1e9} // whole seconds: what utimes(2) can put back
		testing.expect(t, os.change_times(agents, mtime, mtime) == nil)
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		k, before := path_stat(agents)
		testing.expect(t, k == .File)
		testing.expect(t, os.write_entire_file(agents, transmute([]u8)string("# PROJECT A\n")) == nil) // the same size, in place
		testing.expect(t, os.change_times(agents, mtime, mtime) == nil)
		_, after := path_stat(agents)
		testing.expect(t, after.inode == before.inode && after.size == before.size && after.mtime == before.mtime, "the stamp is as it was")
		testing.expect(t, fsnap_after_now())
		testing.expect(t, fsnap_settle())
		testing.expect(t, fsnap_instructions(&ui_cp_live.cp) == fsnap_disk_twin(42), "the new bytes")
	}

	// A command's write pokes the thread: while the pass after the poke is held the last result stays,
	// and the gather after it shows the write.
	@(test)
	fsnap_poke_gates_the_next_gather :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-poke")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		shared_before, _ := fsnap_layer_digest(&ui_cp_live.cp, "pi", .Shared)
		state.selected_project = 43
		testing.expect(t, fsnap_settle())
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		frame_io_stall_set(f.proj_b, time.Minute) // a pass holds on project b's files (the switch asked for them)
		text := "- a new shared rule\n"
		r := run_command(Instructions_Set{target = "global", text = text}, {kind = .UI})
		testing.expect(t, r.ok, r.error)
		for start := time.tick_now(); frame_io_stall_hits() == 0 && time.tick_since(start) < 10 * time.Second; do time.sleep(time.Millisecond)
		testing.expect(t, frame_io_stall_hits() > 0, "the pass after the poke is held")
		gated := !fsnap_ready()
		testing.expect(t, gated, "no snapshot answers the poke yet")
		if !gated {
			frame_io_stall_release() // the gather would wait on project b's files
			return
		}
		ui_window_view()
		testing.expect(t, ui_cp_live.cp_waiting, "the gate holds the gather")
		held, _ := fsnap_layer_digest(&ui_cp_live.cp, "pi", .Shared)
		testing.expect_value(t, held, shared_before)
		frame_io_stall_release()
		testing.expect(t, fsnap_settle())
		after, _ := fsnap_layer_digest(&ui_cp_live.cp, "pi", .Shared)
		testing.expect_value(t, after, customization_sha256_hex(text))
	}

	// The snapshot never holds a credential's bytes, here a project's AGENTS.md hard-linked to pi's
	// sign-in (read with no credential check of its own): the thread refuses it before reading.
	@(test)
	fsnap_no_credential_bytes :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-creds")
		agents := fmt.tprintf("%s/AGENTS.md", f.proj_b)
		os.remove(agents)
		testing.expect(t, posix.link(strings.clone_to_cstring(f.pi_auth, context.temp_allocator), strings.clone_to_cstring(agents, context.temp_allocator)) == .OK)
		state.selected_project = 43
		testing.expect(t, fsnap_settle())
		refused := false
		for e in fsnap_entries() {
			testing.expectf(t, !strings.contains(e.text, SECRET), "%v %s holds the secret", e.op, e.path)
			if e.path == agents && e.op == .Read_Nofollow do refused = e.filled && e.refused != ""
		}
		testing.expect(t, refused, "the hard link was asked for and refused")
		testing.expect(t, fsnap_counts().refused > 0, "sometimes: a refusal")
		testing.expect_value(t, fsnap_check(), "")
	}

	// No cache keeps a miss: claude_marked answers a snapshot read without remembering it, so a check
	// right after sees the folder's credentials. The gather never writes: grants are not migrated by
	// it, and are by the next command's load.
	@(test)
	fsnap_no_latching :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-latch")
		profile := fmt.tprintf("%s/other-profile", f.root)
		testing.expect(t, tk_write(fmt.tprintf("%s/.credentials.json", profile), "{}"))
		secret := fmt.tprintf("%s/notes.txt", profile)
		testing.expect(t, tk_write(secret, "x"))
		claude_marks_forget()
		delegation_reset(f.data_root)
		defer delegation_reset()
		grants := fmt.tprintf("%s/%s", f.data_root, GRANTS_FILE)
		testing.expect(t, !os.exists(grants))

		{
			fsnap_scope()
			testing.expect(t, fsnap_reading, "a snapshot read")
			testing.expect(t, !claude_credential(secret), "a miss: not known to be a credential (and the gather is dropped)")
			_, _, _, _ = delegation_view_snapshot()
			testing.expect(t, fsnap_misses() > 0, "the gather missed")
		}
		testing.expect(t, claude_credential(secret), "the miss was not remembered")
		testing.expect(t, !os.exists(grants), "the gather wrote nothing")
		_, _, _, err := delegation_view_snapshot()
		testing.expect_value(t, err, "") // the miss was not kept as "unreadable"
		testing.expect(t, os.exists(grants), "the next load migrates and saves")
	}

	// A pass (begun after now) has been published: what a gather missed is in the snapshot. The
	// thread woken for each (one under way may have begun before now), not FSNAP_EVERY's timer.
	@(private = "file")
	fsnap_next_pass :: proc() -> bool {
		_ = fsnap_ready() // (starts the thread)
		g := fsnap_gen()
		fsnap_wake()
		if !fsnap_wait(g) do return false
		fsnap_wake()
		return fsnap_wait(g + 1)
	}

	// Each reader's own cap, whatever the others ask (a reference twin: the disk's read under the
	// same cap): a file over FSNAP_READ_MAX reads whole under a larger cap, its head under a
	// smaller one. Asked first under a small cap, a larger one is a miss until a pass reads more.
	@(test)
	fsnap_read_caps :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-caps")
		big := fmt.tprintf("%s/big.json", f.proj_b)
		data := make([]u8, FSNAP_READ_MAX + 4096, context.temp_allocator)
		for &b, i in data do b = u8('a' + i % 26)
		testing.expect(t, tk_write(big, string(data)))
		CAPS :: [?]int{10, FSNAP_READ_MAX, 64 << 20} // (64 MiB: claude_lists' ACCOUNT_FILE_MAX)
		caps := CAPS
		// in a gather until whole (n: the gathers that missed)
		reads :: proc(path: string, caps: []int) -> (rs: [len(CAPS)]Fsnap_Read, n: int) {
			for _ in 0 ..< 50 {
				missed := 0
				{
					fsnap_scope()
					m := fsnap_misses()
					for c, i in caps do rs[i] = path_read(path, false, c)
					missed = fsnap_misses() - m
				}
				if missed == 0 do return
				n += 1
				if !fsnap_next_pass() do return
			}
			return
		}
		_, n := reads(big, caps[:1])
		testing.expect(t, n > 0, "the first ask: a miss")
		rs: [len(CAPS)]Fsnap_Read
		rs, n = reads(big, caps[:])
		testing.expect(t, n > 0, "held under 10 bytes: a larger cap is a miss, never the head as the whole")
		for c, i in caps {
			disk := path_read(big, false, c) // (no snapshot outside a gather)
			r := rs[i]
			testing.expectf(t, r.read_ok == disk.read_ok && r.cut == disk.cut && r.text == disk.text && r.stamp == disk.stamp, "cap %d: from the snapshot %v %v %d, from the disk %v %v %d", c, r.read_ok, r.cut, len(r.text), disk.read_ok, disk.cut, len(disk.text))
		}
		testing.expect(t, rs[2].read_ok && len(rs[2].text) == len(data), "over 8 MiB under a 64 MiB cap: whole")
		testing.expect(t, rs[0].cut && len(rs[0].text) == 10, "under 10 bytes: its head, cut")
		testing.expect_value(t, fsnap_check(), "")
	}

	// Settings reopened shows what changed while it was closed (an agent's Skill_Write): its own
	// inputs, never the stores' read meanwhile.
	@(test)
	fsnap_settings_reopened_shows_a_write :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		_ = fsnap_fix(t, "fsnap-reopen")
		fsnap_view(42, .Tools)
		testing.expect(t, fsnap_settle(), "Tools open")
		fsnap_view(42, .Sessions)
		testing.expect(t, fsnap_settle(), "closed")
		r := run_command(Skill_Write{op = "add", name = "fsnap-new-skill", description = "Written while closed", body = "1. Run `git status` in the project.\n2. Verify that it lists no changes.\n\n## Error Recovery\n\n- If `git status` fails, run `git init` first.\n"}, Caller{kind = .Script})
		testing.expect(t, r.ok, r.error)
		testing.expect(t, fsnap_settle(), "the stores read it, Settings closed")
		fsnap_view(42, .Tools)
		testing.expect(t, fsnap_settle(), "reopened")
		testing.expect(t, strings.contains(fmt.tprintf("%v", ui_cp_live.cp.skills), "fsnap-new-skill"), "reopened: the new skill shows")
	}

	// A dismissed proposal never comes back: every Atlas gather after Proposal_Dismiss (its .Atlas
	// bump pokes the snapshot) reads the file as written, so the list and its count (the badge)
	// never show it again.
	@(test)
	fsnap_dismissed_proposal_stays_gone :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		_ = fsnap_fix(t, "fsnap-dismiss")
		pending_proposals_reset_cache_for_test()
		defer pending_proposals_reset_cache_for_test()
		ids: [2]string
		for &id, i in ids {
			err: string
			id, _, err = pending_proposals_stage({kind = "customization", signature = fmt.tprintf("fsnap_%d", i), summary = "a card"})
			testing.expect(t, err == "", err)
		}
		ui_control_plane_bump({.Atlas_Proposals}) // a new proposal (atlas_live_state_sync)
		fsnap_view(0, .Sessions)
		testing.expect(t, fsnap_settle())
		listed :: proc(id: string) -> bool {
			for p in ui_cp_live.cp.atlas.proposals.proposals do if p.id == id do return true
			return false
		}
		testing.expect(t, ui_cp_live.cp.atlas.proposals.count == 2 && listed(ids[0]), "both listed")
		before := ui_cp_live.cp_cache.atlas_proposals.gen
		testing.expect(t, run_command(Proposal_Dismiss{id = ids[0]}, Caller{kind = .UI}).ok)
		gathers := 0
		for start := time.tick_now(); time.tick_since(start) < 10 * time.Second; {
			ui_window_view()
			if ui_cp_live.cp_cache.atlas_proposals.gen != before {
				before = ui_cp_live.cp_cache.atlas_proposals.gen
				gathers += 1
				testing.expectf(t, !listed(ids[0]) && ui_cp_live.cp.atlas.proposals.count == 1, "always: Atlas gather %d after the dismiss shows it gone (count %d)", gathers, ui_cp_live.cp.atlas.proposals.count)
				if gathers == 1 do testing.expect(t, fsnap_after_now(), "and another pass after it") // bytes from before never come back
				else if gathers >= 2 do break
				ui_control_plane_bump({.Atlas_Proposals})
			}
			time.sleep(time.Millisecond)
		}
		testing.expect(t, gathers >= 2, "sometimes: Atlas was gathered again after the dismiss")
	}

	// What the gather reads in memory moves the view with no timer: a project added (by anyone), the
	// coding agents checklist refreshed, Claude Code's lists read by their worker.
	@(test)
	fsnap_inputs_move_the_view :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-inputs")
		shows :: proc(what: string) -> bool {return strings.contains(fmt.tprintf("%v", ui_cp_live.cp), what)}
		fsnap_view(42, .Tools)
		testing.expect(t, fsnap_settle())

		added := fmt.tprintf("%s/proj-added", f.root)
		testing.expect(t, os.make_directory_all(added) == nil)
		testing.expect(t, !shows("proj-added"))
		r := run_command(Add_Project{cwd = added}, Caller{kind = .UI})
		testing.expect(t, r.ok, r.error)
		fsnap_view(42, .Tools) // the same focus: the list alone moved
		testing.expect(t, fsnap_settle())
		testing.expect(t, shows("proj-added"), "a project added shows")

		harness_facts_probe = proc() -> Harness_Facts {
			f: Harness_Facts
			f.installed[.Codex], f.bin[.Codex], f.version[.Codex] = true, "/fake/codex", "9.8.7"
			return f
		}
		defer {
			harness_facts_probe = nil
			clear(&harness_items)
		}
		testing.expect(t, !shows("9.8.7"))
		harness_checklist_refresh(bump = false)
		testing.expect(t, fsnap_settle())
		testing.expect(t, shows("9.8.7"), "the checklist's refresh shows")

		claude_lists_reset()
		defer claude_lists_reset()
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/settings.json", f.home_dir), `{"enabledPlugins":{"fsnap-plugin@market":true}}`))
		testing.expect(t, !shows("fsnap-plugin"))
		claude_lists_refresh_now() // the worker's work, here
		testing.expect(t, fsnap_settle())
		testing.expect(t, shows("fsnap-plugin"), "Claude Code's lists show")
	}

	// A gather's miss never caches a harness as missing: with nvm's default alias layered
	// (default -> lts/* -> lts/iron -> a version), each layer is a miss first, and the harness is
	// found once the snapshot holds them all.
	@(test)
	fsnap_harness_miss_never_latches :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-harness")
		tk_env(t, "DECKHAND_CLAUDE_BIN", "")
		tk_env(t, "PATH", "/usr/bin:/bin") // never the developer's own claude
		// ~/.nvm a link (as fnm's per-shell folder): the cached folder is the one it points to, which
		// harness_real_dir resolves (a Real pair: a miss of its own)
		nvm_real := fmt.tprintf("%s/nvm-real", f.root)
		testing.expect(t, os.make_directory_all(nvm_real) == nil)
		nvm := fmt.tprintf("%s/.nvm", f.home_dir)
		testing.expect(t, posix.symlink(strings.clone_to_cstring(nvm_real, context.temp_allocator), strings.clone_to_cstring(nvm, context.temp_allocator)) == .OK)
		for v in ([]string{"v20.1.0", "v22.3.0"}) do testing.expect(t, tk_write(fmt.tprintf("%s/versions/node/%s/bin/claude", nvm, v), "#!/bin/sh\n"))
		for v in ([]string{"v20.1.0", "v22.3.0"}) do testing.expect(t, os.chmod(fmt.tprintf("%s/versions/node/%s/bin/claude", nvm, v), {.Read_User, .Write_User, .Execute_User}) == nil)
		testing.expect(t, tk_write(fmt.tprintf("%s/alias/default", nvm), "lts/*\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/alias/lts/*", nvm), "lts/iron\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/alias/lts/iron", nvm), "v20.1.0\n"))
		want := fmt.tprintf("%s/versions/node/v20.1.0/bin", fs_real(nvm_real))
		harness_recheck(.Claude)
		defer harness_recheck(.Claude)
		missed := 0
		path: string
		found: bool
		for _ in 0 ..< 50 {
			m := 0
			{
				fsnap_scope()
				before := fsnap_misses()
				path, found = harness_installed(.Claude)
				m = fsnap_misses() - before
			}
			testing.expect(t, harness_found[.Claude] != .No, "always: a miss never caches 'not installed'")
			if m == 0 do break
			missed += 1
			testing.expect(t, found, "a miss: there, asked again")
			testing.expect(t, fsnap_next_pass())
		}
		testing.expect(t, missed >= 2, "sometimes: the layers missed one after another")
		testing.expect(t, found && harness_found[.Claude] == .Yes && strings.has_prefix(path, want), path)
	}

	// The login shell's answer moves the view with no timer: Codex, not found by stat, shows
	// installed and pending while the shell is asked ("asking: there"), then missing once it answers,
	// also when a checklist made meanwhile (Settings was open) still says unchecked.
	@(test)
	fsnap_lookup_answer_moves_the_view :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-lookup")
		go := fmt.tprintf("%s/answer-now", f.root)
		shell := fmt.tprintf("%s/fake-shell", f.root)
		testing.expect(t, tk_write(shell, fmt.tprintf("#!/bin/sh\nwhile [ ! -f '%s' ]; do sleep 0.01; done\nexit 1\n", go))) // command -v: not found
		testing.expect(t, os.chmod(shell, {.Read_User, .Write_User, .Execute_User}) == nil)
		tk_env(t, "SHELL", shell)
		harness_lookup_in_unit_tests = true
		clear(&harness_items)
		harness_recheck(.Codex)
		defer {
			harness_lookup_in_unit_tests = false
			harness_recheck(.Codex)
		}
		// its row as the settings view has it
		row :: proc() -> string {
			text, _ := ui_view_json(&state, "settings", {}, &ui_cp_live.cp)
			at := strings.index(text, `{"id":"codex","name":`)
			return at < 0 ? "" : text[at:min(len(text), at + 100)]
		}
		fsnap_view(42, .Tools)
		for checklist in ([]bool{false, true}) {
			os.remove(go)
			harness_recheck(.Codex)
			if checklist do harness_checklist_refresh(bump = false)
			else do ui_control_plane_input_moved({.Harnesses})
			testing.expect(t, fsnap_settle())
			testing.expect(t, harness_lookup_state(.Codex) == .Asking && strings.contains(row(), `"installed":true,"pending":true`), row())
			testing.expect(t, tk_write(go, "")) // the shell answers
			for start := time.tick_now(); harness_lookup_state(.Codex) == .Asking && time.tick_since(start) < 10 * time.Second; do time.sleep(time.Millisecond)
			testing.expect_value(t, harness_lookup_state(.Codex), Harness_Lookup.Missing)
			testing.expect(t, fsnap_settle())
			testing.expectf(t, strings.contains(row(), `"installed":false,"pending":false,"state":"missing"`), "the answer shows: missing (a checklist: %v): %s", checklist, row())
		}
		clear(&harness_items)
		// Refresh shell environment: every harness is looked up again, the view at once (no checklist)
		testing.expect(t, len(harness_items) == 0, "no checklist to forget")
		run_command(Refresh_Shell_Env_Done{ok = false}, Caller{kind = .Internal}) // (no new environment)
		testing.expect(t, ui_cp_snapshot_due(), "refreshed: the harness rows are read again now")
	}

	// A mod blamed after its errors shows so in Atlas with no timer (its errors are in memory).
	@(test)
	fsnap_blamed_mod_moves_the_view :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-mod")
		mod_host_reset(fmt.tprintf("%s/mods-dir", f.root), no_spawn = true)
		defer mod_host_reset(no_spawn = true)
		toml := "id = \"fsnap_mod\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\"]\n"
		r := run_command(Mod_Propose{id = "fsnap_mod", manifest_toml = toml, worker_js = "1\n"}, Caller{kind = .UI})
		testing.expect(t, r.ok, r.error)
		fsnap_view(0, .Sessions)
		testing.expect(t, fsnap_settle())
		row :: proc() -> (m: Atlas_Wire_Mod, ok: bool) {
			for x in ui_cp_live.cp.atlas.mods.mods do if x.id == "fsnap_mod" do return x, true
			return
		}
		m, ok := row()
		testing.expect(t, ok && m.hold != "blamed", "listed, not blamed")
		for _ in 0 ..< MOD_BLAME_LIMIT do _ = mod_record_error("fsnap_mod", "crash")
		testing.expect(t, fsnap_settle())
		m, ok = row()
		testing.expectf(t, ok && m.hold == "blamed" && m.errors > 0, "blamed shows: %v %d", m.hold, m.errors)
	}

	// A gather made for a change shows it however soon after the last: the memory and skills
	// snapshots' 2 s fast paths are a live command's, never a gather's (its stats are the file
	// snapshot's), and a gather never stamps them.
	@(test)
	fsnap_edit_shows_in_the_next_gather :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		_ = fsnap_fix(t, "fsnap-edit")
		r := run_command(Skill_Write{op = "add", name = "fsnap-edit-skill", description = "first words", body = "1. Run `git status` in the project.\n2. Verify that it lists no changes.\n\n## Error Recovery\n\n- If `git status` fails, run `git init` first.\n"}, Caller{kind = .Script})
		testing.expect(t, r.ok, r.error)
		mem := fmt.tprintf("%s/USER.md", memory_store_dir())
		FIRST :: "- fsnap first fact\n"
		EDITED :: "- fsnap first fact\n- fsnap edited fact\n"
		testing.expect(t, tk_write(mem, FIRST))
		fsnap_view(42, .Tools)
		testing.expect(t, fsnap_settle())
		shows :: proc(what: string) -> bool {return strings.contains(fmt.tprintf("%v", ui_cp_live.cp), what)}
		used :: proc() -> int {return ui_cp_live.cp.atlas.memory.capacities.user_used} // USER.md's size, as Atlas shows it
		testing.expect(t, used() == len(FIRST) && shows("first words"), "both read")
		// a live command's read stamps the 2 s throttles just before the edits
		lr, _ := memory_list_apply(Memory_List{limit = 10}, Caller{kind = .UI}) // (as the gather's call, live)
		testing.expect(t, lr.ok, lr.error)
		_, serr := skills_scan_all()
		testing.expect(t, serr == "", serr)
		skill := fmt.tprintf("%s/fsnap-edit-skill/SKILL.md", skills_store_dir())
		text, _ := os.read_entire_file(skill, context.temp_allocator)
		edited, _ := strings.replace_all(string(text), "first words", "second words", context.temp_allocator)
		testing.expect(t, tk_write(skill, edited))
		testing.expect(t, tk_write(mem, EDITED))
		testing.expect(t, fsnap_after_now(), "a poked pass sees the edits") // (a command's bump: within 2 s of the live read)
		testing.expect(t, fsnap_settle())
		testing.expect_value(t, used(), len(EDITED)) // USER.md's edit shows
		testing.expect(t, shows("second words"), "SKILL.md's edit shows")
	}

	// A gather's key names the snapshot it read: a pass published during the gather moves the key
	// only after it, so its change is gathered next.
	@(test)
	fsnap_key_names_the_snapshot_read :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-key")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		{
			fsnap_scope()
			read := fsnap_moved()
			testing.expect(t, tk_write(fmt.tprintf("%s/AGENTS.md", f.proj_dir), "# project a, rewritten\n"))
			testing.expect(t, fsnap_next_pass())
			testing.expect_value(t, fsnap_moved(), read) // in the scope: the snapshot it holds
			testing.expect_value(t, ui_cp_keys(0, "", false).moved, read)
		}
		testing.expect(t, ui_cp_snapshot_due(), "after it: the newer snapshot is due")
	}

	// Regression (P1): a concurrent pass that observes an external edit while a newly interested
	// part B reads the cached entry from snapshot G0 must not lose B's first invalidation when B is
	// merged into e.parts on the following pass (and steady-state merging with no edit must not
	// spuriously advance B).
	@(test)
	fsnap_concurrent_pass_does_not_lose_new_part_invalidation :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		root := fmt.tprintf("/tmp/deckhand-fsnap-race-%d", posix.getpid())
		os.remove_all(root)
		defer os.remove_all(root)
		testing.expect(t, os.make_directory_all(root) == nil)
		f_steady := fmt.tprintf("%s/steady.txt", root)
		f_race := fmt.tprintf("%s/race.txt", root)
		testing.expect(t, tk_write(f_steady, "v1"))
		testing.expect(t, tk_write(f_race, "v1"))

		old_on := fsnap_on
		fsnap_reset()
		fsnap_on = true
		defer {
			fsnap_reset()
			fsnap_on = old_on
		}

		// Run one fsnap_pass on a separate worker thread so thread-local fsnap_reading stays isolated.
		run_pass_on_worker :: proc() {
			th := thread.create_and_start(proc() {
				a: virtual.Arena
				if virtual.arena_init_growing(&a) != nil do return
				defer virtual.arena_destroy(&a)
				context.allocator = runtime.heap_allocator()
				context.temp_allocator = virtual.arena_allocator(&a)
				fsnap_pass()
			})
			thread.join(th)
			thread.destroy(th)
		}

		// 1. Seed both entries under part .Catalog only (pass G1).
		{
			fsnap_scope()
			fsnap_part_scope(.Catalog)
			_, _ = path_stat(f_steady)
			_, _ = path_stat(f_race)
		}
		run_pass_on_worker()
		testing.expect_value(t, fsnap_check(), "")

		// 2. Steady state: part .Instructions hits f_steady in G1 with no external edit.
		// Merging .Instructions into e.parts on G2 must NOT spuriously advance .Instructions.
		ins_before_steady := fsnap_part_moved(.Instructions)
		{
			fsnap_scope()
			fsnap_part_scope(.Instructions)
			_, _ = path_stat(f_steady)
			testing.expect_value(t, fsnap_misses(), 0)
		}
		run_pass_on_worker()
		testing.expect_value(t, fsnap_part_moved(.Instructions), ins_before_steady)
		testing.expect_value(t, fsnap_check(), "")

		// 3. Concurrent race on f_race:
		//    - Part .Instructions pins snapshot G2 and hits f_race (seen_gen = G2, 0 misses).
		//    - Before .Instructions's scope ends, f_race changes on disk and worker pass G3 runs:
		//      G3 advances .Catalog (changed_gen = G3) and does NOT know about .Instructions yet.
		//    - .Instructions's scope ends (merges seen_gen = G2 into fsnap.asked) and pass G4 runs:
		//      G4 sees moved == false on disk, yet seen_gen[.Instructions] (G2) < prev.changed_gen (G3),
		//      so it MUST advance fsnap_part_moved(.Instructions) to G4!
		ins_before_race := fsnap_part_moved(.Instructions)
		cat_before_race := fsnap_part_moved(.Catalog)
		{
			fsnap_scope()
			{
				fsnap_part_scope(.Instructions)
				k, st := path_stat(f_race)
				testing.expect(t, k == .File && st.size == 2, "part B observed G2's pre-edit entry")
				testing.expect_value(t, fsnap_misses(), 0)
			}
			// Concurrent external edit + pass G3 while part B's scope still holds G2.
			testing.expect(t, tk_write(f_race, "v2-external-edit"))
			run_pass_on_worker()
			// Inside the scope, fsnap_part_moved still sees pinned G2.
			testing.expect_value(t, fsnap_part_moved(.Catalog), cat_before_race)
			testing.expect_value(t, fsnap_part_moved(.Instructions), ins_before_race)
		}
		// After scope ends (before pass G4): G3 advanced .Catalog only, not .Instructions yet,
		// AND fsnap_scope_end MUST have set fsnap.woken = true because the entry changed after G2!
		testing.expect(t, fsnap_part_moved(.Catalog) > cat_before_race, "pass G3 advanced .Catalog")
		testing.expect_value(t, fsnap_part_moved(.Instructions), ins_before_race)
		testing.expect(t, fsnap_woken_for_test(), "fsnap_scope_end must wake worker on stale first-interest hit")
		// Pass G4 merges .Instructions (seen_gen=G2 < changed_gen=G3) and MUST advance .Instructions.
		run_pass_on_worker()
		ins_after_g4 := fsnap_part_moved(.Instructions)
		testing.expect(t, ins_after_g4 > ins_before_race, "pass G4 must advance newly interested part .Instructions")
		testing.expect_value(t, fsnap_check(), "")

		// 3b. Opposite wakeup ordering: a new part (.Settings_Skills) reads f_race from G4 and
		//     closes its scope DURING pass G5 (after G5 drained fsnap.asked, BEFORE G5 publishes
		//     the external edit). Pass G5's post-publish check MUST set fsnap.woken = true!
		@(static)
		race_file_for_hook: string
		race_file_for_hook = f_race
		fsnap_pass_before_publish_hook = proc() {
			fsnap_scope()
			fsnap_part_scope(.Settings_Skills)
			_, _ = path_stat(race_file_for_hook)
		}
		defer {
			fsnap_pass_before_publish_hook = nil
			race_file_for_hook = ""
		}
		sk_before := fsnap_part_moved(.Settings_Skills)
		testing.expect(t, tk_write(f_race, "v3-during-pass-edit"))
		run_pass_on_worker() // G5: hook runs before publish, so fsnap.woken starts false and G5's post-publish loop must set it true
		fsnap_pass_before_publish_hook = nil
		testing.expect(t, fsnap_woken_for_test(), "fsnap_pass post-publish check must wake worker when a scope ended during the pass")
		run_pass_on_worker() // G6 merges .Settings_Skills and advances it
		sk_after_g6 := fsnap_part_moved(.Settings_Skills)
		ins_after_g6 := fsnap_part_moved(.Instructions)
		testing.expect(t, sk_after_g6 > sk_before, "pass G6 must advance .Settings_Skills")
		testing.expect_value(t, fsnap_check(), "")

		// 4. Subsequent idle pass G7 must NOT re-advance .Instructions or .Settings_Skills.
		run_pass_on_worker()
		testing.expect_value(t, fsnap_part_moved(.Instructions), ins_after_g6)
		testing.expect_value(t, fsnap_part_moved(.Settings_Skills), sk_after_g6)
		testing.expect_value(t, fsnap_check(), "")
	}

	// Step 3.3 contract:
	// 1. None of the 5 native discovery families (native instructions, native skills, native Crew
	//    profiles, native prompts, Codex plugins/MCP) register entries in fsnap on .Sessions or .Tools.
	// 2. Warm .Sessions and .Tools gathers keep frame_io_failures == 0 both under fsnap and when
	//    ui_cp_now() runs with frame_io_strict = true and fsnap_on = false (fsnap_reading == false).
	// 3. An accidental uncached disk read inside a strict frame_io_scope with fsnap_reading == false
	//    is still caught with frame_io_failures > 0.
	@(test)
	fsnap_working_set_and_strict_frame_io :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-shrink")
		catalog_native_sources = true
		fail_before := frame_io_failures
		defer frame_io_failures = fail_before

		// Populate all 5 native discovery families so we prove they are served from discovery
		// cache and NEVER enter fsnap's working set.
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/skills/shrink-sk/SKILL.md", f.home_dir), "---\nname: shrink-sk\ndescription: Global native skill\n---\nbody\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.github/skills/proj-sk/SKILL.md", f.proj_dir), "---\nname: proj-sk\ndescription: Project native skill\n---\nbody\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/shrink-agent.md", f.home_dir), "---\nname: shrink-agent\ndescription: Global native agent\n---\nbody\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/agents/proj-agent.md", f.proj_dir), "---\nname: proj-agent\ndescription: Project native agent\n---\nbody\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.pi/agent/prompts/shrink-prompt.md", f.home_dir), "# shrink prompt\n"))
		testing.expect(t, tk_write(fmt.tprintf("%s/.claude/commands/proj-prompt.md", f.proj_dir), "# proj prompt\n"))
		testing.expect(t, os.make_directory_all(fmt.tprintf("%s/.codex/plugins/cache/market/shrink-plug/1.0.0", f.home_dir)) == nil)
		testing.expect(t, tk_write(fmt.tprintf("%s/.codex/config.toml", f.home_dir), "[mcp_servers.shrink_mcp]\ncommand = \"npx\"\n"))

		// 1. Settle .Sessions and measure warm fsnap working set.
		fsnap_view(42, .Sessions)
		testing.expect(t, fsnap_settle(), ".Sessions settles")
		frame_io_take()
		_ = ui_window_view() // steady warm pass under fsnap + strict frame_io
		testing.expect_value(t, frame_io_take().calls, 0)
		sessions_entries := fsnap_entries()
		sessions_snap_n := len(sessions_entries)
		sessions_warm_asked := fsnap_last_asked_count()
		testing.expect_value(t, frame_io_failures, fail_before)

		// 2. Settle .Tools (triggers background discovery for all 5 families) and measure warm working set.
		fsnap_view(42, .Tools)
		testing.expect(t, fsnap_settle(), ".Tools settles")
		testing.expect(t, discovery_stats().published > 0, "sometimes: background discovery published")
		frame_io_take()
		_ = ui_window_view() // steady warm pass under fsnap + strict frame_io
		testing.expect_value(t, frame_io_take().calls, 0)
		tools_entries := fsnap_entries()
		tools_snap_n := len(tools_entries)
		tools_warm_asked := fsnap_last_asked_count()
		testing.expect_value(t, frame_io_failures, fail_before)

		// Non-vacuous: confirm discovery actually projected items from the 5 families onto .Tools.
		cp_dump := fmt.tprintf("%v", ui_cp_live.cp)
		for want in ([]string{"shrink-sk", "proj-sk", "shrink-agent", "proj-agent", "shrink-prompt", "proj-prompt", "shrink-plug", "shrink_mcp", "style.instructions.md"}) {
			testing.expectf(t, strings.contains(cp_dump, want), "Tools view projects %s from discovery cache", want)
		}

		// Assert ZERO native discovery roots or leaf paths entered fsnap's working set on either tab.
		forbidden_native := []string{
			".claude/skills", ".github/skills", ".claude/agents", ".pi/agent/prompts", ".claude/commands",
			".codex/plugins/cache", ".github/instructions", ".codex/config.toml",
			"shrink-sk", "proj-sk", "shrink-agent", "proj-agent", "shrink-prompt", "proj-prompt",
			"shrink-plug", "style.instructions.md", "more.instructions.md",
		}
		for snap in ([2][]Fsnap_Entry_View{sessions_entries, tools_entries}) {
			for e in snap {
				for forbidden in forbidden_native {
					testing.expectf(t, !strings.contains(e.path, forbidden), "fsnap must not track native discovery path: %v %s", e.op, e.path)
				}
			}
		}

		// 3. With fsnap_on == false (fsnap_reading == false) and frame_io_strict == true:
		//    - Warm .Sessions and .Tools ui_cp_now() gathers make 0 disk calls & 0 failures.
		//    - An accidental uncached disk read inside a strict frame_io_scope is STILL caught
		//      with frame_io_failures > 0 even though fsnap_reading == false.
		{
			prev_fsnap, prev_strict := fsnap_on, frame_io_strict
			fsnap_on = false
			defer {
				fsnap_on, frame_io_strict = prev_fsnap, prev_strict
			}
			for tab in ([2]Left_Tab{.Sessions, .Tools}) {
				fsnap_view(42, tab)
				frame_io_strict = false
				_ = ui_cp_now() // warm cp_cache under non-fsnap keys
				frame_io_strict = true
				frame_io_take()
				_ = ui_cp_now()
				testing.expect(t, !fsnap_reading, "fsnap_reading stays false")
				testing.expect_value(t, frame_io_take().calls, 0)
				testing.expect_value(t, frame_io_failures, fail_before)
			}

			// Deliberate fault through the production supervisor gather paths with fsnap_on == false:
			// a cold ui_cp_now() / ui_window_view() read MUST be caught by their
			// strict = frame_io_strict || fsnap_on wiring (frame_io_failures > 0).
			err_logs := 0
			prev_logger := context.logger
			context.logger = log.Logger{
				procedure = proc(data: rawptr, level: log.Level, text: string, options: log.Options, location := #caller_location) {
					if level >= .Error do (cast(^int)data)^ += 1
				},
				data = &err_logs,
			}
			defer context.logger = prev_logger

			ui_cp_free()
			frame_io_take()
			_ = ui_cp_now()
			testing.expect(t, !fsnap_reading, "fsnap_reading stays false during cold strict cp gather")
			testing.expect(t, frame_io_take().calls > 0, "sometimes: cold ui_cp_now performs disk I/O")
			testing.expect(t, frame_io_failures > fail_before, "ui_cp_now strict wiring catches disk read without fsnap_reading")
			testing.expect(t, err_logs > 0, "ui_cp_now strict wiring logs error in ODIN_TEST")
			frame_io_failures = fail_before
			err_logs = 0

			// And verify ui_window_view()'s own strict scope catches disk I/O outside ui_cp_now
			// (worktrees/uv_files_root path on a warm cp_cache).
			frame_io_take()
			_ = ui_window_view()
			testing.expect(t, !fsnap_reading, "fsnap_reading stays false during ui_window_view")
			testing.expect(t, frame_io_take().calls > 0, "sometimes: ui_window_view uv_files_root performs disk I/O with fsnap off")
			testing.expect(t, frame_io_failures > fail_before, "ui_window_view strict wiring catches disk read without fsnap_reading")
			testing.expect(t, err_logs > 0, "ui_window_view strict wiring logs error in ODIN_TEST")
			frame_io_failures = fail_before
		}

		if os.get_env("FRAME_IO_REPORT", context.temp_allocator) != "" {
			fmt.eprintfln("fsnap working set: sessions_entries=%d sessions_warm_asked=%d tools_entries=%d tools_warm_asked=%d",
				sessions_snap_n, sessions_warm_asked, tools_snap_n, tools_warm_asked)
		}
		testing.expect_value(t, fsnap_check(), "")
	}
}
