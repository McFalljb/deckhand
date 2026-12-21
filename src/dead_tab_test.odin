package main

// A pi tab whose process exited (a "dead tab"): how it ended (exit code or
// signal, from waitpid) on the tab, in its terminal and in the state;
// opening its session again starts pi again in the same tab on the same
// session; pi_restart (the bar's Restart) and Restart with model… (pi's
// model selector once the new pi is up). Same rules as core_test.odin:
// shared global State, one thread (`./build.sh test`).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
D_SCRIPT :: core.Caller{kind = .Script}
@(private = "file")
D_UI :: core.Caller{kind = .UI}

@(private = "file")
d_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	core.dead_tab_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	return runtime.heap_allocator()
}

@(private = "file")
d_done :: proc() {
	core.inbox_drain()
	for _, t in core.terms do core.reader_stop_and_close(t)
	core.harness_installed_probe[.Claude] = nil
	os.set_env("DECKHAND_CMD", "sleep 30")
}

// One project with one listed session (dddd-1) in a temp HOME's pi store.
@(private = "file")
d_home :: proc() -> (project: u64) {
	home := fmt.aprintf("%s/deckhand-dead-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	dir, _ := filepath.join({home, ".pi", "agent", "sessions", "--tmp--"}, context.temp_allocator)
	os.make_directory_all(dir)
	header := `{"type":"session","version":3,"id":"dddd-1","cwd":"/tmp"}` + "\n"
	_ = os.write_entire_file(fmt.tprintf("%s/2026-10-30T10-00-00-000Z_dddd-1.jsonl", dir), transmute([]u8)header)
	os.set_env("HOME", home)
	core.rescan_now()
	for p in state.projects do if p.cwd == "/tmp" do return p.id
	return 0
}

// A tab's terminal running sh -c `cmd` (in place of its pi).
@(private = "file")
d_term :: proc(tab_id: u64, cmd: string) {
	t := new(core.Term)
	core.term_init(t, 80, 24)
	core.term_start(t, {"/bin/sh", "-c", cmd}, "/tmp")
	core.terms[tab_id] = t
}

@(private = "file")
d_file_has :: proc(path, want: string) -> bool {
	for _ in 0 ..< 300 {
		data, _ := os.read_entire_file(path, context.temp_allocator)
		if strings.contains(string(data), want) do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

// Every way of opening the session again starts pi again in the same tab.
@(test)
dead_tab_open_restarts :: proc(t: ^testing.T) {
	context.allocator = d_reset()
	defer d_done()
	pid := d_home()
	args := fmt.tprintf("%s/deckhand-dead-args-%d", os.get_env("TMPDIR", context.temp_allocator), time.now()._nsec)
	defer os.remove(args)
	os.set_env("DECKHAND_CMD", "exit 1")
	r := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = "dddd-1"}, D_SCRIPT)
	sess := r.created_id
	tab := core.find_session(sess).tabs[0].id
	testing.expect(t, core.tk_wait_exited(tab))

	// the listed session's row (and the palette, the bell, open_session)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`printf '%%s\n' "$@" > '%s.tmp'; mv '%s.tmp' '%s'; exec sleep 30`, args, args, args))
	r2 := core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = "dddd-1"}, D_UI)
	testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, r2.created_id, sess)
	testing.expect_value(t, len(state.open_sessions), 1)
	s := core.find_session(sess)
	testing.expect_value(t, len(s.tabs), 1)
	testing.expect_value(t, s.tabs[0].id, tab)
	testing.expect_value(t, s.tabs[0].status, core.Tab_Status.Running)
	testing.expect_value(t, s.tabs[0].exit, core.Exit_Info{})
	testing.expect(t, core.term_of(tab) != nil && core.term_of(tab).running, "a new pi runs")
	testing.expect(t, d_file_has(args, "--session"), "pi resumes the session file")
	testing.expect(t, d_file_has(args, "dddd-1.jsonl"))
	// open while it runs: only focused, nothing restarted
	pid1 := core.term_of(tab).pty.pid
	core.run_command(core.Open_Session_Cmd{project_id = pid, pi_session_id = "dddd-1"}, D_UI)
	testing.expect_value(t, core.term_of(tab).pty.pid, pid1)

	// the Open group's row (a focus that opens): restarts; a plain focus does not
	os.set_env("DECKHAND_CMD", "exit 1")
	core.run_command(core.Pi_Restart{tab_id = tab}, D_SCRIPT) // refused: still running
	testing.expect_value(t, core.term_of(tab).pty.pid, pid1)
	core.drop_term(tab) // the old pi goes
	d_term(tab, "exit 1")
	testing.expect(t, core.tk_wait_exited(tab))
	os.set_env("DECKHAND_CMD", "sleep 30")
	core.run_command(core.Focus_Session{session = sess}, D_UI)
	_, tb, _ := core.find_tab(tab)
	testing.expect_value(t, tb.status, core.Tab_Status.Exited)
	// Only the trusted window path can request reopening, and only for an explicit open gesture.
	b := UI_Host_Bridge{cfg = {platform = "macos", run = proc(cmd: core.Command) -> core.Result {return core.run_command(cmd, D_UI)}}}
	// A bundled focus without the flag (IDE → Session, Handoff View here, a notification) keeps the exit output.
	ok, why := ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = "focus_session", args = core.command_wire_json(core.Focus_Session{session = sess})})
	testing.expect(t, ok, why)
	_, tb, _ = core.find_tab(tab)
	testing.expect_value(t, tb.status, core.Tab_Status.Exited)
	// The stock session row sends focus_session with reopen = true (sidebar.lua): that restarts.
	ok, why = ui_bridge_dispatch(&b, {route = .Command, kind = .Core, trust = .Bundled, event = .Press, action_id = "focus_session", args = fmt.tprintf(`{{"session":%d,"reopen":true}}`, sess)})
	testing.expect(t, ok, why)
	_, tb, _ = core.find_tab(tab)
	testing.expect_value(t, tb.status, core.Tab_Status.Running)
}
