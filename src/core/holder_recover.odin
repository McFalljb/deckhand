package core

// The session holder lost mid-run (holder_lose: a send timed out, a rejoin failed, the holder
// died, #108). Until now nothing said so: the sessions it held could not be reached, and new tabs
// ran directly under the core (holder_wanted is false once lost), so they stop at its next restart
// or quit. The window now shows it (holder_lost_view: a bar over the centre, ui_holder.odin) with
// one way out, Holder_Recover (the bar's Restart session holder; this machine's user only):
//
//   - the old holder still runs: attach to it again, as a launch does (holder_client_start, every
//     peer, code and WELCOME check), and when it is the same holder run (its instance) the tabs
//     that waited for it (held away) get their terminals back from its tails (inexact, as after a
//     crash: holder_adopt_all), the same processes. What this core let go of meanwhile (a closed
//     tab) is released then. It does not answer: no second holder beside it; the bar then offers
//     to stop it, saying how many sessions that ends (stop: SIGTERM, then SIGKILL, only the process
//     this core attached to: holder_stop_ours), and a new holder starts. Attaching to a running
//     holder never removes its socket or launches another (holder_attach_only).
//   - it is gone (or stopped): a new holder starts. The tabs whose terminals were in it end here,
//     saying "the session holder stopped", and restart as usual.
//
// Either way new tabs are held again once a holder is attached.
//
// Recover automatically (holder_auto_tick): a lost holder proven dead (its pid gone, or another
// process's by its start time) is replaced as the bar's action does, without the user: a new holder
// starts, tabs get what Restart session holder gives them, and services start again by their
// policy. A holder that is away or hung (its process still the one this core started) never is:
// what runs in it may still run. A failed start is tried again after 5 s, 30 s, 2 min, then every
// 10 min (a holder that dies at once never makes a loop); one that stayed up 10 min starts that over.

import "core:fmt"
import "core:strings"
import "core:sync"
import "core:time"

// What the window shows (Core_Live.holder_lost, or in process holder_lost_now).
Holder_Lost_Live :: struct {
	lost:     bool, // the holder this run used is lost: what it held can't be reached, new tabs aren't held
	alive:    bool, // its process still runs (so may its sessions)
	sessions: int, // its child processes, when alive (0 = not known)
	stop:     bool, // attaching to it again failed: the action stops it (its sessions end)
}

holder_lost_now :: proc() -> Holder_Lost_Live {
	if !state.settings.keep_sessions || !sync.atomic_load(&hc.lost) || hc.handed do return {}
	alive := holder_alive()
	return {lost = true, alive = alive, sessions = alive ? holder_children(hc.pid) : 0, stop = alive && hc.recover_failed}
}

// The core's (a replica's live section) or this process's.
holder_lost_view :: proc() -> Holder_Lost_Live {
	if replica_process do return state.live.holder_lost
	return holder_lost_now()
}

Holder_Recover :: struct {
	stop: bool `cmd:"omit"`, // the old holder still runs but did not answer: stop it first (its sessions end)
}

// The tabs of the lost holder still ending (their terminals not torn down yet).
@(private = "file")
holder_tabs_ending :: proc() -> bool {
	for _, t in terms do if t.running && t.pty.held != 0 do return true
	return false
}

// Holder_Recover (main thread), or Recover automatically (auto). See the top.
holder_recover :: proc(stop: bool, auto := false) -> Result {
	if auto do log_ln("Deckhand: session holder: proven gone (pid", hc.pid, "): starting a new one (Recover automatically)")
	else do log_fln("Deckhand: session holder: Restart session holder (stop %v), as the user asked", stop)
	if !sync.atomic_load(&hc.lost) || hc.handed do return fail("the session holder is not lost")
	if holder_tabs_ending() do return fail("the tabs of the lost session holder are still ending: try again in a moment")
	old_pid := hc.pid
	old_instance := strings.clone(hc.instance, context.temp_allocator)
	old_path := strings.clone(hc.path, context.temp_allocator)
	alive := holder_alive()
	if stop && alive {
		now, ok := lock_proc_ident(old_pid)
		if !holder_stop_ours(hc.pid_start, now, ok) do return fail("that process is not a session holder this Deckhand started: nothing was stopped")
		log_ln("Deckhand: session holder: stopping the one that stopped answering (pid", old_pid, ") as the user asked; its sessions end")
		holder_stop_pid(old_pid, hc.pid_start) // checked again before each signal
		if hc.path != "" do sock_unlink(hc.path)
		alive = false
	}
	// the tabs whose process runs on in it (their terminal ids), and what this core let go of
	// meanwhile (every terminal that ended here: those minus the waiting ones)
	away := make(map[u64]u32, 8, context.temp_allocator)
	for s in state.open_sessions do for &tab in s.tabs do if id := tab_held_away(&tab); id != 0 do away[tab.id] = id
	released := make(map[u32]bool, 8, context.temp_allocator)
	let_go := make([dynamic]u32, context.temp_allocator) // hc.released as it was (put back if no attach)
	sync.lock(&hc.mu)
	for id in hc.released {
		released[id] = true
		append(&let_go, id)
	}
	sync.unlock(&hc.mu)
	for _, id in away do delete_key(&released, id)
	if !alive do holder_away_end(away, "stopped")

	holder_client_reset()
	old_start := hc.pid_start
	// still running: that holder alone (never its socket removed, never another launched)
	if !(alive ? holder_attach_only(old_path) : holder_client_start()) {
		// as it was: lost (the held ids and the old instance are saved for the next launch)
		delete(hc.instance)
		delete(hc.path)
		hc.instance, hc.path = strings.clone(old_instance), strings.clone(old_path)
		hc.pid, hc.pid_start = old_pid, old_start
		sync.lock(&hc.mu)
		held_ids_map(&hc.released)
		for id in let_go do hc.released[id] = true // released at a later attach (holder_adopt_all)
		sync.unlock(&hc.mu)
		sync.atomic_store(&hc.lost, true)
		hc.recover_failed = alive
		window_state_changed()
		if alive do return fail("the session holder still isn't answering: no second one is started beside it")
		return fail("a new session holder did not start: new tabs still stop when Deckhand's core restarts")
	}
	// the old run still there (the same instance): its terminals go back to the tabs that waited.
	// Its pid now answering as another instance, or not running: that run is gone with its sessions.
	same := alive && hc.instance == old_instance
	gone := !pid_running(old_pid) || (hc.pid == old_pid && !same)
	if same {
		delete(held_holder)
		held_holder = strings.clone(hc.instance)
		for &s in state.open_sessions do for &tab in s.tabs do if id, has := away[tab.id]; has {
			tab.held, tab.held_away = id, 0
			tab.status = .Not_Started // adopt_tab takes its Term again
		}
	} else if gone && alive do holder_away_end(away, "stopped")
	holder_adopt_all(same ? released : nil) // its ids are that run's: another run's may overlap
	// a waiting tab whose terminal the holder no longer lists (it exited meanwhile): ended here
	n := 0
	for &s in state.open_sessions do for &tab in s.tabs do if _, has := away[tab.id]; has && same {
		if tab.status == .Running {
			n += 1
			continue
		}
		tab.status = .Exited
		if t := term_of(tab.id); t != nil do holder_term_ended(t, "it ended in the session holder")
		socket_forget_tab(tab.id)
	}
	log_fln("Deckhand: session holder: attached again (%s), %d session(s) back", same ? "the same run" : "a new one", n)
	if auto do window_toast("Session holder restarted: the last one stopped. Tabs that ran in it ended; services start again.")
	else if n > 0 do window_toast(fmt.tprintf("The session holder is back: %d session%s reconnected, and new tabs keep running again.", n, n == 1 ? "" : "s"))
	else do window_toast("A session holder runs again: tabs opened from now on keep running when Deckhand's core restarts.")
	window_state_changed()
	return {ok = true}
}

// Recover automatically's schedule: tries so far (since the last steady holder), the next one's
// time and the last success's (ms on a monotonic clock).
Holder_Auto :: struct {
	n:     int,
	next:  i64,
	ok_at: i64,
}
holder_auto: Holder_Auto

HOLDER_AUTO_DELAYS := [?]i64{5_000, 30_000, 120_000, 600_000} // after the 1st, 2nd, 3rd, later tries
HOLDER_AUTO_STEADY :: 600_000 // a holder up this long: its loss starts the schedule over

// Whether to try now (and the try counted) for a holder that is dead (proven) or not. Pure.
holder_auto_due :: proc(a: ^Holder_Auto, now: i64, dead: bool) -> bool {
	if !dead do return false
	if a.ok_at != 0 && now - a.ok_at >= HOLDER_AUTO_STEADY do a^ = {}
	if a.n > 0 && now < a.next do return false
	a.next = now + HOLDER_AUTO_DELAYS[min(a.n, len(HOLDER_AUTO_DELAYS) - 1)]
	a.n += 1
	return true
}

// The holder this run used is lost and proven gone: its pid runs nothing, or another process (its
// start time is not the one recorded). Not answering alone (away, hung, stopped) is not enough.
holder_proven_dead :: proc() -> bool {
	if !state.settings.keep_sessions || !sync.atomic_load(&hc.lost) || hc.handed || hc.pid <= 0 do return false
	now, ok := lock_proc_ident(hc.pid)
	if !ok || !pid_running(hc.pid) do return true
	return hc.pid_start != 0 && now.start != hc.pid_start
}

// Main thread, every tick: Recover automatically (see the top).
holder_auto_tick :: proc() {
	@(static) t0: time.Tick
	if replica_process || !holder_proven_dead() || holder_tabs_ending() do return
	if t0 == {} do t0 = time.tick_now()
	now := i64(time.duration_milliseconds(time.tick_since(t0))) + 1
	if !holder_auto_due(&holder_auto, now, true) do return
	r := holder_recover(false, auto = true)
	if r.ok do holder_auto.ok_at = now
	else do log_ln("Deckhand: session holder: Recover automatically failed:", r.error, "- tried again in", HOLDER_AUTO_DELAYS[min(holder_auto.n - 1, len(HOLDER_AUTO_DELAYS) - 1)] / 1000, "s")
}

// The tabs that waited for a holder that is gone now: they end here, saying why, and restart as
// usual (their tokens go with their processes).
@(private = "file")
holder_away_end :: proc(away: map[u64]u32, why: string) {
	for &s in state.open_sessions do for &tab in s.tabs do if _, has := away[tab.id]; has {
		tab.held_away = 0
		if t := term_of(tab.id); t != nil do holder_term_ended(t, fmt.tprintf("the session holder %s", why))
		socket_forget_tab(tab.id)
	}
}

@(private = "file")
holder_term_ended :: proc(t: ^Term, what: string) {
	t.holder_away, t.holder_lost = 0, true
	msg := fmt.tprintf("\r\n\x1b[2m[%s: this session ended]\x1b[0m", what)
	term_vt_write(t, transmute([]u8)msg)
	t.changed = true
}

// Whether the process now at the attached holder's pid is that holder (Stop signals it): it runs a
// session holder binary and started when the one this core attached to did (recorded_start, at
// attach). A pid reused since (another Deckhand's holder, say) never matches.
holder_stop_ours :: proc(recorded_start: i64, now: Lock_Holder, ok: bool) -> bool {
	return ok && recorded_start != 0 && now.start == recorded_start && strings.has_suffix(now.exe, "/" + HOLDER_BIN)
}
