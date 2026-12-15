package main

// Hot reload (reload.odin, ui_reload.odin, claude_reload.odin, ui_claude_reload.odin):
// debounce, watch filtering, burst bounds, caller authority, version drift, and Claude restart flows.

import "base:runtime"
import "core:fmt"
import "core:log"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sys/posix"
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
r_term :: proc(id: u64) -> ^core.Term {
	tm := new(core.Term)
	core.term_init(tm, 80, 24)
	core.term_start(tm, {"/bin/sh", "-c", "exec sleep 30"}, "/tmp")
	core.terms[id] = tm
	return tm
}

@(private = "file")
r_tab :: proc(id: u64) -> ^core.Tab {
	_, tb, _ := core.find_tab(id)
	return tb
}

@(private = "file")
r_status :: proc(id: u64, agent: core.Agent_State, waiting := false, blockers: []string = nil) {
	core.run_command(core.Pi_Status_Update{tab_id = id, agent = agent, waiting = waiting, blockers = blockers}, {kind = .Panel, tab_id = id})
}

@(private = "file")
r_changed :: proc(path: string, scope := "") {
	core.run_command(core.Reload_Watch{paths = {path}, scopes = {scope}})
}

@(private = "file")
r_w :: proc(p, text: string) { _ = os.write_entire_file(p, transmute([]u8)text) }

@(private = "file")
r_far :: proc() -> time.Tick { return time.tick_add(time.tick_now(), 2 * time.Second) }

// Read-only invariant: reload change lists remain bounded and never expose credentials or ignored trees.
@(private = "file")
reload_state_check :: proc(t: ^testing.T, loc := #caller_location) {
	testing.expectf(t, len(state.reload.changed) <= core.RELOAD_CHANGED_MAX, "changed %d > max", len(state.reload.changed), loc = loc)
	for p in state.reload.changed {
		testing.expectf(t, !strings.contains(p, "node_modules") && !strings.contains(p, "/.env") && !strings.contains(p, "auth.json") && !strings.contains(p, "secret.json"), "leaked pi path %q", p, loc = loc)
	}
	for p in state.reload.claude.changed {
		testing.expectf(t, !strings.contains(p, ".credentials") && !strings.contains(p, ".claude.json") && !strings.contains(p, "history.jsonl"), "leaked claude path %q", p, loc = loc)
	}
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

// 1. TIMING benchmark (tests/unit.py): 20k FSEvents paths stay O(1) past RELOAD_CHANGED_MAX.
@(test)
reload_burst :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r_reset(t, "alpha", "beta")
	base := core.fs_real(core.tk_dir(t, "pd-reload-burst"), context.temp_allocator)
	ad := fmt.tprintf("%s/agent", base)
	os.make_directory_all(fmt.tprintf("%s/extensions", ad))
	core.tk_env(t, "PI_CODING_AGENT_DIR", ad)
	paths := make([dynamic]string, context.temp_allocator)
	for i in 0 ..< 20_000 do append(&paths, fmt.tprintf("%s/extensions/pkg/src/f%d.ts", ad, i))
	for i in 0 ..< 1000 do append(&paths, fmt.tprintf("%s/extensions/pkg/node_modules/x/f%d.js", ad, i))
	took_events, took_flush := time.Duration(1 << 62), time.Duration(1 << 62)
	cred_checks, dedup_checks := 0, 0
	for _ in 0 ..< 5 {
		r_reset(t, "alpha", "beta")
		core.reload_build({"/tmp/alpha"})
		cred0, dedup0 := core.reload_cred_checks, core.reload_dedup_checks
		t0 := core.thread_cpu_now()
		for p in paths do core.reload_fs_event(p)
		took_events = min(took_events, core.thread_cpu_since(t0))
		cred_checks, dedup_checks = core.reload_cred_checks - cred0, core.reload_dedup_checks - dedup0
		t1 := core.thread_cpu_now()
		testing.expect(t, core.reload_flush(r_far()))
		took_flush = min(took_flush, core.thread_cpu_since(t1))
	}
	testing.expect_value(t, cred_checks, core.RELOAD_CHANGED_MAX)
	testing.expect_value(t, dedup_checks, core.RELOAD_CHANGED_MAX)
	on_ci := os.get_env("CI", context.temp_allocator) != ""
	core.perf_expect(t, "reload_burst: 20k FSEvents paths, best of 5 (release builds: about half)", took_events, on_ci ? 40 * time.Millisecond : 25 * time.Millisecond)
	core.perf_expect(t, "reload_burst: the report, best of 5", took_flush, on_ci ? 10 * time.Millisecond : 5 * time.Millisecond)
	log.infof("20k FSEvents paths: %v; the report: %v", took_events, took_flush)
	testing.expect(t, len(state.reload.changed) == core.RELOAD_CHANGED_MAX && state.reload.changed_more == 20_000 - core.RELOAD_CHANGED_MAX && state.reload.gen == 1, "capped burst")
	testing.expect(t, state.open_sessions[0].tabs[0].reload.stale && state.open_sessions[1].tabs[0].reload.stale, "both stale")
	reload_state_check(t)
	for i in 0 ..< 100 do core.reload_fs_event(fmt.tprintf("%s/extensions/pkg/node_modules/y/%d.js", ad, i))
	testing.expect(t, !core.reload_flush(r_far()), "node_modules only flushes nothing")
}

// 2. Pi reload watching: debounce + save bypass, scope routing, 0600 private vs .env,
//    pi-own settings.json key filter, watched sources map, FSEvents cred skip, and stat poll.
@(test)
pi_reload_watch_filter_and_debounce :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ids := r_reset(t, "alpha", "beta")
	state.open_sessions[1].cwd = "/tmp/alpha/sub"
	home := core.Open_Session{id = core.new_id(), home = true, cwd = "/Users/x"}
	append(&home.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, status = .Running, agent = .Idle})
	append(&state.open_sessions, home)
	atlas := home.tabs[0].id

	// Debounce + dedup + immediate save
	t0 := time.tick_now()
	ms :: proc(t0: time.Tick, n: int) -> time.Tick { return time.tick_add(t0, time.Duration(n) * time.Millisecond) }
	core.reload_pending_add("/x/settings.json", "", t0)
	testing.expect(t, !core.reload_flush(ms(t0, 500)), "too soon")
	core.reload_pending_add("/x/extensions/a.ts", "", ms(t0, 800))
	core.reload_pending_add("/x/settings.json", "", ms(t0, 850))
	testing.expect(t, !core.reload_flush(ms(t0, 1500)) && state.reload.gen == 0, "window reset")
	testing.expect(t, core.reload_flush(ms(t0, 1900)) && len(state.reload.changed) == 2 && r_tab(ids[0]).reload.stale, "flushed 2 deduped")
	testing.expect(t, !core.reload_flush(ms(t0, 5000)), "once")
	core.reload_note_save("/x/keybindings.json", "")
	testing.expect(t, core.reload_flush() && state.reload.from_save, "save bypasses debounce")

	// Scopes matrix
	for id in ([]u64{ids[0], ids[1], atlas}) do r_tab(id).reload.stale = false
	r_changed("/tmp/alpha/sub/AGENTS.md", "/tmp/alpha/sub")
	testing.expect(t, !r_tab(ids[0]).reload.stale && r_tab(ids[1]).reload.stale && !r_tab(atlas).reload.stale, "sub scope")
	r_changed("/tmp/AGENTS.md", "/tmp")
	testing.expect(t, r_tab(ids[0]).reload.stale && !r_tab(atlas).reload.stale, "parent scope")
	r_changed("/data/atlas/ATLAS.md", core.RELOAD_SCOPE_ATLAS)
	testing.expect(t, r_tab(atlas).reload.stale, "atlas scope")
	r_tab(atlas).reload.stale, r_tab(ids[0]).reload.stale = false, false
	r_changed("/home/.pi/agent/settings.json")
	testing.expect(t, r_tab(ids[0]).reload.stale && r_tab(atlas).reload.stale, "global scope")
	r_tab(ids[1]).reload.stale, r_tab(ids[1]).status = false, .Exited
	r_changed("/home/.pi/agent/models.json")
	testing.expect(t, !r_tab(ids[1]).reload.stale, "exited not marked")

	// Sources map + 0600 private files vs .env + pi-own settings keys + stat poll
	r_reset(t, "x")
	base := core.fs_real(core.tk_dir(t, "pd-reload-src"), context.temp_allocator)
	ad, kit, proj := fmt.tprintf("%s/home/.pi/agent", base), fmt.tprintf("%s/kit", base), fmt.tprintf("%s/code/proj", base)
	for d in ([]string{fmt.tprintf("%s/extensions/x", ad), fmt.tprintf("%s/prompts", ad), fmt.tprintf("%s/skills", ad), fmt.tprintf("%s/extensions", kit), fmt.tprintf("%s/agents", kit), fmt.tprintf("%s/.pi/prompts", proj), fmt.tprintf("%s/elsewhere/s1", base)}) do os.make_directory_all(d)
	r_w(fmt.tprintf("%s/settings.json", ad), `{"theme":"dark","defaultModel":"a","lastChangelogVersion":"1.0.0","packages":["npm:pi-x@1",{"source":"../../../kit"},"git:github.com/a/b"],"skills":["-./skip"]}`)
	r_w(fmt.tprintf("%s/package.json", kit), `{"name":"kit","pi":{"extensions":["./extensions/a/index.ts"],"skills":["./agents"]}}`)
	r_w(fmt.tprintf("%s/AGENTS.md", ad), "# all\n")
	r_w(fmt.tprintf("%s/auth.json", ad), "{}")
	r_w(fmt.tprintf("%s/code/AGENTS.md", base), "# code\n")
	r_w(fmt.tprintf("%s/.pi/settings.json", proj), `{}`)
	os.symlink(fmt.tprintf("%s/elsewhere/s1", base), fmt.tprintf("%s/skills/s1", ad))
	core.tk_env(t, "PI_CODING_AGENT_DIR", ad)

	core.reload_build({proj})
	src := core.reload_sources_for_test()
	for pair in ([]struct{ k, sc: string }{
		{fmt.tprintf("%s/settings.json", ad), ""}, {fmt.tprintf("%s/AGENTS.md", ad), ""}, {fmt.tprintf("%s/extensions/", ad), ""},
		{fmt.tprintf("%s/elsewhere/s1/", base), ""}, {fmt.tprintf("%s/package.json", kit), ""}, {fmt.tprintf("%s/extensions/", kit), ""},
		{fmt.tprintf("%s/agents/", kit), ""}, {fmt.tprintf("%s/.pi/settings.json", proj), proj}, {fmt.tprintf("%s/.pi/prompts/", proj), proj},
		{fmt.tprintf("%s/code/AGENTS.md", base), fmt.tprintf("%s/code", base)}, {fmt.tprintf("%s/AGENTS.md", proj), proj},
	}) {
		v, ok := src[pair.k]
		testing.expectf(t, ok && v == pair.sc, "source %s -> %q (want %q)", pair.k, v, pair.sc)
	}
	for k, _ in src do testing.expectf(t, !strings.contains(k, "auth.json") && !strings.contains(k, "/sessions") && !strings.has_prefix(k, "npm:"), "never watched: %s", k)

	// 0600 extension & prompt reload; .env & 0600 secret.json & unrelated ignored
	mk600 :: proc(p, txt: string) { r_w(p, txt); posix.chmod(strings.clone_to_cstring(p, context.temp_allocator), {.IRUSR, .IWUSR}) }
	env_p := fmt.tprintf("%s/extensions/x/.env", ad)
	sec_p := fmt.tprintf("%s/extensions/secret.json", ad)
	mk600(env_p, "K=v"); mk600(sec_p, "{}")
	core.reload_fs_event(env_p); core.reload_fs_event(sec_p); core.reload_fs_event(fmt.tprintf("%s/unrelated.txt", base))
	testing.expect(t, !core.reload_flush(r_far()), "credentials & unrelated ignored")
	for rel in ([]string{"extensions/x/index.ts", "prompts/p.md"}) {
		p := fmt.tprintf("%s/%s", ad, rel)
		mk600(p, "x")
		core.reload_fs_event(p)
		testing.expect(t, core.reload_flush(r_far()) && slice.contains(state.reload.changed[:], p), rel)
	}
	kit_ext := fmt.tprintf("%s/extensions/a/index.ts", kit)
	clear(&state.reload.changed)
	core.reload_fs_event(kit_ext)
	testing.expect(t, core.reload_flush(r_far()) && len(state.reload.changed) == 1 && state.reload.changed[0] == kit_ext, "local kit FSEvent")

	// Stat poll: pi-own settings keys ignored, theme change (0600) reloads, parent AGENTS & new .pi/extensions noticed
	sp := fmt.tprintf("%s/settings.json", ad)
	posix.chmod(strings.clone_to_cstring(sp, context.temp_allocator), {.IRUSR, .IWUSR})
	state.open_sessions[0].cwd = proj
	core.reload_poll()
	testing.expect(t, !core.reload_flush(r_far()), "poll baseline")
	r_w(sp, `{"lastChangelogVersion":"1.4.0","theme":"dark","defaultProvider":"x","defaultModel":"b","defaultThinkingLevel":"high","modelThinkingLevels":{"x/b":"low"},"deviceId":"d","packages":["npm:pi-x@1",{"source":"../../../kit"},"git:github.com/a/b"],"skills":["-./skip"]}`)
	core.reload_poll()
	testing.expect(t, !core.reload_flush(r_far()), "pi-own keys silent")
	r_w(sp, `{"lastChangelogVersion":"1.4.0","theme":"light","defaultModel":"b","packages":["npm:pi-x@1",{"source":"../../../kit"},"git:github.com/a/b"],"skills":["-./skip"]}`)
	core.reload_poll()
	testing.expect(t, core.reload_flush(r_far()) && slice.contains(state.reload.changed[:], sp), "0600 settings theme change reloads")
	r_w(fmt.tprintf("%s/code/AGENTS.md", base), "# code longer\n")
	core.reload_poll()
	testing.expect(t, core.reload_flush(r_far()) && slice.contains(state.reload.changed[:], fmt.tprintf("%s/code/AGENTS.md", base)), "parent AGENTS poll")
	os.make_directory_all(fmt.tprintf("%s/.pi/extensions", proj))
	core.reload_poll()
	testing.expect(t, core.reload_flush(r_far()), "new .pi/extensions noticed")
	core.reload_poll()
	_, has_ext := core.reload_sources_for_test()[fmt.tprintf("%s/.pi/extensions/", proj)]
	testing.expect(t, has_ext && slice.contains(core.reload_watch_dirs(), fmt.tprintf("%s/.pi/extensions", proj)), "new dir handed to FSEvents")
	reload_state_check(t)
}

// 3. Pi reload dispatch: idle/busy/blocked/no-bridge counts, blocker confirmation, bridge retry,
//    Later dismiss, double-kick idempotence, and Control vs Script caller authority.
@(test)
pi_reload_dispatch_idempotence_and_callers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ids := r_reset(t, "idle", "busy", "shells", "nobridge")
	idle, busy, shells, nob := ids[0], ids[1], ids[2], ids[3]
	r_status(busy, .Working)
	r_status(shells, .Idle, blockers = {"shell sh1: npm test", "subagent review"})
	r_tab(nob).agent = .Unknown
	r_changed("/home/.pi/agent/settings.json")
	testing.expect_value(t, core.reload_counts(false), core.Reload_Counts{idle = 1, busy = 2, no_bridge = 1})
	msg, can := core.reload_message(false)
	testing.expect(t, msg == "pi settings changed — Reload 1 idle tab · 2 busy when idle" && can && core.reload_bar_shows(), msg)

	// The work bar must reach the window even with a shell selected; its details stay local.
	tabs, _ := core.ui_view_json(state, "tabs", {})
	for part in ([]string{msg, "/home/.pi/agent/settings.json", "background work: shell sh1: npm test", "no status from its bridge"}) do testing.expect(t, strings.contains(tabs, part), part)
	for scope in ([]core.Ui_View_Scope{{web = true}, {hub = true}}) {
		other, _ := core.ui_view_json(state, "tabs", scope)
		testing.expect(t, !strings.contains(other, "/home/.pi/agent/settings.json") && !strings.contains(other, "shell sh1: npm test"))
	}

	// Blocker confirmation -> idle sent, busy & shells queued
	r := core.run_command(core.Pi_Reload_All{only_changed = true}, R_UI)
	testing.expect(t, r.error == "needs_confirmation" && strings.has_prefix(r.confirm_summary, "Reload 3 pi tabs? Background work that a reload would stop: /tmp/shells (shell sh1: npm test; +1)."), r.confirm_summary)
	testing.expect(t, r_tab(idle).reload.queued == .None && r_tab(idle).reload.step == .None, "no action before confirm")
	r = core.run_command(core.Pi_Reload_All{only_changed = true, confirm = r.confirm_token}, R_UI)
	testing.expect(t, r.ok && r.data == fmt.tprintf(`{{"reloading":[%d],"queued":[%d,%d],"no_bridge":[%d]}}`, idle, busy, shells, nob), r.data)
	testing.expect(t, r_tab(idle).reload.step == .Reload_Kicked && r_tab(busy).reload.queued == .Reload && r_tab(shells).reload.note == "waits for shell sh1: npm test" && r_tab(nob).reload.queued == .None, "queued states")
	msg, can = core.reload_message(false)
	testing.expect(t, msg == "Reloading pi — 2 tabs wait until idle" && !can, msg)

	// Double-kick idempotence: status + stray Reload_Kick before/during/after send at most 1 request
	r_status(idle, .Idle)
	core.inbox_drain()
	testing.expect(t, len(r_sends) == 1 && r_sends[0].tab_id == idle && r_tab(idle).reload.step == .Reload_Sent, "single send")
	core.run_command(core.Reload_Kick{tab_id = idle})
	r_status(idle, .Idle)
	core.inbox_drain()
	testing.expect_value(t, len(r_sends), 1)
	core.run_command(core.Bridge_Done{request_id = r_sends[0].request_id, ok = true})
	testing.expect(t, !r_tab(idle).reload.stale && r_tab(idle).reload.note == "reloaded", "idle reloaded")
	core.run_command(core.Reload_Kick{tab_id = idle})
	core.inbox_drain()
	testing.expect_value(t, len(r_sends), 1)

	// Busy goes idle -> bridge rejects "not idle" -> stays queued; shells unblock -> reload succeeds
	r_status(busy, .Idle)
	core.inbox_drain()
	testing.expect_value(t, len(r_sends), 2)
	core.run_command(core.Bridge_Done{request_id = r_sends[1].request_id, ok = false, error = "not idle: agent working"})
	testing.expect(t, r_tab(busy).reload.queued == .Reload && r_tab(busy).reload.stale, "re-queued on busy")
	r_status(shells, .Idle, blockers = {"shell sh1: npm test"})
	testing.expect_value(t, r_tab(shells).reload.queued, core.Reload_Op.Reload)
	r_status(shells, .Idle)
	core.inbox_drain()
	testing.expect_value(t, len(r_sends), 3)
	core.run_command(core.Bridge_Done{request_id = r_sends[2].request_id, ok = true})
	testing.expect(t, !r_tab(shells).reload.stale, "shells reloaded")

	// Later hides bar & drops queue; next change re-shows; no-blocker reload executes without confirm
	core.run_command(core.Pi_Reload_Later{}, R_UI)
	testing.expect(t, r_tab(busy).reload.queued == .None && !core.reload_bar_shows(), "Later dropped queue")
	r_changed("/home/.pi/agent/extensions/x.ts")
	r_status(busy, .Idle)
	testing.expect(t, core.reload_bar_shows() && core.run_command(core.Pi_Reload_All{only_changed = true}, R_UI).ok, "immediate reload without blockers")

	// Caller authority: Control always user-confirmed even under Auto; Script obeys Auto; single Pi_Reload names blockers
	cids := r_reset(t, "alpha", "beta")
	core.run_command(core.Set_Confirm_Policy{caller = .Control, class = .Session_Restart, mode = .Auto}, R_UI)
	rc := core.run_command(core.Pi_Reload_All{}, core.Caller{kind = .Control, tab_id = cids[1]})
	testing.expect(t, rc.error == "needs_confirmation" && rc.confirm_by_user && rc.confirm_token == "" && rc.confirm_summary == "A script asks: reload 1 pi tab?", rc.confirm_summary)
	core.run_command(core.Set_Confirm_Policy{caller = .Script, class = .Session_Restart, mode = .Auto}, R_UI)
	testing.expect(t, core.run_command(core.Pi_Reload_All{}, {kind = .Script}).ok && r_tab(cids[0]).reload.step == .Reload_Kicked, "script auto")
	r_status(cids[0], .Idle, blockers = {"shell sh1: npm test"})
	rp := core.run_command(core.Pi_Reload{tab_id = cids[0]}, R_UI)
	testing.expect(t, strings.has_suffix(rp.confirm_summary, "Background work stops: shell sh1: npm test."), rp.confirm_summary)
}

// 4. Pi version drift, Pi_Wait_Idle handoff (timeout re-queues without killing -> idle restarts
//    only after old PID exits), missing session_file refusal, and DECKHAND_PI_PACKAGE reprobe.
@(test)
pi_reload_version_drift_and_reprobe :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ids := r_reset(t, "alpha", "beta")
	dir := core.tk_dir(t, "pd-reload-ver")
	delete(state.open_sessions[0].cwd)
	state.open_sessions[0].cwd = strings.clone(core.tk_dir(t, "pd-reload-alpha"))
	r_stop_children(t)
	pkg := fmt.tprintf("%s/package.json", dir)
	r_w(pkg, `{"name":"pi","version":"1.0.0"}`)
	core.tk_env(t, "DECKHAND_PI_PACKAGE", pkg)
	core.tk_env(t, "PI_CODING_AGENT_DIR", fmt.tprintf("%s/agent", dir))
	testing.expect_value(t, core.pkg_version(pkg), "1.0.0")

	core.reload_tick()
	testing.expect(t, state.reload.pi_version == "1.0.0" && r_tab(ids[0]).reload.version == "1.0.0" && !core.restart_bar_shows(), "initial version")
	r_w(pkg, `{"name":"pi","version":"1.10.0"}`)
	core.reload_poll()
	testing.expect(t, core.reload_flush(r_far()) && state.reload.pi_version == "1.10.0" && core.reload_outdated(r_tab(ids[0])) && core.restart_bar_shows(), "version drift")
	r_status(ids[1], .Working)
	msg, can := core.reload_message(true)
	testing.expect(t, msg == "pi updated to 1.10.0 — Restart 1 idle tab · 1 busy when idle" && can, msg)
	tabs, _ := core.ui_view_json(state, "tabs", {})
	testing.expect(t, strings.contains(tabs, msg) && strings.contains(tabs, "idle, on pi 1.0.0"), "the work bar names the update and the affected tab's current version")

	// New tab picks up new version
	s := core.Open_Session{id = core.new_id(), cwd = "/tmp/gamma"}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, status = .Running, agent = .Idle})
	append(&state.open_sessions, s)
	core.reload_tick()
	testing.expect(t, r_tab(s.tabs[0].id).reload.version == "1.10.0" && !core.reload_outdated(r_tab(s.tabs[0].id)), "new tab current")

	// Pi_Wait_Idle timeout -> stays running & queued; second ok -> stops old, waits for exit, restarts
	sf := fmt.tprintf("%s/session.jsonl", dir)
	r_w(sf, "{}\n")
	state.open_sessions[0].session_file = strings.clone(sf)
	old_tm := r_term(ids[0])
	old_pid := old_tm.pty.pid
	r := core.run_command(core.Pi_Restart_Updated{}, R_UI)
	testing.expect(t, r.ok && r.data == fmt.tprintf(`{{"restarting":[%d],"queued":[%d],"no_bridge":[]}}`, ids[0], ids[1]), r.data)
	core.inbox_drain()
	a := r_tab(ids[0])
	w, is_w := r_sends[0].cmd.(core.Pi_Wait_Idle)
	testing.expect(t, len(r_sends) == 1 && is_w && w.tab_id == ids[0] && w.timeout_ms > 0 && core.term_of(a.id) == old_tm, "asked wait_idle")
	core.run_command(core.Bridge_Done{request_id = r_sends[0].request_id, ok = false, error = "timeout"})
	testing.expect(t, core.term_of(a.id) == old_tm && a.status == .Running && a.reload.queued == .Restart, "timeout preserves process")
	r_status(ids[0], .Idle)
	core.inbox_drain()
	testing.expect_value(t, len(r_sends), 2)
	core.run_command(core.Bridge_Done{request_id = r_sends[1].request_id, ok = true})
	testing.expect(t, core.term_of(a.id) == nil && a.status != .Running, "old stopped before respawn")
	for _ in 0 ..< 300 {
		core.pty_reap()
		core.reload_tick()
		if a.status == .Running do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, a.status == .Running && core.term_of(a.id) != nil && core.term_of(a.id).pty.pid != old_pid && posix.kill(posix.pid_t(old_pid), .NONE) != .OK, "restarted after exit")
	testing.expect(t, a.agent == .Unknown && a.reload.version == "1.10.0" && a.reload.note == "restarted on pi 1.10.0", a.reload.note)

	// Missing session_file refuses cleanly without bridge ask; Later hides bar
	r_status(ids[1], .Idle)
	core.inbox_drain()
	testing.expect(t, r_tab(ids[1]).reload.note == "not restarted: pi has not reported its session file" && r_tab(ids[1]).reload.queued == .None && len(r_sends) == 2, "no session_file")
	core.run_command(core.Pi_Reload_Later{restart = true}, R_UI)
	testing.expect(t, !core.restart_bar_shows(), "Later hides restart bar")

	// Reprobe when DECKHAND_PI_PACKAGE moves
	pkg2 := fmt.tprintf("%s/b.json", dir)
	r_w(pkg2, `{"version":"2.0.0"}`)
	os.set_env("DECKHAND_PI_PACKAGE", pkg2)
	core.reload_pending_add("/x/settings.json", "")
	testing.expect(t, core.reload_flush(r_far()))
	core.reload_tick()
	testing.expect(t, core.reload_flush(r_far()) && state.reload.pi_version == "2.0.0", "reprobed 2.0.0")
}

// 5. Claude reload classify matrix (30 paths), watched sources + #keys + poll, enabledPlugins
//    key-order & broken-JSON invariants, and settings_after_save (live, global, nested rules).
@(test)
claude_reload_classify_sources_and_save :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r_reset(t)
	base, cfg, proj := cr_env(t, "cls")
	home := fmt.tprintf("%s/home", base)
	plugin := os.get_env("DECKHAND_CLAUDE_PLUGIN", context.temp_allocator)
	C :: core.Claude_File_Class
	for c in ([]struct{ p: string, want: C }{
		// Live
		{fmt.tprintf("%s/settings.json", cfg), .Live}, {fmt.tprintf("%s/keybindings.json", cfg), .Live},
		{fmt.tprintf("%s/skills/s1/SKILL.md", cfg), .Live}, {fmt.tprintf("%s/agents/a.md", cfg), .Live},
		{fmt.tprintf("%s/.claude/settings.json", proj), .Live}, {fmt.tprintf("%s/.claude/settings.local.json", proj), .Live},
		{fmt.tprintf("%s/.claude/skills/x/SKILL.md", proj), .Live}, {fmt.tprintf("%s/.claude/agents/x.md", proj), .Live},
		// Restart
		{fmt.tprintf("%s/CLAUDE.md", cfg), .Restart}, {fmt.tprintf("%s/rules/r.md", cfg), .Restart},
		{fmt.tprintf("%s/output-styles/s.md", cfg), .Restart}, {fmt.tprintf("%s/commands/c.md", cfg), .Restart},
		{fmt.tprintf("%s/CLAUDE.md", proj), .Restart}, {fmt.tprintf("%s/CLAUDE.local.md", proj), .Restart},
		{fmt.tprintf("%s/.claude/CLAUDE.md", proj), .Restart}, {fmt.tprintf("%s/.claude/rules/r.md", proj), .Restart},
		{fmt.tprintf("%s/.claude/commands/c.md", proj), .Restart}, {fmt.tprintf("%s/.mcp.json", proj), .Restart},
		{fmt.tprintf("%s/code/CLAUDE.md", base), .Restart}, {fmt.tprintf("%s/hooks/hooks.json", plugin), .Restart},
		// Ignored
		{fmt.tprintf("%s/.credentials.json", cfg), .Ignored}, {fmt.tprintf("%s/.claude.json", cfg), .Ignored},
		{fmt.tprintf("%s/.claude.json", home), .Ignored}, {fmt.tprintf("%s/projects/-p/s.jsonl", cfg), .Ignored},
		{fmt.tprintf("%s/history.jsonl", cfg), .Ignored}, {fmt.tprintf("%s/sessions/1.json", cfg), .Ignored},
		{fmt.tprintf("%s/plugins/installed_plugins.json", cfg), .Ignored}, {fmt.tprintf("%s/src/main.go", proj), .Ignored},
		{fmt.tprintf("%s/.env", proj), .Ignored},
	}) {
		testing.expectf(t, core.claude_file_class(c.p) == c.want, "%s -> %v (want %v)", c.p, core.claude_file_class(c.p), c.want)
	}

	// Watched sources map + never-watched exclusions
	for f in ([]string{"CLAUDE.md", "settings.json", "keybindings.json", ".credentials.json", "history.jsonl", "projects/-p/s.jsonl"}) do r_w(fmt.tprintf("%s/%s", cfg, f), "{}")
	r_w(fmt.tprintf("%s/.claude.json", home), "{}")
	r_w(fmt.tprintf("%s/code/CLAUDE.md", base), "# code\n")
	r_w(fmt.tprintf("%s/.mcp.json", proj), "{}")
	core.claude_reload_build({proj})
	src := core.claude_reload_sources_for_test()
	for pair in ([]struct{ k, sc: string }{
		{fmt.tprintf("%s/CLAUDE.md", cfg), ""}, {fmt.tprintf("%s/rules/", cfg), ""}, {fmt.tprintf("%s/output-styles/", cfg), ""},
		{fmt.tprintf("%s/commands/", cfg), ""}, {fmt.tprintf("%s/agents/", cfg), ""}, {fmt.tprintf("%s/hooks/hooks.json", plugin), ""},
		{fmt.tprintf("%s/code/CLAUDE.md", base), fmt.tprintf("%s/code", base)}, {fmt.tprintf("%s/CLAUDE.md", proj), proj},
		{fmt.tprintf("%s/CLAUDE.local.md", proj), proj}, {fmt.tprintf("%s/.mcp.json", proj), proj}, {fmt.tprintf("%s/.claude/commands/", proj), proj},
		{fmt.tprintf("%s/settings.json#keys", cfg), ""}, {fmt.tprintf("%s/.claude/settings.json#keys", proj), proj}, {fmt.tprintf("%s/.claude/settings.local.json#keys", proj), proj},
	}) {
		v, ok := src[pair.k]
		testing.expectf(t, ok && v == pair.sc, "claude src %s -> %q (want %q)", pair.k, v, pair.sc)
	}
	for k, _ in src {
		if strings.has_suffix(k, "settings.json#keys") || strings.has_suffix(k, "settings.local.json#keys") do continue
		for never in ([]string{"settings.json", "keybindings.json", ".credentials", ".claude.json", "/projects/-p", "history.jsonl", "/skills/s1", "#keys"}) {
			testing.expectf(t, !strings.contains(k, never), "never watched: %s", k)
		}
	}

	// settings_after_save before any Claude tab exists: live silent, global CLAUDE.md shows info bar
	core.settings_after_save(0, fmt.tprintf("%s/settings.json", cfg))
	core.claude_reload_flush(r_far())
	testing.expect(t, len(state.reload.claude.changed) == 0 && !core.claude_bar_shows(false), "live save silent")
	core.settings_after_save(0, fmt.tprintf("%s/CLAUDE.md", cfg))
	core.claude_reload_flush(r_far())
	msg, can := core.claude_reload_message(false)
	testing.expect(t, state.reload.claude.from_save && core.claude_bar_shows(false) && msg == "Claude Code settings changed — new Claude tabs use it" && !can, msg)

	// Running Claude tab: commands poll, enabledPlugins (key order, broken JSON, local, note_save), nested rules save
	core.claude_reload_watch_reset()
	user := fmt.tprintf("%s/settings.json", cfg)
	local := fmt.tprintf("%s/.claude/settings.local.json", proj)
	r_w(user, `{"model":"x","enabledPlugins":{"a@m":true}}`)
	r_w(local, `{}`)
	sess := cr_session(proj)
	id := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
	if !testing.expect(t, id != 0, "claude tab") do return
	core.claude_reload_tick()
	core.claude_reload_poll_now()
	_, tb, _ := core.find_tab(id)
	r_w(user, `{"model":"yy","enabledPlugins":{"a@m":true}}`)
	r_w(fmt.tprintf("%s/.claude/commands/c.md", proj), "do it\n")
	core.claude_reload_poll_now()
	testing.expect(t, len(state.reload.claude.changed) == 1 && slice.contains(state.reload.claude.changed[:], fmt.tprintf("%s/.claude/commands", proj)) && tb.reload.stale && core.claude_bar_shows(false) && !core.reload_bar_shows(), "commands poll shows Claude bar only")

	// enabledPlugins diff, key-order invariance, broken JSON ignored, local settings, note_save
	core.run_command(core.Claude_Reload_Later{})
	tb.reload.stale = false
	r_w(user, `{"model":"yy","enabledPlugins":{"a@m":false}}`)
	core.claude_reload_poll_now()
	testing.expect(t, tb.reload.stale && slice.contains(state.reload.claude.changed[:], user), "enabledPlugins changed")
	core.run_command(core.Claude_Reload_Later{})
	tb.reload.stale = false
	r_w(user, `{"enabledPlugins":{"a@m":false},"model":"yy"}`)
	core.claude_reload_poll_now()
	testing.expect(t, !tb.reload.stale, "key reorder invariant")
	r_w(user, `{"enabledPlugins":{"a@m":tru`)
	core.claude_reload_poll_now()
	testing.expect(t, !tb.reload.stale, "broken JSON ignored")
	r_w(local, `{"enabledPlugins":{"b@m":true}}`)
	core.claude_reload_poll_now()
	testing.expect(t, tb.reload.stale && slice.contains(state.reload.claude.changed[:], local), "local enabledPlugins")
	core.run_command(core.Claude_Reload_Later{})
	tb.reload.stale = false
	r_w(user, `{"enabledPlugins":{"a@m":false},"model":"zzz"}`)
	core.claude_reload_note_save(user)
	testing.expect_value(t, core.claude_reload_pending_count(), 0)
	r_w(user, `{"enabledPlugins":{"a@m":true},"model":"zzz"}`)
	core.claude_reload_note_save(user)
	testing.expect_value(t, core.claude_reload_pending_count(), 1)
	core.claude_reload_flush()
	testing.expect(t, tb.reload.stale, "note_save flushed")

	// Nested .claude/rules/sub/x.md save reaches project tab
	tb.reload.stale = false
	os.make_directory_all(fmt.tprintf("%s/.claude/rules/sub", proj))
	nested := fmt.tprintf("%s/.claude/rules/sub/x.md", proj)
	r_w(nested, "# rule\n")
	core.settings_after_save(0, nested)
	core.claude_reload_flush(r_far())
	testing.expect(t, tb.reload.stale, "nested rules save")
	reload_state_check(t)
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

// 7. Claude binary version detection (all install layouts, never executed) + relink update restart,
//    and silent subagent hold + Restart anyway (desktop bar & web_bars_json).
@(test)
claude_reload_version_and_silent_subagent :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r_reset(t)
	when core.TEST_HOOKS { defer core.claude_agents_clock_skew = 0 }
	base, cfg, proj := cr_env(t, "ver")
	ran := fmt.tprintf("%s/ran", base)
	fake := fmt.tprintf("#!/bin/sh\ntouch '%s'\n", ran)
	vers := fmt.tprintf("%s/home/.local/share/claude/versions", base)
	os.make_directory_all(vers)
	for v in ([]string{"2.1.300", "2.1.301"}) {
		p := fmt.tprintf("%s/%s", vers, v)
		r_w(p, fake); os.change_mode(p, os.perm_number(0o755))
	}
	bin := fmt.tprintf("%s/home/.local/bin", base)
	os.make_directory_all(bin)
	link := fmt.tprintf("%s/claude", bin)
	os.symlink(fmt.tprintf("%s/2.1.300", vers), link)
	cask := fmt.tprintf("%s/Caskroom/claude-code/2.1.299", base)
	latest := fmt.tprintf("%s/Caskroom/claude-code@latest/2.1.301", base)
	npm := fmt.tprintf("%s/lib/node_modules/@anthropic-ai/claude-code", base)
	for d in ([]string{cask, latest, npm}) do os.make_directory_all(d)
	r_w(fmt.tprintf("%s/claude", cask), fake)
	r_w(fmt.tprintf("%s/claude", latest), fake)
	r_w(fmt.tprintf("%s/cli.js", npm), fake)
	r_w(fmt.tprintf("%s/package.json", npm), `{"name":"@anthropic-ai/claude-code","version":"2.1.250"}`)
	os.symlink(fmt.tprintf("%s/cli.js", npm), fmt.tprintf("%s/npm-claude", base))
	other_bin := fmt.tprintf("%s/other-claude", base)
	r_w(other_bin, fake)

	for c in ([]struct{ p, lbl, pref: string }{
		{link, "2.1.300", "2.1.300"}, {fmt.tprintf("%s/claude", cask), "2.1.299", ""},
		{fmt.tprintf("%s/claude", latest), "2.1.301", ""}, {fmt.tprintf("%s/npm-claude", base), "2.1.250", ""},
		{other_bin, "", "build:"}, {fmt.tprintf("%s/missing", base), "", ""},
	}) {
		lbl, ident := core.claude_version_of(c.p)
		testing.expectf(t, lbl == c.lbl && (c.pref == "" || strings.has_prefix(ident, c.pref)), "%s -> (%q,%q)", c.p, lbl, ident)
	}
	testing.expect_value(t, core.claude_binary_path(), "")
	os.set_env("DECKHAND_CLAUDE_BIN", link)
	testing.expect_value(t, core.claude_binary_path(), link)

	// Relink version drift + Later + confirmed update restart
	args := fmt.tprintf("%s/args", base)
	os.set_env("DECKHAND_CLAUDE_CMD", cr_args_cmd(args))
	sess := cr_session(proj)
	id := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--plugin-dir"), "id initial spawn wrote args")
	os.remove(args)
	other := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, R_UI).created_id
	testing.expect(t, cr_has(args, "--plugin-dir"), "other initial spawn wrote args")
	cr_report(id, "0c1a0de0-aaaa-4222-8333-444455556663", "idle")
	cr_report(other, "0c1a0de0-aaaa-4222-8333-444455556672", "submitted")
	core.claude_reload_tick(); core.claude_reload_poll_now(); core.claude_reload_tick()
	_, tb, _ := core.find_tab(id)
	testing.expect(t, state.reload.claude.version == "2.1.300" && tb.reload.version == "2.1.300" && !core.claude_bar_shows(true), "initial version")
	os.remove(link); os.symlink(fmt.tprintf("%s/2.1.301", vers), link)
	core.claude_reload_poll_now()
	msg, can := core.claude_reload_message(true)
	testing.expect(t, state.reload.claude.version == "2.1.301" && core.claude_reload_outdated(tb) && strings.has_prefix(msg, "Claude Code updated to 2.1.301") && can, msg)
	core.run_command(core.Claude_Reload_Later{update = true})
	testing.expect(t, !core.claude_bar_shows(true), "Later hides update")
	state.reload.claude.update_dismissed = false
	ru := core.run_command(core.Claude_Restart_Changed{update = true}, R_UI)
	os.remove(args)
	testing.expect(t, core.run_command(core.Claude_Restart_Changed{update = true, confirm = ru.confirm_token}, R_UI).ok)
	testing.expect(t, cr_running_again(id) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556663"))
	core.claude_reload_tick()
	_, tb, _ = core.find_tab(id)
	testing.expect(t, tb.reload.version == "2.1.301" && !os.exists(ran), "updated without running binary")

	// Silent subagent hold + Restart anyway (desktop bar + web_bars_json + independent sibling restart)
	cr_report(id, "0c1a0de0-aaaa-4222-8333-444455556663", "idle")
	testing.expect(t, core.run_command(core.Claude_Subagent{tab_id = id, event = "start", agent_id = "a1", agent_type = "general-purpose"}, CR_SCRIPT).ok)
	core.claude_reload_tick()
	core.run_command(core.Claude_Reload_Watch{paths = {fmt.tprintf("%s/CLAUDE.md", cfg)}, scopes = {""}})
	rc := core.run_command(core.Claude_Restart_Changed{}, R_UI)
	testing.expect(t, core.run_command(core.Claude_Restart_Changed{confirm = rc.confirm_token}, R_UI).ok)
	testing.expect_value(t, core.run_command(core.Claude_Restart_Anyway{tab_id = id}, R_UI).error, "this tab's restart waits until it is idle (a subagent runs)")
	ts, _ := core.claude_reload_silent_tab(false)
	testing.expect(t, ts == nil && !strings.contains(core.web_bars_json(), "claude_restart_anyway"), "not stale yet")
	when core.TEST_HOOKS { core.claude_agents_clock_skew = core.CLAUDE_AGENT_STALE + 5 * time.Minute }
	core.claude_reload_tick()
	_, tb, _ = core.find_tab(id)
	why: string
	ts, why = core.claude_reload_silent_tab(false)
	wb := core.web_bars_json()
	testing.expect(t, tb.status == .Running && tb.reload.queued == .Restart && ts != nil && ts.id == id && why == "a subagent silent for 2h 05m", why)
	testing.expect(t, strings.contains(wb, fmt.tprintf(`{{"label":"Restart anyway","command":{{"type":"claude_restart_anyway","tab_id":%d}}}}`, id)) && strings.contains(wb, ": a subagent silent for 2h 05m") && core.web_may_run("claude_restart_anyway", core.command_spec("claude_restart_anyway").who), wb)
	R_WEB :: core.Caller{kind = .UI, web = true}
	rw := core.run_command(core.Claude_Restart_Anyway{tab_id = id}, R_WEB)
	testing.expect(t, rw.error == "needs_confirmation" && rw.confirm_token != "" && core.run_command(core.Cancel_Confirmation{token = rw.confirm_token}, R_WEB).ok, "web confirm & cancel")
	// Sibling restarts independently when idle; confirmed Restart anyway restarts held tab
	os.remove(args)
	core.run_command(core.Claude_Turn_Report{tab_id = other, state = "idle"}, CR_SCRIPT)
	core.claude_reload_tick()
	testing.expect(t, cr_running_again(other) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556672") && tb.reload.queued == .Restart, "sibling independent")
	ra := core.run_command(core.Claude_Restart_Anyway{tab_id = id}, R_UI)
	testing.expect(t, ra.error == "needs_confirmation" && strings.contains(ra.confirm_summary, "may still be working"), ra.confirm_summary)
	os.remove(args)
	testing.expect(t, core.run_command(core.Claude_Restart_Anyway{tab_id = id, confirm = ra.confirm_token}, R_UI).ok)
	testing.expect(t, cr_running_again(id) && cr_has(args, "--resume\n0c1a0de0-aaaa-4222-8333-444455556663") && r_tab(id).reload.queued == .None, "restarted anyway")
}
