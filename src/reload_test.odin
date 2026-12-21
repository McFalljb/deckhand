package main

// Hot reload (reload.odin, ui_reload.odin, claude_reload.odin, ui_claude_reload.odin):
// debounce, watch filtering, burst bounds, caller authority, version drift, and Claude restart flows.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
R_UI :: core.Caller{kind = .UI}
@(private = "file")
CR_SCRIPT :: core.Caller{kind = .Script}
@(private = "file")
CR_CONTROL :: core.Caller{kind = .Control}

@(private = "file")
R_Send :: struct {
	tab_id, request_id: u64,
	cmd:                core.Command,
}
@(private = "file")
r_sends: [dynamic]R_Send

@(init, private = "file")
cr_no_user_claude :: proc "contextless" () {
	context = runtime.default_context()
	os.unset_env("CLAUDE_CONFIG_DIR")
}

@(private = "file")
r_reset :: proc(t: ^testing.T, names: ..string) -> []u64 {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	context.allocator = runtime.heap_allocator()
	for _, tm in core.terms {
		core.term_free(tm)
		free(tm)
	}
	clear(&core.terms)
	core.inbox_drain()
	state^ = core.State{}
	core.reload_watch_reset()
	core.claude_reload_watch_reset()
	core.dead_tab_reset()
	core.platform, win_os = {}, {}
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	clear(&r_sends)
	core.reload_send = proc(tab_id, request_id: u64, cmd: core.Command) -> bool {
		append(&r_sends, R_Send{tab_id, request_id, cmd})
		return true
	}
	testing.cleanup(t, proc(_: rawptr) {
		core.inbox_drain()
		for _, tm in core.terms do core.reader_stop_and_close(tm)
		core.reload_watch_reset()
		core.claude_reload_watch_reset()
		core.dead_tab_reset()
		core.reload_send = core.socket_bridge_send
		core.harness_installed_probe[.Claude] = nil
	}, nil)
	ids := make([]u64, len(names), context.temp_allocator)
	for name, i in names {
		s := core.Open_Session{id = core.new_id(), pi_session_id = fmt.aprintf("pi-%s", name), cwd = fmt.aprintf("/tmp/%s", name)}
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
		ids[i] = s.tabs[0].id
	}
	if len(names) > 0 do state.current_session = state.open_sessions[0].id
	return ids
}

@(private = "file")
r_stop_children :: proc(t: ^testing.T) {
	// Register AFTER core.tk_dir so LIFO stops live PTY children before temp dirs are removed.
	testing.cleanup(t, proc(_: rawptr) {
		core.inbox_drain()
		for _, tm in core.terms do core.reader_stop_and_close(tm)
	}, nil)
}

@(private = "file")
cr_env :: proc(t: ^testing.T, tag: string) -> (base, cfg, proj: string) {
	raw := core.tk_dir(t, fmt.tprintf("pd-creload-%s", tag))
	r_stop_children(t)
	base = core.fs_real(raw, context.temp_allocator)
	cfg = fmt.tprintf("%s/home/cfg", base)
	proj = fmt.tprintf("%s/code/proj", base)
	for d in ([]string{cfg, proj, fmt.tprintf("%s/rules", cfg), fmt.tprintf("%s/skills/s1", cfg), fmt.tprintf("%s/projects/-p", cfg), fmt.tprintf("%s/.claude/commands", proj)}) do os.make_directory_all(d)
	core.tk_env(t, "HOME", fmt.tprintf("%s/home", base))
	core.tk_env(t, "CLAUDE_CONFIG_DIR", cfg)
	wd, _ := os.get_working_directory(context.temp_allocator)
	core.tk_env(t, "DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	core.tk_env_unset(t, "DECKHAND_CLAUDE_BIN")
	core.tk_env(t, "DECKHAND_CLAUDE_CMD", "exec sleep 30")
	core.claude_reload_watch_reset()
	core.dead_tab_reset()
	core.harness_installed_probe[.Claude] = stand_in_installed
	return
}

@(private = "file")
cr_session :: proc(cwd: string) -> u64 {
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-cr"), cwd = strings.clone(cwd)}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Running, agent = .Idle})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	return s.id
}

@(private = "file")
cr_args_cmd :: proc(args: string) -> string {
	return fmt.tprintf(`printf '%%s\n' "$@" > '%s.'$$'.tmp'; mv '%s.'$$'.tmp' '%s'; exec sleep 30`, args, args, args)
}

@(private = "file")
cr_has :: proc(path, want: string) -> bool {
	deadline := time.tick_add(time.tick_now(), 20 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		data, _ := os.read_entire_file(path, context.temp_allocator)
		if strings.contains(string(data), want) do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(private = "file")
cr_running_again :: proc(id: u64) -> bool {
	deadline := time.tick_add(time.tick_now(), 20 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		core.pump_all()
		core.pty_reap()
		core.dead_tab_tick()
		if _, tb, _ := core.find_tab(id); tb != nil && tb.status == .Running && !core.restart_waiting(id) do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(private = "file")
cr_report :: proc(id: u64, sid, turn: string) {
	core.run_command(core.Claude_Session_Report{tab_id = id, session_id = sid, source = "startup"}, CR_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = id, state = turn}, CR_SCRIPT)
}

// 6. Claude restart flows: changed (scoped/Later/typing-hold), all=true (palette/popover),
//    and agent/script caller authority (skips own session, strips saved flags, always user-confirmed).
@(test)
claude_reload_restart_policy_and_all :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r_reset(t)
	base, cfg, proj := cr_env(t, "flow")
	args := fmt.tprintf("%s/args", base)
	os.set_env("DECKHAND_CLAUDE_CMD", cr_args_cmd(args))

	sess := cr_session(proj)
	idle := core.run_command(core.New_Claude_Tab{session = sess, args = {"--model", "opus"}, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--model\nopus"), "idle initial spawn wrote args")
	os.remove(args)
	busy := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--plugin-dir"), "busy initial spawn wrote args")
	os.remove(args)
	none := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--plugin-dir"), "none initial spawn wrote args")
	cr_report(idle, "0c1a0de0-aaaa-4222-8333-444455556661", "idle")
	cr_report(busy, "0c1a0de0-aaaa-4222-8333-444455556662", "submitted")
	core.claude_reload_tick()

	// Nothing changed: changed refused, restart_all_claude offered
	testing.expect(t, !core.claude_bar_shows(false) && !core.run_command(core.Claude_Restart_Changed{}, R_UI).ok, "nothing changed")
	testing.expect(t, action_ok("restart_all_claude") && !action_ok("restart_changed_claude"), "action availability")
	testing.expect(t, strings.contains(core.command_spec("claude_restart_changed").args, "all?"), "spec has all?")

	// Scoped watch + Later + message
	testing.expect(t, core.run_command(core.Claude_Reload_Watch{paths = {fmt.tprintf("%s/CLAUDE.md", cfg)}, scopes = {""}}).ok)
	msg, can := core.claude_reload_message(false)
	testing.expect(t, msg == "Claude Code settings changed — Restart 1 idle Claude tab · 1 busy when idle" && can, msg)
	core.run_command(core.Claude_Reload_Later{})
	for &x in core.find_session(sess).tabs do x.reload.stale = false
	core.run_command(core.Claude_Reload_Watch{paths = {"/elsewhere/CLAUDE.md"}, scopes = {"/elsewhere"}})
	testing.expect(t, !core.claude_bar_shows(false), "other folder ignored")
	core.run_command(core.Claude_Reload_Watch{paths = {fmt.tprintf("%s/CLAUDE.md", proj)}, scopes = {proj}})
	testing.expect(t, core.claude_bar_shows(false), "project scope re-shows")

	// Confirmed restart: idle restarts with --resume + user flags; busy queued & held while typing; no-session untouched
	r := core.run_command(core.Claude_Restart_Changed{}, R_UI)
	testing.expect(t, r.error == "needs_confirmation" && strings.contains(r.confirm_summary, "background"), r.confirm_summary)
	os.remove(args)
	r = core.run_command(core.Claude_Restart_Changed{confirm = r.confirm_token}, R_UI)
	testing.expect(t, r.ok && core.json_path(r.data, "restarting.0") == fmt.tprint(idle) && core.json_path(r.data, "queued.0") == fmt.tprint(busy) && core.json_path(r.data, "no_session.0") == fmt.tprint(none), r.data)
	testing.expect(t, cr_running_again(idle) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556661\n--model\nopus"), "idle resumed with user flags")
	_, bt, _ := core.find_tab(busy)
	core.run_command(core.Claude_Turn_Report{tab_id = busy, state = "idle"}, CR_SCRIPT)
	core.claude_note_typed(bt)
	core.claude_reload_tick()
	testing.expect_value(t, bt.status, core.Tab_Status.Running) // held while typing
	core.run_command(core.Claude_Turn_Report{tab_id = busy, state = "submitted"}, CR_SCRIPT)
	core.run_command(core.Claude_Turn_Report{tab_id = busy, state = "idle"}, CR_SCRIPT)
	os.remove(args)
	core.claude_reload_tick()
	testing.expect(t, cr_running_again(busy) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556662"), "busy resumed once idle & untouched")
	_, nt, _ := core.find_tab(none)
	testing.expect_value(t, nt.status, core.Tab_Status.Running)

	// Restart all=true on unchanged tabs + agent confirm skips own session & strips saved flags + Script always user-confirmed
	cr_report(idle, "0c1a0de0-aaaa-4222-8333-444455556661", "idle")
	cr_report(busy, "0c1a0de0-aaaa-4222-8333-444455556662", "submitted")
	ra := core.run_command(core.Claude_Restart_Changed{all = true}, R_UI)
	testing.expect(t, ra.error == "needs_confirmation" && strings.contains(ra.confirm_summary, "Restart 2 Claude tabs?"), ra.confirm_summary)
	os.remove(args)
	testing.expect(t, core.run_command(core.Claude_Restart_Changed{all = true, confirm = ra.confirm_token}, R_UI).ok)
	testing.expect(t, cr_running_again(idle) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556661\n--model\nopus"), "restart_all replays user flags")
	os.remove(args)
	core.run_command(core.Claude_Turn_Report{tab_id = busy, state = "idle"}, CR_SCRIPT)
	core.claude_reload_tick()
	testing.expect(t, cr_running_again(busy) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556662"), "restart_all queued busy finished")

	// Second session owned by Control agent: agent confirm skips own session & strips saved flags on `sess`
	mine_s := cr_session(proj)
	agent := core.Caller{kind = .Control, tab_id = core.find_session(mine_s).tabs[0].id}
	os.remove(args)
	mine := core.run_command(core.New_Claude_Tab{session = mine_s, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--plugin-dir"), "mine initial spawn wrote args")
	cr_report(mine, "0c1a0de0-aaaa-4222-8333-444455556681", "idle")
	cr_report(idle, "0c1a0de0-aaaa-4222-8333-444455556661", "idle")
	core.run_command(core.Claude_Reload_Watch{paths = {fmt.tprintf("%s/CLAUDE.md", cfg)}, scopes = {""}})
	rc := core.run_command(core.Claude_Restart_Changed{}, agent)
	testing.expect(t, rc.error == "needs_confirmation" && rc.confirm_by_user && len(state.pending_confirmations) == 1, "agent confirm parked")
	os.remove(args)
	confirm_pending(state.pending_confirmations[0].token)
	core.inbox_drain()
	testing.expect(t, cr_running_again(idle) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556661"), "other session restarted")
	ad_bytes, _ := os.read_entire_file(args, context.temp_allocator)
	_, mt, _ := core.find_tab(mine)
	testing.expect(t, !strings.contains(string(ad_bytes), "--model") && !core.restart_waiting(mine) && mt.reload.stale, "agent strips flags & skips own session")
	testing.expect(t, strings.contains(core.json_path(core.run_command(core.Get_State{}, R_UI).data, "reload.claude.changed.0"), "CLAUDE.md"), "snapshot exposes changed")
	for mode in ([]core.Confirm_Mode{.Trusted, .Auto}) {
		state.settings.confirm[.Script][.Session_Restart] = mode
		core.run_command(core.Claude_Reload_Watch{paths = {fmt.tprintf("%s/CLAUDE.md", cfg)}, scopes = {""}})
		rs := core.run_command(core.Claude_Restart_Changed{}, CR_SCRIPT)
		testing.expect(t, rs.error == "needs_confirmation" && rs.confirm_by_user && rs.confirm_token == "", "script still user-confirmed")
		clear(&state.pending_confirmations)
	}
}
