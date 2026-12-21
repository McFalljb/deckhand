package main

// Claude rows and tabs at parity with pi's (claude_rows.odin; docs/CLAUDE-TABS.md §4b): the transcript
// path and model in the history, the row's session info, Reveal and Copy path, the model's
// switches, the question and error dots, the rename pushed to Claude Code, the exit's bell entry,
// Send and close in a Claude-only session, Ask Claude to review, PI_KIT_NOTES_DIR and
// `deckhand --claude DIR`. Same rules as core_test.odin: shared global State, one thread, harmless
// processes standing in for claude.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
R_UI :: core.Caller{kind = .UI}

@(private = "file")
r_clip: string
@(private = "file")
r_revealed: string

@(private = "file")
r_reset :: proc() -> runtime.Allocator {
	context.allocator = tk_window_reset()
	core.dead_tab_reset()
	core.harness_installed_probe[.Claude] = stand_in_installed // the stand-in claude counts as installed
	r_clip, r_revealed = "", ""
	win_os = {set_clipboard = proc(s: string) {r_clip = strings.clone(s, runtime.heap_allocator())}, reveal = proc(p: string) {r_revealed = strings.clone(p, runtime.heap_allocator())}}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	core.harness_found[.Claude] = .Yes
	// never the user's real Claude folder: a fake one (tests that need files make their own)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/deckhand-cr-no-claude-config", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")))
	return runtime.heap_allocator()
}

@(private = "file")
r_done :: proc() {
	core.inbox_drain()
	for _, t in core.terms do core.reader_stop_and_close(t)
	os.set_env("DECKHAND_CLAUDE_CMD", "sleep 30")
	os.unset_env("CLAUDE_CONFIG_DIR")
}

@(private = "file")
r_dir :: proc(tag: string) -> string {return core.tk_temp("deckhand-cr", tag)}

// `deckhand --claude DIR`: a Claude session there on start; a bare DIR stays a pi chat.
@(test)
claude_rows_launch_args :: proc(t: ^testing.T) {
	a, ok := app_args_parse({"--claude", "/x"})
	testing.expect(t, ok)
	testing.expect_value(t, a.dir, "/x")
	testing.expect(t, a.claude)
	a, ok = app_args_parse({"/x"})
	testing.expect(t, ok && !a.claude && a.dir == "/x")
	_, ok = app_args_parse({"--claude"})
	testing.expect(t, !ok, "--claude needs DIR")
	_, ok = app_args_parse({"--bogus", "/x"})
	testing.expect(t, !ok)
	a, ok = app_args_parse({"--fresh", "--claude", "/y"})
	testing.expect(t, ok && a.fresh && a.claude && a.dir == "/y")
	// no shortcut of its own: "New session" (⇧⌘N) offers Claude Code in its picker (harness.odin)
	testing.expect(t, action_by_id("new_claude_session") == nil, "no separate action")
	testing.expect_value(t, menubar_key_action(.N, sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT | sapp.MODIFIER_SUPER), "")
}

// `deckhand [--claude] DIR` starts in DIR's project only: never in the
// project that happened to be selected.
@(test)
claude_rows_launch_needs_its_project :: proc(t: ^testing.T) {
	context.allocator = r_reset()
	defer r_done()
	testing.expect(t, launch_start(true, 0) == nil, "no project: nothing")
	testing.expect(t, launch_start(false, 0) == nil, "no project: no chat either")
	testing.expect(t, launch_start(true, 987654321) == nil, "not a project")
	pid := core.run_command(core.Add_Project{cwd = r_dir("launch")}, R_UI).created_id
	_, is := launch_start(true, pid).(core.New_Claude_Session)
	testing.expect(t, is, "a Claude session")
	chat, is_chat := launch_start(false, pid).(core.New_Chat)
	testing.expect(t, is_chat && chat.project_id == pid, "a pi chat in DIR's project")
	// a failed Add_Project (Chats' folder, an empty path): no project to start in
	testing.expect_value(t, launch_project(core.Result{ok = false, created_id = pid}), u64(0))
	testing.expect_value(t, launch_project(core.Result{ok = true, created_id = pid}), pid)
}

// Audit: `deckhand DIR` with Codex the only harness installed starts a Codex session there, as
// with Claude Code alone, never a pi chat that cannot start.
@(test)
launch_start_codex_alone :: proc(t: ^testing.T) {
	context.allocator = r_reset()
	defer r_done()
	pid := core.run_command(core.Add_Project{cwd = r_dir("launchcodex")}, R_UI).created_id
	defer core.harness_installed_probe[.Pi] = nil
	defer core.harness_installed_probe[.Claude] = nil
	defer core.harness_installed_probe[.Codex] = nil
	core.harness_installed_probe[.Pi] = proc() -> bool {return false}
	core.harness_installed_probe[.Claude] = proc() -> bool {return false}
	core.harness_installed_probe[.Codex] = proc() -> bool {return true}
	c, is := launch_start(false, pid).(core.New_Claude_Session)
	testing.expect(t, is && c.harness == .Codex && c.project_id == pid, "a Codex session in DIR's project")
	// Claude Code and Codex: Claude Code, as before
	core.harness_installed_probe[.Claude] = proc() -> bool {return true}
	c, is = launch_start(false, pid).(core.New_Claude_Session)
	testing.expect(t, is && c.harness != .Codex, "a Claude session")
	// pi there: a pi chat
	core.harness_installed_probe[.Pi] = proc() -> bool {return true}
	_, is_chat := launch_start(false, pid).(core.New_Chat)
	testing.expect(t, is_chat, "a pi chat")
}
