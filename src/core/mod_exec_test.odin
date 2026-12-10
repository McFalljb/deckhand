package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

// mod.exec.done events the tests saw (heap copies).
@(private = "file")
exec_events: [dynamic]Mod_Exec_Done_Event

@(private = "file")
exec_e2e_args: string

@(private = "file")
exec_test_setup :: proc(tag: string, no_spawn := true) -> (dir: string, old_hook: proc(ev: Event)) {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	dir = fmt.tprintf("%s/dh-modexec-%s-%d-%d", base, tag, posix.getpid(), time.now()._nsec % 1_000_000_000)
	_ = os.make_directory_all(dir, {.Read_User, .Write_User, .Execute_User})
	ledger_reset(dir)
	mod_host_reset(dir, no_spawn = no_spawn)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = .Free
	mod_exec_kill_grace = 200 * time.Millisecond
	exec_events = make([dynamic]Mod_Exec_Done_Event, runtime.heap_allocator())
	old_hook = window.test_event
	window.test_event = proc(ev: Event) {
		if e, ok := ev.(Mod_Exec_Done_Event); ok {
			h := runtime.heap_allocator()
			c := e
			c.mod_id = strings.clone(e.mod_id, h)
			c.command = strings.clone(e.command, h)
			c.cwd = strings.clone(e.cwd, h)
			c.error = strings.clone(e.error, h)
			c.stdout = strings.clone(e.stdout, h)
			c.stderr = strings.clone(e.stderr, h)
			append(&exec_events, c)
		}
		// what a mod's callback sent back (mod_exec_e2e_real_host)
		if ce, ok := ev.(Command_Event); ok {
			if mc, is_mc := ce.command.(Mod_Command); is_mc && mc.cmd_type == "mod.e2e_exec.got" {
				delete(exec_e2e_args, runtime.heap_allocator())
				exec_e2e_args = strings.clone(mc.args, runtime.heap_allocator())
			}
		}
	}
	return
}

@(private = "file")
exec_test_teardown :: proc(old_hook: proc(ev: Event)) {
	mod_host_reset()
	window.test_event = old_hook
	mod_exec_kill_grace = 2 * time.Second
	h := runtime.heap_allocator()
	for e in exec_events {
		delete(e.mod_id, h)
		delete(e.command, h)
		delete(e.cwd, h)
		delete(e.error, h)
		delete(e.stdout, h)
		delete(e.stderr, h)
	}
	delete(exec_events)
	exec_events = nil
	for &n in state.notices.items do notice_free(&n)
	delete(state.notices.items)
	state.notices = {}
}

// A user-made mod with exec, approved and running; its live token's caller. Loading a mod
// restarts every mod host (new tokens): make the mods first, then take their callers.
@(private = "file")
exec_test_mod :: proc(t: ^testing.T, id: string, caps := `["display", "exec"]`) -> Caller {
	toml := fmt.tprintf("id = \"%s\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = %s\n", id, caps)
	r := run_command(Mod_Propose{id = id, manifest_toml = toml, init_lua = "deck.log('hi')\n"}, {kind = .UI})
	testing.expectf(t, r.ok && strings.contains(r.data, `"status":"loaded"`), "local user exec mod loads: %v %s", r.ok, r.data)
	return exec_test_caller(t, id)
}

@(private = "file")
exec_test_caller :: proc(t: ^testing.T, id: string) -> Caller {
	tid, ok := socket_mod_token_id_for_test(id)
	testing.expect(t, ok && tid != 0, "the loaded mod has a token")
	caps_live, _ := socket_mod_token_live(tid)
	return Caller{kind = .Mod, mod_id = id, mod_caps = caps_live, mod_token_id = tid}
}

@(private = "file")
exec_id_of :: proc(r: Result) -> u64 {
	s := json_path(r.data, "exec_id")
	n, _ := strconv.parse_u64(s)
	return n
}

// Ticks until exec id has reported (or ms pass); the event, or nil.
@(private = "file")
exec_wait :: proc(id: u64, ms := 10_000) -> ^Mod_Exec_Done_Event {
	start := time.tick_now()
	for time.tick_since(start) < time.Duration(ms) * time.Millisecond {
		mod_exec_tick()
		for &e in exec_events do if e.exec_id == id do return &e
		time.sleep(10 * time.Millisecond)
	}
	return nil
}

@(private = "file")
exec_pid_alive :: proc(pid: int) -> bool {
	if pid <= 0 do return false
	return posix.kill(posix.pid_t(pid), posix.Signal(0)) == .OK
}

@(test)
mod_exec_cap_map_and_policy :: proc(t: ^testing.T) {
	_, old := exec_test_setup("policy")
	defer exec_test_teardown(old)

	testing.expect_value(t, MOD_CAP_NAMES[.Exec], "exec")
	c, ok := mod_cap_from_name("exec")
	testing.expect(t, ok && c == .Exec)
	testing.expect(t, .Exec in MOD_CAPS_ALL)
	for name in ([]string{"mod_exec", "mod_exec_status", "mod_exec_cancel"}) {
		spec := command_spec(name)
		testing.expectf(t, spec != nil, "%s in the command table", name)
		cap, allowed := mod_cap_for_command(name, spec.who)
		testing.expectf(t, allowed && cap == .Exec, "%s needs exec", name)
	}
	// run_process (and every other cap) is not exec: already-approved mods gain nothing
	no_exec := Caller{kind = .Mod, mod_id = "x", mod_caps = MOD_CAPS_ALL - {.Exec}}
	testing.expect(t, !caller_may(no_exec, Mod_Exec{argv = {"/usr/bin/true"}}), "a mod without exec cannot mod_exec")
	testing.expect(t, caller_may(Caller{kind = .Mod, mod_id = "x", mod_caps = {.Exec}}, Mod_Exec{argv = {"/usr/bin/true"}}))
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}}, Caller{kind = .Control}).ok, "control cannot mod_exec")
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}}, Caller{kind = .Script}).ok, "script cannot mod_exec")
	testing.expect_value(t, mod_cap_warning([]string{"display"}, []string{"display", "exec"}), "Can run any command on this Mac")
	testing.expect_value(t, mod_cap_warning([]string{"display", "run_process"}), "")

	lua := "deck.log('hi')\n"
	exec_toml := "id = \"agent_exec\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"exec\"]\n"
	// Free dial: an agent's exec mod still waits for approval
	state.settings.dial_mods = .Free
	r1 := run_command(Mod_Propose{id = "agent_exec", manifest_toml = exec_toml, init_lua = lua}, {kind = .Control})
	testing.expectf(t, r1.ok, "propose: %s", r1.error)
	testing.expect(t, strings.contains(r1.data, `"status":"pending_approval"`), "Free still parks an exec mod")
	// approved by the user: loads, isolated
	r2 := run_command(Mod_Approve{id = "agent_exec"}, {kind = .UI})
	testing.expect(t, r2.ok && strings.contains(r2.data, `"status":"loaded"`) && strings.contains(r2.data, `"host_mode":"isolated"`), "approved exec mod runs isolated")
	approved_hash := mod_host.mods["agent_exec"].approved.hash
	// an update that keeps exec (new code, same caps): parked even under Free; the approved
	// version keeps running
	r3 := run_command(Mod_Propose{id = "agent_exec", manifest_toml = exec_toml, init_lua = "deck.log('changed')\n"}, {kind = .Control})
	testing.expectf(t, r3.ok && strings.contains(r3.data, `"status":"pending_approval"`), "an update keeping exec parks under Free: %s", r3.data)
	ae := mod_host.mods["agent_exec"]
	testing.expect(t, ae != nil && ae.has_candidate && ae.has_approved && ae.approved.hash == approved_hash, "the approved version stays")
	_, has_tok := socket_mod_token_id_for_test("agent_exec")
	testing.expect(t, has_tok && mod_should_run(ae), "and keeps running")
	// the user approves it: it loads
	r3b := run_command(Mod_Approve{id = "agent_exec"}, {kind = .UI})
	testing.expect(t, r3b.ok && strings.contains(r3b.data, `"status":"loaded"`), "approved update loads")
	// a disk reload of the very approved bytes loads as before
	testing.expect(t, mod_policy_accepts(&ae.approved, &ae.approved, .Agent), "the approved bytes themselves pass")

	// a loaded mod that gains exec on an update: parked, the approved version keeps running
	plain_toml := "id = \"gains_exec\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"run_process\"]\n"
	r4 := run_command(Mod_Propose{id = "gains_exec", manifest_toml = plain_toml, init_lua = lua}, {kind = .Control})
	testing.expect(t, r4.ok && strings.contains(r4.data, `"status":"loaded"`), "Free loads a run_process mod")
	gain_toml := "id = \"gains_exec\"\nversion = \"2.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"run_process\", \"exec\"]\n"
	r5 := run_command(Mod_Propose{id = "gains_exec", manifest_toml = gain_toml, init_lua = lua}, {kind = .Control})
	testing.expect(t, r5.ok && strings.contains(r5.data, `"status":"pending_approval"`), "gaining exec waits for approval even on Free")
	rec := mod_host.mods["gains_exec"]
	testing.expect(t, rec != nil && rec.has_approved && .Exec not_in rec.approved.manifest.capabilities, "the approved version (without exec) stays")

	// a local user's own mod loads as today
	exec_test_mod(t, "user_exec")
}

// A parked update of an exec mod is written to disk over the approved bytes (as for any parked
// mod). The approved version runs until the core restarts; after that the mod waits for the user's
// decision on the pending version and never loads those unapproved bytes.
@(test)
mod_exec_parked_update_waits_after_a_restart :: proc(t: ^testing.T) {
	dir, old := exec_test_setup("restart")
	defer exec_test_teardown(old)
	lua := "deck.log('v1')\n"
	toml := "id = \"agent_exec\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\", \"exec\"]\n"
	testing.expect(t, run_command(Mod_Propose{id = "agent_exec", manifest_toml = toml, init_lua = lua}, {kind = .Control}).ok)
	testing.expect(t, run_command(Mod_Approve{id = "agent_exec"}, {kind = .UI}).ok, "approved")
	r := run_command(Mod_Propose{id = "agent_exec", manifest_toml = toml, init_lua = "deck.log('v2 unapproved')\n"}, {kind = .Control})
	testing.expect(t, r.ok && strings.contains(r.data, `"status":"pending_approval"`), "the update parks")
	cand := strings.clone(mod_host.mods["agent_exec"].candidate.hash, context.temp_allocator)
	_, running := socket_mod_token_id_for_test("agent_exec")
	testing.expect(t, running, "the approved version runs until a restart")

	// restart: everything in memory goes; the scan reads the disk with the saved approved_hash
	mod_host_reset(dir, no_spawn = true)
	state.settings.mods_enabled = true
	state.settings.mods_paused = false
	state.settings.dial_mods = .Free
	mod_host_on_startup()
	rec := mod_host.mods["agent_exec"]
	testing.expect(t, rec != nil, "the mod is known")
	if rec == nil do return
	testing.expect_value(t, mod_status(rec), Mod_Status.Pending_Approval)
	testing.expect(t, rec.has_candidate && rec.candidate.hash == cand, "the pending version is the parked one")
	testing.expect(t, !rec.has_approved || rec.approved.hash != cand, "never approved by the restart")
	testing.expect(t, !mod_should_run(rec), "it does not run")
	_, tok := socket_mod_token_id_for_test("agent_exec")
	testing.expect(t, !tok, "no host, no token")
	caller := Caller{kind = .Mod, mod_id = "agent_exec", mod_caps = {.Exec}}
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}}, caller).ok, "it cannot exec")
	// the user approves it: it loads
	ra := run_command(Mod_Approve{id = "agent_exec"}, {kind = .UI})
	testing.expect(t, ra.ok && strings.contains(ra.data, `"status":"loaded"`), "approved after the restart, it loads")
}

@(test)
mod_exec_runs_reports_and_logs :: proc(t: ^testing.T) {
	_, old := exec_test_setup("run")
	defer exec_test_teardown(old)
	old_shell := os.get_env("SHELL", context.temp_allocator)
	os.set_env("SHELL", "/bin/sh")
	defer os.set_env("SHELL", old_shell)
	exec_test_mod(t, "other")
	plain := exec_test_mod(t, "plainmod", `["display", "run_process"]`)
	caller := exec_test_mod(t, "runner")
	other := exec_test_caller(t, "other")

	r := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "echo out; echo err >&2; exit 3", "sh"}}, caller)
	testing.expectf(t, r.ok, "mod_exec: %s", r.error)
	id := exec_id_of(r)
	testing.expect(t, id != 0, "an exec_id at once")
	e := exec_wait(id)
	testing.expect(t, e != nil, "mod.exec.done arrives")
	if e == nil do return
	testing.expect_value(t, e.code, 3)
	testing.expect_value(t, e.signal, 0)
	testing.expect_value(t, e.stdout, "out\n")
	testing.expect_value(t, e.stderr, "err\n")
	testing.expect(t, !e.timed_out && !e.cancelled && !e.truncated)
	testing.expect_value(t, e.mod_token_id, caller.mod_token_id)

	// mod_exec_status: the same result (the poll fallback)
	st := run_command(Mod_Exec_Status{exec_id = id}, caller)
	testing.expect(t, st.ok && json_path(st.data, "state") == "done" && json_path(st.data, "code") == "3" && json_path(st.data, "stdout") == "out\n", "status has the result")
	// another mod never sees it
	testing.expect(t, !run_command(Mod_Exec_Status{exec_id = id}, other).ok, "another mod's exec is unknown to it")

	// cmd through the login shell, env from the mod, default cwd = home
	r2 := run_command(Mod_Exec{cmd = "printf '%s|%s' \"$GREETING\" \"$(pwd)\"", env = `{"GREETING":"hello"}`}, caller)
	testing.expectf(t, r2.ok, "cmd: %s", r2.error)
	e2 := exec_wait(exec_id_of(r2))
	testing.expect(t, e2 != nil && e2.code == 0, "cmd runs")
	if e2 != nil {
		home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
		testing.expectf(t, e2.stdout == fmt.tprintf("hello|%s", home), "env and home cwd: %q", e2.stdout)
	}

	// the log line: the command secret-redacted, sizes instead of output
	secret := "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
	r3 := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "echo \"$1\"", "visible", fmt.tprintf("--token=%s", secret), "--password", "hunter2-not-logged"}}, caller)
	e3 := exec_wait(exec_id_of(r3))
	testing.expect(t, e3 != nil, "echo reports")
	if e3 != nil {
		line := event_json(e3^)
		testing.expectf(t, !strings.contains(line, secret) && !strings.contains(line, "hunter2-not-logged"), "the log never holds the secrets: %s", line)
		testing.expect(t, strings.contains(line, `"mod_id":"runner"`) && strings.contains(line, `"cwd":`) && strings.contains(line, `"code":0`) && strings.contains(line, `"duration_ms":`), "the log line has mod, cwd, exit, duration")
		testing.expect(t, strings.contains(line, "visible") && strings.contains(line, `"stdout_bytes":`), "the log line shows the command and the output's size")
		testing.expect(t, !strings.contains(line, `"stdout":`), "never the output itself")
		full := event_json(e3^, full = true)
		testing.expect(t, strings.contains(full, `"stdout":`), "the mod's copy has the output")
	}
	// mod_exec itself is never broadcast (its command line and stdin stay the mod's)
	testing.expect(t, command_sends_no_event(Mod_Exec{}, false))
	testing.expect(t, command_sends_no_event(Mod_Exec_Status{}, false))

	// refusals
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}, cmd = "true"}, caller).ok, "argv and cmd together")
	testing.expect(t, !run_command(Mod_Exec{}, caller).ok, "neither argv nor cmd")
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}, cwd = "relative"}, caller).ok, "relative cwd")
	// a cwd that is not a folder: the worker finds it (never the main thread, which a stale mount
	// could hang); the command still answers an exec_id at once, and the end says why
	rc := run_command(Mod_Exec{argv = {"/usr/bin/true"}, cwd = "/nonexistent/deckhand-no-such-dir"}, caller)
	testing.expectf(t, rc.ok && exec_id_of(rc) != 0, "an exec_id at once: %s", rc.error)
	if rc.ok {
		ec := exec_wait(exec_id_of(rc))
		testing.expect(t, ec != nil && ec.code == -1 && ec.error == "cwd is not a folder", "a missing cwd is the exec's error")
	}
	// argv[0] without a slash: found on the exec's own PATH (by the worker)
	rw := run_command(Mod_Exec{argv = {"sh", "-c", "exit 5"}, env = `{"PATH":"/bin"}`}, caller)
	ew := exec_wait(exec_id_of(rw))
	testing.expect(t, ew != nil && ew.code == 5 && ew.error == "", "argv[0] found on the exec's PATH")
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}, env = `{"BAD NAME":"x"}`}, caller).ok, "bad env name")
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}, env = `{"N":1}`}, caller).ok, "env value not a string")
	// a token that claims exec for a mod whose approved version lacks it
	plain.mod_caps += {.Exec}
	plain.mod_token_id = 0
	rp := run_command(Mod_Exec{argv = {"/usr/bin/true"}}, plain)
	testing.expect(t, !rp.ok && strings.contains(rp.error, "not approved for exec"), "exec needs the approved version's capability")
	// a command that cannot start: reported, code -1 with an error
	r4 := run_command(Mod_Exec{argv = {"/nonexistent/deckhand-no-such-program"}}, caller)
	e4 := exec_wait(exec_id_of(r4))
	testing.expect(t, e4 != nil && e4.code == -1 && e4.error != "", "a start failure is reported")
}

@(test)
mod_exec_timeout_kills_the_group_and_is_not_a_mod_error :: proc(t: ^testing.T) {
	_, old := exec_test_setup("timeout")
	defer exec_test_teardown(old)
	caller := exec_test_mod(t, "sleeper")

	// the shell starts a background sleep (same group), says its pid, and waits
	r := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "sleep 300 & echo $!; wait"}, timeout_s = 1}, caller)
	testing.expectf(t, r.ok, "mod_exec: %s", r.error)
	e := exec_wait(exec_id_of(r))
	testing.expect(t, e != nil, "a timed-out exec reports")
	if e == nil do return
	testing.expect(t, e.timed_out && !e.cancelled, "timed_out")
	testing.expect(t, e.signal != 0, "ended by a signal")
	child, _ := strconv.parse_int(strings.trim_space(e.stdout))
	testing.expect(t, child > 0, "the child's pid was read before the timeout")
	time.sleep(50 * time.Millisecond)
	testing.expectf(t, !exec_pid_alive(child), "the background child %d died with its group", child)
	rec := mod_host.mods["sleeper"]
	testing.expect(t, rec != nil && rec.error_count == 0 && rec.hold == .None, "a timeout is no mod error (no strike toward auto-disable)")

	// the command exits by itself: what it left running in its group is killed too
	r2 := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "sleep 300 & echo $!"}}, caller)
	e2 := exec_wait(exec_id_of(r2))
	testing.expect(t, e2 != nil && e2.code == 0 && !e2.timed_out, "the leader exits 0")
	if e2 != nil {
		left, _ := strconv.parse_int(strings.trim_space(e2.stdout))
		time.sleep(50 * time.Millisecond)
		testing.expectf(t, left > 0 && !exec_pid_alive(left), "the leftover %d is gone", left)
	}
}

// A queued or running exec keeps a windowless core from idling out (core_idle_facts); the quit
// kills it, and the command log says so (one line per exec).
@(test)
mod_exec_keeps_the_core_and_the_quit_logs_its_kills :: proc(t: ^testing.T) {
	dir, old := exec_test_setup("quit")
	defer exec_test_teardown(old)
	caller := exec_test_mod(t, "longrun")
	testing.expect(t, !core_idle_facts().mod_exec, "no exec yet")
	for _ in 0 ..< MOD_EXEC_RUNNING + 1 do testing.expect(t, run_command(Mod_Exec{argv = {"/bin/sleep", "300"}}, caller).ok)
	f := core_idle_facts()
	testing.expect(t, f.mod_exec, "running execs keep the core")
	since: time.Tick
	t0 := time.tick_now()
	testing.expect(t, !core_idle_due(&since, f, t0) && !core_idle_due(&since, f, time.tick_add(t0, 2 * CORE_IDLE_EXIT)), "never idle while one runs")

	event_log_open(dir)
	mod_exec_shutdown()
	event_log_close()
	testing.expect(t, !core_idle_facts().mod_exec, "none after the quit")
	data, _ := os.read_entire_file(fmt.tprintf("%s/commands.log", dir), context.temp_allocator)
	killed, never := 0, 0
	for line in strings.split_lines(string(data), context.temp_allocator) {
		if !strings.contains(line, `"event":"mod.exec.done"`) || !strings.contains(line, `"mod_id":"longrun"`) do continue
		if strings.contains(line, `"cancelled":true`) && strings.contains(line, `"error":"killed: the core quit"`) && strings.contains(line, `"signal":15`) do killed += 1
		if strings.contains(line, `"code":-1`) && strings.contains(line, `"error":"cancelled before it started: the core quit"`) do never += 1
	}
	testing.expectf(t, killed == MOD_EXEC_RUNNING && never == 1, "one log line per exec the quit ended (killed %d, never started %d): %s", killed, never, string(data))
}

// What a crashed core leaves: <data dir>/mod-execs names each running exec's group (its leader's
// pid and start time); the next core start kills a recorded group only while its leader is that
// very process, then drops the record. A clean quit leaves no record.
@(test)
mod_exec_crash_record_kills_orphans_at_start :: proc(t: ^testing.T) {
	dir, old := exec_test_setup("reap")
	defer exec_test_teardown(old)
	caller := exec_test_mod(t, "orphan")
	record := fmt.tprintf("%s/mod-execs", dir)
	r := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "sleep 300 & echo $!; wait"}}, caller)
	testing.expectf(t, r.ok, "mod_exec: %s", r.error)
	id := exec_id_of(r)
	line := ""
	for start := time.tick_now(); time.tick_since(start) < 5 * time.Second && line == ""; {
		mod_exec_tick()
		data, _ := os.read_entire_file(record, context.temp_allocator)
		line = strings.trim_space(string(data))
		time.sleep(10 * time.Millisecond)
	}
	f := strings.fields(line, context.temp_allocator)
	testing.expectf(t, len(f) == 2, "the running exec is recorded: %q", line)
	if len(f) != 2 do return
	pid, _ := strconv.parse_int(f[0])
	start, _ := strconv.parse_i64(f[1])
	testing.expect(t, exec_pid_alive(pid) && holder_pid_start(i32(pid)) == start, "its leader, as it runs")

	// a record whose start time is not the running process's (a reused pid): left alone
	_ = os.write_entire_file(record, transmute([]u8)fmt.tprintf("%d %d\n", pid, start + 1))
	mod_exec_reap_orphans()
	testing.expect(t, !os.exists(record), "the record goes")
	time.sleep(100 * time.Millisecond)
	testing.expect(t, exec_pid_alive(pid), "another process with that pid is never signalled")
	q, running := mod_exec_counts("orphan")
	testing.expect(t, q == 0 && running == 1, "still running")

	// the very process: its whole group is killed
	_ = os.write_entire_file(record, transmute([]u8)fmt.tprintf("%d %d\n", pid, start))
	mod_exec_reap_orphans()
	testing.expect(t, !os.exists(record), "the record goes")
	e := exec_wait(id)
	testing.expect(t, e != nil && e.signal == 9 && !e.cancelled && !e.timed_out, "the recorded group was killed")
	if e != nil {
		child, _ := strconv.parse_int(strings.trim_space(e.stdout))
		time.sleep(50 * time.Millisecond)
		testing.expectf(t, child > 0 && !exec_pid_alive(child), "the leader's child %d died with its group", child)
	}

	// a clean quit leaves no record
	r2 := run_command(Mod_Exec{argv = {"/bin/sleep", "300"}}, caller)
	testing.expect(t, r2.ok)
	for start := time.tick_now(); time.tick_since(start) < 5 * time.Second && !os.exists(record); {
		mod_exec_tick()
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, os.exists(record), "recorded")
	mod_exec_shutdown()
	testing.expect(t, !os.exists(record), "no record after a clean quit")
}

@(test)
mod_exec_output_cap :: proc(t: ^testing.T) {
	_, old := exec_test_setup("cap")
	defer exec_test_teardown(old)
	caller := exec_test_mod(t, "chatty")
	// 3 MiB on stdout, 2 MiB on stderr; a cap must not block the command (it exits by itself)
	r := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "head -c 3145728 /dev/zero; head -c 2097152 /dev/zero >&2; echo done >&2; exit 0"}}, caller)
	e := exec_wait(exec_id_of(r))
	testing.expect(t, e != nil, "reports")
	if e == nil do return
	testing.expect_value(t, e.code, 0)
	testing.expect(t, !e.timed_out, "never blocked on a full pipe")
	testing.expect(t, e.truncated, "truncated")
	testing.expect_value(t, len(e.stdout), MOD_EXEC_OUT_CAP)
	testing.expect_value(t, len(e.stderr), MOD_EXEC_OUT_CAP)
	// the event the mod receives stays valid JSON
	full := event_json(e^, full = true)
	testing.expect_value(t, json_path(full, "truncated"), "true")
}

@(test)
mod_exec_cancel_queue_and_kill_on_disable :: proc(t: ^testing.T) {
	_, old := exec_test_setup("cancel")
	defer exec_test_teardown(old)
	caller := exec_test_mod(t, "busy")

	// four run, the fifth waits
	ids: [5]u64
	for i in 0 ..< 5 {
		r := run_command(Mod_Exec{argv = {"/bin/sleep", "300"}}, caller)
		testing.expectf(t, r.ok, "exec %d: %s", i, r.error)
		ids[i] = exec_id_of(r)
	}
	queued, running := mod_exec_counts("busy")
	testing.expect_value(t, running, MOD_EXEC_RUNNING)
	testing.expect_value(t, queued, 1)
	st := run_command(Mod_Exec_Status{exec_id = ids[4]}, caller)
	testing.expect_value(t, json_path(st.data, "state"), "queued")

	// cancel the queued one: it never starts
	c := run_command(Mod_Exec_Cancel{exec_id = ids[4]}, caller)
	testing.expect(t, c.ok, "cancel queued")
	e4 := exec_wait(ids[4])
	testing.expect(t, e4 != nil && e4.cancelled && e4.code == -1, "a cancelled queued exec reports without running")

	// cancel a running one: its group is stopped
	start := time.tick_now()
	testing.expect(t, run_command(Mod_Exec_Cancel{exec_id = ids[0]}, caller).ok, "cancel running")
	e0 := exec_wait(ids[0])
	testing.expect(t, e0 != nil && e0.cancelled && e0.signal != 0, "a cancelled running exec is killed")
	testing.expect(t, time.tick_since(start) < 5 * time.Second, "promptly")

	// a sixth starts in the freed slot
	r5 := run_command(Mod_Exec{argv = {"/bin/sh", "-c", "echo $$; exec sleep 300"}}, caller)
	id5 := exec_id_of(r5)
	mod_exec_tick()
	_, running = mod_exec_counts("busy")
	testing.expect_value(t, running, MOD_EXEC_RUNNING)

	// disabling the mod kills every exec it has
	time.sleep(200 * time.Millisecond)
	st5 := run_command(Mod_Exec_Status{exec_id = id5}, caller)
	testing.expect_value(t, json_path(st5.data, "state"), "running")
	testing.expect(t, run_command(Mod_Disable{id = "busy"}, {kind = .UI}).ok, "disable")
	for id in ([]u64{ids[1], ids[2], ids[3], id5}) {
		e := exec_wait(id)
		testing.expectf(t, e != nil && e.cancelled, "exec %d ended with its mod", id)
	}
	q2, r2 := mod_exec_counts("busy")
	testing.expect(t, q2 == 0 && r2 == 0, "nothing of a disabled mod runs")
	// and a disabled mod cannot start more
	testing.expect(t, !run_command(Mod_Exec{argv = {"/usr/bin/true"}}, caller).ok, "a disabled mod cannot exec")
}

@(test)
mod_exec_done_is_only_the_issuing_tokens :: proc(t: ^testing.T) {
	ev := Mod_Exec_Done_Event{exec_id = 1, mod_id = "m", mod_token_id = 42, stdout = "SECRET-OUTPUT"}
	testing.expect(t, event_visible_to(ev, Caller{kind = .Mod, mod_id = "m", mod_caps = {.Exec}, mod_token_id = 42}), "the issuing token")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Mod, mod_id = "m2", mod_caps = MOD_CAPS_ALL, mod_token_id = 43}), "never another mod")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Mod, mod_id = "m", mod_caps = MOD_CAPS_ALL, mod_token_id = 0}), "never a tokenless caller")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Control}), "never a control")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Script}), "never a script")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .UI}), "never the window")
	testing.expect(t, !event_visible_to(ev, Caller{kind = .Panel, tab_id = 7}), "never a tab")
	testing.expect(t, !event_visible_to(Mod_Exec_Done_Event{mod_token_id = 0}, Caller{kind = .Mod, mod_id = "m"}), "an event with no token reaches nobody")
	// the log's copy never holds the output
	testing.expect(t, !strings.contains(event_json(ev), "SECRET-OUTPUT"))
	testing.expect(t, strings.contains(event_json(ev, full = true), "SECRET-OUTPUT"))
}

// The real mod host: a mod with exec and no read_state runs deck.exec from an action (after load),
// hears its mod.exec.done without subscribing, and its callback runs with the output.
@(test)
mod_exec_e2e_real_host :: proc(t: ^testing.T) {
	bin, bin_ok := mod_test_require_host_bin(t)
	if !bin_ok do return
	_, old := exec_test_setup("e2e", no_spawn = false)
	defer {
		exec_test_teardown(old)
		socket_stop()
		delete(exec_e2e_args, runtime.heap_allocator())
		exec_e2e_args = ""
	}
	mod_host_set_bin_override(bin)
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	rdir := fmt.tprintf("%s/dh-modexec-sock-%d", base != "" ? base : "/tmp", posix.getpid())
	_ = os.make_directory_all(rdir, {.Read_User, .Write_User, .Execute_User})
	testing.expect(t, socket_start(rdir), "socket_start")

	toml := "id = \"e2e_exec\"\nversion = \"1.0\"\napi = 1\ncreated_by = \"user\"\ncapabilities = [\"display\", \"exec\"]\n"
	lua_src := `
deck.action({
  id = "run",
  title = "Run",
  handler = function(ev)
    deck.exec({ argv = { "/bin/sh", "-c", "echo e2e-out; exit 4" } }, function(done)
      deck.call("mod.e2e_exec.got", { args = { out = done.stdout, code = done.code } })
    end)
  end
})
deck.action({
  id = "big",
  title = "Big",
  handler = function(ev)
    -- 1 MiB on each stream, stderr as control bytes (\u0001 escapes): a done line of about 8 MiB
    deck.exec({ argv = { "/bin/sh", "-c", "head -c 1048576 /dev/zero | tr '\\000' a; head -c 1048576 /dev/zero | tr '\\000' '\\001' >&2" } }, function(done)
      deck.call("mod.e2e_exec.got", { args = { big = #done.stdout + #done.stderr, a = done.stdout:sub(-1), ctl = done.stderr:byte(-1) } })
    end)
  end
})
`
	r := run_command(Mod_Propose{id = "e2e_exec", manifest_toml = toml, init_lua = lua_src}, {kind = .UI})
	testing.expectf(t, r.ok && strings.contains(r.data, `"host_mode":"isolated"`), "an exec mod runs in its own host: %s %s", r.error, r.data)
	deadline := time.tick_add(time.tick_now(), 5 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 && len(state.mod_actions) < 2 {
		inbox_drain()
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, len(state.mod_actions) == 2, "the host registered the actions")

	testing.expect(t, run_command(Mod_Action{mod_id = "e2e_exec", action_id = "run"}, {kind = .UI}).ok)
	deadline = time.tick_add(time.tick_now(), 10 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 && exec_e2e_args == "" {
		inbox_drain()
		mod_host_tick()
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, strings.contains(exec_e2e_args, `"out":"e2e-out\n"`) && strings.contains(exec_e2e_args, `"code":4`), "the callback ran with the result: %q (%s)", exec_e2e_args, run_command(Mod_List{}, {kind = .UI}).data)
	testing.expect(t, len(exec_events) == 1 && exec_events[0].mod_id == "e2e_exec", "one mod.exec.done")

	// a done line of megabytes reaches the callback whole (the host reads it 8 KiB at a time)
	delete(exec_e2e_args, runtime.heap_allocator())
	exec_e2e_args = ""
	testing.expect(t, run_command(Mod_Action{mod_id = "e2e_exec", action_id = "big"}, {kind = .UI}).ok)
	deadline = time.tick_add(time.tick_now(), 20 * time.Second)
	for time.tick_diff(time.tick_now(), deadline) > 0 && exec_e2e_args == "" {
		inbox_drain()
		mod_host_tick()
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, strings.contains(exec_e2e_args, `"big":2097152`) && strings.contains(exec_e2e_args, `"a":"a"`) && strings.contains(exec_e2e_args, `"ctl":1`), "the big result arrived whole: %q", exec_e2e_args)
}
