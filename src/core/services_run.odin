package core

// Running services (docs/plans/mods-and-services.md §4.4, P3). services.odin holds the model; this
// file does what its effects say and reports back:
//
//   - Spawn: through the session holder (holder_spawn), as `<serve bin> svc-run --log <log> --spec
//     <hash> -- <argv>…` (coremain/svc_run.odin): the program's output goes to its log file and the
//     holder's terminal is only its handle. Its output there is dropped (Held.service).
//   - The claim (services_claim, from holder_adopt_all before the tab rules): a recorded instance
//     is taken back only when its {holder instance, terminal, pid, start time} all match.
//   - One stop path, the core's own: SIGTERM to the group, SIGKILL after 10 s, each after the
//     identity check (services_group_ours), never the holder's SIGNAL.
//   - The group cleanup on every exit and before every start: members of the last group that
//     started by its exit are killed; a start waits until none is left.
//   - Orphans (a holder gone, its group still alive) are cleaned up the same way.
//   - Logs rotate by copy-truncate at 10 MiB × 3, checked each minute and at the core's start.
//   - The TCP health check runs on a worker thread.
//
// <data>/services.json (0600, atomic, grow-only) is the registry: approvals, flags, counters and
// each running instance. tokens.json never holds a service (a released core refuses the whole
// file on an unknown kind). <data>/services/<name>/ holds service.toml and logs/.

import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import jg "../jsonguard"

SERVICES_FILE :: "services.json"
SERVICES_DIR :: "services"
SERVICES_FILE_MAX :: 4 * 1024 * 1024
SERVICE_LOG :: "current.log"
SERVICE_LOG_MAX :: 10 * 1024 * 1024 // then rotated: current.log, .1 and .2 (10 MiB × 3)
SERVICE_LOG_KEEP :: 2 // rotated files
SERVICE_LOGS_DEFAULT :: 64 * 1024
SERVICE_LOGS_MAX :: 256 * 1024
SERVICES_STOP_ALL_WAIT :: 12 * time.Second // Stop All, every service in parallel
SERVICE_ROTATE_EVERY :: time.Minute
SERVICE_FILE_EVERY :: 2 * time.Second // the spec file is read again this often (changed: review)
SERVICE_AWAY_EVERY :: time.Second // an away service's holder and group are looked at this often

// A running (or recorded) instance: services.json's "instance" and "previous".
Service_Instance :: struct {
	holder_instance: string, // WELCOME.instance of the holder that keeps it (terminal ids repeat across holders)
	holder_pid:      i32, // that holder's pid and start time: whether it may still run (away or gone)
	holder_start:    i64,
	terminal:        u32,
	pid, pgid:       i32,
	start_time:      i64, // the leader's start time (lock_proc_ident's unit): a reused pid is never it
	hash:            string, // the spec hash it runs
	started_at:      i64, // unix seconds
	boot:            string, // the boot it ran in (svc_boot_id): a record from another boot is forgotten unsignalled
	seen_at:         i64, // its leader last seen alive (lock_proc_ident's unit): the bound of an exit no one saw
	exit_mark:       i64, // previous only: the bound of its exit (svc_member_ours)
}

Service :: struct {
	id, slug:    string,
	m:           Svc,
	hash:        string, // approved (hex)
	argv0:       string, // resolved when approved
	toml:        string, // the approved spec's text
	approved_at: i64,
	created_by:  string,
	// from the approved spec
	name, description, open: string,
	ports:       []int,
	pass_env:    []string,
	health_port: int,
	inst:        Service_Instance, // while m.live (or away)
	prev:        Service_Instance, // while m.prev: the last group, not proven empty yet
	term:        u32, // the holder terminal this run watches for its exit (0: none)
	note:        string, // the card's extra words (a port's owner, a start error)
	wildcard:    bool, // its group listens on every address (reachable from the network)
	healthy:     enum u8 {Unknown, Ok, Failing},
	probe:       ^Service_Probe,
	file_at:     time.Tick, // the spec file last read
	away_at:     time.Tick,
	file_text:   string, // the file's text when it no longer matches (Review… shows it)
	extra:       string, // its entry's keys this core does not know (`,"k":v…`), written back as they were
	emitted:     Service_Emitted,
	exit_logged: bool,
}

Service_Emitted :: struct {
	status:    Service_Status,
	health:    u8,
	restarts:  u32,
	last_exit: Svc_Exit,
	valid:     bool,
}

Service_Probe :: struct {
	port:    int,
	timeout: int, // ms
	th:      ^thread.Thread,
	done:    bool, // atomic
	ok:      bool,
}

Services :: struct {
	list:    [dynamic]^Service,
	loaded:  bool,
	booted:  bool, // the Boot event went (holder_adopt_all's claim)
	t0:      time.Tick,
	dirty:   bool, // services.json to write
	rows:    bool, // State.services to rebuild
	rotate_at: time.Tick,
	lost_seen: bool, // the holder loss was handled
	seen_save_at: time.Tick, // a leader's seen_at last written (services.json), doubling to a minute
	seen_every:   time.Duration,
	kept:         [dynamic]string, // services.json entries this core cannot use (another kind, a later key): written back as they were
	top_extra:    string, // services.json's other top-level keys (`,"k":v…`), likewise
}
services: Services

// ---- the clock and the facts ----

// The machine's clock: ms since the first use (never 0, a timer's "none").
svc_now :: proc() -> i64 {
	if services.t0 == {} do services.t0 = time.tick_now()
	return i64(time.duration_milliseconds(time.tick_since(services.t0))) + 1
}

services_facts :: proc() -> Svc_Facts {
	f := Svc_Facts{now = svc_now(), keep_sessions = state.settings.keep_sessions, env_ready = jobs_login_env_ready()}
	switch {
	case hc.on && !sync.atomic_load(&hc.lost) && !sync.atomic_load(&hc.handed) && !holder_upgrading():
		f.holder = .Attached
	case hc.unreachable || (sync.atomic_load(&hc.lost) && holder_alive()):
		f.holder = .Away
	case:
		f.holder = .None
	}
	when TEST_HOOKS do if autotest_active do f.env_ready = true // test mode never reads the login shell
	return f
}

// ---- paths ----

@(private = "file")
svc_data :: proc() -> string {return strings.trim_right(home_root, "/")}

service_dir :: proc(slug: string) -> string {return fmt.tprintf("%s/%s/%s", svc_data(), SERVICES_DIR, slug)}
service_spec_path :: proc(slug: string) -> string {return fmt.tprintf("%s/service.toml", service_dir(slug))}
service_log_path :: proc(slug: string) -> string {return fmt.tprintf("%s/logs/%s", service_dir(slug), SERVICE_LOG)}

// A 0700 directory of ours (made if missing). False: it could not be.
@(private = "file")
svc_private_dir :: proc(dir: string) -> bool {
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	posix.mkdir(cdir, posix.S_IRWXU)
	st: posix.stat_t
	if posix.lstat(cdir, &st) != .OK || !posix.S_ISDIR(st.st_mode) || st.st_uid != posix.getuid() do return false
	if st.st_mode & (posix.S_IRWXG | posix.S_IRWXO) != {} do posix.chmod(cdir, posix.S_IRWXU)
	return true
}

// A regular file of ours (never a link) of at most max_n bytes. Temp allocator.
@(private = "file")
svc_read_file :: proc(path: string, max_n: int) -> (text: string, ok: bool) {
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 do return "", false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) || st.st_uid != posix.getuid() || i64(st.st_size) > i64(max_n) do return "", false
	b := make([]u8, int(st.st_size), context.temp_allocator)
	got := 0
	for got < len(b) {
		n := posix.read(fd, &b[got], uint(len(b)) - uint(got))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do return "", false
		got += int(n)
	}
	return string(b), true
}

// ---- the registry ----

services_find :: proc(id: string) -> ^Service {
	for s in services.list do if s.id == id do return s
	return nil
}

@(private = "file")
svc_inst_clone :: proc(i: Service_Instance) -> Service_Instance {
	o := i
	o.holder_instance = strings.clone(i.holder_instance)
	o.hash = strings.clone(i.hash)
	o.boot = strings.clone(i.boot)
	return o
}

@(private = "file")
svc_inst_free :: proc(i: ^Service_Instance) {
	delete(i.holder_instance)
	delete(i.hash)
	delete(i.boot)
	i^ = {}
}

@(private = "file")
svc_free :: proc(s: ^Service) {
	for x in ([]string{s.id, s.slug, s.hash, s.argv0, s.toml, s.created_by, s.name, s.description, s.open, s.note, s.file_text, s.extra}) do delete(x)
	delete(s.ports)
	for e in s.pass_env do delete(e)
	delete(s.pass_env)
	svc_inst_free(&s.inst)
	svc_inst_free(&s.prev)
	if s.probe != nil {
		thread.join(s.probe.th)
		thread.destroy(s.probe.th)
		free(s.probe)
	}
	free(s)
}

// The approved spec's fields, from its text (the registry's copy).
@(private = "file")
svc_apply_spec :: proc(s: ^Service, spec: Service_Spec) {
	for x in ([]^string{&s.name, &s.description, &s.open}) do delete(x^)
	s.name, s.description, s.open = strings.clone(spec.name), strings.clone(spec.description), strings.clone(spec.open)
	delete(s.ports)
	s.ports = slice.clone(spec.ports)
	for e in s.pass_env do delete(e)
	delete(s.pass_env)
	s.pass_env = make([]string, len(spec.pass_env))
	for e, i in spec.pass_env do s.pass_env[i] = strings.clone(e)
	s.health_port = spec.health_port
	s.m.restart, s.m.start, s.m.health = spec.restart, spec.start, spec.health_port != 0
}

@(private = "file")
svc_set :: proc(dst: ^string, v: string) {
	delete(dst^)
	dst^ = strings.clone(v)
}

// Reads <data>/services.json (once, at the core's start). A bad file or entry is logged and left
// out; the file is never rewritten from a partial read until something changes.
services_load :: proc() {
	if services.loaded || replica_process || home_root == "" do return
	services.loaded = true
	services.rows = true
	text, ok := svc_read_file(fmt.tprintf("%s/%s", svc_data(), SERVICES_FILE), SERVICES_FILE_MAX)
	if !ok do return
	v, perr := jg.parse_string(text, .JSON, true, context.temp_allocator, max_depth = 8)
	root, is := v.(json.Object)
	if perr != nil || !is {
		log_ln("Deckhand: services.json not used: not JSON")
		return
	}
	list, lok := root["services"].(json.Array)
	if !lok do return
	// what a later core wrote and this one does not know stays in the file (grow-only)
	raw :: proc(v: json.Value) -> string {
		b, err := json.marshal(v, {sort_maps_by_key = true}, context.temp_allocator)
		return err == nil ? string(b) : "null"
	}
	others :: proc(o: json.Object, known: []string) -> string {
		keys := make([dynamic]string, context.temp_allocator)
		outer: for k in o {
			for kk in known do if k == kk do continue outer
			append(&keys, k)
		}
		slice.sort(keys[:])
		b := strings.builder_make(context.temp_allocator)
		for k in keys {
			strings.write_byte(&b, ',')
			json_quote(&b, k)
			strings.write_byte(&b, ':')
			strings.write_string(&b, raw(o[k]))
		}
		return strings.clone(strings.to_string(b))
	}
	services.top_extra = others(root, {"services"}) // "v" too: a later core's version stays its own
	str :: proc(o: json.Object, k: string) -> string {s, _ := o[k].(json.String); return string(s)}
	int_of :: proc(o: json.Object, k: string) -> i64 {n, _ := o[k].(json.Integer); return n}
	inst_of :: proc(o: json.Object, k: string) -> Service_Instance {
		io, has := o[k].(json.Object)
		if !has do return {}
		i := Service_Instance{
			holder_instance = strings.clone(str(io, "holder_instance")),
			holder_pid = i32(clamp(int_of(io, "holder_pid"), 0, i64(max(i32)))),
			holder_start = int_of(io, "holder_start"),
			terminal = u32(clamp(int_of(io, "terminal"), 0, i64(max(u32)))),
			pid = i32(clamp(int_of(io, "pid"), 0, i64(max(i32)))),
			pgid = i32(clamp(int_of(io, "pgid"), 0, i64(max(i32)))),
			start_time = int_of(io, "start_time"),
			hash = strings.clone(str(io, "hash")),
			started_at = int_of(io, "started_at"),
			boot = strings.clone(str(io, "boot")),
			seen_at = int_of(io, "seen_at"),
			exit_mark = int_of(io, "exit_mark"),
		}
		if i.pid <= 1 || i.pgid <= 1 || i.start_time == 0 do svc_inst_free(&i) // never a group we cannot prove is ours
		// another boot's (or an unknown one's): its processes are gone and its pids and start times
		// may be anyone's now (Linux counts start times from the boot). Forgotten, never signalled
		if i.pid != 0 && !svc_boot_same(i.boot, svc_boot_id()) {
			log_ln("Deckhand: services.json: an instance of another boot forgotten (pid", i.pid, ")")
			svc_inst_free(&i)
		}
		return i
	}
	for item in list {
		o, ook := item.(json.Object)
		if !ook do continue
		id := str(o, "id")
		toml := str(o, "toml")
		hash := str(o, "hash")
		argv0 := str(o, "argv0")
		if service_spec_hash(toml, argv0) != hash {
			log_ln("Deckhand: services.json: entry", cut_utf8(id, 60), "dropped: its spec does not match its hash")
			continue
		}
		spec, sok, why := service_spec_parse(toml)
		if !service_id_ok(id) || services_find(id) != nil || len(hash) != 64 || !strings.has_prefix(argv0, "/") || len(services.list) >= SERVICES_MAX || !sok {
			log_ln("Deckhand: services.json: entry", cut_utf8(id, 60), "not used here (kept as it is):", sok ? "not a service this version runs" : why)
			append(&services.kept, strings.clone(raw(item)))
			continue
		}
		s := new(Service)
		s.id, s.slug = strings.clone(id), strings.clone(id[2:])
		s.hash, s.argv0, s.toml = strings.clone(hash), strings.clone(argv0), strings.clone(toml)
		s.approved_at = int_of(o, "approved_at")
		s.created_by = strings.clone(str(o, "created_by") != "" ? str(o, "created_by") : "user")
		svc_apply_spec(s, spec)
		s.m.approved = svc_hash_id(hash)
		s.m.stopped_by_user, _ = o["stopped_by_user"].(json.Boolean)
		s.m.restarts = u32(clamp(int_of(o, "restarts"), 0, i64(max(u32))))
		if le, has := o["last_exit"].(json.Object); has {
			s.m.last_exit = {known = true, code = i32(clamp(int_of(le, "code"), 0, 255)), signal = i32(clamp(int_of(le, "signal"), 0, 127))}
		}
		s.inst = inst_of(o, "instance")
		s.prev = inst_of(o, "previous")
		s.m.live = s.inst.pid != 0
		s.m.inst_hash = svc_hash_id(s.inst.hash)
		s.m.prev = s.prev.pid != 0
		s.extra = others(o, {"id", "owner", "created_by", "hash", "argv0", "approved_at", "stopped_by_user", "restarts", "last_exit", "instance", "previous", "toml"})
		append(&services.list, s)
	}
}

// Writes services.json when something it holds changed (atomic, 0600).
services_save :: proc() {
	if !services.dirty || !services.loaded || home_root == "" do return
	services.dirty = false
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{%s,"services":[`, services.top_extra != "" ? services.top_extra[1:] : `"v":1`)
	inst :: proc(b: ^strings.Builder, k: string, i: Service_Instance) {
		if i.pid == 0 do return
		fmt.sbprintf(b, `,"%s":{{"holder_instance":`, k)
		json_quote(b, i.holder_instance)
		fmt.sbprintf(b, `,"holder_pid":%d,"holder_start":%d,"terminal":%d,"pid":%d,"pgid":%d,"start_time":%d,"hash":`, i.holder_pid, i.holder_start, i.terminal, i.pid, i.pgid, i.start_time)
		json_quote(b, i.hash)
		fmt.sbprintf(b, `,"started_at":%d,"boot":`, i.started_at)
		json_quote(b, i.boot)
		fmt.sbprintf(b, `,"seen_at":%d,"exit_mark":%d}}`, i.seen_at, i.exit_mark)
	}
	for s, n in services.list {
		if n > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"id":`)
		json_quote(&b, s.id)
		strings.write_string(&b, `,"owner":"user","created_by":`)
		json_quote(&b, s.created_by)
		strings.write_string(&b, `,"hash":`)
		json_quote(&b, s.hash)
		strings.write_string(&b, `,"argv0":`)
		json_quote(&b, s.argv0)
		fmt.sbprintf(&b, `,"approved_at":%d,"stopped_by_user":%v,"restarts":%d`, s.approved_at, s.m.stopped_by_user, s.m.restarts)
		if s.m.last_exit.known do fmt.sbprintf(&b, `,"last_exit":{{"code":%d,"signal":%d}}`, s.m.last_exit.code, s.m.last_exit.signal)
		inst(&b, "instance", s.inst) // from its spawn on (svc_record_spawn), before the machine has it
		inst(&b, "previous", s.m.prev ? s.prev : {})
		strings.write_string(&b, `,"toml":`)
		json_quote(&b, s.toml)
		strings.write_string(&b, s.extra)
		strings.write_byte(&b, '}')
	}
	for k, n in services.kept {
		if n > 0 || len(services.list) > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, k)
	}
	strings.write_string(&b, "]}\n")
	if why := write_atomic(fmt.tprintf("%s/%s", svc_data(), SERVICES_FILE), strings.to_string(b)); why != "" {
		log_ln("Deckhand: cannot write services.json:", why)
		services.dirty = true
	}
}

// Forgets every service (tests; the core's end).
services_reset :: proc() {
	for s in services.list do svc_free(s)
	delete(services.list)
	for k in services.kept do delete(k)
	delete(services.kept)
	delete(services.top_extra)
	for &r in state.services do service_row_free(&r)
	delete(state.services)
	state.services = {}
	services = {}
}

// ---- stepping ----

// One event into a service's machine, then its effects, each reported back. The refusal, if any.
services_event :: proc(s: ^Service, ev: Svc_Ev, depth := 0) -> Svc_Refusal {
	f := services_facts()
	before := s.m
	fx, no := svc_step(&s.m, ev, f)
	if no != .None do return no
	// the records follow the machine: an instance that ended (or whose holder went) is the previous
	// one now, its exit bounded by its leader's last sighting; a previous group proven gone is forgotten
	if before.live && !s.m.live && s.inst.pid != 0 do svc_retire(s)
	if !s.m.prev && s.prev.pid != 0 {
		svc_inst_free(&s.prev)
		services.dirty = true
	}
	if fx != {} || s.m != before {
		services.rows = true
		if s.m.stopped_by_user != before.stopped_by_user || s.m.live != before.live || s.m.prev != before.prev || s.m.restarts != before.restarts || s.m.last_exit != before.last_exit || s.m.inst_hash != before.inst_hash do services.dirty = true
	}
	if depth > 8 { // effects answer at once; never a loop
		log_ln("Deckhand: BUG: services: effects nested too deep for", s.id)
		return .None
	}
	if .Term in fx do services_signal(s, .SIGTERM)
	if .Kill in fx do services_signal(s, .SIGKILL)
	if .Cleanup in fx && services_cleanup(s) do services_event(s, {kind = .Group_Gone}, depth + 1)
	if .Spawn in fx do services_event(s, services_spawn(s), depth + 1)
	if .Probe in fx do services_probe_start(s)
	if .Bell in fx {
		why := s.m.why == .Daemonized ? service_why_text(.Daemonized) : fmt.tprintf("keeps exiting: %s", svc_exit_text(s.m.last_exit))
		notify_failed(fmt.tprintf("Service %s", s.name), why)
	}
	if .Remove in fx do services_remove(s)
	return .None
}

svc_exit_text :: proc(e: Svc_Exit) -> string {
	if !e.known do return "exit unknown"
	if e.signal != 0 do return fmt.tprintf("signal %d", e.signal)
	return fmt.tprintf("code %d", e.code)
}

@(private = "file")
services_remove :: proc(s: ^Service) {
	for x, i in services.list do if x == s {
		ordered_remove(&services.list, i)
		break
	}
	if s.slug != "" && service_slug_ok(s.slug) do svc_remove_tree(service_dir(s.slug))
	if s.probe != nil do sync.atomic_store(&s.probe.done, true)
	svc_free(s)
	services.dirty, services.rows = true, true
}

// Removes a service's folder (its spec and logs; nothing outside it, no link followed).
@(private = "file")
svc_remove_tree :: proc(dir: string) {
	st: posix.stat_t
	cdir := strings.clone_to_cstring(dir, context.temp_allocator)
	if posix.lstat(cdir, &st) != .OK || !posix.S_ISDIR(st.st_mode) do return
	files, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err == nil do for f in files {
		fst: posix.stat_t
		cf := strings.clone_to_cstring(f.fullpath, context.temp_allocator)
		if posix.lstat(cf, &fst) != .OK do continue
		if posix.S_ISDIR(fst.st_mode) do svc_remove_tree(f.fullpath)
		else do posix.unlink(cf)
	}
	posix.rmdir(cdir)
}

// ---- the claim ----

// At the core's start (holder_adopt_all, before the tab rules), and again whenever a holder
// attaches later (holder_recover, a lapsed successor reservation): each recorded instance is
// claimed when the attached holder is the one it was recorded with and lists its terminal with
// that pid, whose start time is the recorded one. Another holder's that may still run: away.
// Neither: its group is cleaned up (an orphan's too) and the start policy applies.
services_claim :: proc(started: bool) {
	if !services.loaded do return
	boot := !services.booted
	services.booted = true
	for s in services.list {
		claim := Svc_Claim.None
		if s.m.live {
			i := s.inst
			switch {
			case started && i.holder_instance == hc.instance && holder_pid_start(i.pid) == i.start_time && holder_service_claim(i.terminal, i.pid):
				claim = .Claimed
				s.term = i.terminal
				s.inst.seen_at = svc_proc_now() // its leader, alive (holder_pid_start)
			case svc_holder_may_run(i) && !(started && i.holder_instance == hc.instance):
				claim = .Away
			case:
				claim = .Dead // its group is cleaned up (svc_retire follows the machine)
			}
		} else if !boot do continue
		// not claimed: the terminal id it watched is the old holder's (a new holder's terminal may
		// have the same id: never read as its exit)
		if s.m.live && claim != .Claimed do s.term = 0
		if boot {
			services_event(s, {kind = .Boot, claim = claim})
		} else {
			#partial switch claim {
			case .Claimed: services_event(s, {kind = .Holder_Back})
			case .Away:    services_event(s, {kind = .Holder_Away})
			case .Dead:    services_event(s, {kind = .Holder_Gone}) // also a stopping one: its stop path ends the group
			}
		}
	}
	services.rows = true
}

// The instance's holder may still run: its pid runs a session holder that started when it did.
@(private = "file")
svc_holder_may_run :: proc(i: Service_Instance) -> bool {
	if i.holder_pid <= 0 || i.holder_start == 0 do return false
	now, ok := lock_proc_ident(i.holder_pid)
	return ok && now.start == i.holder_start && strings.has_suffix(now.exe, "/" + HOLDER_BIN)
}

// The live instance becomes the previous one (its group to clean up). Its exit's bound is the last
// time its leader was seen alive (a watched exit: when the holder said so), never "now": a group
// reused since (a pid recycled after its holder went, the core down) holds newer processes only.
@(private = "file")
svc_retire :: proc(s: ^Service) {
	svc_inst_free(&s.prev)
	s.prev = s.inst
	s.prev.exit_mark = svc_exit_bound(s.inst)
	s.inst = {}
	if s.term != 0 {
		holder_release(s.term) // ended (or not ours any more): the holder forgets it
		s.term = 0
	}
	services.dirty = true
}

// ---- the group: who is in it, and whether it is ours ----

// The current time in lock_proc_ident's start-time unit (Darwin: µs since the epoch; Linux: clock
// ticks since boot).
svc_proc_now :: proc() -> i64 {
	when ODIN_OS == .Darwin {
		return time.now()._nsec / 1000
	} else {
		b, err := os.read_entire_file("/proc/uptime", context.temp_allocator)
		if err != nil do return max(i64)
		f := strings.fields(string(b), context.temp_allocator)
		if len(f) == 0 do return max(i64)
		up, ok := strconv.parse_f64(f[0])
		if !ok do return max(i64)
		return i64(up * f64(posix.sysconf(._CLK_TCK))) + 1
	}
}

// This boot's identity (Darwin kern.bootsessionuuid, Linux's boot_id): "" when unknown. Read once.
svc_boot_id :: proc() -> string {
	@(static) id: string
	@(static) read: bool
	if read do return id
	read = true
	when ODIN_OS == .Darwin {
		buf: [64]u8
		n := uint(len(buf))
		if svc_sysctlbyname("kern.bootsessionuuid", &buf[0], &n, nil, 0) == 0 && n > 1 do id = strings.clone(strings.trim_right_null(string(buf[:n])))
	} else {
		b, err := os.read_entire_file("/proc/sys/kernel/random/boot_id", context.temp_allocator)
		if err == nil do id = strings.clone(strings.trim_space(string(b)))
	}
	return id
}

// The pids in process group pgid (temp).
svc_group_pids :: proc(pgid: i32) -> []i32 {
	if pgid <= 1 do return nil
	when ODIN_OS == .Darwin {
		// libproc's answer is a count of pids (proc_listpids' is bytes)
		buf := make([]i32, 4096, context.temp_allocator)
		n := proc_listpgrppids(posix.pid_t(pgid), raw_data(buf), c.int(len(buf) * size_of(i32)))
		return buf[:clamp(int(n), 0, len(buf))]
	} else {
		out := make([dynamic]i32, context.temp_allocator)
		d := posix.opendir("/proc")
		if d == nil do return nil
		defer posix.closedir(d)
		for {
			e := posix.readdir(d)
			if e == nil do break
			pid, ok := strconv.parse_int(string(cstring(&e.d_name[0])), 10)
			if !ok || pid <= 1 do continue
			b, err := os.read_entire_file(fmt.tprintf("/proc/%d/stat", pid), context.temp_allocator)
			if err != nil do continue
			st := string(b)
			close := strings.last_index_byte(st, ')')
			if close < 0 do continue
			f := strings.fields(st[close + 1:], context.temp_allocator)
			if len(f) < 3 || f[0] == "Z" do continue
			if g, gok := strconv.parse_int(f[2], 10); gok && i32(g) == pgid do append(&out, i32(pid))
		}
		return out[:]
	}
}

when ODIN_OS == .Darwin {
	foreign import svcproc "system:proc"
	@(default_calling_convention = "c")
	foreign svcproc {
		proc_listpgrppids :: proc(pgrpid: posix.pid_t, buffer: rawptr, buffersize: c.int) -> c.int ---
	}
	foreign import svclibc "system:System"
	@(default_calling_convention = "c")
	foreign svclibc {
		@(link_name = "sysctlbyname")
		svc_sysctlbyname :: proc(name: cstring, oldp: rawptr, oldlenp: ^uint, newp: rawptr, newlen: uint) -> c.int ---
	}
}

// A recorded instance is of this boot: a known boot, the same one. Else its pids and start times
// may be anyone's now.
svc_boot_same :: proc(recorded, now: string) -> bool {return recorded != "" && recorded == now}

// An ended instance's exit bound: its leader's last sighting (never before its start).
svc_exit_bound :: proc(i: Service_Instance) -> i64 {return max(i.seen_at, i.start_time)}

// Whether a process of i's group (pid, its start time) is the instance's own (§4.4 "Identity"):
// its leader while the leader is the recorded process (pid and start time); while the leader so
// lives, any member that started at or after it (no other session's process joins its group); once
// not, a member that started from the instance's start to its bound: the exit's (exit_mark), else
// its leader's last sighting (seen_at). Never "now": a group id is reused only once every member
// is gone, and the reuser started after the last sighting. One rule for every signal and check.
svc_member_ours :: proc(i: Service_Instance, leader_alive: bool, pid: i32, start: i64) -> bool {
	if pid == i.pid && start == i.start_time do return true
	if start < i.start_time do return false
	if leader_alive do return true
	return start <= (i.exit_mark != 0 ? i.exit_mark : svc_exit_bound(i))
}

// The members of i's group that are its own (svc_member_ours). Temp.
svc_group_ours :: proc(i: Service_Instance) -> []i32 {
	if i.pgid <= 1 || i.start_time == 0 do return nil
	pids := svc_group_pids(i.pgid)
	starts := make([]i64, len(pids), context.temp_allocator)
	leader_alive := false
	for pid, k in pids {
		id, ok := lock_proc_ident(pid)
		starts[k] = ok ? id.start : -1 // a zombie or gone
		if ok && pid == i.pid && id.start == i.start_time do leader_alive = true
	}
	out := make([dynamic]i32, context.temp_allocator)
	for pid, k in pids do if starts[k] >= 0 && svc_member_ours(i, leader_alive, pid, starts[k]) do append(&out, pid)
	return out[:]
}

// The stop path's signal: to the whole group with kill(-pgid), only after the identity check
// (the live instance's group, or the last one's while it goes). Never the holder's SIGNAL.
services_signal :: proc(s: ^Service, sig: posix.Signal) {
	i := s.m.live ? s.inst : s.prev
	if len(svc_group_ours(i)) == 0 do return // nothing of ours left: never a reused group
	posix.kill(-posix.pid_t(i.pgid), sig)
}

// The group cleanup (after an exit, and before a start): each member of the last group that is
// its own (by its exit's bound) is killed. True once none is left.
services_cleanup :: proc(s: ^Service) -> bool {
	if !s.m.prev do return true
	i := s.prev
	ours := svc_group_ours(i)
	for pid in ours do posix.kill(posix.pid_t(pid), .SIGKILL)
	if len(ours) == 0 do return true
	// SIGKILL is quick; a member still there is looked at again next tick
	for _ in 0 ..< 20 {
		if len(svc_group_ours(i)) == 0 do return true
		time.sleep(5 * time.Millisecond)
	}
	return false
}

// ---- the spawn ----

// The serve binary that runs svc-run: this core's own when it is deckhand-core-serve, else the one
// beside the holder (an in-process core).
@(private = "file")
svc_serve_bin :: proc() -> string {
	exe := executable_path()
	if strings.has_suffix(exe, "/" + CORE_SERVE_BIN) do return exe
	return core_serve_bin_find(context.temp_allocator)
}

// The service's environment: the basics, the job PATH, then pass_env's names from Deckhand's
// login environment (§4.2). Its values (the secrets) too, for the logs' redaction. Temp.
svc_env :: proc(s: ^Service) -> (env: []string, secrets: []string) {
	out := make([dynamic]string, context.temp_allocator)
	sec := make([dynamic]string, context.temp_allocator)
	base := child_base_env()
	for k in MOD_EXEC_BASE_ENV do if v, ok := env_lookup(base, k); ok do append(&out, fmt.tprintf("%s=%s", k, v)) // env-read-ok: k from MOD_EXEC_BASE_ENV, a literal list
	append(&out, fmt.tprintf("PATH=%s", jobs_env_path()))
	for name in s.pass_env {
		taken := false
		for e in out do if env_key(e) == name do taken = true
		v, has := env_lookup(base, name) // env-read-ok: the spec's pass_env names (DECKHAND_/PI_DESK_ refused by service_spec_parse), handed to that service only, as jobs' script_env
		if taken || !has do continue
		append(&out, fmt.tprintf("%s=%s", name, v))
		if len(v) >= SCRIPT_SECRET_MIN do append(&sec, v)
	}
	return out[:], sec[:]
}

// cwd as the spec says: absolute, ~/…, or relative to the home folder (a user service's owner
// folder); "" = ~. Temp.
service_cwd :: proc(cwd: string) -> string {
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	switch {
	case cwd == "" || cwd == "~": return home
	case strings.has_prefix(cwd, "/"): return cwd
	case strings.has_prefix(cwd, "~/"): return fmt.tprintf("%s/%s", home, cwd[2:])
	}
	return fmt.tprintf("%s/%s", home, cwd)
}

// argv[0] resolved when the spec is saved: an absolute path, or the first executable of that name
// in the job PATH's absolute folders (a relative one, or an empty one meaning ".", would name a
// program by the core's working folder: never approved); for cmd, the login shell. "" = not found.
service_resolve_argv0 :: proc(spec: Service_Spec) -> string {
	if spec.cmd != "" do return login_shell()
	a := spec.argv[0]
	if strings.has_prefix(a, "/") {
		if path_kind(a) == .File && posix.access(strings.clone_to_cstring(a, context.temp_allocator), {.X_OK}) == .OK do return a
		return ""
	}
	dirs := make([dynamic]string, context.temp_allocator)
	for d in strings.split(jobs_env_path(), ":", context.temp_allocator) do if strings.has_prefix(d, "/") do append(&dirs, d)
	return mod_exec_which(a, strings.join(dirs[:], ":", context.temp_allocator))
}

// The process listening on TCP port on this Mac (any address), if one of this user's does. Darwin.
@(private = "file")
svc_port_owner :: proc(port: int) -> (pid: i32, name: string, found: bool) {
	when ODIN_OS == .Darwin {
		buf := make([]i32, 8192, context.temp_allocator)
		n := proc_listpids(PROC_UID_ONLY, u32(posix.getuid()), raw_data(buf), c.int(len(buf) * size_of(i32)))
		for p in buf[:clamp(int(n) / size_of(i32), 0, len(buf))] {
			if p <= 0 do continue
			if l, _ := pid_listens(p, port); l {
				_, _, nm := proc_look(p)
				return p, nm, true
			}
		}
	}
	return 0, "", false
}

// Spawns an instance for a due start; the answer is the event (Spawned, Spawn_Failed or Port_Busy).
services_spawn :: proc(s: ^Service) -> Svc_Ev {
	f := services_facts()
	assert(f.holder == .Attached && !s.m.live && !s.m.prev, "services: a spawn without a holder, or while a group may live") // invariant 5 and 1
	fail :: proc(s: ^Service, why: string) -> Svc_Ev {
		svc_set(&s.note, why)
		log_ln("Deckhand: service", s.id, "did not start:", why)
		return {kind = .Spawn_Failed, matches = true}
	}
	// the bytes it runs: read once, hashed with the argv[0] approved, parsed from the same bytes
	text, rok := svc_read_file(service_spec_path(s.slug), SERVICE_SPEC_MAX)
	if !rok || service_spec_hash(text, s.argv0) != s.hash {
		svc_set(&s.file_text, rok ? text : "")
		return {kind = .Spawn_Failed, matches = false} // changed: review
	}
	spec, pok, perr := service_spec_parse(text)
	if !pok do return fail(s, perr) // cannot happen for an approved hash
	cwd := service_cwd(spec.cwd)
	if !os.is_dir(cwd) do return fail(s, fmt.tprintf("its folder %s is not there", cwd))
	if path_kind(s.argv0) != .File || posix.access(strings.clone_to_cstring(s.argv0, context.temp_allocator), {.X_OK}) != .OK do return fail(s, fmt.tprintf("%s is not there", s.argv0))
	// a declared port another program holds: never signalled, never started beside it
	for p in s.ports {
		if pid, name, found := svc_port_owner(p); found {
			svc_set(&s.note, fmt.tprintf("Port %d is in use by %s, pid %d", p, name, pid))
			return {kind = .Port_Busy}
		}
		if page_listening(p) {
			svc_set(&s.note, fmt.tprintf("Port %d is in use by another program", p))
			return {kind = .Port_Busy}
		}
	}
	bin := svc_serve_bin()
	if bin == "" do return fail(s, "deckhand-core-serve was not found")
	if !svc_private_dir(fmt.tprintf("%s/%s", svc_data(), SERVICES_DIR)) || !svc_private_dir(service_dir(s.slug)) || !svc_private_dir(fmt.tprintf("%s/logs", service_dir(s.slug))) do return fail(s, "its log folder cannot be made")
	service_log_rotate(s.slug)
	argv := make([dynamic]string, context.temp_allocator)
	append(&argv, bin, "svc-run", "--log", service_log_path(s.slug), "--spec", s.hash[:12], "--")
	if spec.cmd != "" do append(&argv, ..shell_script_argv(s.argv0, spec.cmd, "sh")[:])
	else {
		append(&argv, s.argv0)
		append(&argv, ..spec.argv[1:])
	}
	env, _ := svc_env(s)
	pty, ok := holder_spawn(argv[:], cwd, env, 80, 24, 0, 0)
	if !ok do return fail(s, "the session holder did not start it")
	holder_service_mark(pty.held)
	svc_record_spawn(s, pty.held, pty.pid, holder_pid_start(pty.pid))
	shown := spec.cmd != "" ? mod_exec_shown({spec.cmd}) : mod_exec_shown(spec.argv)
	log_fln("Deckhand: service %s started: pid %d, spec %s (%s)", s.id, pty.pid, s.hash[:12], shown)
	return {kind = .Spawned, hash = svc_hash_id(s.hash)}
}

// A spawned instance's record, written to services.json at once: a core that dies before its tick
// ends must still find it (and claim it) rather than start a second one.
svc_record_spawn :: proc(s: ^Service, terminal: u32, pid: i32, start: i64) {
	svc_inst_free(&s.inst)
	services.seen_every = 0 // its seen_at saved within a second, then less often
	s.inst = {
		holder_instance = strings.clone(hc.instance),
		holder_pid = hc.pid,
		holder_start = hc.pid_start,
		terminal = terminal,
		pid = pid,
		pgid = pid, // a session leader (src/holder spawn)
		start_time = start,
		hash = strings.clone(s.hash),
		started_at = time.to_unix_seconds(time.now()),
		boot = strings.clone(svc_boot_id()),
		seen_at = start,
	}
	s.term = terminal
	s.exit_logged = false
	s.healthy, s.wildcard = .Unknown, false
	svc_set(&s.note, "")
	services.dirty = true
	services_save()
}

// ---- the health check ----

@(private = "file")
services_probe_start :: proc(s: ^Service) {
	if s.health_port == 0 || s.probe != nil do return
	p := new(Service_Probe)
	p.port = s.health_port
	p.timeout = s.m.status == .Starting ? 800 : 5000
	p.th = thread.create_and_start_with_poly_data(p, proc(p: ^Service_Probe) {
		p.ok = svc_tcp_answers(p.port, p.timeout)
		sync.atomic_store(&p.done, true)
	})
	if p.th == nil {
		free(p)
		return
	}
	s.probe = p
}

// Something accepts a TCP connection on 127.0.0.1:port (else [::1]:port) within timeout_ms.
svc_tcp_answers :: proc(port, timeout_ms: int) -> bool {
	try :: proc(v6: bool, port, timeout_ms: int) -> bool {
		fd := posix.socket(v6 ? .INET6 : .INET, .STREAM, .TCP)
		if fd < 0 do return false
		defer posix.close(fd)
		posix.fcntl(fd, .SETFL, posix.fcntl(fd, .GETFL) | posix.O_NONBLOCK)
		res: posix.result
		if v6 {
			sa: posix.sockaddr_in6
			when ODIN_OS == .Darwin do sa.sin6_len = size_of(sa)
			sa.sin6_family = .INET6
			sa.sin6_port = posix.in_port_t(port)
			sa.sin6_addr.s6_addr[15] = 1
			res = posix.connect(fd, (^posix.sockaddr)(&sa), size_of(sa))
		} else {
			sa := posix.sockaddr_in{sin_family = .INET, sin_port = posix.in_port_t(port), sin_addr = {s_addr = 0x7f000001}}
			when ODIN_OS == .Darwin do sa.sin_len = size_of(sa)
			res = posix.connect(fd, (^posix.sockaddr)(&sa), size_of(sa))
		}
		if res == .OK do return true
		if posix.errno() != .EINPROGRESS do return false
		pfd := posix.pollfd{fd = fd, events = {.OUT}}
		if posix.poll(&pfd, 1, c.int(timeout_ms)) <= 0 do return false
		err: i32
		n := posix.socklen_t(size_of(err))
		if posix.getsockopt(fd, posix.SOL_SOCKET, .ERROR, &err, &n) != .OK do return false
		return err == 0
	}
	return try(false, port, timeout_ms) || try(true, port, max(timeout_ms / 4, 100))
}

// ---- the tick ----

// Each core tick: the holder's news, exits, groups that went, the spec files, health answers,
// the timers, the logs, then State.services and services.json.
services_tick :: proc() {
	if !services.loaded || replica_process do return
	if !services.booted do services_claim(hc.on) // no launch adopt ran (unit tests): the policy still applies
	f := services_facts()
	lost := sync.atomic_load(&hc.lost) && !sync.atomic_load(&hc.handed)
	if lost && !services.lost_seen {
		services.lost_seen = true
		alive := holder_alive()
		for s in services.list do if s.m.live && s.inst.holder_instance == hc.instance do services_event(s, {kind = alive ? .Holder_Away : .Holder_Gone})
	}
	if !lost do services.lost_seen = false
	// a start that waits for a holder: one is attached (or launched) as for a new tab
	waiting := false
	for s in services.list do if s.m.status == .Waiting do waiting = true
	if waiting && f.holder == .None && state.settings.keep_sessions && !hc.tried do holder_wanted()
	now := time.tick_now()
	for i := 0; i < len(services.list); i += 1 {
		s := services.list[i]
		n := len(services.list)
		services_watch(s, now)
		if len(services.list) != n {
			i -= 1 // removed
			continue
		}
		services_event(s, {kind = .Tick})
		if len(services.list) != n do i -= 1
	}
	if services.rotate_at == {} || time.tick_since(services.rotate_at) >= SERVICE_ROTATE_EVERY {
		services.rotate_at = now
		for s in services.list do service_log_rotate(s.slug)
	}
	services_after()
}

// What happened to one service since the last tick.
@(private = "file")
services_watch :: proc(s: ^Service, now: time.Tick) {
	// its leader's exit, as the holder reports it
	if s.m.live && s.term != 0 && !sync.atomic_load(&hc.lost) {
		holder_service_drain(s.term)
		if e, ended := holder_exit(s.term); ended {
			// the holder says so as it happens, and this run watched it since its spawn or claim
			// (each found its leader alive): now bounds the exit
			s.inst.seen_at = svc_proc_now()
			services_exited(s, {known = e.known, code = i32(e.code), signal = i32(e.signal)})
			return
		}
	}
	// the live leader, each second: seen alive (the bound of an exit no one sees, saved now and
	// then), or, when no terminal watches it (away, or its holder lost), found dead
	if s.m.live && (s.away_at == {} || time.tick_since(s.away_at) >= SERVICE_AWAY_EVERY) {
		s.away_at = now
		id, ok := lock_proc_ident(s.inst.pid)
		alive := ok && id.start == s.inst.start_time
		if alive {
			s.inst.seen_at = svc_proc_now()
			if time.tick_since(services.seen_save_at) >= services.seen_every {
				services.seen_save_at = now
				services.seen_every = clamp(services.seen_every * 2, time.Second, time.Minute)
				services.dirty = true
			}
		}
		if s.term == 0 || sync.atomic_load(&hc.lost) {
			if !alive && s.m.status == .Away && len(svc_group_ours(s.inst)) == 0 {
				services_event(s, {kind = .Holder_Gone}) // every member is dead: nothing can run twice
				return
			}
			if !alive && s.m.status != .Away {
				services_exited(s, {})
				return
			}
			if s.m.status == .Away && !svc_holder_may_run(s.inst) {
				services_event(s, {kind = .Holder_Gone})
				return
			}
		}
	}
	// the last group gone (a stop, or a cleanup that waited)
	if s.m.prev && len(svc_group_ours(s.prev)) == 0 {
		services_event(s, {kind = .Group_Gone})
		if services_find(s.id) == nil do return
	}
	// the spec file: changed: review (and back when it matches again)
	if s.file_at == {} || time.tick_since(s.file_at) >= SERVICE_FILE_EVERY {
		s.file_at = now
		svc_spec_look(s)
	}
	// a health answer
	if p := s.probe; p != nil && sync.atomic_load(&p.done) {
		thread.join(p.th)
		thread.destroy(p.th)
		ok := p.ok
		free(p)
		s.probe = nil
		s.healthy = ok ? .Ok : .Failing
		services.rows = true // health and wildcard are the row's, not the machine's: a claimed one's first answer changes no state
		if ok && s.m.live && s.health_port != 0 {
			when ODIN_OS == .Darwin {
				_, s.wildcard = listener_owned_by_group(s.inst.pgid, s.health_port)
			}
		}
		services_event(s, {kind = ok ? .Health_Ok : .Health_Fail})
	}
}

// The spec file read again: changed: review when it no longer matches (and back when it does),
// its newest text kept while it does not (each edit, not the first: Review… shows and Save
// approves what the file says now).
@(private = "file")
svc_spec_look :: proc(s: ^Service) {
	text, ok := svc_read_file(service_spec_path(s.slug), SERVICE_SPEC_MAX)
	matches := ok && service_spec_hash(text, s.argv0) == s.hash
	if matches != !s.m.changed do services_event(s, {kind = .File_Changed, matches = matches})
	want := matches ? "" : text
	if s.file_text != want {
		svc_set(&s.file_text, want)
		services.rows = true
	}
}

// The leader exited: its exit line in the log, then the machine (a daemonize check first).
@(private = "file")
services_exited :: proc(s: ^Service, e: Svc_Exit) {
	held := false
	when ODIN_OS == .Darwin {
		for p in s.ports do if owned, _ := listener_owned_by_group(s.inst.pgid, p); owned == .Ours do held = true
	}
	ran := time.to_unix_seconds(time.now()) - s.inst.started_at
	svc_log_line(s.slug, fmt.tprintf("— exited %s after %s", svc_exit_text(e), svc_duration_text(ran)))
	log_fln("Deckhand: service %s exited (%s)", s.id, svc_exit_text(e))
	services_event(s, {kind = .Exited, exit = e, port_held = held})
}

svc_duration_text :: proc(sec: i64) -> string {
	switch {
	case sec < 60:    return fmt.tprintf("%d s", max(sec, 0))
	case sec < 3600:  return fmt.tprintf("%d m", sec / 60)
	case sec < 86400: return fmt.tprintf("%d h", sec / 3600)
	}
	return fmt.tprintf("%d d", sec / 86400)
}

// A line of the core's own in a service's log (O_APPEND, as the program writes).
@(private = "file")
svc_log_line :: proc(slug, line: string) {
	path := service_log_path(slug)
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.WRONLY, .APPEND, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return
	defer posix.close(fd)
	l := fmt.tprintf("%s\n", line)
	posix.write(fd, raw_data(l), len(l))
}

// copy-truncate at SERVICE_LOG_MAX: .1 → .2, current.log's last SERVICE_LOG_MAX bytes copied to
// .1 (a file grown far past the cap costs no more to rotate, and .1 stays within it), then
// truncated (the program's O_APPEND writes go on at the new end).
service_log_rotate :: proc(slug: string) {
	path := service_log_path(slug)
	st: posix.stat_t
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.lstat(cpath, &st) != .OK || !posix.S_ISREG(st.st_mode) || i64(st.st_size) <= SERVICE_LOG_MAX do return
	for k := SERVICE_LOG_KEEP; k > 1; k -= 1 {
		posix.rename(strings.clone_to_cstring(fmt.tprintf("%s.%d", path, k - 1), context.temp_allocator), strings.clone_to_cstring(fmt.tprintf("%s.%d", path, k), context.temp_allocator))
	}
	src := posix.open(cpath, {.NOFOLLOW, .CLOEXEC})
	if src < 0 do return
	defer posix.close(src)
	dst := posix.open(strings.clone_to_cstring(fmt.tprintf("%s.1", path), context.temp_allocator), {.WRONLY, .CREAT, .TRUNC, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if dst < 0 do return
	buf := make([]u8, 256 * 1024, context.temp_allocator)
	off := i64(st.st_size) - SERVICE_LOG_MAX
	for end := i64(st.st_size); off < end; {
		n := posix.pread(src, raw_data(buf), uint(min(i64(len(buf)), end - off)), posix.off_t(off))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do break
		posix.write(dst, raw_data(buf), uint(n))
		off += i64(n)
	}
	posix.close(dst)
	posix.truncate(cpath, 0)
}

// After a tick or a command: State.services, the events, services.json.
services_after :: proc() {
	if services.rows {
		services.rows = false
		if services_rows_build() {
			state.version += 1
			window_state_changed()
		}
	}
	for s in services.list {
		e := Service_Emitted{status = s.m.status, health = u8(s.healthy), restarts = s.m.restarts, last_exit = s.m.last_exit, valid = true}
		if e == s.emitted do continue
		s.emitted = e
		emit_event(Service_Changed_Event{id = s.id, status = s.m.status, health = service_health_name(s), restarts = s.m.restarts, last_exit = s.m.last_exit})
	}
	services_save()
	services_check_or_say("a service event")
}

// ---- Stop All ----

// Quit Deckhand and Stop All Sessions (both stop sites, before holder_shutdown), and any quit
// while Keep sessions running is off: every service's group gets SIGTERM, SIGKILL after 10 s,
// all at once and 12 s in all, each signal after the identity check. Their records are cleared;
// the start policy applies again at the next core start.
services_stop_all :: proc() {
	if !services.loaded || replica_process do return
	group :: proc(s: ^Service) -> []i32 {
		if s.m.live do return svc_group_ours(s.inst)
		if s.m.prev do return svc_group_ours(s.prev)
		return nil
	}
	any := false
	for s in services.list do if s.m.live || s.m.prev || s.m.status == .Stopping {
		services_event(s, {kind = .Stop_All}) // SIGTERM to a live group (the stop path)
		if !s.m.live && s.m.prev do services_signal(s, .SIGTERM) // a group still going: the same
		any = true
	}
	if any {
		log_ln("Deckhand: services: stopping every service (Stop All)")
		start := time.tick_now()
		killed := false
		for {
			left := 0
			for s in services.list do if len(group(s)) > 0 do left += 1
			if left == 0 do break
			if !killed && time.tick_since(start) >= time.Duration(SVC_STOP_GRACE_MS) * time.Millisecond {
				killed = true
				for s in services.list do for pid in group(s) do posix.kill(posix.pid_t(pid), .SIGKILL)
			}
			if time.tick_since(start) >= SERVICES_STOP_ALL_WAIT {
				log_ln("Deckhand: services: groups still there after", SERVICES_STOP_ALL_WAIT)
				break
			}
			time.sleep(20 * time.Millisecond)
		}
		for s in services.list do if len(group(s)) == 0 {
			if s.m.live do services_event(s, {kind = .Exited}) // its leader went with the group (no EXITED waited for)
			if s.m.prev do services_event(s, {kind = .Group_Gone})
		}
	}
	services.dirty = true
	services_after()
}

// Both stop sites (serve_stop, the in-process quit), before the holder's shutdown or handover:
// Stop All for Quit Deckhand and Stop All Sessions and for any quit while Keep sessions running is
// off (the holder's pid-only SIGHUP never decides a service's fate); then the core's end.
services_at_quit :: proc() {
	if app_stop_sessions || !state.settings.keep_sessions do services_stop_all()
	services_shutdown()
}

// What keeps the core up (Idle_Facts.service): a service running, due, waiting or away.
services_keep_core :: proc() -> bool {
	for s in services.list {
		if s.m.live || s.m.prev do return true
		#partial switch s.m.status {
		case .Waiting, .Backoff, .Starting, .Running, .Unhealthy, .Stopping, .Away: return true
		}
	}
	return false
}

// The core's end (both stop sites, after Stop All or a handover): the probes end; the processes
// run on in the holder.
services_shutdown :: proc() {
	for s in services.list do if s.probe != nil {
		thread.join(s.probe.th)
		thread.destroy(s.probe.th)
		free(s.probe)
		s.probe = nil
	}
	services_save()
}

// ---- the invariants ----

// "" when every service holds the invariants of §6 P3, else the first that does not: each machine's
// (svc_check: timers, flags, instances), ports unique among saved specs, at most SERVICES_MAX, ids
// unique, and each recorded instance claimed (its terminal watched), away, or being stopped or
// cleaned up.
services_check :: proc() -> string {
	if len(services.list) > SERVICES_MAX do return "more services than the limit"
	seen_ports := make(map[int]string, 16, context.temp_allocator)
	for s, i in services.list {
		if why := svc_check(s.m); why != "" do return fmt.tprintf("%s: %s", s.id, why)
		for t in services.list[i + 1:] do if t.id == s.id do return fmt.tprintf("%s: listed twice", s.id)
		for p in s.ports {
			if other, has := seen_ports[p]; has do return fmt.tprintf("%s: port %d is %s's too", s.id, p, other)
			seen_ports[p] = s.id
		}
		if s.m.approved != svc_hash_id(s.hash) do return fmt.tprintf("%s: the machine's hash is not the approved one", s.id)
		if s.m.live {
			if s.inst.pid == 0 do return fmt.tprintf("%s: live without an instance", s.id)
			if s.term == 0 && s.m.status != .Away && s.m.status != .Stopping && !sync.atomic_load(&hc.lost) do return fmt.tprintf("%s: an instance neither claimed nor away", s.id)
			if svc_hash_id(s.inst.hash) != s.m.inst_hash do return fmt.tprintf("%s: the instance's hash is not the one it ran", s.id)
		}
		if s.m.prev && s.prev.pid == 0 do return fmt.tprintf("%s: a group to clean up without its record", s.id)
		if !s.m.live && (s.inst.pid != 0 || s.term != 0) do return fmt.tprintf("%s: an instance or terminal recorded while none runs", s.id)
	}
	return ""
}

// Test builds: services_check after every command and every service event; a failure is a bug,
// said in the log as "BUG: services_check" (the scenes grep for it), and a unit test's panic.
services_check_or_say :: proc(after: string) {
	when TEST_HOOKS {
		why := services_check()
		if why == "" do return
		log_fln("Deckhand: BUG: services_check after %s: %s", after, why)
		when ODIN_TEST do fmt.panicf("services_check after %s: %s", after, why)
	}
}

// ---- State.services ----

// One service as UI clients see it (the window, paired browsers); get_state shows fewer fields
// (json_write.odin).
Service_Row :: struct {
	id:              string,
	name:            string,
	description:     string,
	owner:           string, // "user" (P3)
	status:          Service_Status,
	health:          string, // none | unknown | ok | failing
	ports:           [dynamic]int,
	open:            string,
	pid:             i32,
	started_at:      i64, // unix seconds
	restarts:        u32,
	last_exit:       Service_Exit_Row,
	hash:            string,
	changed:         bool, // changed: review
	stopped_by_user: bool,
	start:           Service_Start,
	restart:         Service_Restart,
	wildcard:        bool, // reachable from the network (listens on all addresses)
	note:            string, // why it is where it is, in words
}

Service_Exit_Row :: struct {
	known:  bool,
	code:   i32,
	signal: i32,
}

service_health_name :: proc(s: ^Service) -> string {
	if s.health_port == 0 do return "none"
	switch s.healthy {
	case .Unknown: return "unknown"
	case .Ok:      return "ok"
	case .Failing: return "failing"
	}
	return "unknown"
}

service_row_free :: proc(r: ^Service_Row) {
	for x in ([]string{r.id, r.name, r.description, r.owner, r.health, r.open, r.hash, r.note}) do delete(x)
	delete(r.ports)
	r^ = {}
}

// State.services from the services; true when it changed.
services_rows_build :: proc() -> bool {
	rows := make([dynamic]Service_Row, 0, len(services.list))
	for s in services.list {
		note := s.note
		if why := service_why_text(s.m.why); why != "" && s.m.why != .Port_Busy && s.m.why != .Start_Error do note = why
		if s.m.why == .Crash_Loop do note = fmt.tprintf("keeps exiting: %s", svc_exit_text(s.m.last_exit))
		if s.m.status == .Away do note = "its session holder isn't answering: it may still run there"
		if s.m.changed && s.m.status != .Stopped do note = "changed: review (the approved version keeps running)"
		r := Service_Row{
			id = strings.clone(s.id),
			name = strings.clone(s.name),
			description = strings.clone(s.description),
			owner = strings.clone("user"),
			status = s.m.status,
			health = strings.clone(service_health_name(s)),
			open = strings.clone(s.open),
			pid = s.m.live ? s.inst.pid : 0,
			started_at = s.m.live ? s.inst.started_at : 0,
			restarts = s.m.restarts,
			last_exit = {known = s.m.last_exit.known, code = s.m.last_exit.code, signal = s.m.last_exit.signal},
			hash = strings.clone(s.hash),
			changed = s.m.changed,
			stopped_by_user = s.m.stopped_by_user,
			start = s.m.start,
			restart = s.m.restart,
			wildcard = s.wildcard,
			note = strings.clone(note),
		}
		r.ports = make([dynamic]int, 0, len(s.ports))
		append(&r.ports, ..s.ports)
		append(&rows, r)
	}
	same := len(rows) == len(state.services)
	if same do for r, i in rows {
		o := state.services[i]
		if r.id != o.id || r.name != o.name || r.description != o.description || r.status != o.status || r.health != o.health || r.open != o.open || r.pid != o.pid || r.started_at != o.started_at || r.restarts != o.restarts || r.last_exit != o.last_exit || r.hash != o.hash || r.changed != o.changed || r.stopped_by_user != o.stopped_by_user || r.start != o.start || r.restart != o.restart || r.wildcard != o.wildcard || r.note != o.note || !slice.equal(r.ports[:], o.ports[:]) {
			same = false
			break
		}
	}
	if same {
		for &r in rows do service_row_free(&r)
		delete(rows)
		return false
	}
	for &r in state.services do service_row_free(&r)
	delete(state.services)
	state.services = rows
	return true
}

// ---- the commands (B1–B4, B7) ----

Service_List :: struct {
	id: string `cmd:"omit"`, // with it: that service and its spec
}
Service_Logs :: struct {
	id:        string,
	since:     i64 `cmd:"omit,nonneg"`, // a byte offset in current.log (its last answer's next)
	max_bytes: int `cmd:"omit,nonneg"`, // default 64 KiB, at most 256 KiB
	log:       string `cmd:"omit"`, // its last answer's log: another one now (rotated since) and since starts over
}
Service_Start_Cmd :: struct {
	id: string,
}
Service_Stop :: struct {
	id: string,
}
Service_Restart_Cmd :: struct {
	id: string,
}
Service_Save :: struct {
	id:   string `cmd:"omit"`, // "" = a new service
	toml: string `cmd:"log=bytes,full"`, // the spec's text: its size in the log, whole on the wire
}
Service_Delete :: struct {
	id: string,
}

@(private = "file")
svc_not_found :: proc(id: string) -> Result {return fail(fmt.tprintf("no service %q", cut_utf8(id, 60)))}

@(private = "file")
svc_row_json :: proc(b: ^strings.Builder, s: ^Service) {
	for &r in state.services do if r.id == s.id {
		wire_write(b, &r, type_info_of(Service_Row))
		return
	}
	strings.write_string(b, "null")
}

apply_service_list :: proc(c: Service_List) -> (Result, bool) {
	services_after() // rows up to date
	b := strings.builder_make(context.temp_allocator)
	if c.id != "" {
		s := services_find(c.id)
		if s == nil do return svc_not_found(c.id), false
		svc_spec_look(s) // the file as it is now: never an older edit's text
		services_after()
		strings.write_string(&b, `{"service":`)
		svc_row_json(&b, s)
		strings.write_string(&b, `,"spec":`)
		json_quote(&b, s.toml)
		strings.write_string(&b, `,"argv0":`)
		json_quote(&b, s.argv0)
		if s.m.changed {
			strings.write_string(&b, `,"changed_spec":`)
			json_quote(&b, s.file_text)
		}
		strings.write_byte(&b, '}')
		return {ok = true, data = strings.to_string(b)}, false
	}
	strings.write_string(&b, `{"services":[`)
	for s, i in services.list {
		if i > 0 do strings.write_byte(&b, ',')
		svc_row_json(&b, s)
	}
	fmt.sbprintf(&b, `],"keep_sessions":%v,"max":%d}}`, state.settings.keep_sessions, SERVICES_MAX)
	return {ok = true, data = strings.to_string(b)}, false
}

// The local user at this Mac (not a browser, not another machine's core): logs unredacted.
@(private = "file")
svc_local_ui :: proc(caller: Caller) -> bool {
	return caller.kind == .UI && !caller_from_web(caller) && !caller_from_hub(caller)
}

SERVICE_LOGS_MARGIN :: 16 * 1024 // read on both sides of a window and redacted with it: a secret across its edge is whole there

// The log's turn: current.log.1's identity (each rotation makes a new one), "0" before the first.
@(private = "file")
svc_log_turn :: proc(path: string) -> string {
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(fmt.tprintf("%s.1", path), context.temp_allocator), &st) != .OK do return "0"
	return fmt.tprintf("%x-%x", u64(st.st_ino), i64(st.st_mtim.tv_sec) * 1_000_000_000 + i64(st.st_mtim.tv_nsec))
}

// A window of a log as a caller may see it (§4.6): whole lines (one longer than the window is cut
// at a whole character), from the first line that starts at or after from (a caller never picks a
// line's middle), and, for a caller who is not the user at this Mac, redacted as part of its
// surroundings: buf holds the file from lo with SERVICE_LOGS_MARGIN past the window on each side,
// and the text is a piece of that whole buffer redacted, cut only where cutting splits no secret
// (else at a key's first line, else nothing: next still moves on). (text, the raw offsets read.)
svc_log_window :: proc(buf: []u8, lo, from, size: i64, max_n: int, red: proc(text: string, secrets: []string) -> string, secrets: []string) -> (text: string, start, next: i64) {
	w := string(buf)
	hi := lo + i64(len(w))
	at :: proc(w: string, lo, off: i64) -> int {return int(off - lo)}
	s := at(w, lo, from)
	if from > 0 && s > 0 && w[s - 1] != '\n' {
		nl := strings.index_byte(w[s:], '\n')
		lim := at(w, lo, min(from + i64(max_n), hi))
		if nl < 0 || s + nl + 1 > lim do return "", min(from + i64(max_n), hi), min(from + i64(max_n), hi) // inside a line longer than the window: past it
		s += nl + 1
	}
	e := at(w, lo, min(i64(s) + lo + i64(max_n), hi))
	if nl := strings.last_index_byte(w[s:e], '\n'); nl >= 0 {
		e = s + nl + 1
	} else if lo + i64(e) == size {
		return "", lo + i64(s), lo + i64(s) // a line still being written: shown once it ends
	} else {
		for e > s && e < len(w) && w[e] & 0xC0 == 0x80 do e -= 1 // a line longer than the window: whole characters
	}
	if red == nil do return w[s:e], lo + i64(s), lo + i64(e)
	r := red(w, secrets)
	clean :: proc(w, r: string, b: int, red: proc(text: string, secrets: []string) -> string, secrets: []string) -> (string, bool) {
		p := red(w[:b], secrets)
		return p, strings.has_prefix(r, p)
	}
	// a cut inside a key (several lines) moves to its first line, never into the buffer's first
	// line (cut by lo: unredacted there)
	floor := 0
	if lo > 0 {
		nl := strings.index_byte(w, '\n')
		floor = nl < 0 ? len(w) + 1 : nl + 1
	}
	key_start :: proc(w: string, b, floor: int) -> int {
		k := strings.last_index(w[:b], "-----BEGIN ")
		if k < 0 do return -1
		k = strings.last_index_byte(w[:k], '\n') + 1
		return k >= floor ? k : -1
	}
	rs, sok := clean(w, r, s, red, secrets)
	if !sok {
		if k := key_start(w, s, floor); k >= 0 {
			s = k
			rs, sok = clean(w, r, s, red, secrets)
		}
	}
	re, eok := clean(w, r, e, red, secrets)
	if !eok {
		if k := key_start(w, e, floor); k > s {
			e = k
			re, eok = clean(w, r, e, red, secrets)
		}
	}
	if !sok || !eok || !strings.has_prefix(re, rs) do return "", lo + i64(e), lo + i64(e)
	return re[len(rs):], lo + i64(s), lo + i64(e)
}

apply_service_logs :: proc(c: Service_Logs, caller: Caller) -> (Result, bool) {
	s := services_find(c.id)
	if s == nil do return svc_not_found(c.id), false
	path := service_log_path(s.slug)
	max_n := c.max_bytes > 0 ? min(c.max_bytes, SERVICE_LOGS_MAX) : SERVICE_LOGS_DEFAULT
	text := ""
	size: i64 = 0
	from := c.since
	next := c.since
	reset := false
	turn := svc_log_turn(path)
	local := svc_local_ui(caller)
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd >= 0 {
		defer posix.close(fd)
		st: posix.stat_t
		if posix.fstat(fd, &st) == .OK && posix.S_ISREG(st.st_mode) {
			size = i64(st.st_size)
			if from > size || (c.log != "" && c.log != turn) {
				from, reset = 0, true // rotated (or cut) since
			}
			if c.since == 0 && size > i64(max_n) do from = size - i64(max_n) // the tail
			lo := max(from - SERVICE_LOGS_MARGIN, 0)
			hi := min(from + i64(max_n) + SERVICE_LOGS_MARGIN, size)
			buf := make([]u8, int(hi - lo), context.temp_allocator)
			got := 0
			for got < len(buf) {
				n := posix.pread(fd, &buf[got], uint(len(buf)) - uint(got), posix.off_t(lo + i64(got)))
				if n < 0 && posix.errno() == .EINTR do continue
				if n <= 0 do break
				got += int(n)
			}
			_, secrets := svc_env(s)
			red :: proc(text: string, secrets: []string) -> string {return svc_hide(redact_secrets(text), secrets)}
			text, from, next = svc_log_window(buf[:got], lo, from, lo + i64(got) < size ? lo + i64(got) : size, max_n, local ? nil : red, secrets)
		}
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`)
	json_quote(&b, s.id)
	strings.write_string(&b, `,"text":`)
	json_quote(&b, text)
	fmt.sbprintf(&b, `,"from":%d,"next":%d,"size":%d,"reset":%v,"log":"%s"`, from, next, size, reset, turn)
	if local {
		strings.write_string(&b, `,"path":`)
		json_quote(&b, path)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

// text with each secret's bytes hidden (pass_env's values: as script_env's are). Temp.
svc_hide :: proc(text: string, secrets: []string) -> string {
	out := text
	for sec in secrets do if sec != "" do out, _ = strings.replace_all(out, sec, SCRIPT_ENV_HIDDEN, context.temp_allocator)
	return out
}

// Start, Stop and Restart: the machine's answer, or why not.
apply_service_run :: proc(id: string, kind: Svc_Ev_Kind) -> (Result, bool) {
	s := services_find(id)
	if s == nil do return svc_not_found(id), false
	if (kind == .Start || kind == .Restart) && !state.settings.keep_sessions do return fail(SERVICE_KEEP_SESSIONS_TEXT), false
	if no := services_event(s, {kind = kind}); no != .None do return fail(services_refusal_text(no)), false
	services_after()
	s = services_find(id)
	st := s != nil ? enum_wire_name(s.m.status) : "stopped"
	return {ok = true, data = fmt.tprintf(`{{"id":"%s","status":"%s"}}`, id, st)}, true
}

apply_service_save :: proc(c: Service_Save) -> (Result, bool) {
	if !services.loaded do services_load()
	if home_root == "" do return fail("no data folder"), false
	spec, ok, why := service_spec_parse(c.toml)
	if !ok do return fail(why), false
	argv0 := service_resolve_argv0(spec)
	if argv0 == "" {
		if spec.cmd != "" do return fail("the login shell was not found"), false
		return fail(fmt.tprintf("%s was not found (on the PATH Deckhand gives jobs: %s)", spec.argv[0], cut_utf8(jobs_env_path(), 200))), false
	}
	s: ^Service
	if c.id != "" {
		s = services_find(c.id)
		if s == nil do return svc_not_found(c.id), false
		if s.m.deleted || (s.m.status == .Stopping && s.m.intent == .Delete) do return fail(services_refusal_text(.Deleting)), false
	} else if len(services.list) >= SERVICES_MAX {
		return fail(fmt.tprintf("at most %d services", SERVICES_MAX)), false
	}
	for o in services.list do if o != s {
		for p in spec.ports do if service_port_listed(o.ports, p) do return fail(fmt.tprintf("port %d is %s's already (two services never declare the same port)", p, o.name)), false
	}
	slug := s != nil ? s.slug : ""
	if s == nil {
		base := service_slug_of(spec.name)
		slug = base
		for n := 2; services_find(fmt.tprintf("u/%s", slug)) != nil || os.exists(service_dir(slug)); n += 1 do slug = fmt.tprintf("%s-%d", base[:min(len(base), 36)], n)
	}
	if !svc_private_dir(fmt.tprintf("%s/%s", svc_data(), SERVICES_DIR)) || !svc_private_dir(service_dir(slug)) do return fail("its folder cannot be made"), false
	if w := write_atomic(service_spec_path(slug), c.toml); w != "" do return fail(fmt.tprintf("cannot write service.toml: %s", w)), false
	hash := service_spec_hash(c.toml, argv0)
	fresh := s == nil
	if fresh {
		s = new(Service)
		s.id, s.slug = strings.clone(fmt.tprintf("u/%s", slug)), strings.clone(slug)
		s.created_by = strings.clone("user")
		append(&services.list, s)
	}
	svc_set(&s.hash, hash)
	svc_set(&s.argv0, argv0)
	svc_set(&s.toml, c.toml)
	svc_set(&s.file_text, "")
	s.approved_at = time.to_unix_seconds(time.now())
	svc_apply_spec(s, spec)
	s.file_at = time.tick_now()
	services.dirty, services.rows = true, true
	log_fln("Deckhand: service %s saved (spec %s), approved by the local user", s.id, hash[:12])
	note := ""
	if fresh {
		s.m.approved = svc_hash_id(hash)
		if spec.start == .Deckhand {
			if no := services_event(s, {kind = .Start}); no != .None do note = services_refusal_text(no)
			else if !state.settings.keep_sessions do note = SERVICE_KEEP_SESSIONS_TEXT // saved, not started
		}
	} else {
		services_event(s, {kind = .Saved, hash = svc_hash_id(hash)})
	}
	services_after()
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"id":`)
	json_quote(&b, s.id)
	strings.write_string(&b, `,"hash":`)
	json_quote(&b, hash)
	strings.write_string(&b, `,"argv0":`)
	json_quote(&b, argv0)
	if note != "" {
		strings.write_string(&b, `,"note":`)
		json_quote(&b, note)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, true
}

apply_service_delete :: proc(c: Service_Delete) -> (Result, bool) {
	s := services_find(c.id)
	if s == nil do return svc_not_found(c.id), false
	services_event(s, {kind = .Delete})
	services_after()
	return {ok = true, data = fmt.tprintf(`{{"id":"%s","deleted":%v}}`, c.id, services_find(c.id) == nil)}, true
}

// ---- service.changed (B9) ----

Service_Changed_Event :: struct {
	seq:       u64,
	id:        string,
	status:    Service_Status,
	health:    string,
	restarts:  u32,
	last_exit: Svc_Exit,
	ts:        time.Time,
}
