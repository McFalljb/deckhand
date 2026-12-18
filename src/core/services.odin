package core

// Services (docs/plans/mods-and-services.md §4, phase P3): programs Deckhand keeps alive, such as
// a local web server. The session holder keeps each one's process (one holder terminal per
// service, its output in a log file: services_run.odin); the core holds the policy. This file
// is the model:
//
//   service_spec_parse(toml)        a spec (<data>/services/<name>/service.toml): P3's keys only,
//                                   by the strict line parser mod.toml uses
//   service_spec_hash(toml, argv0)  the approved hash (§4.2)
//   svc_step(m, ev, facts)          the state machine, pure: an event in, the effects out
//                                   (spawn, the stop signals, the group cleanup, a probe); the
//                                   runner does them and reports back as events
//   svc_check(m), services_check()  the invariants (§6 P3), after every command in tests and scenes
//
// The machine (Svc) is plain data with no pointers, so the exhaustive sweep
// (services_sweep_test.odin) copies it freely and the Quint model's traces replay against it
// (formal_itf_replay_test.odin).

import "core:crypto/hash"
import "core:encoding/hex"
import "core:fmt"
import "core:strconv"
import "core:strings"

SERVICES_MAX :: 32 // persistent services per machine (§4.2)
SERVICE_SPEC_MAX :: 64 * 1024
SERVICE_ARGV_MAX :: 64
SERVICE_ARGV_BYTES :: 16 * 1024
SERVICE_PORTS_MAX :: 8
SERVICE_PASS_ENV_MAX :: 32
SERVICE_NAME_MAX :: 80
SERVICE_DESC_MAX :: 512

// The fixed times of P3 (§4.2, §4.3), in milliseconds.
SVC_START_TIMEOUT_MS :: 60_000 // the longest `starting` lasts
SVC_ALIVE_MS :: 3_000 // without a health check: up once alive this long
SVC_STOP_GRACE_MS :: 10_000 // SIGTERM, then SIGKILL after this
SVC_KILL_AGAIN_MS :: 2_000 // after SIGKILL, looked at (and killed) again this often until gone
SVC_PROBE_STARTING_MS :: 1_000 // health checks while starting
SVC_PROBE_EVERY_MS :: 30_000 // ...and once running
SVC_UNHEALTHY_AFTER :: 3 // failed checks in a row
SVC_BACKOFF_MAX_MS :: 300_000
SVC_BACKOFF_RESET_MS :: 600_000 // backoff starts over after this long running
SVC_LOOP_WINDOW_MS :: 600_000
SVC_LOOP_FAILS :: 5 // failed starts within the window: failed (a crash loop)
SVC_DAEMON_MS :: 3_000 // exit 0 sooner than this with the port still held: it daemonized
SVC_CLEANUP_RETRY_MS :: 1_000 // a start waits this long for the last group to go (uncounted)

Service_Status :: enum u8 {
	Stopped,
	Waiting, // a start is due but no holder is attached (or the login environment is not read yet)
	Starting,
	Running,
	Unhealthy,
	Stopping,
	Backoff,
	Away, // the holder that keeps it is not answering: it may still run there, so never started twice
	Failed,
}

// What follows `stopping` (§4.3).
Service_Intent :: enum u8 {None, Stop, Restart, Recover, Replace, Delete}

Service_Restart :: enum u8 {On_Failure, Always, Never}
Service_Start :: enum u8 {Deckhand, Manual}

// Why a service is where it is, for its card (services_why_text).
Service_Why :: enum u8 {
	None,
	Keep_Sessions_Off,
	Changed,
	Port_Busy,
	Start_Error,
	Crash_Loop,
	Daemonized,
	Exited,
	Unhealthy,
	Start_Timeout,
	Holder_Gone,
}

// A command the machine turns down (the command's error: services_refusal_text).
Svc_Refusal :: enum u8 {None, Away, Changed, Keep_Off, Deleting}

Svc_Exit :: struct {
	known:  bool,
	code:   i32,
	signal: i32,
}

// One service's state machine. Times are milliseconds on the runner's clock; 0 = no timer.
Svc :: struct {
	status:          Service_Status,
	intent:          Service_Intent, // only in Stopping
	why:             Service_Why,
	stopped_by_user: bool, // a caller stopped it: no start policy applies until someone sends Start (saved)
	changed:         bool, // the spec file no longer matches the approved hash: nothing new starts
	deleted:         bool, // deleted (the runner removes it)
	restart:         Service_Restart,
	start:           Service_Start,
	health:          bool, // a tcp health check is declared
	approved:        u64, // the approved hash (its first 8 bytes)
	live:            bool, // an instance was spawned and its leader is not known to have exited
	inst_hash:       u64, // the hash the live instance runs
	prev:            bool, // an earlier instance's group is not proven empty yet: no start until it is
	backoff_at:      i64, // Backoff only
	start_deadline:  i64, // Starting only
	kill_at:         i64, // Stopping only: SIGKILL (again) then
	health_at:       i64, // Starting, Running, Unhealthy: the next check (or, with none, up at)
	spawned_at:      i64,
	up_since:        i64,
	exited_at:       i64, // the observed exit: the group cleanup kills members that started by then
	fails:           [SVC_LOOP_FAILS]i64, // the latest failed starts (0 = none)
	backoff_n:       u8,
	health_fails:    u8,
	again:           bool, // the next spawn is a restart (counted in restarts)
	restarts:        u32,
	last_exit:       Svc_Exit,
}

Svc_Holder :: enum u8 {Attached, None, Away}

// What the runner knows when it steps the machine.
Svc_Facts :: struct {
	now:           i64,
	holder:        Svc_Holder,
	keep_sessions: bool,
	env_ready:     bool, // the login environment was read (the first start waits for it, as jobs do)
}

Svc_Ev_Kind :: enum u8 {
	Start, // a caller's Start
	Stop, // a caller's Stop (sets stopped_by_user)
	Restart,
	Delete,
	Stop_All, // Quit Deckhand and Stop All Sessions: stopped, not by the user
	Saved, // the local user saved a spec: hash
	File_Changed, // the spec file was read: matches the approved hash or not
	Boot, // the core started: claim says what became of the recorded instance
	Spawned, // hash: what the spawn parsed
	Spawn_Failed, // a start error (counted); matches false: the file changed at the spawn (not counted)
	Port_Busy, // a declared port is held by another program (counted)
	Exited, // the leader exited: exit, port_held (its group still listens on a declared port)
	Group_Gone, // no member of the group is left
	Health_Ok,
	Health_Fail,
	Tick, // the timers
	Holder_Away, // the holder that keeps it stopped answering
	Holder_Gone, // ...and is proven gone (or every member of the group is dead)
	Holder_Back, // ...and attached again, and the claim matched
}

Svc_Claim :: enum u8 {None, Claimed, Away, Dead}

Svc_Ev :: struct {
	kind:      Svc_Ev_Kind,
	claim:     Svc_Claim,
	hash:      u64,
	matches:   bool,
	exit:      Svc_Exit,
	port_held: bool,
}

Svc_Effect :: enum u8 {
	Spawn, // start an instance (the runner answers Spawned, Spawn_Failed or Port_Busy)
	Term, // SIGTERM to the group, after the identity check
	Kill, // SIGKILL to the group, after the identity check
	Cleanup, // kill the members of the last group that started by its exit; Group_Gone once empty
	Probe, // a health check (Health_Ok or Health_Fail comes back)
	Bell, // it failed: the bell rings
	Remove, // deleted: the runner forgets it
}
Svc_Effects :: bit_set[Svc_Effect;u8]

// ---- the machine ----

svc_step :: proc(m: ^Svc, ev: Svc_Ev, f: Svc_Facts) -> (fx: Svc_Effects, no: Svc_Refusal) {
	now := f.now
	switch ev.kind {
	case .Start, .Restart:
		if m.deleted || (m.status == .Stopping && m.intent == .Delete) do return {}, .Deleting
		if m.status == .Away do return {}, .Away
		if m.changed do return {}, .Changed
		if !f.keep_sessions do return {}, .Keep_Off
		m.stopped_by_user = false
		switch m.status {
		case .Starting, .Running, .Unhealthy:
			if ev.kind == .Restart {
				m.again = true
				fx += svc_stop_begin(m, .Restart, now)
			}
		case .Stopping:
			// starts once the group is gone (a replace starts on the new spec anyway)
			if m.intent == .Stop || m.intent == .Recover do m.intent = m.live && m.inst_hash != m.approved ? .Replace : .Restart
		case .Failed, .Stopped, .Backoff, .Waiting, .Away:
			if m.status == .Failed {
				m.fails = {}
				m.backoff_n = 0
			}
			m.why = .None
			fx += svc_try_start(m, f)
		}
	case .Stop, .Stop_All:
		if ev.kind == .Stop do m.stopped_by_user = true
		if m.status == .Stopping {
			if m.intent != .Delete do m.intent = .Stop // stop wins
		} else if m.live {
			fx += svc_stop_begin(m, .Stop, now)
		} else {
			svc_settle(m, .Stopped)
			if m.prev do fx += {.Cleanup}
		}
	case .Delete:
		if m.live || m.status == .Stopping {
			if m.status == .Stopping do m.intent = .Delete
			else do fx += svc_stop_begin(m, .Delete, now)
		} else {
			svc_settle(m, .Stopped)
			m.deleted = true
			fx += {.Remove}
			if m.prev do fx += {.Cleanup}
		}
	case .Saved:
		m.approved = ev.hash
		m.changed = false
		m.fails, m.backoff_n = {}, 0
		if m.status == .Failed do svc_settle(m, .Stopped)
		if m.live && m.inst_hash != m.approved {
			switch m.status {
			case .Stopping:
				if m.intent != .Stop && m.intent != .Delete do m.intent = .Replace
			case .Away: // replaced once its holder is back (Holder_Back) or gone
			case .Stopped, .Waiting, .Starting, .Running, .Unhealthy, .Backoff, .Failed:
				fx += svc_stop_begin(m, .Replace, now)
			}
		}
	case .File_Changed:
		m.changed = !ev.matches
	case .Boot:
		// the core started: what the registry kept (approved, flags, the instance) is in m; every
		// timer is the old core's
		m.backoff_at, m.start_deadline, m.kill_at, m.health_at = 0, 0, 0, 0
		m.intent, m.why, m.health_fails = .None, .None, 0
		switch ev.claim {
		case .Claimed:
			m.live = true
			fx += svc_back(m, now)
		case .Away:
			m.live = true
			m.status = .Away
		case .Dead:
			m.live = false
			m.prev = true
			fx += svc_policy(m, f)
		case .None:
			fx += svc_policy(m, f)
		}
	case .Spawned:
		m.live = true
		m.inst_hash = ev.hash
		if m.again do m.restarts += 1
		m.again = false
		m.status, m.why = .Starting, .None
		m.spawned_at = now
		m.start_deadline = now + SVC_START_TIMEOUT_MS
		m.health_at = now + (m.health ? SVC_PROBE_STARTING_MS : SVC_ALIVE_MS)
		m.backoff_at, m.kill_at = 0, 0
		m.health_fails = 0
	case .Spawn_Failed:
		if !ev.matches {
			m.changed = true
			svc_settle(m, .Stopped)
			m.why = .Changed
		} else do fx += svc_fail(m, .Start_Error, now)
	case .Port_Busy:
		fx += svc_fail(m, .Port_Busy, now)
	case .Exited:
		if !m.live do return
		m.last_exit = ev.exit
		m.exited_at = now
		m.live = false
		m.prev = true
		// stopping: the stop path's grace goes on (SIGKILL at kill_at); the intent follows once the
		// group is gone (Group_Gone). Otherwise what is left of the group is killed now
		if m.status == .Stopping do return
		fx += {.Cleanup}
		clean := ev.exit.known && ev.exit.code == 0 && ev.exit.signal == 0
		if clean && ev.port_held && m.status == .Starting && now - m.spawned_at < SVC_DAEMON_MS {
			svc_settle(m, .Failed)
			m.why = .Daemonized
			fx += {.Bell}
		} else if m.restart == .Never || (clean && m.restart == .On_Failure) {
			svc_settle(m, .Stopped)
			m.why = .Exited
		} else {
			fx += svc_fail(m, .Exited, now)
		}
	case .Group_Gone:
		m.prev = false
		if m.status != .Stopping do return
		if m.live do return // the leader still runs: not gone yet
		intent := m.intent
		m.intent, m.kill_at = .None, 0
		switch intent {
		case .Stop, .None:
			svc_settle(m, .Stopped)
		case .Delete:
			svc_settle(m, .Stopped)
			m.deleted = true
			fx += {.Remove}
		case .Restart, .Replace:
			m.status = .Stopped // for svc_try_start
			fx += svc_try_start(m, f)
		case .Recover:
			m.status = .Stopped
			fx += svc_fail(m, m.why != .None ? m.why : .Unhealthy, now)
		}
	case .Health_Ok:
		#partial switch m.status {
		case .Starting:
			svc_up(m, now)
		case .Unhealthy, .Running:
			m.status, m.why = .Running, .None
			m.health_fails = 0
			if now - m.up_since >= SVC_BACKOFF_RESET_MS do m.backoff_n = 0
		}
	case .Health_Fail:
		#partial switch m.status {
		case .Running, .Unhealthy:
			if m.health_fails < 255 do m.health_fails += 1
			if m.health_fails >= SVC_UNHEALTHY_AFTER && m.status == .Running {
				m.status, m.why = .Unhealthy, .Unhealthy
				if m.restart != .Never do fx += svc_stop_begin(m, .Recover, now, .Unhealthy)
			}
		}
	case .Tick:
		#partial switch m.status {
		case .Backoff:
			if m.backoff_at != 0 && now >= m.backoff_at {
				m.backoff_at = 0
				fx += svc_try_start(m, f)
			}
		case .Waiting:
			fx += svc_try_start(m, f)
		case .Starting:
			if now >= m.start_deadline {
				fx += svc_stop_begin(m, .Recover, now, .Start_Timeout)
			} else if now >= m.health_at {
				if m.health {
					fx += {.Probe}
					m.health_at = now + SVC_PROBE_STARTING_MS
				} else do svc_up(m, now)
			}
		case .Running, .Unhealthy:
			if now >= m.health_at {
				if m.health do fx += {.Probe}
				m.health_at = now + SVC_PROBE_EVERY_MS
				if m.status == .Running && now - m.up_since >= SVC_BACKOFF_RESET_MS do m.backoff_n = 0
			}
		case .Stopping:
			if m.kill_at != 0 && now >= m.kill_at {
				fx += {.Kill}
				m.kill_at = now + SVC_KILL_AGAIN_MS
			}
		}
	case .Holder_Away:
		#partial switch m.status {
		case .Starting, .Running, .Unhealthy:
			m.status = .Away
			m.start_deadline, m.health_at = 0, 0
		}
	case .Holder_Gone:
		if !m.live do return
		m.live = false // its leader went with the holder (or is proven dead)
		m.prev = true
		if m.status == .Stopping do return // the stop path finishes (SIGKILL at kill_at, then Group_Gone)
		m.why = .Holder_Gone
		m.status = .Stopped
		fx += {.Cleanup}
		fx += svc_policy_again(m, f)
	case .Holder_Back:
		if m.status == .Away do fx += svc_back(m, now)
	}
	return
}

// Stopped, Backoff or Failed with no timer of another state.
@(private = "file")
svc_settle :: proc(m: ^Svc, s: Service_Status) {
	m.status, m.intent = s, .None
	m.backoff_at, m.start_deadline, m.kill_at, m.health_at = 0, 0, 0, 0
}

@(private = "file")
svc_up :: proc(m: ^Svc, now: i64) {
	m.status, m.why = .Running, .None
	m.up_since = now
	m.start_deadline = 0
	m.health_fails = 0
	m.health_at = now + SVC_PROBE_EVERY_MS
}

// Its instance is claimed again (a core start, or its holder back): up, checked again now; stopped
// when a caller had stopped it, replaced when it runs a hash no longer approved.
@(private = "file")
svc_back :: proc(m: ^Svc, now: i64) -> Svc_Effects {
	svc_up(m, now)
	m.health_at = now
	if m.stopped_by_user do return svc_stop_begin(m, .Stop, now)
	if m.inst_hash != m.approved do return svc_stop_begin(m, .Replace, now)
	return {}
}

// SIGTERM to the group, SIGKILL after the grace.
@(private = "file")
svc_stop_begin :: proc(m: ^Svc, intent: Service_Intent, now: i64, why := Service_Why.None) -> Svc_Effects {
	m.status, m.intent = .Stopping, intent
	if why != .None do m.why = why
	m.backoff_at, m.start_deadline, m.health_at = 0, 0, 0
	m.kill_at = now + SVC_STOP_GRACE_MS
	return {.Term}
}

// What the start policy says at the core's start: start it, or leave it stopped.
@(private = "file")
svc_policy :: proc(m: ^Svc, f: Svc_Facts) -> Svc_Effects {
	svc_settle(m, .Stopped)
	if m.start == .Deckhand && !m.stopped_by_user do return svc_try_start(m, f)
	if m.prev do return {.Cleanup}
	return {}
}

// After its holder went: started again by policy (an uncounted backoff while the group goes),
// unless a caller stopped it.
@(private = "file")
svc_policy_again :: proc(m: ^Svc, f: Svc_Facts) -> Svc_Effects {
	if m.stopped_by_user {
		svc_settle(m, .Stopped)
		return {}
	}
	return svc_try_start(m, f)
}

// A start is due: spawn now, or wait for what it needs (uncounted), or stay stopped.
@(private = "file")
svc_try_start :: proc(m: ^Svc, f: Svc_Facts) -> Svc_Effects {
	if m.stopped_by_user || m.deleted {
		svc_settle(m, .Stopped)
		return m.prev ? {.Cleanup} : {}
	}
	if m.changed {
		svc_settle(m, .Stopped)
		m.why = .Changed
		return m.prev ? {.Cleanup} : {}
	}
	if !f.keep_sessions {
		svc_settle(m, .Stopped)
		m.why = .Keep_Sessions_Off
		return m.prev ? {.Cleanup} : {}
	}
	if m.live do return {} // never a second instance
	if m.prev {
		// the last group first (Cleanup; Group_Gone clears prev), then the start
		svc_settle(m, .Backoff)
		m.backoff_at = f.now + SVC_CLEANUP_RETRY_MS
		return {.Cleanup}
	}
	if f.holder != .Attached || !f.env_ready {
		svc_settle(m, .Waiting)
		return {}
	}
	svc_settle(m, .Starting) // Spawned sets its timers; Spawn_Failed and Port_Busy settle it
	return {.Spawn}
}

// A failed start (counted): backoff, or failed after SVC_LOOP_FAILS within the window.
@(private = "file")
svc_fail :: proc(m: ^Svc, why: Service_Why, now: i64) -> Svc_Effects {
	m.live = false
	m.why = why
	oldest := 0
	for t, i in m.fails do if t < m.fails[oldest] do oldest = i
	m.fails[oldest] = now
	recent := 0
	for t in m.fails do if t != 0 && now - t < SVC_LOOP_WINDOW_MS do recent += 1
	if recent >= SVC_LOOP_FAILS {
		svc_settle(m, .Failed)
		m.why = .Crash_Loop
		return {.Bell}
	}
	svc_settle(m, .Backoff)
	m.backoff_at = now + svc_backoff_ms(m.backoff_n)
	if m.backoff_n < 32 do m.backoff_n += 1
	m.again = true
	return {}
}

// 1 s, 2 s, 4 s … up to 5 min.
svc_backoff_ms :: proc(n: u8) -> i64 {
	if n >= 9 do return SVC_BACKOFF_MAX_MS
	return min(i64(1000) << n, SVC_BACKOFF_MAX_MS)
}

// "" when the machine holds its invariants (§6 P3: 3, 4, 5, 8 and the instance ones), else the
// first that does not.
svc_check :: proc(m: Svc) -> string {
	if m.backoff_at != 0 && m.status != .Backoff do return "a backoff timer outside backoff"
	if m.start_deadline != 0 && m.status != .Starting do return "a start timeout outside starting"
	if m.kill_at != 0 && m.status != .Stopping do return "a kill timer outside stopping"
	if m.health_at != 0 && m.status != .Starting && m.status != .Running && m.status != .Unhealthy do return "a health timer outside starting, running or unhealthy"
	if m.status == .Backoff && m.backoff_at == 0 do return "backoff without its timer"
	if m.status == .Stopping && (m.kill_at == 0 || m.intent == .None) do return "stopping without its kill timer or intent"
	if (m.status == .Starting || m.status == .Running || m.status == .Unhealthy) && m.health_at == 0 do return "up without a health timer"
	if m.status == .Starting && m.start_deadline == 0 do return "starting without its timeout"
	if m.intent != .None && m.status != .Stopping do return "a stop intent outside stopping"
	if m.stopped_by_user {
		#partial switch m.status {
		case .Waiting, .Backoff, .Starting, .Running, .Unhealthy:
			return "stopped by the user, yet it runs or a start is due"
		case .Stopping:
			if m.intent == .Restart || m.intent == .Replace || m.intent == .Recover do return "stopped by the user, yet stopping to start again"
		}
	}
	switch m.status {
	case .Starting, .Running, .Unhealthy, .Away:
		if !m.live do return "up or away without an instance"
	case .Stopped, .Waiting, .Backoff, .Failed:
		if m.live do return "an instance in a state without one"
	case .Stopping:
	}
	if m.live && m.prev do return "an instance started while the last group may live"
	if m.status == .Waiting && m.prev do return "waiting while the last group may live"
	if m.live && m.inst_hash != m.approved {
		ok := m.status == .Away || (m.status == .Stopping && (m.intent == .Replace || m.intent == .Delete || m.intent == .Stop))
		if !ok do return "an instance runs a hash that is not approved"
	}
	if m.deleted && (m.status != .Stopped || m.live) do return "deleted while it may run"
	return ""
}

// ---- the spec ----

Service_Spec :: struct {
	name:        string,
	description: string,
	argv:        []string, // as written (argv[0] resolved when saved: service_resolve_argv0)
	cmd:         string,
	cwd:         string, // as written ("" = ~)
	pass_env:    []string,
	ports:       []int,
	open:        string,
	health_port: int, // tcp:<port>; 0 = none
	restart:     Service_Restart,
	start:       Service_Start,
}

SERVICE_LATER_KEYS :: [?]string{"env", "pin", "start_timeout_s", "nice", "max_memory_mb", "stop_signal", "log_max_mb", "accent"}

// Parses and checks a spec: P3's keys only, unknown ones refused (docs/plans/mods-and-services.md
// §4.2). Temp allocator.
service_spec_parse :: proc(toml_src: string) -> (out: Service_Spec, ok: bool, err: string) {
	if len(toml_src) == 0 || len(toml_src) > SERVICE_SPEC_MAX do return {}, false, "service.toml is empty or too large"
	if strings.index_byte(toml_src, 0) >= 0 do return {}, false, "service.toml holds a NUL byte"
	seen := make(map[string]bool, 16, context.temp_allocator)
	has_name := false
	out.restart, out.start = .On_Failure, .Deckhand
	lines := strings.split_lines(toml_src, context.temp_allocator)
	for i := 0; i < len(lines); {
		line := strings.trim_space(toml_strip_comment(lines[i]))
		i += 1
		if line == "" do continue
		if strings.has_prefix(line, "[") do return {}, false, fmt.tprintf("sections are not allowed in service.toml: %q", cut_utf8(line, 40))
		eq := strings.index_byte(line, '=')
		if eq <= 0 do return {}, false, fmt.tprintf("malformed line in service.toml: %q", cut_utf8(line, 40))
		key := strings.trim_space(line[:eq])
		raw := strings.trim_space(line[eq + 1:])
		if strings.has_prefix(raw, "[") && !strings.has_suffix(raw, "]") {
			ab := strings.builder_make(context.temp_allocator)
			strings.write_string(&ab, raw)
			for i < len(lines) {
				nxt := strings.trim_space(toml_strip_comment(lines[i]))
				i += 1
				if nxt == "" do continue
				strings.write_byte(&ab, ' ')
				strings.write_string(&ab, nxt)
				if strings.has_suffix(nxt, "]") do break
			}
			raw = strings.to_string(ab)
		}
		if key in seen do return {}, false, fmt.tprintf("duplicate key %q in service.toml", key)
		seen[key] = true
		str :: proc(raw, key: string) -> (string, bool, string) {
			v, ok := toml_parse_string(raw, context.temp_allocator)
			if !ok do return "", false, fmt.tprintf("%s must be a string", key)
			return v, true, ""
		}
		switch key {
		case "name":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			if len(v) > SERVICE_NAME_MAX || strings.contains_any(v, "\r\n") do return {}, false, "name must be one line of at most 80 bytes"
			out.name = mod_sanitize_label(v, SERVICE_NAME_MAX, context.temp_allocator)
			if out.name == "" do return {}, false, "name is empty"
			has_name = true
		case "description":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			if len(v) > SERVICE_DESC_MAX do return {}, false, "description is longer than 512 bytes"
			out.description = mod_sanitize_label(v, SERVICE_DESC_MAX, context.temp_allocator)
		case "argv":
			arr, aok := toml_parse_string_array(raw, context.temp_allocator)
			if !aok do return {}, false, "argv must be an array of strings"
			if len(arr) == 0 || arr[0] == "" do return {}, false, "argv is empty"
			if len(arr) > SERVICE_ARGV_MAX do return {}, false, "argv has more than 64 items"
			n := 0
			for a in arr do n += len(a)
			if n > SERVICE_ARGV_BYTES do return {}, false, "argv is longer than 16 KiB"
			if strings.index_byte(arr[0], '/') >= 0 && !strings.has_prefix(arr[0], "/") do return {}, false, "argv[0] must be a program name or an absolute path"
			out.argv = arr
		case "cmd":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			if strings.trim_space(v) == "" do return {}, false, "cmd is empty"
			if len(v) > SERVICE_ARGV_BYTES do return {}, false, "cmd is longer than 16 KiB"
			out.cmd = v
		case "cwd":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			if v == "" || len(v) > 4096 || strings.contains_any(v, "\r\n") do return {}, false, "cwd must be a path"
			for part in strings.split(v, "/", context.temp_allocator) do if part == ".." do return {}, false, "cwd must not name .."
			out.cwd = v
		case "pass_env":
			arr, aok := toml_parse_string_array(raw, context.temp_allocator)
			if !aok do return {}, false, "pass_env must be an array of names"
			if len(arr) > SERVICE_PASS_ENV_MAX do return {}, false, "pass_env has more than 32 names"
			for x in arr {
				if !env_name_valid(x) do return {}, false, fmt.tprintf("pass_env: %q is not an environment variable name", x)
				if strings.has_prefix(x, "DECKHAND_") || strings.has_prefix(x, "PI_DESK_") do return {}, false, fmt.tprintf("pass_env: %s is Deckhand's own", x)
			}
			out.pass_env = arr
		case "ports":
			ports, pok := service_parse_ports(raw)
			if !pok do return {}, false, "ports must be at most 8 different numbers from 1024 to 65535"
			out.ports = ports
		case "open":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			out.open = v
		case "health":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			if !strings.has_prefix(v, "tcp:") do return {}, false, `health must be "tcp:<port>"`
			n, nok := strconv.parse_int(v[4:], 10)
			if !nok || n < 1024 || n > 65535 do return {}, false, `health must be "tcp:<port>"`
			out.health_port = n
		case "restart":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			switch v {
			case "always":     out.restart = .Always
			case "on-failure": out.restart = .On_Failure
			case "never":      out.restart = .Never
			case:              return {}, false, `restart must be "always", "on-failure" or "never"`
			}
		case "start":
			v, sok, e := str(raw, key)
			if !sok do return {}, false, e
			switch v {
			case "deckhand": out.start = .Deckhand
			case "manual":   out.start = .Manual
			case "login":    return {}, false, `start = "login" is not available yet: use "deckhand" (when Deckhand's core starts) or "manual"`
			case:            return {}, false, `start must be "deckhand" or "manual"`
			}
		case:
			for k in SERVICE_LATER_KEYS do if k == key do return {}, false, fmt.tprintf("%s is not available in this version of Deckhand", key)
			return {}, false, fmt.tprintf("unknown key %q in service.toml", key)
		}
	}
	if !has_name do return {}, false, "service.toml has no name"
	if (len(out.argv) > 0) == (out.cmd != "") do return {}, false, "give argv or cmd (one of them)"
	if out.open != "" {
		if !mod_open_url_ok(out.open) do return {}, false, "open must be an http(s) URL on 127.0.0.1, localhost or [::1] with a port"
		if !service_port_listed(out.ports, service_url_port(out.open)) do return {}, false, "open's port must be in ports"
	}
	if out.health_port != 0 && !service_port_listed(out.ports, out.health_port) do return {}, false, "health's port must be in ports"
	return out, true, ""
}

// `[8787, 8788]`: at most 8 different ports from 1024 to 65535.
service_parse_ports :: proc(raw: string) -> (ports: []int, ok: bool) {
	s := strings.trim_space(raw)
	if len(s) < 2 || s[0] != '[' || s[len(s) - 1] != ']' do return nil, false
	inner := strings.trim_space(s[1:len(s) - 1])
	out := make([dynamic]int, context.temp_allocator)
	if inner == "" do return out[:], true
	for part in strings.split(inner, ",", context.temp_allocator) {
		p := strings.trim_space(part)
		if p == "" do return nil, false
		for c in transmute([]u8)p do if c < '0' || c > '9' do return nil, false
		n, nok := strconv.parse_int(p, 10)
		if !nok || n < 1024 || n > 65535 do return nil, false
		for x in out do if x == n do return nil, false
		append(&out, n)
	}
	if len(out) > SERVICE_PORTS_MAX do return nil, false
	return out[:], true
}

service_port_listed :: proc(ports: []int, p: int) -> bool {
	for x in ports do if x == p do return true
	return false
}

// The port of a URL mod_open_url_ok accepted (0 if none).
service_url_port :: proc(u: string) -> int {
	rest := u[strings.index(u, "://") + 3:]
	if i := strings.index_any(rest, "/?#"); i >= 0 do rest = rest[:i]
	c := strings.last_index_byte(rest, ':')
	if c < 0 do return 0
	n, _ := strconv.parse_int(rest[c + 1:], 10)
	return n
}

// SHA-256 of "deckhand-service-v1\x00" || len(toml) || ":" || toml || "\x00argv0\x00" ||
// resolved argv[0], as 64 lowercase hex (§4.2). Temp allocator.
service_spec_hash :: proc(toml, argv0: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, "deckhand-service-v1\x00")
	strings.write_int(&b, len(toml))
	strings.write_byte(&b, ':')
	strings.write_string(&b, toml)
	strings.write_string(&b, "\x00argv0\x00")
	strings.write_string(&b, argv0)
	sum: [32]u8
	hash.hash_string_to_buffer(.SHA256, strings.to_string(b), sum[:])
	return string(hex.encode(sum[:], context.temp_allocator))
}

// The machine's short form of a hash: its first 8 bytes (0 for none or a bad one).
svc_hash_id :: proc(hex_hash: string) -> u64 {
	if len(hex_hash) < 16 do return 0
	n, ok := strconv.parse_u64(hex_hash[:16], 16)
	return ok ? n : 0
}

// A service id: "u/<slug>" (a user's; m/ and p/ come with mods and projects).
service_id_ok :: proc(id: string) -> bool {
	return strings.has_prefix(id, "u/") && service_slug_ok(id[2:])
}

// A service's folder name: 1-40 of a-z, 0-9, - and _, starting with a letter or digit.
service_slug_ok :: proc(s: string) -> bool {
	if len(s) == 0 || len(s) > 40 do return false
	for c, i in transmute([]u8)s {
		ok := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || (i > 0 && (c == '-' || c == '_'))
		if !ok do return false
	}
	return true
}

// A slug from a name: lowercased, runs of other characters as one "-", at most 40 ("service" when
// nothing is left). Temp allocator.
service_slug_of :: proc(name: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	dash := false
	for c in transmute([]u8)name {
		lc := c >= 'A' && c <= 'Z' ? c + 32 : c
		if (lc >= 'a' && lc <= 'z') || (lc >= '0' && lc <= '9') {
			if dash && strings.builder_len(b) > 0 do strings.write_byte(&b, '-')
			dash = false
			strings.write_byte(&b, lc)
		} else do dash = true
		if strings.builder_len(b) >= 36 do break
	}
	s := strings.to_string(b)
	return s == "" ? "service" : s
}

// ---- words ----

SERVICE_KEEP_SESSIONS_TEXT :: "Services need Keep sessions running (Settings › Sessions & files)"

services_refusal_text :: proc(no: Svc_Refusal) -> string {
	switch no {
	case .None:     return ""
	case .Away:     return "the session holder that keeps this service isn't answering: it may still run there, so it is not started again"
	case .Changed:  return "this service's service.toml changed since it was saved: review it and save it at the Mac (changed: review)"
	case .Keep_Off: return SERVICE_KEEP_SESSIONS_TEXT
	case .Deleting: return "this service is being deleted"
	}
	return ""
}

service_why_text :: proc(why: Service_Why) -> string {
	switch why {
	case .None:              return ""
	case .Keep_Sessions_Off: return SERVICE_KEEP_SESSIONS_TEXT
	case .Changed:           return "changed: review"
	case .Port_Busy:         return "a declared port is in use by another program"
	case .Start_Error:       return "it could not start"
	case .Crash_Loop:        return "keeps exiting"
	case .Daemonized:        return "It started a background copy of itself and exited. Run it in the foreground."
	case .Exited:            return "it exited"
	case .Unhealthy:         return "its health check failed 3 times in a row"
	case .Start_Timeout:     return "it did not come up within 60 s"
	case .Holder_Gone:       return "its session holder stopped"
	}
	return ""
}
