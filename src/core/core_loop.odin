package core

// The core's tick: what runs whether or not a frame is drawn (design §10.2, M2-A, M2-C). frame()
// calls it first; while no frame has run for CORE_IDLE_AFTER (the window hidden or minimised, App
// Nap), a main-queue timer calls it instead (core_timer_fire), so parsing, status dots, exits,
// bells and saving go on. Never inside frame() or a modal loop frame() started: a call then is
// skipped and run once that ends (core_tick_guarded, core_frame_end).

import "base:runtime"
import "core:strings"
import "core:time"

// The context Odin code runs in from C callbacks (ghostty's, the platform's, CEF's); main sets it
// at start.
app_context: runtime.Context

// The run's end and its frames (main.odin's App keeps the window's own state):
app_quitting: bool // quit confirmed (or nothing to confirm): the window may close, timers stop
app_stop_sessions: bool // that quit stops the session holder's sessions too (Quit.stop_sessions)
app_frames_called: u64 // frame callbacks, drawn or not (frame-pause measurements; per-frame caches)

CORE_IDLE_AFTER :: 50 * time.Millisecond // no frame for this long: the timer ticks the core
CORE_TIMER_EVERY :: 50 * time.Millisecond // the timer's period (platform.core_timer)
CORE_TIMER_SLOW :: 500 * time.Millisecond // ...after CORE_IDLE_SLOW_AFTER of ticks with nothing going on
CORE_IDLE_SLOW_AFTER :: 3 * time.Second
QUIT_STALL_AFTER :: 200 * time.Millisecond // a quit waiting this long for a frame: the timer closes the window
OUTPUT_ACTIVE_FOR :: 2 * time.Second // a terminal's output this recent holds off App Nap (Q11)

// The core loop's own state (main thread only).
Core_Loop :: struct {
	ticking:     bool, // core_tick runs now
	frame_depth: int, // frame() runs now (a modal loop it started may call frame() again)
	missed:      bool, // a call came while ticking or in a frame: run once that ends
	last_frame:  time.Tick, // the last frame's end (its start while it runs); {} = none yet
	period:      time.Duration, // the timer's period now (CORE_TIMER_EVERY or CORE_TIMER_SLOW); 0 = not started
	idle_since:  time.Tick, // the timer's ticks have found nothing going on since; {} = something is
	stopped:     bool, // the timer does nothing more (quitting)
	timer_ticks: u64, // ticks the timer ran (test mode logs it: hidden-window.sh)
	ticks:       u64, // core ticks run (per-tick caches: claude_accounts, which frames alone left stale while hidden)
	skipped:     u64, // timer fires skipped because a tick or a frame ran
}
core_loop: Core_Loop

// The tick itself, once: from core_tick_guarded only.
@(private = "file")
core_tick_body :: proc() {
	inbox_drain()
	if window.test_step != nil do window.test_step() // test mode's script (autotest.odin)
	pump_all()
	pty_reap()
	persist_tick()
	files_sessions_sweep() // a Files session whose file never opened (files_session.odin)
	select_project_scan_tick() // async Select_Project directory scans (sessions.odin)
	titles_tick() // titles the worker read (titles.odin)
	web_view_tick() // the open sessions: their titles and ages, at most once a second each (web_view.odin)
	jobs_tick() // Atlas's jobs: notes, the clock, running runs (jobs.odin)
	memory_sync_tick() // async/pending memory_rebuild completions and toasts (memory_index.odin)
	atlas_live_state_sync() // zero-disk-IO sync of state.atlas_pending & state.memory_indexing (atlas_overview.odin)
	agent_pending_tick() // Send to Atlas text that waited too long for pi (session_info.odin)
	peer_pi_tick() // peer pi tabs: parked sends and awaiting_start no-run timeouts (peer_pi.odin)
	peer_mail_tick() // cross-harness peer mail: ask deadlines, peer_wait timeouts, Pi outbox retries (peer_mail.odin)
	claude_tick() // Claude tabs: held texts that can go now, their Enter (claude.odin)
	usage_tick() // quota and usage: the view follows the accounts; a read when one is due (usage.odin)
	claude_wait_tick() // claude_wait_idle: waits whose Claude tab is idle, gone or past its deadline (claude_wait.odin)
	dead_tab_tick() // Restart with model…: pi's selector once the new pi is up (dead_tab.odin)
	control_token_clip_tick() // Copy a control token: off the clipboard after a minute (commands.odin)
	holder_successor_retry_tick() // after REFUSED{secret}: attach again once the reservation lapsed (holder_client.odin)
	core_handover_tick() // a handover waits for job runs, then quits (core_handover.odin)
	holder_hung_tick() // a holder that never answered: its held_away tabs start fresh after PONG_TIMEOUT (holder_client.odin)
	holder_auto_tick() // Recover automatically: a lost holder proven gone is replaced (holder_recover.odin)
	holder_upgrade_tick() // an older holder than the bundled one: upgraded once, after the adopt (holder_restart.odin)
	holder_restart_tick() // Restart session holder's outcome, as a toast (holder_restart.odin; the toast redraws)
	output_activity_tick(time.tick_now())
	tab_term_facts_tick(time.tick_now())
	tab_live_tick()
	core_live_tick() // the update bar, the install run, worktree clean ups (core_live.odin)
	wt_window_tick() // a separate window's worktree switcher: its repository read here too (worktrees.odin)
	app_boxes_tick() // an inspected app tab's boxes (app_tab_core.odin)
	tab_host_tick() // the window's calls and requests past their deadline (tabhost_route.odin)
	mod_host_tick() // supervised Lua mod hosts: reap crashes, expire mod_ui_prompt timeouts (mod_host.odin)
	services_tick() // services: exits, the holder's news, health, timers, logs (services_run.odin)
	ui_supervisor_tick() // the headless UI host: deck.view deltas in, a browser's UI tree out; stopped when idle (ui_supervisor.odin)
	if doc_service_tick() { 	// documents: disk checks, recovery journal flushes (doc_service.odin)
		state.version += 1
		window_state_changed()
	}
	core_tick_event_tick(time.tick_now()) // periodic 30s core.tick event for subscribers & mod hosts (events.odin)
	term_streams_flush() // what the terminals parsed this tick, to the window's copies (term_stream.odin)
}

// One core tick (frame() calls it first). A call from inside a tick (a modal loop a command
// started runs the main queue: the timer, a frame) is skipped and run right after the outer one.
core_tick :: proc() {
	if core_loop.ticking {
		core_loop.missed = true
		return
	}
	core_loop.ticking = true
	defer core_loop.ticking = false
	core_loop.missed = false
	core_loop.ticks += 1
	core_tick_body()
	// a nested call came meanwhile: once more, then stop (it may come again in a long modal)
	for i := 0; core_loop.missed && i < 2; i += 1 {
		core_loop.missed = false
		core_tick_body()
	}
}

// frame() starts and ends (main.odin): frames run the core themselves, so the timer stays out
// meanwhile; one it skipped runs as the outermost frame ends.
core_frame_begin :: proc(now: time.Tick) {
	core_loop.frame_depth += 1
	core_loop.last_frame = now
	core_loop_wake() // frames are back: the timer at its fast pace for when they stop
}
core_frame_end :: proc(now: time.Tick) {
	core_loop.last_frame = now // the 50 ms count from here: a long frame just ran the core
	core_loop.frame_depth -= 1
	if core_loop.frame_depth > 0 do return
	core_loop.frame_depth = 0
	if core_loop.missed && !core_loop.ticking && !core_loop.stopped {
		core_loop.missed = false
		core_tick()
	}
}

// Whether the timer should tick the core at now: no frame for CORE_IDLE_AFTER, none running and no
// tick running. Pure but for the state it reads.
core_timer_due :: proc(now: time.Tick) -> bool {
	if core_loop.stopped || core_loop.frame_depth > 0 || core_loop.ticking do return false
	return core_loop.last_frame == {} || time.tick_diff(core_loop.last_frame, now) >= CORE_IDLE_AFTER
}

// The timer (platform.core_timer, every CORE_TIMER_EVERY on the main queue): a tick while frames
// don't run. Inside a frame or a tick it is skipped and remembered (run when that ends). True: it
// ticked.
core_timer_fire :: proc(now: time.Tick) -> bool {
	if core_loop.stopped || app_quitting do return false
	if core_loop.frame_depth > 0 || core_loop.ticking {
		core_loop.missed = true
		core_loop.skipped += 1
		return false
	}
	if !core_timer_due(now) do return false
	core_loop.timer_ticks += 1
	if platform.before_timer_tick != nil do platform.before_timer_tick() // the window's facts now (frames stopped: hidden, occluded)
	core_tick()
	// nothing going on for a while (hidden and idle): a slower pace, back at once when there is
	if core_loop_busy() {
		core_loop_wake()
	} else if core_loop.idle_since == {} {
		core_loop.idle_since = now
	} else if time.tick_diff(core_loop.idle_since, now) >= CORE_IDLE_SLOW_AFTER {
		core_timer_set(CORE_TIMER_SLOW)
	}
	return true
}

// What the slow pace would delay: a terminal's recent output or a running job (activity_hold),
// the token's clipboard clear, the holder's attach retry. (Jobs' and Claude waits' own timers,
// socket commands and other threads' work arrive through the inbox: core_loop_wake.)
core_loop_busy :: proc() -> bool {
	return activity_reasons != {} || control_token_clip.deadline != {} || hc.successor_retry != {}
}

// Main thread: a frame, or a wake (work in the inbox): the timer back at its fast pace.
core_loop_wake :: proc() {
	core_loop.idle_since = {}
	if core_loop.period != 0 do core_timer_set(CORE_TIMER_EVERY)
}

// A quit sokol would carry out from its next frame (it closes the window), while no frame has run
// for QUIT_STALL_AFTER (minimised, App Nap): the window side closes the window itself. Never
// inside a frame or a tick, nor once the quit went through (core_loop_stop).
core_quit_stalled :: proc(now: time.Tick) -> bool {
	if !app_quitting || core_loop.stopped || core_loop.frame_depth > 0 || core_loop.ticking do return false
	return core_loop.last_frame == {} || time.tick_diff(core_loop.last_frame, now) >= QUIT_STALL_AFTER
}

@(private = "file")
core_timer_fire_now :: proc() {core_timer_fire(time.tick_now())}

// The timer's period, set on the platform's timer only when it changes.
@(private = "file")
core_timer_set :: proc(every: time.Duration) {
	if core_loop.period == every do return
	core_loop.period = every
	if platform.core_timer != nil do platform.core_timer(every, core_timer_fire_now)
}

// Main thread, once init is done: the platform's timer starts (nil in unit tests: nothing).
core_loop_start :: proc() {
	core_loop.stopped = false
	core_loop.period, core_loop.idle_since = 0, {}
	core_timer_set(CORE_TIMER_EVERY)
}

// Quitting: the timer does nothing more.
core_loop_stop :: proc() {core_loop.stopped = true}

// ---- a separate core's idle exit (docs/plans/background-core.md §6 "Idle", Q2) ----
//
// `deckhand-core serve` with nothing to do saves and exits: no window attached, no tab's process
// running, no job run, no enabled job schedule and nothing running on an online linked machine
// (a hub: machines_keep_core), for CORE_IDLE_EXIT (not a setting): a schedule keeps it, or its
// jobs would silently stop (M5's login agent starts a core for them). Its holder, left with no
// core and no terminal, exits on its own.

CORE_IDLE_EXIT :: 10 * time.Minute

Idle_Facts :: struct {
	window:      bool, // a window is attached
	tab_process: bool, // some tab's process runs (a held one too)
	job_run:     bool, // a job run is under way
	job_schedule: bool, // an enabled job has a schedule (until M5's login agent starts a core for it)
	machine_live: bool, // a hub: an online linked machine runs a tab or a job (machines_keep_core)
	web:         bool, // web access is on: a browser may come at any time (web.odin)
	mod_exec:    bool, // a mod's command is queued or running (mod_exec.odin)
	service:     bool, // a service runs, is due, waiting or away (services_run.odin)
}

// What keeps the core now.
// Live Lua mod hosts (mod_host.odin) are intentionally NOT counted here: they monitor the
// keepalive pipe and exit cleanly when the core idles out after CORE_IDLE_EXIT (10 minutes).
core_idle_facts :: proc() -> (f: Idle_Facts) {
	f.window = window_attached()
	f.job_run = jobs_any_running()
	f.job_schedule = jobs_any_scheduled()
	f.machine_live = machines_keep_core(state.machines, state.open_sessions[:], state.machine_jobs[:])
	f.web = state.settings.web_access
	f.mod_exec = mod_exec_any_live()
	f.service = services_keep_core()
	for _, t in terms do if t.running {
		f.tab_process = true
		break
	}
	return
}

// A hub with no window is still where its linked machines' bells and jobs that need the user ring
// (machine_mirror.odin): it stays while an online machine runs a tab (its mirrored status) or a job
// run there. An online machine with nothing running keeps nothing (a linked core never idles out
// while this hub is attached: window_attached there), so the two do not keep each other forever.
// A remote core with a hub attached is kept by its window link (window_attached) (#135).
machines_keep_core :: proc(machines: []Machine_View, sessions: []Open_Session, jobs: []Job_Row) -> bool {
	online :: proc(machines: []Machine_View, no: u64) -> bool {
		for m in machines do if m.no == no do return m.status == .Online
		return false
	}
	for s in sessions do for tab in s.tabs do if tab.machine != 0 && tab.status == .Running && online(machines, tab.machine) do return true
	for j in jobs do if j.machine != 0 && j.running && online(machines, j.machine) do return true
	return false
}

// The idle rule on any clock: since is when the core last had nothing to do ({} = it has
// something). True: exit now.
core_idle_due :: proc(since: ^time.Tick, f: Idle_Facts, now: time.Tick) -> bool {
	if f.window || f.tab_process || f.job_run || f.job_schedule || f.machine_live || f.web || f.mod_exec || f.service {
		since^ = {}
		return false
	}
	if since^ == {} {
		since^ = now
		return false
	}
	return time.tick_diff(since^, now) >= CORE_IDLE_EXIT
}

// A terminal tab's record says what the window shows of its terminal (the window reads only its
// replica, never a Term): that the core has one, and that it printed lately (the tab strip's
// running placeholder, ui.odin). Changed only when one flips. Each tick, and before each delta.
TAB_OUTPUT_RECENT :: 1500 * time.Millisecond

tab_term_facts_tick :: proc(now: time.Tick) {
	changed := false
	for &s in state.open_sessions do for &tab in s.tabs {
		if tab.machine != 0 do continue // another machine's: its own core's facts (machine_mirror.odin)
		t := terms[tab.id] or_else nil
		recent := t != nil && t.running && t.last_output != {} && time.tick_diff(t.last_output, now) < TAB_OUTPUT_RECENT
		if tab.has_term == (t != nil) && tab.output_recent == recent do continue
		tab.has_term, tab.output_recent = t != nil, recent
		changed = true
	}
	if changed do window_state_changed()
}

// What a window in another process reads of each tab instead of the core's runtime (Tab_Live):
// only while one is attached over core.sock; changed only when one flips.
tab_live_tick :: proc() {
	if !window_link_is_sock() do return
	tab_live_refresh()
}

@(private)
tab_live_refresh :: proc() {
	changed := false
	for &s in state.open_sessions do for &tab in s.tabs {
		l: Tab_Live
		l.away = tab_held_away(&tab)
		l.dead = tab_is_dead(&tab)
		l.restart_wait = restart_waiting(tab.id)
		if t := terms[tab.id] or_else nil; t != nil {
			l.held, l.held_term, l.inexact, l.holder_lost = t.pty.held != 0, t.pty.held, t.inexact, t.holder_lost
			if t.pty.held != 0 do l.pid, l.holder_degraded = t.pty.pid, holder_term_degraded(t.pty.held)
		}
		if ct, is := &tab.kind.(Agent_Tab); is {
			l.claude_wait = agent_tab_wait_of(&tab, ct)
			l.claude_typed = claude_typed(tab.id)
			l.claude_quiet = claude_hooks_silent(&tab) && !claude_status_dismissed(tab.id)
			l.codex_signed_out = codex_signed_out_due(&tab)
			l.codex_plain = harness_is_codex(ct.harness) && codex_plain_version(tab.id) != ""
			l.claude_restart = claude_restart_class(&tab)
			l.claude_status = claude_status_message(&tab)
			l.claude_background = claude_background_running(tab.id)
		}
		if _, is := tab.kind.(App_Tab); is do l.app_connected = socket_app_connected(tab.id)
		if v := changes_view(tab.id); v != nil do l.changes_busy, l.changes_notice, l.changes_notice_err = v.busy, v.notice, v.notice_err
		if l == tab.live do continue
		delete(tab.live.changes_busy)
		delete(tab.live.changes_notice)
		delete(tab.live.claude_status)
		l.changes_busy, l.changes_notice = strings.clone(l.changes_busy), strings.clone(l.changes_notice) // the view's change under it
		l.claude_status = strings.clone(l.claude_status)
		tab.live = l
		changed = true
	}
	if changed do window_state_changed()
}

// Q11: while some terminal had output in the last OUTPUT_ACTIVE_FOR, App Nap stays off (parsing
// keeps up with a hidden window's output; it costs energy, so only then).
output_activity_tick :: proc(now: time.Tick) {
	recent := false
	for _, t in terms {
		if t.last_output != {} && time.tick_diff(t.last_output, now) < OUTPUT_ACTIVE_FOR {
			recent = true
			break
		}
	}
	activity_hold(.Output, recent)
}
