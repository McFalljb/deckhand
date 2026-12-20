package main

// `deckhand-core serve` (docs/plans/background-core.md §10.3 M4-C): the core package under a
// headless main. It takes core.lock and instance.lock, owns core.sock (the control socket, and
// the window's door: run/window.token, window_sock.odin), adopts the session holder, restores
// the workspace and serves, with or without a window. Job runs are its children.
//
// The loop is poll(2) on a self-pipe (platform.wake from any thread, a reader's first output:
// core.output_wake) and the window's socket, with the core timer's period as the timeout. Each
// turn: what run_later queued, the windows that said hello, a core tick, the socket's writes. A
// tick that left terminal output unparsed (READ_BUDGET) runs again at once.
//
// Lifecycle (§6, M4-D): ⌘Q closes the window and this core runs on; a Quit command (Quit Deckhand
// and Stop All Sessions, or an agent's quit) ends it, and tells the window to quit too
// (window.request quit) rather than reconnect. SIGTERM ends it with no such word (logout, a
// handover's predecessor): a window then reconnects. With no window, no tab's process and no job
// run, no job schedule and no mod's command for 10 minutes it exits (core_idle_due). Notifications go through the window while one is
// attached, else they are Deckhand Core's own banners. Updates are checked, downloaded and
// installed here; the bundle replaced is the window's (window.facts exe).

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

import "../core"

// the platform's few calls: platform_darwin.odin (the Obj-C shim), platform_linux.odin

@(private = "file")
loop: struct {
	wake_r, wake_w: posix.FD,
	woken:          bool, // atomic: a wake since the last turn
	later:          [dynamic]proc(),
	every:          time.Duration, // the core timer's period (0: none)
	fire:           proc(),
	next_fire:      time.Tick,
	quit:           bool,
	idle_since:     time.Tick, // nothing to do since ({} = something; core_idle_due)
	signal:         int, // atomic: the signal that stopped it (0: none, 1: SIGTERM, 2: SIGINT)
}

SERVE_USAGE :: "usage: deckhand-core-serve serve --run DIR --data DIR [--ready PATH] [--secret-stdin]"

SERVE_FD_SOFT_MAX :: 10240

// launchd starts a job with a soft RLIMIT_NOFILE of 256; raise it to the hard limit (capped at
// SERVE_FD_SOFT_MAX, OPEN_MAX on macOS), matching src/fd_limit.odin and src/holder.
@(private = "file")
serve_fd_limit_raise :: proc() {
	rl: posix.rlimit
	if posix.getrlimit(.NOFILE, &rl) != .OK do return
	want := min(u64(rl.rlim_max), SERVE_FD_SOFT_MAX)
	if u64(rl.rlim_cur) >= want do return
	rl.rlim_cur = type_of(rl.rlim_cur)(want)
	if posix.setrlimit(.NOFILE, &rl) != .OK do fmt.eprintln("deckhand-core serve: cannot raise the open-file limit to", want)
}

serve_main :: proc(args: []string) -> int {
	run, data, ready: string
	secret_stdin := false
	for i := 0; i < len(args); i += 1 {
		if args[i] == "--secret-stdin" { // a handover's successor, spawned directly: the secret on stdin
			secret_stdin = true
			continue
		}
		if i + 1 >= len(args) {
			fmt.eprintln(SERVE_USAGE)
			return 2
		}
		switch args[i] {
		case "--run":   run = args[i + 1]
		case "--data":  data = args[i + 1]
		case "--ready": ready = args[i + 1]
		case:
			fmt.eprintln(SERVE_USAGE)
			return 2
		}
		i += 1
	}
	if run == "" || data == "" {
		fmt.eprintln(SERVE_USAGE)
		return 2
	}
	serve_fd_limit_raise()
	posix.signal(.SIGPIPE, auto_cast posix.SIG_IGN)
	// SIGTERM, SIGINT: a clean stop (the handover keeps the held sessions), as Quit does
	posix.signal(.SIGTERM, serve_on_signal)
	posix.signal(.SIGINT, serve_on_signal)
	// launched through launchd: the launcher's environment (it carries the window's settings)
	// a handover's successor: the holder's secret, for its one HELLO (core.successor_given)
	if ready != "" {
		if !serve_ready_handshake(ready) do return 1
		// a launchd job's working dir is the launcher's temp dir (launchd_darwin.odin), removed
		// once the launch is over: never kept as this core's
		posix.chdir("/")
	} else if secret_stdin {
		buf: [65]u8
		n := 0
		for n < len(buf) {
			r := posix.read(0, &buf[n], uint(len(buf) - n))
			if r <= 0 do break
			n += int(r)
		}
		if n == 65 && buf[64] == '\n' do copy(core.successor_given[:], buf[:64])
		core.trust_wipe(buf[:])
	}
	// Linux: a handover that exec'd this core in its predecessor's process left us that one's
	// children, with no waiter (core_exec_in_place): reaped from now on, before any child of ours
	when ODIN_OS == .Linux do core.core_reap_inherited()
	core.persist.launch = time.tick_now()
	core.core_separate = true
	core.app_context = context
	when core.TEST_HOOKS do core.autotest_active = core.hook_env(.Script) != ""
	if !serve_platform() do return 1
	if !serve_platform_prepare(run) do return 1
	core.data_dir_migrate() // the bundle id flip's move (data may be the old path: read through the link)
	core.home_root = strings.clone(data)
	core.window_floor_load() // the window floor of earlier runs (window_sock.odin)
	core.login_note(i32(posix.getpid())) // test builds: this core's login, for a window's check (login_session.odin)
	if why := core.instance_guard(core.home_root, !core.autotest_active || core.hook_env(.Runtime_Dir) != ""); why != "" {
		core.log_ln("deckhand-core serve:", why)
		core.core_refused_write(run, why) // its window says why (client_core_dial)
		return 3
	}
	// a refresh of the login shell's environment (login_env.odin); a Linux core has no window to
	// inherit it from, so it asks at its start (a successor inherited its predecessor's). After the
	// instance lock (a surplus core never runs the login shell), before any thread starts; what
	// runs before it uses the inherited environment (serve_platform_prepare's loginctl: its PATH)
	core.login_env_adopt(no_window = ODIN_OS == .Linux, inherited = secret_stdin)
	core.log_fln("deckhand-core serve: pid %d, data %s, run %s", posix.getpid(), data, run)
	core.event_log_open(core.home_root)
	{
		y, m, d := time.date(time.now())
		core.agent_prompt_migrate(fmt.tprintf("%04d-%02d-%02d", y, int(m), d))
		core.agent_guide_install()
	}
	files := !core.autotest_active || core.hook_env(.Data_Dir) != "" // test mode: only with a data dir of its own
	if files do core.titles_load(core.data_dir(context.temp_allocator))
	core.claude_accounts_refresh()
	core.rescan_now(claude = false)
	core.rescan_at = time.tick_now() // a Rescan when the window comes to the front waits from here (commands.odin)
	// the window's token first: a window that sees core.sock answer finds the token too
	if !core.window_token_publish(run) {
		core.log_ln("deckhand-core serve: cannot write", run, "/", core.WINDOW_TOKEN_FILE)
		return 1
	}
	if !core.socket_start() {
		core.log_ln("deckhand-core serve: cannot listen on core.sock")
		return 1
	}
	// test mode: a control token in the core's log, for the scenes' --ctl (never in a release build)
	when core.TEST_HOOKS {
		if core.autotest_active {
			fmt.printf("export DECKHAND_SOCKET='%s' DECKHAND_TOKEN='%s'\n", core.socket_path(), core.socket_mint_token({kind = .Control}, context.temp_allocator))
			os.flush(os.stdout)
		}
	}
	core.settings_defaults()
	if files {
		core.persist_init(core.data_dir(context.temp_allocator))
		core.claude_disk_launching = true
		core.persist_load(false)
		core.claude_disk_launching = false
		core.doc_journal_scan() // unsaved documents' recovery copies from a crash (doc_journal.odin)
		core.dry_docks_load_state() // the Dry Docks the views list (dry_dock.odin)
	}
	core.machines_reachable_grant_take() // Linux: an install over ssh let other machines connect (machine_install.odin)
	core.machines_load() // other machines over SSH (machines.odin): links start at the loop's first turn
	if files do core.services_load() // services.json: the claim runs in holder_adopt_all, before the tabs' (services_run.odin)
	core.holder_adopt_all()
	core.core_collect_after_adopt(data) // the installed versions no tab uses any more (core_versions.odin)
	if files {
		core.mod_host_on_startup(core.hc.previous == "crash")
		core.delegation_load() // grants.json: its only writer ends an earlier launch's Session grants before a window reads it
		_ = core.pending_proposals_refresh()
		core.atlas_live_state_sync()
	}
	// the restored current tab is focused (its session starts), as the in-process window does after
	// its first layout: a window that attaches, or reconnects after a crash, finds it current
	core.persist_after_layout(skip = false)
	core.harness_no_sudo_sweep(at_quit = false)
	if core.claude_startup_rescan_due() do core.run_command(core.Rescan{}, {kind = .Internal})
	if files && !core.setup_due() {
		core.chats_instructions_ensure(core.date_stamp())
		if !core.autotest_active {
			core.memory_sync_enable_auto()
		}
	}
	// MIGRATION (folders.odin): the sheet again for an inherited PI_KIT_NOTES_DIR (the window opens it)
	if files && (!core.autotest_active || core.hook_env(.First_Run) == "1") do core.notes_env_migrate()
	core.update_from_window = true // the bundle it replaces is its window's (update.odin)
	core.update_init()
	core.core_loop_start()
	serve_loop()
	serve_stop(run)
	return 0
}

// The platform a headless core gives the core package (platform.odin).
@(private = "file")
serve_platform :: proc() -> bool {
	fds: [2]posix.FD
	if posix.pipe(&fds) != .OK do return false
	for fd in fds {
		posix.fcntl(fd, .SETFL, posix.fcntl(fd, .GETFL) | posix.O_NONBLOCK)
		posix.fcntl(fd, .SETFD, posix.FD_CLOEXEC)
	}
	loop.wake_r, loop.wake_w = fds[0], fds[1]
	loop.later = make([dynamic]proc(), runtime.heap_allocator())
	core.output_wake_on = true
	if !core.autotest_active do dh_core_notify_init()
	core.platform = {
		quit = proc() {
			core.app_quitting = true
			loop.quit = true
			core.window_quit("Deckhand's background core quit") // the window goes too, never reconnects
		},
		wake = proc() {
			if sync.atomic_exchange(&loop.woken, true) do return // one byte per turn is enough
			b := [1]u8{1}
			posix.write(loop.wake_w, &b[0], 1)
		},
		run_later = proc(p: proc()) {append(&loop.later, p)},
		notify = proc(title, body: string) {
			if core.autotest_active do fmt.println("[autotest] notify:", title, "-", body, core.window_attached() ? "" : "(Deckhand Core)")
			if core.window_link_web() do core.window_notify(title, body) // a browser is told, and the core shows its own banner too
			if core.window_attached() && !core.window_link_hub() && !core.window_link_web() do core.window_notify(title, body) // a hub drops it: the core's own banner
			else if !core.autotest_active do dh_core_notify(strings.clone_to_cstring(title, context.temp_allocator), strings.clone_to_cstring(body, context.temp_allocator))
		},
		notify_front = proc(title, body: string) {
			if core.autotest_active do fmt.println("[autotest] notify (front):", title, "-", body, core.window_attached() ? "" : "(Deckhand Core)")
			if core.window_link_web() do core.window_notify(title, body, front = true)
			if core.window_attached() && !core.window_link_hub() && !core.window_link_web() do core.window_notify(title, body, front = true)
			else if !core.autotest_active do dh_core_notify(strings.clone_to_cstring(title, context.temp_allocator), strings.clone_to_cstring(body, context.temp_allocator)) // the core is never in front
		},
		notify_rich = proc(title, body: string, meta: core.Notify_Meta) {
			if core.autotest_active do fmt.println(meta.front ? "[autotest] notify (front):" : "[autotest] notify:", title, "-", body, core.window_attached() ? "" : "(Deckhand Core)")
			if core.window_link_web() do core.window_notify(title, body, meta.front, meta) // a browser is told, and the core shows its own banner too
			if core.window_attached() && !core.window_link_hub() && !core.window_link_web() do core.window_notify(title, body, meta.front, meta) // a hub drops it: the core's own banner
			else if !core.autotest_active {
				t := context.temp_allocator
				dh_core_notify_rich(
					strings.clone_to_cstring(title, t),
					strings.clone_to_cstring(body, t),
					meta.session_id,
					meta.tab_id,
					strings.clone_to_cstring(meta.kind, t),
					strings.clone_to_cstring(meta.job_id, t),
				)
			}
		},
		trash = proc(path: string) -> bool {
			buf: [4096]u8
			if dh_core_trash(strings.clone_to_cstring(path, context.temp_allocator), raw_data(buf[:]), c.int(len(buf))) != 1 do return false
			// where the Trash put it, for restore_path (Linux: trash_xdg set it already)
			if buf[0] != 0 do core.fs_trash_where = strings.clone(string(cstring(raw_data(buf[:]))), context.temp_allocator)
			return true
		},
		activity = proc(on: bool) {dh_core_activity(on ? 1 : 0)},
		core_timer = proc(every: time.Duration, fire: proc()) {
			loop.every, loop.fire = every, fire
			loop.next_fire = time.tick_add(time.tick_now(), every)
		},
	}
	return true
}

// Builds the pollfd set for serve_loop: wake pipe, window link, ui-host pipes
// (before machine links so a full machine set cannot crowd out the ui-host), then machines.
serve_poll_build :: proc(pfd: []posix.pollfd, wake_r: posix.FD) -> int {
	pfd[0] = {fd = wake_r, events = {.IN}}
	n := 1
	if fd, out := core.window_link_fd(); fd >= 0 {
		pfd[1] = {fd = fd, events = out ? {.IN, .OUT} : {.IN}}
		n = 2
	}
	n += core.ui_supervisor_poll_fds(pfd[n:])
	n += core.machines_poll_fds(pfd[n:])
	return n
}

@(private = "file")
serve_loop :: proc() {
	pfd: [4 + 32]posix.pollfd // wake pipe, window link, ui-host pipes, machines' links (machines_poll_fds)
	for !loop.quit {
		// how long to sleep: until the timer, or not at all while the last tick left output to parse
		timeout := -1
		if loop.every > 0 do timeout = max(0, int(time.duration_milliseconds(time.tick_diff(time.tick_now(), loop.next_fire))) + 1)
		before := terms_bytes_in()
		n := serve_poll_build(pfd[:], loop.wake_r)
		if at, ok := core.term_stream_retry_at(); ok { // a window's snapshot backs off: try it when due
			ms := max(0, int(time.duration_milliseconds(time.tick_diff(time.tick_now(), at))) + 1)
			timeout = timeout < 0 ? ms : min(timeout, ms)
		}
		if loop_again do timeout = 0
		posix.poll(&pfd[0], posix.nfds_t(n), c.int(timeout))
		drain: [64]u8
		for posix.read(loop.wake_r, &drain[0], len(drain)) > 0 {}
		sync.atomic_store(&loop.woken, false)
		later := loop.later
		loop.later = make([dynamic]proc(), runtime.heap_allocator())
		for p in later do p()
		delete(later)
		core.window_door_tick()
		core.web_tick() // web access: its listener as the settings say (web.odin)
		core.machines_tick()
		now := time.tick_now()
		if loop.every > 0 && time.tick_diff(loop.next_fire, now) >= 0 {
			loop.next_fire = time.tick_add(now, loop.every)
			if loop.fire != nil do loop.fire() // core_timer_fire: a tick (no frames here)
		} else do core.core_tick()
		core.reload_tick() // hot reload: pi's (its RELOAD_POLL stamps: the window's watcher is not ours)
		core.claude_reload_tick() // and Claude Code's
		core.fs_model_tick() // its file models' scans: git status, worktrees, the Changes tabs (fs_model.odin)
		core.window_link_io()
		core.ui_supervisor_after_link_io()
		core.window_link_io()
		loop_again = core.output_backlog() && terms_bytes_in() != before
		if core.core_idle_due(&loop.idle_since, core.core_idle_facts(), time.tick_now()) {
			core.log_fln("deckhand-core serve: no window, no tab's process, no job run and nothing running on a linked machine for %v: exiting", core.CORE_IDLE_EXIT)
			loop.quit = true
		}
		// a holder (or a core) could not be started because this core's login has ended (#202,
		// core.launchd_login_gone): it stops as for the idle exit, rather than run on in a dead login
		if sync.atomic_load(&core.login_gone) {
			core.log_ln("deckhand-core serve: this login has ended (launchd refuses its launches): exiting")
			loop.quit = true
		}
		free_all(context.temp_allocator)
	}
}

@(private = "file")
loop_again: bool

@(private = "file")
serve_on_signal :: proc "c" (sig: posix.Signal) {
	sync.atomic_store(&loop.signal, sig == .SIGTERM ? 1 : 2)
	loop.quit = true
	b := [1]u8{1}
	posix.write(loop.wake_w, &b[0], 1)
}

// Every terminal's bytes parsed so far: a tick that parsed nothing makes no progress to repeat.
@(private = "file")
terms_bytes_in :: proc() -> int {
	n := 0
	for _, t in core.terms do n += t.bytes_in
	return n
}

// The end (Quit, or a signal): as the in-process window's quit and cleanup do.
@(private = "file")
serve_stop :: proc(run: string) {
	// the journal (Linux) or core.log says why it stopped, and that the stop was clean
	why := core.app_stop_sessions ? "Quit and stop all sessions" : "Quit, or the idle exit"
	switch sync.atomic_load(&loop.signal) {
	case 1: why = "SIGTERM"
	case 2: why = "SIGINT"
	}
	core.log_fln("deckhand-core serve: stopping (%s)", why)
	core.core_loop_stop()
	if core.core_handover_due() do core.jobs_shutdown(.Update) // runs that did not end in time (core_handover.odin)
	// services first, with the core's own stop path: the holder's pid-only SIGHUP and 1 s wait never
	// decide a service's fate (Stop All; any quit while Keep sessions running is off)
	core.services_at_quit()
	if core.app_stop_sessions do core.holder_shutdown()
	else do core.holder_handover()
	core.persist_quit()
	core.login_env_kill_probe()
	core.harness_no_sudo_sweep(at_quit = true)
	core.titles_save()
	core.web_stop() // no more browsers: the listener goes (its link with the window door, below)
	core.socket_stop()
	core.jobs_shutdown()
	core.mod_exec_shutdown() // mods' running commands: their process groups (mod_exec.odin)
	core.skill_verify_shutdown()
	core.mod_host_flush_metrics()
	core.memory_sync_shutdown()
	core.discovery_stop()
	core.close_all()
	core.holder_stop_clean() // nothing handed over: still a GOODBYE, so the holder sees a clean stop (#135)
	core.holder_client_stop()
	core.comments_shutdown()
	core.machines_stop()
	core.core_handover_finish(run) // a handover: the locks go, the successor starts with the holder's secret
	dh_core_activity(0)
	// the window's link (not one of srv.conns) goes last: a window that reconnects finds the core
	// gone, not one still holding core.lock through its handover and save
	core.window_door_stop()
	core.log_ln("deckhand-core serve: stopped cleanly")
	if core.autotest_active do fmt.println("[autotest] core: stopped")
	core.core_handover_exec(run) // Linux, the unit's main process: the successor runs in this process (no return)
}

// `deckhand-core __detach serve ARGS...` (the launchd job, launchd_darwin.odin): fork, the parent
// exits, the child calls setsid and execs `deckhand-core serve ARGS...` (a relative --ready made
// absolute, as the holder's detach does: the job's working dir is the launcher's temp dir).
detach_serve :: proc(args: []string) -> int {
	self := os.args[0]
	if !strings.has_prefix(self, "/") {
		core.log_ln("deckhand-core __detach serve: not started by its absolute path:", self)
		return 2
	}
	cwd, _ := os.get_working_directory(context.temp_allocator)
	argv := make([dynamic]cstring, context.temp_allocator)
	append(&argv, strings.clone_to_cstring(self, context.temp_allocator), "serve")
	for i := 0; i < len(args); i += 1 {
		a := args[i]
		if a == "--ready" && i + 1 < len(args) && !strings.has_prefix(args[i + 1], "/") {
			append(&argv, "--ready", strings.clone_to_cstring(fmt.tprintf("%s/%s", strings.trim_right(cwd, "/"), args[i + 1]), context.temp_allocator))
			i += 1
			continue
		}
		append(&argv, strings.clone_to_cstring(a, context.temp_allocator))
	}
	append(&argv, nil)
	pid := posix.fork()
	if pid < 0 do return 1
	if pid > 0 do return 0
	posix.setsid()
	posix.chdir("/")
	posix.execv(argv[0], raw_data(argv[:]))
	posix._exit(127)
}
