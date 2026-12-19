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
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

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
		ui_window_view_free()
		testing.cleanup(t, proc(_: rawptr) {
			ui_window_view_free()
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
		if !ui_supervisor_wants_settings() do ui_cp_apply_settings(&cp, {}) // the last view's, kept while none shows them
		return fmt.tprintf("%v", cp)
	}

	// The same parts from the disk (no snapshot), with the view as state has it now.
	@(private = "file")
	fsnap_disk_cp :: proc() -> string {
		fsnap_on = false
		defer fsnap_on = true
		project, _ := ui_control_plane_focus(&state)
		cp := ui_control_plane_gather(atlas = true, settings = false)
		cp.assignments = ui_supervisor_wants_assignments()
		if ui_supervisor_wants_settings() do ui_cp_apply_settings(&cp, ui_control_plane_gather_settings(project))
		cp.undo_change, cp.undo_area, cp.undo_project = ui_control_plane_undo.change_id, ui_control_plane_undo.area, ui_control_plane_undo.project_id
		return fsnap_cp_json(cp)
	}

	// The window's view until its gather completed from the snapshot (false: not within ~10 s).
	@(private = "file")
	fsnap_settle :: proc() -> bool {
		for start := time.tick_now(); time.tick_since(start) < 10 * time.Second; {
			ui_window_view()
			if !ui_sup.cp_waiting do return true
			for !ui_cp_snapshot_due() && time.tick_since(start) < 10 * time.Second do time.sleep(time.Millisecond)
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
		for p in cp.plans do if p.plan.harness == harness do for l in p.plan.layers do if l.kind == kind do return l.digest, true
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
			ui_control_plane_bump({.Stores}) // what the gather reads moved
			for v in FSNAP_VIEWS {
				fsnap_view(v.focus, v.tab)
				testing.expectf(t, fsnap_settle(), "%s (home %q): the gather completes", v.name, home) // first: every cache cold
				got := fsnap_cp_json(ui_sup.cp)
				want := fsnap_disk_cp()
				testing.expectf(t, got == want, "%s (home %q): from the snapshot\n%s\nfrom the disk\n%s", v.name, home, got, want)
				testing.expect_value(t, fsnap_check(), "")
			}
		}
		customization_home_override = f.home_dir
		c := fsnap_counts()
		testing.expect(t, c.incomplete > 0 && c.misses > 0, "sometimes: a gather missed and was dropped")
		testing.expect(t, c.reads > 0 && c.lists > 0, "sometimes: the thread read and listed")
		// the fixture is what the twin covers: a project's natives, a symlink refused, the credential
		disk := fsnap_disk_twin(42)
		for want in ([]string{"style.instructions.md", "more.instructions.md", f.proj_dir}) do testing.expectf(t, strings.contains(disk, want), "the fixture reaches %s", want)
		testing.expect(t, !strings.contains(disk, "leak.instructions.md"), "the credential is refused on the disk too")
	}

	// The frame reads no file for a switch, Atlas or the Tools page, with every path of the fixture
	// slow: the snapshot answers all of it (a file call there fails the test: frame_io.odin). The
	// baseline (no snapshot) is frame_io_baseline_project_switch's; FRAME_IO_REPORT=1 prints both.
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
		for v, i in FSNAP_VIEWS {
			fsnap_view(v.focus, v.tab)
			testing.expectf(t, fsnap_settle(), "%s: settles", v.name) // first: every cache cold
			want[i] = fsnap_disk_cp()
		}
		fsnap_view(42, .Sessions)
		testing.expect(t, fsnap_settle())
		frame_io_take()
		frame_io_stall_set(f.root, 10 * time.Millisecond) // every project, the notes, the data and the home
		views := FSNAP_VIEWS
		for v, i in views[1:] {
			fsnap_view(v.focus, v.tab)
			ui_window_view()
			a := frame_io_take()
			testing.expectf(t, a.calls == 0, "%s: %d file calls", v.name, a.calls)
			testing.expectf(t, !ui_sup.cp_waiting, "%s: whole from the snapshot", v.name)
			testing.expectf(t, fsnap_cp_json(ui_sup.cp) == want[i + 1], "%s: what the disk holds", v.name)
			if report do show(fmt.tprintf("%s, with the snapshot", v.name), a)
		}
		frame_io_stall_release()
	}

	// A miss is never "absent": a gather that asks for a file the snapshot does not hold yet is
	// dropped (the last result stays), and the next pass brings the file.
	@(test)
	fsnap_miss_then_next_pass :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-miss")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		last := fsnap_instructions(&ui_sup.cp)
		missed := fsnap_counts().incomplete
		fresh := fmt.tprintf("%s/.github/instructions/fresh.instructions.md", f.proj_dir)
		testing.expect(t, tk_write(fresh, "# fresh\n"))
		g := fsnap_gen()
		testing.expect(t, fsnap_wait(g) && fsnap_wait(g + 1), "a pass begun after the write sees the folder move")
		ui_window_view() // no timer: the snapshot moved
		testing.expect(t, ui_sup.cp_waiting, "the new file is a miss: the gather is dropped")
		testing.expect(t, fsnap_instructions(&ui_sup.cp) == last, "the last result stays")
		testing.expect(t, fsnap_settle())
		testing.expect(t, fsnap_counts().incomplete > missed, "sometimes: the incomplete path ran")
		testing.expect(t, strings.contains(fsnap_instructions(&ui_sup.cp), fresh), "the next pass brought the file")
		testing.expect(t, fsnap_instructions(&ui_sup.cp) == fsnap_disk_twin(42))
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
		testing.expect(t, strings.contains(fsnap_instructions(&ui_sup.cp), a), "project a's files show")
		before := fsnap_counts()
		frame_io_take()
		frame_io_stall_set(c, time.Millisecond) // every path of c (the thread's passes too)
		state.selected_project = 44
		start := time.tick_now()
		gathers := 0
		for time.tick_since(start) < 10 * time.Second {
			ui_window_view()
			gathers += 1
			testing.expect(t, !strings.contains(fsnap_instructions(&ui_sup.cp), a), "never project a's files under c")
			if !ui_sup.cp_waiting do break
			for !ui_cp_snapshot_due() && time.tick_since(start) < 10 * time.Second do time.sleep(time.Millisecond)
		}
		frame_io_stall_release()
		testing.expect_value(t, frame_io_take().calls, 0)
		testing.expect(t, !ui_sup.cp_waiting, "the switch completes")
		testing.expect(t, fsnap_instructions(&ui_sup.cp) == fsnap_disk_twin(44), "with what the disk holds")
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
		ui_control_plane_bump({.Stores}) // a command: the gather waits for the pass after it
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
		style := fmt.tprintf("%s/.github/instructions/style.instructions.md", f.proj_dir)
		mtime := time.Time{_nsec = 1_700_000_000 * 1e9} // whole seconds: what utimes(2) can put back
		testing.expect(t, os.change_times(style, mtime, mtime) == nil)
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		k, before := path_stat(style)
		testing.expect(t, k == .File)
		testing.expect(t, os.write_entire_file(style, transmute([]u8)string("# STYLE A\n")) == nil) // the same size, in place
		testing.expect(t, os.change_times(style, mtime, mtime) == nil)
		_, after := path_stat(style)
		testing.expect(t, after.inode == before.inode && after.size == before.size && after.mtime == before.mtime, "the stamp is as it was")
		testing.expect(t, fsnap_after_now())
		testing.expect(t, fsnap_settle())
		testing.expect(t, fsnap_instructions(&ui_sup.cp) == fsnap_disk_twin(42), "the new bytes")
	}

	// A command's write pokes the thread: while the pass after the poke is held the last result stays,
	// and the gather after it shows the write.
	@(test)
	fsnap_poke_gates_the_next_gather :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-poke")
		state.selected_project = 42
		testing.expect(t, fsnap_settle())
		shared_before, _ := fsnap_layer_digest(&ui_sup.cp, "pi", .Shared)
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
		testing.expect(t, ui_sup.cp_waiting, "the gate holds the gather")
		held, _ := fsnap_layer_digest(&ui_sup.cp, "pi", .Shared)
		testing.expect_value(t, held, shared_before)
		frame_io_stall_release()
		testing.expect(t, fsnap_settle())
		after, _ := fsnap_layer_digest(&ui_sup.cp, "pi", .Shared)
		testing.expect_value(t, after, customization_sha256_hex(text))
	}

	// The snapshot never holds a credential's bytes, here a project's CLAUDE.md hard-linked to pi's
	// sign-in (read with no credential check of its own): the thread refuses it before reading.
	@(test)
	fsnap_no_credential_bytes :: proc(t: ^testing.T) {
		context.allocator = tk_atlas_lock(t)
		f := fsnap_fix(t, "fsnap-creds")
		claude := fmt.tprintf("%s/CLAUDE.md", f.proj_b)
		testing.expect(t, posix.link(strings.clone_to_cstring(f.pi_auth, context.temp_allocator), strings.clone_to_cstring(claude, context.temp_allocator)) == .OK)
		state.selected_project = 43
		testing.expect(t, fsnap_settle())
		refused := false
		for e in fsnap_entries() {
			testing.expectf(t, !strings.contains(e.text, SECRET), "%v %s holds the secret", e.op, e.path)
			if e.path == claude && e.op == .Read_Nofollow do refused = e.filled && e.refused != ""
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
}
