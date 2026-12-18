package core

// The service state machine (services.odin svc_step) swept exhaustively, as docs/plans/
// mods-and-services.md §6 P3 asks: two services that try to share a port, every sequence of
// actions to depth 4 from two starting worlds, over start, stop (also during stopping), restart,
// exit 0, exit 1, a leader that exits while a member keeps the port, failed health checks, the
// start timeout, the timers, a core restart (and one whose holder was replaced meanwhile), a holder
// that stops answering (and still does not after PONG_TIMEOUT), a holder that is gone, a holder that
// attaches, a saved spec, a spec file edited on disk, delete and Stop All; and, while the core is
// down, a holder whose groups all died and whose group ids another session reused, in this boot
// or after a reboot (Linux's start times count from the boot, so a reused id's may fall in the
// old instance's window).
//
// A small world stands in for the runner (services_run.odin): processes (each service's leader and
// one member of its group), the holder (attached, not answering, gone; its instance), the spec file
// on disk, a clock; each group's id, which a process of another session may hold once the group is
// gone, and the start times the runner's identity rule reads (svc_member_ours, svc_exit_bound,
// svc_boot_same: the runner's own). It does what each effect says and reports back as the runner
// does. After every step: svc_check on each machine, the world's own safety (one live group per
// service; no spawn without a holder, from an unapproved hash, or while the last group lives; no
// signal to another session's process), and a reference twin,
// written apart from the machine, that says what must hold from the world alone (who stopped it,
// which statuses need a live leader, no process for a machine that records none). Each hard
// branch is counted ("sometimes") and must have run.

import "core:fmt"
import "core:testing"

@(private = "file")
SW_PORT_OWNER :: 0 // service 0 declares the port; service 1's program binds it too, undeclared

@(private = "file")
Sw_Svc :: struct {
	m:          Svc,
	exists:     bool,
	file:       u64, // the spec file's hash on disk
	leader:     bool, // the program (the group's leader) runs
	member:     bool, // a member of its group runs (it holds the port once the leader is gone)
	inst_epoch: int, // the holder instance it was spawned in
	twin_off:   bool, // the twin: a caller stopped it, and no Start since
	// its group as the record has it (the runner's Service_Instance) and the processes in its id
	g_start:    i64, // the leader's (and the member's) start time
	g_seen:     i64, // the leader last seen alive
	g_mark:     i64, // the exit's bound, once not live
	g_boot:     int,
	alien:      bool, // a process of another session holds the group's id (pid = pgid): never ours
	alien_at:   i64, // its start time
}

@(private = "file")
Sw_Holder :: enum u8 {Attached, Away, Gone}

@(private = "file")
Sw_World :: struct {
	now:       i64,
	holder:    Sw_Holder,
	epoch:     int,
	next_hash: u64,
	s:         [2]Sw_Svc,
	bad:       string, // the first safety violation the world saw
	starting:  int, // a caller's Start or Restart of this service runs now (+1; 0: none)
	clock:     i64, // start times' clock (one step per action)
	boot:      int,
}

@(private = "file")
Sw_Hit :: enum {
	Backoff,
	Crash_Loop,
	Port_Refusal,
	Claim,
	Claim_Other_Holder,
	Orphan_Reclaim,
	Cleanup_Kills_Member,
	Stop_Beats_Restart,
	Away_Past_Pong,
	Waiting_Then_Started,
	Changed_Review,
	Foreign_Spared, // a cleanup, kill or Stop All looked at a group whose id another session holds
	Other_Boot_Forgotten, // a record of another boot, a process in its group's id: forgotten
}

@(private = "file")
sw_hits: [Sw_Hit]int

@(private = "file")
sw_facts :: proc(w: ^Sw_World) -> Svc_Facts {
	h := Svc_Holder.None
	switch w.holder {
	case .Attached: h = .Attached
	case .Away:     h = .Away
	case .Gone:     h = .None
	}
	return {now = w.now, holder = h, keep_sessions = true, env_ready = true}
}

@(private = "file")
sw_fail :: proc(w: ^Sw_World, why: string) {
	if w.bad == "" do w.bad = why
}

// Its record as the runner keeps it (one group id per service: 100 + i).
@(private = "file")
sw_inst :: proc(sv: ^Sw_Svc, i: int) -> Service_Instance {
	return {pid = i32(100 + i), pgid = i32(100 + i), start_time = sv.g_start, seen_at = sv.g_seen, exit_mark = sv.m.live ? 0 : sv.g_mark}
}

// The runner's kill of what in the group is its own (svc_group_ours: services_cleanup, the stop
// path's group signal, Stop All): the leader, the member, never another session's process.
@(private = "file")
sw_kill_ours :: proc(w: ^Sw_World, i: int) {
	sv := &w.s[i]
	inst := sw_inst(sv, i)
	l := sv.leader && svc_member_ours(inst, sv.leader, inst.pid, sv.g_start)
	m := sv.member && svc_member_ours(inst, sv.leader, inst.pid + 100, sv.g_start)
	f := sv.alien && svc_member_ours(inst, sv.leader, inst.pid, sv.alien_at)
	if f || (sv.alien && (l || m)) do sw_fail(w, "a process of another session signalled (its group id reused)")
	if sv.alien do sw_hits[.Foreign_Spared] += 1
	if l do sv.leader = false
	if m do sv.member = false
}

// One event into service i's machine, then what its effects do in the world (as services_event).
@(private = "file")
sw_event :: proc(w: ^Sw_World, i: int, ev: Svc_Ev, depth := 0) -> Svc_Refusal {
	sv := &w.s[i]
	if !sv.exists do return .None
	before := sv.m
	if ev.kind == .Stop && before.status == .Stopping && (before.intent == .Restart || before.intent == .Replace || before.intent == .Recover) do sw_hits[.Stop_Beats_Restart] += 1
	fx, no := svc_step(&sv.m, ev, sw_facts(w))
	if no != .None do return no
	if before.live && !sv.m.live do sv.g_mark = svc_exit_bound(sw_inst(sv, i)) // svc_retire
	if depth > 8 {
		sw_fail(w, "effects nested too deep")
		return .None
	}
	if sv.m.status == .Backoff && before.status != .Backoff do sw_hits[.Backoff] += 1
	if sv.m.why == .Changed && sv.m.status == .Stopped do sw_hits[.Changed_Review] += 1
	if .Term in fx {} // the world's programs exit on their own actions (exit 0, exit 1) or SIGKILL
	if .Kill in fx {
		if sv.leader || sv.member || sv.alien {
			was := sv.leader
			sw_kill_ours(w, i)
			if was && !sv.leader && sv.m.live {
				sv.g_seen = w.clock // the holder reports it as it happens
				sw_event(w, i, {kind = .Exited, exit = {known = true, signal = 9}}, depth + 1)
			}
			if sv.m.prev && !sv.leader && !sv.member do sw_event(w, i, {kind = .Group_Gone}, depth + 1)
		}
	}
	if .Cleanup in fx && !sv.m.live { 	// never the live instance's group (the machine asks for the last one's)
		if sv.member do sw_hits[.Cleanup_Kills_Member] += 1
		sw_kill_ours(w, i)
		if sv.m.prev && !sv.leader && !sv.member do sw_event(w, i, {kind = .Group_Gone}, depth + 1)
	}
	if .Spawn in fx {
		if w.holder != .Attached do sw_fail(w, "a spawn with no holder attached")
		if sv.leader || sv.member do sw_fail(w, "a spawn while a member of the last group lives")
		if sv.m.prev || sv.m.live do sw_fail(w, "a spawn while the machine records a group")
		if sv.twin_off && w.starting != i + 1 do sw_fail(w, "a spawn after a caller's Stop")
		if sv.file != sv.m.approved {
			sw_event(w, i, {kind = .Spawn_Failed, matches = false}, depth + 1)
		} else if i == SW_PORT_OWNER && (w.s[1].leader || w.s[1].member) {
			sw_hits[.Port_Refusal] += 1
			sw_event(w, i, {kind = .Port_Busy}, depth + 1)
		} else {
			sv.leader, sv.member = true, true
			sv.inst_epoch = w.epoch
			sv.alien = false // a new group: a new id
			sv.g_start, sv.g_seen, sv.g_mark, sv.g_boot = w.clock, w.clock, 0, w.boot
			sw_event(w, i, {kind = .Spawned, hash = sv.file}, depth + 1)
			if sv.m.inst_hash != sv.m.approved do sw_fail(w, "an instance started from a hash that is not approved")
		}
	}
	if .Probe in fx do sw_event(w, i, {kind = sv.leader ? .Health_Ok : .Health_Fail}, depth + 1)
	if .Bell in fx && sv.m.why == .Crash_Loop do sw_hits[.Crash_Loop] += 1
	if .Remove in fx do sv.exists = false
	return .None
}

@(private = "file")
sw_tick_all :: proc(w: ^Sw_World) {
	for i in 0 ..< 2 {
		sv := &w.s[i]
		if !sv.exists do continue
		if sv.m.live && sv.leader do sv.g_seen = w.clock // the runner's look each second
		// the runner's watch: the last group gone
		if sv.m.prev && !sv.leader && !sv.member do sw_event(w, i, {kind = .Group_Gone})
		was_waiting := sv.m.status == .Waiting
		sw_event(w, i, {kind = .Tick})
		if was_waiting && sv.m.status == .Starting && sv.m.live do sw_hits[.Waiting_Then_Started] += 1
	}
}

// The program (and its group) exits; its holder reports it when it is attached.
@(private = "file")
sw_exit :: proc(w: ^Sw_World, i: int, code: i32, member_stays: bool) {
	sv := &w.s[i]
	if !sv.exists || !sv.leader do return
	sv.leader = false
	if !member_stays do sv.member = false
	if w.holder == .Attached && sv.m.live {
		sv.g_seen = w.clock // the holder reports it as it happens (services_watch)
		held := member_stays && i == SW_PORT_OWNER
		sw_event(w, i, {kind = .Exited, exit = {known = true, code = code}, port_held = held})
	} else if sv.m.status == .Away && !sv.member {
		sw_event(w, i, {kind = .Holder_Gone}) // every member is dead: proven, nothing runs twice
	} else if sv.m.live && sv.m.status != .Away {
		sw_event(w, i, {kind = .Exited}) // no holder reports it: the runner finds its leader dead
	}
	if sv.m.prev && !sv.leader && !sv.member do sw_event(w, i, {kind = .Group_Gone})
}

// A new core: each machine from what the registry keeps, then the claim and Boot.
@(private = "file")
sw_core_restart :: proc(w: ^Sw_World) {
	for i in 0 ..< 2 {
		sv := &w.s[i]
		if !sv.exists do continue
		old := sv.m
		sv.m = Svc{approved = old.approved, stopped_by_user = old.stopped_by_user, restarts = old.restarts, last_exit = old.last_exit, live = old.live, inst_hash = old.inst_hash, prev = old.prev, restart = old.restart, start = old.start, health = old.health, changed = sv.file != old.approved}
		// services_load: a record of another boot is forgotten, never signalled
		if (sv.m.live || sv.m.prev) && !svc_boot_same(fmt.tprint(sv.g_boot), fmt.tprint(w.boot)) {
			if sv.alien do sw_hits[.Other_Boot_Forgotten] += 1
			sv.m.live, sv.m.prev, sv.m.inst_hash = false, false, 0
		}
		claim := Svc_Claim.None
		if sv.m.live {
			switch {
			case w.holder == .Attached && sv.inst_epoch == w.epoch && sv.leader:
				claim = .Claimed
				sv.g_seen = w.clock
				sw_hits[.Claim] += 1
			case w.holder == .Away && sv.inst_epoch == w.epoch:
				claim = .Away
			case:
				claim = .Dead
				if sv.inst_epoch != w.epoch do sw_hits[.Claim_Other_Holder] += 1
				if sv.member do sw_hits[.Orphan_Reclaim] += 1
			}
		}
		sw_event(w, i, {kind = .Boot, claim = claim})
	}
}

SW_ACTIONS :: 32

@(private = "file")
sw_act :: proc(w: ^Sw_World, a: int) {
	w.clock += 1
	if a < 22 {
		i := a % 2
		sv := &w.s[i]
		if !sv.exists do return
		switch a / 2 {
		case 0:
			w.starting = i + 1
			if sw_event(w, i, {kind = .Start}) == .None do sv.twin_off = false
			w.starting = 0
		case 1:
			sw_event(w, i, {kind = .Stop})
			sv.twin_off = true
		case 2:
			w.starting = i + 1
			if sw_event(w, i, {kind = .Restart}) == .None do sv.twin_off = false
			w.starting = 0
		case 3: sw_exit(w, i, 0, false)
		case 4: sw_exit(w, i, 1, false)
		case 5: sw_exit(w, i, 0, true)
		case 6:
			for _ in 0 ..< SVC_UNHEALTHY_AFTER do sw_event(w, i, {kind = .Health_Fail})
		case 7:
			if sv.m.status == .Starting && sv.m.start_deadline > w.now {
				w.now = sv.m.start_deadline
				sw_tick_all(w)
			}
		case 8:
			w.next_hash += 1
			sv.file = w.next_hash
			sw_event(w, i, {kind = .Saved, hash = w.next_hash})
		case 9:
			w.next_hash += 1
			sv.file = w.next_hash
			sw_event(w, i, {kind = .File_Changed, matches = false})
		case 10:
			sw_event(w, i, {kind = .Delete})
		}
		return
	}
	switch a {
	case 22: // the next timer
		next := i64(0)
		for sv in w.s do if sv.exists do for t in ([]i64{sv.m.backoff_at, sv.m.start_deadline, sv.m.kill_at, sv.m.health_at}) do if t > w.now && (next == 0 || t < next) do next = t
		w.now = next != 0 ? next : w.now + 1000
		sw_tick_all(w)
	case 23:
		sw_core_restart(w)
	case 24: // the holder died while the core was down: a new one attaches at the restart
		for &sv in w.s do sv.leader = false // the kept slave fd: each leader gets SIGHUP
		w.epoch += 1
		w.holder = .Attached
		sw_core_restart(w)
	case 25:
		if w.holder != .Attached do return
		w.holder = .Away
		for i in 0 ..< 2 do sw_event(w, i, {kind = .Holder_Away})
	case 26:
		if w.holder != .Away do return
		w.now += 30_000 // PONG_TIMEOUT: tabs start fresh then; services stay away
		sw_tick_all(w)
		for sv in w.s do if sv.exists && sv.m.status == .Away do sw_hits[.Away_Past_Pong] += 1
	case 27:
		if w.holder == .Gone do return
		w.holder = .Gone
		for &sv in w.s do sv.leader = false // members outlive their leader: orphans
		for i in 0 ..< 2 do sw_event(w, i, {kind = .Holder_Gone})
		for i in 0 ..< 2 do if w.s[i].exists && w.s[i].m.prev && !w.s[i].member do sw_event(w, i, {kind = .Group_Gone})
	case 28:
		switch w.holder {
		case .Attached:
			return
		case .Away: // the same holder answers again: the claim takes them back
			w.holder = .Attached
			for i in 0 ..< 2 {
				sv := &w.s[i]
				if sv.exists && sv.m.status == .Away && sv.inst_epoch == w.epoch && sv.leader do sw_event(w, i, {kind = .Holder_Back})
				else if sv.exists && sv.m.status == .Away do sw_event(w, i, {kind = .Holder_Gone})
			}
		case .Gone: // Restart session holder, or Recover automatically (proven gone)
			w.epoch += 1
			w.holder = .Attached
		}
		sw_tick_all(w)
	case 29: // Stop All: the core's stop path ends every group (SIGKILL by 10 s at the latest)
		for i in 0 ..< 2 do sw_event(w, i, {kind = .Stop_All})
		for i in 0 ..< 2 {
			sv := &w.s[i]
			if !sv.exists do continue
			was := sv.leader
			if sv.m.live || sv.m.prev do sw_kill_ours(w, i)
			if was && !sv.leader && sv.m.live do sw_event(w, i, {kind = .Exited})
			if sv.m.prev && !sv.leader && !sv.member do sw_event(w, i, {kind = .Group_Gone})
		}
	case 30, 31:
		// while the core is down every process of each group dies (its holder too, unless it hangs)
		// and another session takes each group's id; then the core starts. 31: across a reboot,
		// whose start times begin again (Linux): the reused id's start falls in the old window
		reboot := a == 31
		if reboot {
			w.boot += 1
			w.clock = 1
		}
		if reboot || w.holder != .Away {
			w.epoch += 1
			w.holder = .Attached
		}
		w.clock += 1
		for &sv in w.s {
			if !sv.exists || !(sv.m.live || sv.m.prev) do continue
			sv.leader, sv.member = false, false
			sv.alien, sv.alien_at = true, reboot ? sv.g_start : w.clock
		}
		sw_core_restart(w)
	}
}

// The twin and the world's safety, after every step: "" or why not.
@(private = "file")
sw_check :: proc(w: ^Sw_World) -> string {
	if w.bad != "" do return w.bad
	for sv, i in w.s {
		if !sv.exists do continue
		m := sv.m
		if why := svc_check(m); why != "" do return fmt.tprintf("service %d: %s", i, why)
		if m.stopped_by_user != sv.twin_off do return fmt.tprintf("service %d: stopped_by_user %v, the twin says %v", i, m.stopped_by_user, sv.twin_off)
		#partial switch m.status {
		case .Starting, .Running, .Unhealthy:
			if !sv.leader do return fmt.tprintf("service %d: %v with no program running", i, m.status)
			if w.holder != .Attached do return fmt.tprintf("service %d: %v while its holder is not attached", i, m.status)
		case .Away:
			if w.holder == .Attached && sv.inst_epoch == w.epoch do return fmt.tprintf("service %d: away while its holder answers", i)
		case .Stopped, .Backoff, .Waiting, .Failed:
			if sv.leader do return fmt.tprintf("service %d: %v while its program runs", i, m.status)
		}
		if !m.live && !m.prev && (sv.leader || sv.member) do return fmt.tprintf("service %d: a process the machine does not record (leader %v, member %v)", i, sv.leader, sv.member)
		if sv.alien && (sv.leader || sv.member) do return fmt.tprintf("service %d: a group id another session holds while the group lives", i)
		if m.live && sv.file == m.approved && m.inst_hash != m.approved && m.status != .Stopping && m.status != .Away do return fmt.tprintf("service %d: runs an old hash outside stopping", i)
	}
	return ""
}

@(private = "file")
sw_seed :: proc(kind: int) -> Sw_World {
	w := Sw_World{now = 1, holder = .Attached, epoch = 1, next_hash = 10, clock = 1}
	for &sv, i in w.s {
		sv.exists = true
		sv.file = u64(i + 1)
		sv.m.approved = sv.file
		sv.m.restart = i == 0 ? .On_Failure : .Always
		sv.m.health = i == 0
		sv.m.start = .Deckhand
	}
	if kind == 1 {
		// service 0 running; service 1 in backoff after four failed starts (one more: a crash loop)
		sw_event(&w, 0, {kind = .Start})
		w.now = 2
		sw_event(&w, 0, {kind = .Health_Ok})
		w.s[1].m.fails = {1, 1, 1, 1, 0}
		w.s[1].m.status = .Backoff
		w.s[1].m.backoff_at = 500
		w.s[1].m.backoff_n = 4
	}
	return w
}

@(private = "file")
Sw_Run :: struct {
	steps: int,
	bad:   string,
	path:  [4]int,
}

@(private = "file")
sw_dfs :: proc(w: Sw_World, depth: int, run: ^Sw_Run) {
	if depth == 4 || run.bad != "" do return
	for a in 0 ..< SW_ACTIONS {
		n := w
		sw_act(&n, a)
		run.steps += 1
		run.path[depth] = a
		if why := sw_check(&n); why != "" {
			run.bad = fmt.tprintf("%s after actions %v", why, run.path[:depth + 1])
			return
		}
		sw_dfs(n, depth + 1, run)
		if run.bad != "" do return
	}
}

@(test)
services_sweep_depth4 :: proc(t: ^testing.T) {
	sw_hits = {}
	run: Sw_Run
	for seed in 0 ..< 2 {
		w := sw_seed(seed)
		if why := sw_check(&w); !testing.expectf(t, why == "", "seed %d: %s", seed, why) do return
		sw_dfs(w, 0, &run)
		if !testing.expectf(t, run.bad == "", "seed %d: %s", seed, run.bad) do return
	}
	// 32 actions to depth 4 from each seed: 2 × (32 + 32² + 32³ + 32⁴) steps
	testing.expect_value(t, run.steps, 2 * (32 + 1024 + 32_768 + 1_048_576))
	for n, hit in sw_hits do testing.expectf(t, n > 0, "never reached: %v", hit)
	fmt.printfln("services sweep: %d steps; sometimes: %v", run.steps, sw_hits)
}

// The sweep's checks go red on a deliberate fault: a machine that starts a stopped service on its
// backoff timer anyway (stop does not win), and one that forgets the group cleanup before a start.
@(test)
services_sweep_catches_faults :: proc(t: ^testing.T) {
	// fault 1: a Stop that leaves the flag unset (as if stop did not win): the twin sees it
	{
		w := sw_seed(1)
		sw_event(&w, 1, {kind = .Stop})
		w.s[1].twin_off = true
		w.s[1].m.stopped_by_user = false // the fault
		testing.expect(t, sw_check(&w) != "", "a lost stopped_by_user must fail the twin")
	}
	// fault 2: a spawn while the last group's member lives (no cleanup before the start)
	{
		w := sw_seed(1)
		sw_exit(&w, 0, 1, true) // leader exits, a member stays; the machine cleans it up
		w.s[0].member = true // the fault: the cleanup did not kill it
		w.s[0].m.prev = false
		w.s[0].m.status = .Stopped
		w.s[0].m.backoff_at = 0
		sw_event(&w, 0, {kind = .Start})
		testing.expect(t, sw_check(&w) != "", "a start beside a live member of the last group must fail")
	}
	// fault 3: an instance whose hash is not the approved one, running: svc_check says so
	{
		w := sw_seed(1)
		w.s[0].m.inst_hash = 999
		testing.expect(t, svc_check(w.s[0].m) != "", "an unapproved hash running must fail svc_check")
	}
}
