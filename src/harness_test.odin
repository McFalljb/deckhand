package main

// General setups (`./build.sh test`): Deckhand without pi or without Claude Code (harness.odin),
// the one "New session" picker, pi's sessions under PI_CODING_AGENT_DIR, non-POSIX login shells,
// and versions read from other install layouts (nix, mise, bun, pnpm). Same rules as core_test.odin:
// shared global State, one thread, `sleep` standing in for pi and claude; never a real pi or claude.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
H_UI :: core.Caller{kind = .UI}

@(private = "file")
h_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	if menu.open do menu_close()
	toast_clear()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	// a fresh HOME and Claude Code's default account (earlier tests leave theirs, maybe deleted)
	os.set_env("HOME", h_dir("home"))
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.claude_accounts_refresh()
	return runtime.heap_allocator()
}

@(private = "file")
h_done :: proc() {
	core.inbox_drain()
	if menu.open do menu_close()
	for _, t in core.terms do core.reader_stop_and_close(t)
	core.harness_installed_probe[.Pi] = nil
	core.harness_installed_probe[.Claude] = nil
	toast_clear()
}

@(private = "file")
h_dir :: proc(tag: string) -> string {
	d := fmt.aprintf("%s/deckhand-hs-%s-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), tag, time.now()._nsec)
	os.make_directory_all(d)
	return d
}

@(private = "file")
h_write :: proc(path, text: string, exec := false) {
	_ = os.write_entire_file(path, transmute([]u8)text)
	if exec do os.change_mode(path, os.perm_number(0o755))
}

@(private = "file")
h_both :: proc() {
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
}

// ---- Atlas and jobs need pi (for now) ----

@(test)
atlas_needs_pi :: proc(t: ^testing.T) {
	context.allocator = h_reset()
	defer h_done()
	core.home_root = h_dir("atlas")
	defer core.home_root = ""
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	r := core.run_command(core.Set_Home{open = true}, H_UI)
	testing.expect(t, !r.ok, "refused")
	testing.expect_value(t, r.error, core.ATLAS_NEEDS_PI)
	testing.expect(t, !state.home_open, "the drawer stays shut")
	testing.expect_value(t, len(state.open_sessions), 0)
	testing.expect_value(t, toast.text, core.ATLAS_NEEDS_PI)
	testing.expect(t, !action_ok("toggle_agent"), "not offered in the palette")
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	testing.expect(t, action_ok("toggle_agent"), "offered with pi")
}

// `deckhand DIR` without --claude: pi, or Claude Code when it is the only harness installed.
@(test)
launch_dir_without_pi :: proc(t: ^testing.T) {
	context.allocator = h_reset()
	defer h_done()
	pid := core.run_command(core.Add_Project{cwd = h_dir("launch")}, H_UI).created_id
	h_both()
	_, is_pi := launch_start(false, pid).(core.New_Chat)
	testing.expect(t, is_pi, "both: pi, as ever")
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	_, is_cl := launch_start(false, pid).(core.New_Claude_Session)
	testing.expect(t, is_cl, "Claude Code alone: a Claude session")
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	_, is_pi = launch_start(false, pid).(core.New_Chat)
	testing.expect(t, is_pi, "neither: pi (its tab says how to install it)")
}

// The login shell is asked in this test (core.harness_lookup_in_unit_tests: a hook-only switch).
@(private = "file")
h_lookup_on :: proc(on: bool) {
	when core.TEST_HOOKS {
		core.harness_lookup_in_unit_tests = on
	}
}

@(private = "file")
h_wait_lookup :: proc(h := core.Harness.Pi) -> bool {
	for _ in 0 ..< 500 {
		if core.harness_lookup_state(h) != .Asking do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

// Every New session the user starts looks again (stat only): a harness installed meanwhile is offered.
@(test)
new_session_ui_looks_again :: proc(t: ^testing.T) {
	context.allocator = h_reset()
	defer h_done()
	dir := h_dir("again")
	pid := core.run_command(core.Add_Project{cwd = dir}, H_UI).created_id
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	core.harness_installed_probe[.Claude] = nil
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	defer os.set_env("HOME", old_home)
	home := fmt.tprintf("%s/home", dir)
	os.make_directory_all(fmt.tprintf("%s/.local/bin", home))
	os.set_env("HOME", home)
	old_path := strings.clone(os.get_env("PATH", context.temp_allocator))
	defer os.set_env("PATH", old_path)
	os.set_env("PATH", "/usr/bin:/bin")
	core.claude_recheck()
	testing.expect(t, !core.claude_installed(), "no claude yet (cached)")
	h_write(fmt.tprintf("%s/.local/bin/claude", home), "#!/bin/sh\nexit 1\n", exec = true) // never run
	new_session_ui(pid)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "picker") // Claude Code installed since: the picker offers both
	state.focus_widget = ""
}

// `deckhand DIR` chooses its harness only once pi's detection has settled: on a cold
// launch pi counts as there while the login shell is asked, and a Codex-only user would get a pi
// chat that exits 127.
@(test)
launch_waits_for_the_pi_lookup :: proc(t: ^testing.T) {
	context.allocator = h_reset()
	defer h_done()
	h_lookup_on(true)
	defer h_lookup_on(false)
	defer core.harness_installed_probe[.Codex] = nil
	old_path := strings.clone(os.get_env("PATH", context.temp_allocator))
	defer os.set_env("PATH", old_path)
	os.set_env("DECKHAND_CMD", "")
	defer os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("PI_CODING_AGENT_DIR", "")
	old_cap := core.harness_lookup_timeout
	defer core.harness_lookup_timeout = old_cap
	core.harness_lookup_timeout = 4 * time.Second
	dir := h_dir("launchwait")
	empty := fmt.tprintf("%s/empty", dir)
	os.make_directory_all(empty)
	os.set_env("PATH", fmt.tprintf("%s:/usr/bin:/bin", empty))
	pid := core.run_command(core.Add_Project{cwd = dir}, H_UI).created_id
	core.harness_installed_probe[.Pi] = nil
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	core.harness_installed_probe[.Codex] = proc() -> bool {return true}
	sh := fmt.tprintf("%s/slow-none-sh", dir)
	h_write(sh, "#!/bin/sh\nsleep 1\nexit 1\n", exec = true) // no pi, after a while
	os.set_env("SHELL", sh)
	core.pi_recheck()
	testing.expect(t, launch_start(false, pid) == nil, "while the login shell is asked: nothing chosen yet")
	testing.expect(t, h_wait_lookup(), "the login shell answered")
	c, is := launch_start(false, pid).(core.New_Claude_Session)
	testing.expect(t, is && c.harness == .Codex, "Codex, once pi is known to be missing")
	// --claude never waits for pi
	core.pi_recheck()
	_, is = launch_start(true, pid).(core.New_Claude_Session)
	testing.expect(t, is, "--claude: a Claude session at once")
	testing.expect(t, h_wait_lookup())
}

@(test)
inspect_new_session_is_project_scoped :: proc(t: ^testing.T) {
	context.allocator = h_reset()
	defer h_done()
	h_both()
	core.state.settings.last_harness = .Pi
	pid := core.run_command(core.Add_Project{cwd = h_dir("inspect")}, H_UI).created_id
	cmd, ok := inspect_new_session(core.find_project(pid))
	if !testing.expect(t, ok) do return
	r := core.run_command(cmd, H_UI)
	if !testing.expect(t, r.ok, r.error) do return
	s := core.find_session(r.created_id)
	if !testing.expect(t, s != nil) do return
	testing.expect_value(t, s.project_id, pid)
	testing.expect(t, pid != 0 && core.find_project(pid).group == .Projects)
	old := inspect
	defer inspect = old
	inspect = {}
	inspect_toggle()
	testing.expect_value(t, inspect.session, s.id) // first entry follows the current session
	inspect_toggle()
	inspect.remembered = core.new_id() // no longer open
	inspect_toggle()
	testing.expect(t, inspect.choosing && inspect.session == 0, "require a choice, never fall back to the current session")
	inspect_toggle()
	for &p in ([]core.Project{{id = pid, group = .Chats}, {group = .Projects}}) {
		_, allowed := inspect_new_session(&p)
		testing.expect(t, !allowed)
	}
}
