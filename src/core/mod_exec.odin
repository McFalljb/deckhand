package core

// Mod exec: an approved Lua mod with the `exec` capability runs a command through Deckhand
// (docs/PROTOCOL.md mod_exec, docs/GUIDE.md Mods). Approved = trusted: no allowlists, no shell
// restrictions. The limits here exist only so a hung command cannot wedge Deckhand:
//
// - mod_exec answers {exec_id} at once; a worker thread runs the command in its own process
//   group (cwd default: the home folder; env: the job PATH and a few basics, plus the mod's env).
//   `cmd` runs through the login shell (shell_script_argv), `argv` directly. What touches the
//   disk (the cwd check, argv[0]'s PATH lookup) is the worker's, never the main thread's.
// - At most MOD_EXEC_RUNNING per mod run at once; more wait in a queue (MOD_EXEC_QUEUED).
// - Timeout (default 10 min, at most 24 h) or cancel: SIGTERM to the group, a grace, then SIGKILL.
//   When the command itself exits, what it left running in its group is killed.
// - stdout and stderr: the first MOD_EXEC_OUT_CAP bytes each (`truncated` past that); the rest
//   is read and dropped so the command never blocks on a full pipe.
// - The end is the event mod.exec.done, for the issuing mod's token only (socket_publish), and
//   its one line in the command log (event_json without `full`: sizes, never the output).
// - An exec dies with its mod: disabled, blamed, unloaded, its token revoked (mod_exec_tick checks
//   each tick) or the core quitting (mod_exec_shutdown).
// - A core that crashes cannot kill them: <data dir>/mod-execs records each running exec's group
//   (its leader's pid and start time), and the next core start kills those still running
//   (mod_exec_reap_orphans).
// - A timeout is the command's outcome, not the mod's error: it never counts toward the 3-error
//   auto-disable (only mod_report_error does).
//
// Main thread, but for mod_exec_worker (its own job only; `done` hands the job back).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import jg "../jsonguard"

MOD_EXEC_RUNNING :: 4 // per mod at once; more queue
MOD_EXEC_QUEUED :: 64 // per mod waiting; more are refused
MOD_EXEC_DEFAULT_TIMEOUT_S :: 10 * 60
MOD_EXEC_MAX_TIMEOUT_S :: 24 * 60 * 60
MOD_EXEC_OUT_CAP :: 1 << 20 // per stream
MOD_EXEC_ENV_MAX :: 64
MOD_EXEC_KEEP_DONE :: 8 // finished execs kept per mod for mod_exec_status
MOD_EXEC_KEEP_FOR :: 10 * time.Minute
MOD_EXEC_SHOWN_MAX :: 512 // the logged command line (redacted), bytes

// Grace between SIGTERM and SIGKILL to a timed-out or cancelled group (tests shorten it).
mod_exec_kill_grace := 2 * time.Second

// What a mod's exec gets besides PATH and its own env (each from the children's base environment).
@(private = "file")
MOD_EXEC_BASE_ENV :: [?]string{"HOME", "USER", "LOGNAME", "LANG", "TMPDIR", "SHELL"}

Mod_Exec :: struct {
	argv:      []string `cmd:"omit,red=items:args"`,
	cmd:       string   `cmd:"omit,red=bytes"`,
	cwd:       string   `cmd:"omit,red=path"`,
	stdin:     string   `cmd:"omit,red=bytes"`,
	env:       string   `cmd:"omit,codec=raw"`, // {NAME: "value", ...}
	timeout_s: int      `cmd:"omit,max=86400,nonneg"`,
}

Mod_Exec_Status :: struct {
	exec_id: u64,
}

Mod_Exec_Cancel :: struct {
	exec_id: u64,
}

// The end of one exec (events.odin, json_write.odin). Only the issuing mod's token receives it
// (socket_publish); the log has it without stdout and stderr.
Mod_Exec_Done_Event :: struct {
	seq:          u64,
	exec_id:      u64,
	mod_id:       string,
	mod_token_id: u64, // who receives it; never written
	command:      string, // argv or cmd as the log shows it (secret-redacted, capped)
	cwd:          string,
	code:         int, // exit status, or 128 + the signal that ended it; -1: it never ran
	signal:       int,
	timed_out:    bool,
	cancelled:    bool,
	truncated:    bool,
	error:        string, // it never ran: why (code -1); or "killed: the core quit"
	duration_ms:  i64,
	stdout:       string,
	stderr:       string,
	ts:           time.Time,
}

Mod_Exec_Phase :: enum u8 {
	Queued,
	Running,
	Done,
}

@(private = "file")
MOD_EXEC_PHASE_NAMES := [Mod_Exec_Phase]string {
	.Queued  = "queued",
	.Running = "running",
	.Done    = "done",
}

// What a run came to (mod_exec_run): strings in the allocator it was given.
Mod_Exec_Outcome :: struct {
	stdout, stderr: string,
	code, signal:   int,
	timed_out:      bool,
	cancelled:      bool,
	truncated:      bool,
	error:          string, // it never started: why ("" = it ran)
}

// A running exec's group leader (the crash record, mod_exec_record_groups).
Mod_Exec_Leader :: struct {
	start: i64, // its start time (holder_pid_start), set before pid
	pid:   i32, // atomic; 0 until it started
}

// One exec, heap-owned. The worker touches only argv..timeout (read), stop (read) and out/done.
@(private = "file")
Mod_Exec_Job :: struct {
	id:          u64,
	mod_id:      string,
	token_id:    u64,
	argv:        []string,
	command:     string, // shown (redacted)
	cwd:         string,
	stdin:       string,
	env:         []string,
	timeout:     time.Duration,
	lookup:      bool, // argv[0] is a name to find on the exec's PATH (by the worker)
	phase:       Mod_Exec_Phase,
	stop:        bool, // atomic: cancel
	quit:        bool, // stopped by mod_exec_shutdown
	done:        bool, // atomic: the worker finished; out and duration_ms are set
	reported:    bool, // mod.exec.done emitted
	th:          ^thread.Thread,
	started:     time.Tick,
	finished:    time.Tick,
	duration_ms: i64,
	out:         Mod_Exec_Outcome, // heap strings
	leader:      Mod_Exec_Leader, // the worker's
}

@(private = "file")
mod_exec_jobs: [dynamic]^Mod_Exec_Job

@(private = "file")
mod_exec_next_id: u64

@(private = "file")
mod_exec_recorded: string // the crash record as last written (heap)

// ---- commands ----

apply_mod_exec :: proc(c: Mod_Exec, caller: Caller) -> (Result, bool) {
	if caller.kind != .Mod || !mod_id_ok(caller.mod_id) do return fail("mod_exec is only allowed for mod callers"), false
	if !mod_exec_mod_approved(caller.mod_id) do return fail("this mod is not approved for exec"), false
	has_argv, has_cmd := len(c.argv) > 0, c.cmd != ""
	if has_argv == has_cmd do return fail("give argv or cmd (one of them)"), false
	if has_argv && c.argv[0] == "" do return fail("argv[0] is empty"), false
	for a in c.argv do if strings.index_byte(a, 0) >= 0 do return fail("argv holds a NUL byte"), false
	if strings.index_byte(c.cmd, 0) >= 0 || strings.index_byte(c.cwd, 0) >= 0 do return fail("cmd or cwd holds a NUL byte"), false
	cwd := c.cwd != "" ? c.cwd : strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	if !strings.has_prefix(cwd, "/") do return fail("cwd must be an absolute path"), false
	queued := 0
	for j in mod_exec_jobs do if j.mod_id == caller.mod_id && j.phase == .Queued do queued += 1
	if queued >= MOD_EXEC_QUEUED do return fail("too many execs waiting for this mod"), false

	env, eerr := mod_exec_env(c.env)
	if eerr != "" do return fail(eerr), false
	// the cwd check and argv[0]'s PATH lookup touch the disk (a stale mount could hang): the worker's
	argv := has_argv ? c.argv : shell_script_argv(login_shell(), c.cmd, "sh")[:]
	timeout_s := c.timeout_s > 0 ? min(c.timeout_s, MOD_EXEC_MAX_TIMEOUT_S) : MOD_EXEC_DEFAULT_TIMEOUT_S

	h := runtime.heap_allocator()
	mod_exec_next_id += 1
	j := new(Mod_Exec_Job, h)
	j.id = mod_exec_next_id
	j.mod_id = strings.clone(caller.mod_id, h)
	j.token_id = caller.mod_token_id
	j.argv = clone_strings(argv, h)
	j.command = strings.clone(mod_exec_shown(has_argv ? c.argv : []string{c.cmd}), h)
	j.cwd = strings.clone(cwd, h)
	j.stdin = strings.clone(c.stdin, h)
	j.env = clone_strings(env, h)
	j.timeout = time.Duration(timeout_s) * time.Second
	j.lookup = has_argv && strings.index_byte(argv[0], '/') < 0
	if mod_exec_jobs.allocator.procedure == nil do mod_exec_jobs = make([dynamic]^Mod_Exec_Job, 0, 8, h)
	append(&mod_exec_jobs, j)
	mod_exec_start_queued()
	return {ok = true, data = fmt.tprintf(`{{"exec_id":%d,"state":"%s"}}`, j.id, MOD_EXEC_PHASE_NAMES[j.phase])}, false
}

apply_mod_exec_status :: proc(c: Mod_Exec_Status, caller: Caller) -> (Result, bool) {
	j := mod_exec_find(c.exec_id, caller)
	if j == nil do return fail("no exec with that id for this mod"), false
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"exec_id":%d,"state":"%s"`, j.id, MOD_EXEC_PHASE_NAMES[j.phase])
	if j.phase == .Done {
		strings.write_byte(&b, ',')
		mod_exec_write_result(&b, j.out.code, j.out, j.duration_ms, true)
	}
	strings.write_byte(&b, '}')
	return {ok = true, data = strings.to_string(b)}, false
}

apply_mod_exec_cancel :: proc(c: Mod_Exec_Cancel, caller: Caller) -> (Result, bool) {
	j := mod_exec_find(c.exec_id, caller)
	if j == nil do return fail("no exec with that id for this mod"), false
	mod_exec_cancel_job(j)
	return {ok = true, data = fmt.tprintf(`{{"exec_id":%d,"state":"%s"}}`, j.id, MOD_EXEC_PHASE_NAMES[j.phase])}, false
}

// ---- the main thread's bookkeeping ----

// Each core tick (mod_host_tick): ends the execs whose mod may no longer run them, reports the
// finished ones, starts queued ones, and forgets old results.
mod_exec_tick :: proc() {
	if len(mod_exec_jobs) == 0 do return
	for j in mod_exec_jobs {
		if j.phase != .Done && !mod_exec_owner_ok(j) do mod_exec_cancel_job(j)
		if j.phase == .Running && sync.atomic_load(&j.done) {
			thread.join(j.th)
			thread.destroy(j.th)
			j.th = nil
			j.phase = .Done
		}
		if j.phase == .Done && !j.reported {
			j.reported = true
			j.finished = time.tick_now()
			mod_exec_report(j)
		}
	}
	mod_exec_start_queued()
	mod_exec_prune()
	mod_exec_record_groups()
}

// The crash record: each running exec's group, its leader's "pid start" per line, rewritten when
// they change and removed when none runs.
@(private = "file")
mod_exec_record_groups :: proc() {
	b := strings.builder_make(context.temp_allocator)
	for j in mod_exec_jobs do if j.phase == .Running && !sync.atomic_load(&j.done) {
		if pid := sync.atomic_load(&j.leader.pid); pid > 0 && j.leader.start != 0 do fmt.sbprintf(&b, "%d %d\n", pid, j.leader.start)
	}
	s := strings.to_string(b)
	if s == mod_exec_recorded do return
	path := mod_exec_record_path()
	if path == "" do return
	if s == "" {
		os.remove(path)
	} else if write_atomic(path, s) != "" {
		return
	}
	delete(mod_exec_recorded, runtime.heap_allocator())
	mod_exec_recorded = strings.clone(s, runtime.heap_allocator())
}

@(private = "file")
mod_exec_record_path :: proc() -> string {
	base := mod_base_dir(context.temp_allocator)
	return base != "" ? fmt.tprintf("%s/mod-execs", base) : ""
}

// Core start (mod_host_on_startup): the groups a crashed core's execs left running are killed,
// each only while its leader is the very process recorded (pid and start time: never a reused
// pid's); then the record goes.
mod_exec_reap_orphans :: proc() {
	path := mod_exec_record_path()
	if path == "" do return
	data, err := os.read_entire_file(path, context.temp_allocator)
	if err != nil do return
	for line in strings.split_lines(string(data), context.temp_allocator) {
		f := strings.fields(line, context.temp_allocator)
		if len(f) != 2 do continue
		pid, pok := strconv.parse_int(f[0], 10)
		start, sok := strconv.parse_i64(f[1], 10)
		if !pok || !sok || pid <= 1 || pid > int(max(i32)) || start == 0 do continue
		if holder_pid_start(i32(pid)) == start do posix.kill(-posix.pid_t(pid), .SIGKILL)
	}
	os.remove(path)
}

// Quit (and tests): every running exec's group is stopped (TERM, grace, KILL) and waited for.
// Each exec not yet reported is, so the command log shows what the quit ended ("killed: the core
// quit"; a queued one never started).
mod_exec_shutdown :: proc() {
	h := runtime.heap_allocator()
	for j in mod_exec_jobs do if j.phase == .Running && !sync.atomic_load(&j.done) && !sync.atomic_load(&j.stop) {
		j.quit = true
		sync.atomic_store(&j.stop, true)
	}
	for j in mod_exec_jobs {
		if j.th != nil {
			thread.join(j.th)
			thread.destroy(j.th)
			j.th = nil
		}
		if !j.reported {
			why := ""
			if j.phase == .Queued {
				j.out.cancelled = true
				j.out.code = -1
				why = "cancelled before it started: the core quit"
			} else if j.quit && j.out.cancelled {
				why = "killed: the core quit"
			}
			if why != "" {
				delete(j.out.error, h)
				j.out.error = strings.clone(why, h)
			}
			mod_exec_report(j)
		}
		mod_exec_free(j)
	}
	delete(mod_exec_jobs)
	mod_exec_jobs = nil
	if mod_exec_recorded != "" {
		if path := mod_exec_record_path(); path != "" do os.remove(path)
		delete(mod_exec_recorded, h)
		mod_exec_recorded = ""
	}
}

// An exec is queued or running: it keeps a windowless core from idling out (core_idle_facts).
mod_exec_any_live :: proc() -> bool {
	for j in mod_exec_jobs do if j.phase != .Done do return true
	return false
}

// How many of a mod's execs are queued and running (tests, diagnostics).
mod_exec_counts :: proc(mod_id: string) -> (queued, running: int) {
	for j in mod_exec_jobs do if j.mod_id == mod_id {
		#partial switch j.phase {
		case .Queued:  queued += 1
		case .Running: running += 1
		}
	}
	return
}

// A mod may exec while its approved version holds exec and it runs (not held, paused or gone).
@(private = "file")
mod_exec_mod_approved :: proc(mod_id: string) -> bool {
	if !mod_host.init do return false
	r, ok := mod_host.mods[mod_id]
	return ok && mod_should_run(r) && .Exec in r.approved.manifest.capabilities
}

// The exec's mod still runs and its token still holds exec (a synthetic test caller has no token).
@(private = "file")
mod_exec_owner_ok :: proc(j: ^Mod_Exec_Job) -> bool {
	if !mod_exec_mod_approved(j.mod_id) do return false
	if j.token_id == 0 do return true
	caps, alive := socket_mod_token_live(j.token_id)
	return alive && .Exec in caps
}

@(private = "file")
mod_exec_find :: proc(id: u64, caller: Caller) -> ^Mod_Exec_Job {
	if caller.kind != .Mod do return nil
	for j in mod_exec_jobs do if j.id == id && j.mod_id == caller.mod_id do return j
	return nil
}

@(private = "file")
mod_exec_cancel_job :: proc(j: ^Mod_Exec_Job) {
	switch j.phase {
	case .Queued:
		j.phase = .Done
		j.out.cancelled = true
		j.out.code = -1
		j.out.error = strings.clone("cancelled before it started", runtime.heap_allocator())
	case .Running:
		sync.atomic_store(&j.stop, true)
	case .Done:
	}
}

@(private = "file")
mod_exec_start_queued :: proc() {
	for j in mod_exec_jobs {
		if j.phase != .Queued do continue
		_, running := mod_exec_counts(j.mod_id)
		if running >= MOD_EXEC_RUNNING do continue
		j.phase = .Running
		j.started = time.tick_now()
		j.th = thread.create_and_start_with_poly_data(j, mod_exec_worker)
		if j.th == nil {
			j.phase = .Done
			j.out.code = -1
			j.out.error = strings.clone("could not start a worker", runtime.heap_allocator())
		}
	}
}

@(private = "file")
mod_exec_worker :: proc(j: ^Mod_Exec_Job) {
	o: Mod_Exec_Outcome
	argv := j.argv
	if j.lookup {
		path, _ := env_lookup(j.env, "PATH")
		if found := mod_exec_which(argv[0], path); found != "" {
			argv = make([]string, len(j.argv), context.temp_allocator)
			copy(argv, j.argv)
			argv[0] = found
		}
	}
	if os.is_dir(j.cwd) {
		o = mod_exec_run(argv, j.cwd, j.env, j.stdin, j.timeout, MOD_EXEC_OUT_CAP, &j.stop, context.temp_allocator, &j.leader)
	} else {
		o = {code = -1, error = "cwd is not a folder"}
	}
	h := runtime.heap_allocator()
	j.out = {
		stdout    = strings.clone(o.stdout, h),
		stderr    = strings.clone(o.stderr, h),
		code      = o.code,
		signal    = o.signal,
		timed_out = o.timed_out,
		cancelled = o.cancelled,
		truncated = o.truncated,
		error     = strings.clone(o.error, h),
	}
	j.duration_ms = i64(time.duration_milliseconds(time.tick_since(j.started)))
	free_all(context.temp_allocator)
	sync.atomic_store(&j.done, true)
}

@(private = "file")
mod_exec_report :: proc(j: ^Mod_Exec_Job) {
	emit_event(Mod_Exec_Done_Event{
		exec_id      = j.id,
		mod_id       = j.mod_id,
		mod_token_id = j.token_id,
		command      = j.command,
		cwd          = j.cwd,
		code         = j.out.code,
		signal       = j.out.signal,
		timed_out    = j.out.timed_out,
		cancelled    = j.out.cancelled,
		truncated    = j.out.truncated,
		error        = j.out.error,
		duration_ms  = j.duration_ms,
		stdout       = j.out.stdout,
		stderr       = j.out.stderr,
		ts           = time.now(),
	})
}

// Forgets reported execs past MOD_EXEC_KEEP_FOR, and all but the newest MOD_EXEC_KEEP_DONE per mod.
@(private = "file")
mod_exec_prune :: proc() {
	now := time.tick_now()
	i := len(mod_exec_jobs) - 1
	kept := make(map[string]int, 8, context.temp_allocator)
	for i >= 0 {
		j := mod_exec_jobs[i]
		if j.phase == .Done && j.reported {
			kept[j.mod_id] += 1
			if kept[j.mod_id] > MOD_EXEC_KEEP_DONE || time.tick_diff(j.finished, now) > MOD_EXEC_KEEP_FOR {
				mod_exec_free(j)
				ordered_remove(&mod_exec_jobs, i)
			}
		}
		i -= 1
	}
}

@(private = "file")
mod_exec_free :: proc(j: ^Mod_Exec_Job) {
	h := runtime.heap_allocator()
	delete(j.mod_id, h)
	for a in j.argv do delete(a, h)
	delete(j.argv, h)
	delete(j.command, h)
	delete(j.cwd, h)
	delete(j.stdin, h)
	for e in j.env do delete(e, h)
	delete(j.env, h)
	delete(j.out.stdout, h)
	delete(j.out.stderr, h)
	delete(j.out.error, h)
	free(j, h)
}

@(private = "file")
clone_strings :: proc(xs: []string, a: runtime.Allocator) -> []string {
	out := make([]string, len(xs), a)
	for x, i in xs do out[i] = strings.clone(x, a)
	return out
}

// The environment: the basics from the children's base environment, the job PATH, then the
// mod's own (a NAME given twice: the mod's wins). Temp allocator.
@(private = "file")
mod_exec_env :: proc(raw: string) -> (env: []string, err: string) {
	out := make([dynamic]string, context.temp_allocator)
	base := child_base_env()
	for k in MOD_EXEC_BASE_ENV do if v, ok := env_lookup(base, k); ok do append(&out, fmt.tprintf("%s=%s", k, v)) // env-read-ok: k from MOD_EXEC_BASE_ENV, a literal list
	append(&out, fmt.tprintf("PATH=%s", jobs_env_path()))
	if raw == "" do return out[:], ""
	v, perr := jg.parse_string(raw, .JSON, false, context.temp_allocator)
	obj, is_obj := v.(json.Object)
	if perr != nil || !is_obj do return nil, "env must be an object of strings"
	if len(obj) > MOD_EXEC_ENV_MAX do return nil, fmt.tprintf("env holds more than %d names", MOD_EXEC_ENV_MAX)
	for k, val in obj {
		s, is_s := val.(json.String)
		if !is_s do return nil, fmt.tprintf("env %s must be a string", k)
		if !mod_exec_env_name_ok(k) do return nil, "env names are letters, digits and _ (not starting with a digit)"
		if strings.index_byte(string(s), 0) >= 0 do return nil, "env values hold no NUL byte"
		for e, i in out {
			if n, _, _ := strings.partition(e, "="); n == k {
				ordered_remove(&out, i)
				break
			}
		}
		append(&out, fmt.tprintf("%s=%s", k, string(s)))
	}
	return out[:], ""
}

@(private = "file")
mod_exec_env_name_ok :: proc(k: string) -> bool {
	if k == "" || len(k) > 128 do return false
	for i in 0 ..< len(k) {
		c := k[i]
		ok := c == '_' || (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (i > 0 && c >= '0' && c <= '9')
		if !ok do return false
	}
	return true
}

// name in PATH's folders (the exec's own PATH, not ours): the first executable file, or "".
@(private = "file")
mod_exec_which :: proc(name, path: string) -> string {
	for d in strings.split(path, ":", context.temp_allocator) {
		if d == "" do continue
		p := fmt.tprintf("%s/%s", strings.trim_right(d, "/"), name)
		if path_kind(p) == .File && posix.access(strings.clone_to_cstring(p, context.temp_allocator), {.X_OK}) == .OK do return p
	}
	return ""
}

// argv (or [cmd]) as the command log shows it: secret-redacted, one line, capped. Temp.
@(private = "file")
mod_exec_shown :: proc(parts: []string) -> string {
	// joined first, so a flag and its value in two arguments (--password x) are redacted too
	s := redact_secrets(mod_exec_one_line(strings.join(parts, " ", context.temp_allocator)))
	if len(s) > MOD_EXEC_SHOWN_MAX do s = strings.concatenate({cut_utf8(s, MOD_EXEC_SHOWN_MAX - 3), "…"}, context.temp_allocator)
	return s
}

// One line: control characters (newlines too) as spaces.
@(private = "file")
mod_exec_one_line :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for r in s do strings.write_rune(&b, r < 0x20 || r == 0x7f ? ' ' : r)
	return strings.to_string(b)
}

// code, signal, timed_out, cancelled, truncated, duration_ms, error? and (with output) stdout,
// stderr, as JSON members (no braces).
mod_exec_write_result :: proc(b: ^strings.Builder, code: int, o: Mod_Exec_Outcome, duration_ms: i64, output: bool) {
	fmt.sbprintf(b, `"code":%d,"signal":%d,"timed_out":%v,"cancelled":%v,"truncated":%v,"duration_ms":%d`, code, o.signal, o.timed_out, o.cancelled, o.truncated, duration_ms)
	if o.error != "" {
		strings.write_string(b, `,"error":`)
		json_quote(b, o.error)
	}
	if output {
		strings.write_string(b, `,"stdout":`)
		json_quote(b, o.stdout)
		strings.write_string(b, `,"stderr":`)
		json_quote(b, o.stderr)
	} else {
		fmt.sbprintf(b, `,"stdout_bytes":%d,"stderr_bytes":%d`, len(o.stdout), len(o.stderr))
	}
}

// ---- the run itself (any thread) ----

// Runs argv (argv[0] a path, or looked up on our PATH by posix_spawnp) in dir with exactly env,
// input on stdin, in its own process group; see the top. Output in `a`.
mod_exec_run :: proc(argv: []string, dir: string, env: []string, input: string, timeout: time.Duration, cap: int, stop: ^bool, a := context.temp_allocator, leader: ^Mod_Exec_Leader = nil, loc := #caller_location) -> (o: Mod_Exec_Outcome) {
	o.code = -1
	if len(argv) == 0 {
		o.error = "nothing to run"
		return
	}
	when ODIN_TEST do test_guard_argv("mod_exec_run", argv, loc, allow_tools = true)
	cargv := make([]cstring, len(argv) + 1, context.temp_allocator)
	for s, i in argv do cargv[i] = strings.clone_to_cstring(s, context.temp_allocator)
	cenv := make([]cstring, len(env) + 1, context.temp_allocator)
	for e, i in env do cenv[i] = strings.clone_to_cstring(e, context.temp_allocator)

	// stdin: the input from an unlinked file (never blocks on a pipe), else /dev/null
	in_fd: posix.FD
	if input != "" {
		tmpdir := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
		if tmpdir == "" do tmpdir = "/tmp"
		ipath := strings.clone_to_cstring(fmt.tprintf("%s/deckhand-modexec-%d-%d.in", tmpdir, os.get_pid(), time.tick_now()._nsec), context.temp_allocator)
		in_fd = posix.open(ipath, {.RDWR, .CREAT, .EXCL, .CLOEXEC}, {.IRUSR, .IWUSR})
		if in_fd < 0 {
			o.error = "cannot write stdin"
			return
		}
		posix.unlink(ipath)
		if posix.write(in_fd, raw_data(input), uint(len(input))) != len(input) || posix.lseek(in_fd, 0, .SET) != 0 {
			posix.close(in_fd)
			o.error = "cannot write stdin"
			return
		}
	} else {
		in_fd = posix.open("/dev/null", {.RDWR, .CLOEXEC})
		if in_fd < 0 {
			o.error = "cannot open /dev/null"
			return
		}
	}
	defer posix.close(in_fd)
	pout, perr: [2]posix.FD
	if posix.pipe(&pout) != .OK {
		o.error = "cannot make a pipe"
		return
	}
	if posix.pipe(&perr) != .OK {
		posix.close(pout[0]); posix.close(pout[1])
		o.error = "cannot make a pipe"
		return
	}
	for fd in ([4]posix.FD{pout[0], pout[1], perr[0], perr[1]}) do posix.fcntl(fd, .SETFD, i32(posix.FD_CLOEXEC))
	for fd in ([2]posix.FD{pout[0], perr[0]}) {
		fl := posix.fcntl(fd, .GETFL)
		if fl >= 0 do posix.fcntl(fd, .SETFL, fl | i32(posix.O_NONBLOCK))
	}
	defer {posix.close(pout[0]); posix.close(perr[0])}

	attr, fa: [512]u8 // opaque (a pointer on macOS, a struct elsewhere)
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawnattr_setpgroup(&attr, 0) // its own group, led by itself
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(in_fd), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(pout[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(perr[1]), 2)
	if dir != "" do posix_spawn_file_actions_addchdir_np(&fa, strings.clone_to_cstring(dir, context.temp_allocator))
	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock) // fork_lock, pty.odin
	serr := posix.posix_spawnp(&pid, cargv[0], &fa, &attr, raw_data(cargv), raw_data(cenv))
	sync.rw_mutex_shared_unlock(&fork_lock)
	posix.close(pout[1])
	posix.close(perr[1])
	if serr != .NONE {
		o.error = strings.clone(fmt.tprintf("cannot start %s (%v)", argv[0], serr), a)
		return
	}

	if leader != nil {
		leader.start = holder_pid_start(i32(pid))
		sync.atomic_store(&leader.pid, i32(pid))
	}
	bout := strings.builder_make(a)
	berr := strings.builder_make(a)
	// Reads what is there now; false once the stream is at its end.
	drain :: proc(fd: posix.FD, b: ^strings.Builder, cap: int, truncated: ^bool) -> bool {
		buf: [16 << 10]u8
		for {
			n := posix.read(fd, &buf[0], len(buf))
			if n == 0 do return false
			if n < 0 {
				e := posix.errno()
				if e == .EINTR do continue
				return e == .EAGAIN || e == .EWOULDBLOCK
			}
			room := max(cap - strings.builder_len(b^), 0)
			strings.write_bytes(b, buf[:min(int(n), room)])
			if int(n) > room do truncated^ = true
		}
	}
	read_some :: proc(o: ^Mod_Exec_Outcome, fds: [2]posix.FD, open: ^[2]bool, bs: [2]^strings.Builder, cap: int, wait_ms: i32) {
		pfds: [2]posix.pollfd
		n := 0
		idx: [2]int
		for k in 0 ..< 2 do if open^[k] {
			pfds[n] = {fd = fds[k], events = {.IN}}
			idx[n] = k
			n += 1
		}
		if n == 0 {
			time.sleep(time.Duration(wait_ms) * time.Millisecond)
			return
		}
		if posix.poll(&pfds[0], posix.nfds_t(n), wait_ms) <= 0 do return
		for m in 0 ..< n {
			if pfds[m].revents == {} do continue
			k := idx[m]
			if !drain(fds[k], bs[k], cap, &o.truncated) do open^[k] = false
		}
	}
	fds := [2]posix.FD{pout[0], perr[0]}
	open := [2]bool{true, true}
	bs := [2]^strings.Builder{&bout, &berr}
	leader_gone :: proc(pid: posix.pid_t) -> bool {
		si: posix.siginfo_t
		wr := posix.waitid(.P_PID, posix.id_t(pid), &si, {.EXITED, .NOHANG, .NOWAIT})
		return wr == 0 && si.si_pid == pid
	}
	deadline := time.tick_add(time.tick_now(), timeout)
	ended := false // the leader exited by itself
	for {
		read_some(&o, fds, &open, bs, cap, 50)
		if leader_gone(pid) {
			ended = true
			break
		}
		if sync.atomic_load(stop) {
			o.cancelled = true
			break
		}
		if time.tick_diff(time.tick_now(), deadline) <= 0 {
			o.timed_out = true
			break
		}
	}
	if !ended {
		// timed out or cancelled: the group gets TERM, a grace, then KILL
		posix.kill(-pid, .SIGTERM)
		grace_end := time.tick_add(time.tick_now(), mod_exec_kill_grace)
		for !leader_gone(pid) && time.tick_diff(time.tick_now(), grace_end) > 0 do read_some(&o, fds, &open, bs, cap, 20)
	}
	// what it left in its group, before its leader is reaped (so the group id cannot be reused)
	posix.kill(-pid, .SIGKILL)
	wstatus: i32
	for posix.waitpid(pid, &wstatus, {}) < 0 && posix.errno() == .EINTR {}
	// the rest of the output; a process that left the group may hold a pipe: not for long
	drain_end := time.tick_add(time.tick_now(), 500 * time.Millisecond)
	for (open[0] || open[1]) && time.tick_diff(time.tick_now(), drain_end) > 0 do read_some(&o, fds, &open, bs, cap, 20)
	switch {
	case posix.WIFEXITED(wstatus):
		o.code = int(posix.WEXITSTATUS(wstatus))
	case posix.WIFSIGNALED(wstatus):
		o.signal = int(posix.WTERMSIG(wstatus))
		o.code = 128 + o.signal
	}
	o.stdout = strings.to_string(bout)
	o.stderr = strings.to_string(berr)
	return
}
