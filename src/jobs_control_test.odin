package main

// Deckhand control for `access: full` job runs (core/jobs_control.odin): the token only for full
// runs, revoked on every end path; the desk extension and skill in pi's argv; a job caller's
// rules (no jobs from jobs, no writes in jobs/, never parks); what it opened recorded on the
// session and in the run's report. A fake HOME, notes and data folder in TMPDIR, a fake `pi`
// (/bin/sh), the control socket in a temp dir. The token's value is never printed or written.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
Fx :: struct {
	dir, notes, data, home, out: string,
	old_root, old_home, old_rt:  string,
	saved:                       core.Settings,
	pin:                         string,
}

@(private = "file")
fx_setup :: proc(t: ^testing.T) -> (fx: Fx) {
	core.inbox_drain()
	core.events_reset()
	fx.dir = fmt.aprintf("%s/pd-jobsc-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	fx.notes = fmt.aprintf("%s/notes", fx.dir)
	fx.data = fmt.aprintf("%s/data", fx.dir)
	fx.home = fmt.aprintf("%s/home", fx.dir)
	fx.out = fmt.aprintf("%s/pi.out", fx.dir)
	for d in ([]string{fmt.tprintf("%s/jobs", fx.notes), fx.data, fx.home, fmt.tprintf("%s/rt", fx.dir)}) do os.make_directory_all(d)
	fx.old_rt = os.get_env("DECKHAND_RUNTIME_DIR", context.allocator)
	os.set_env("DECKHAND_RUNTIME_DIR", fmt.tprintf("%s/rt", fx.dir))
	rdir, ok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, ok, "runtime dir")
	testing.expect(t, core.socket_start(rdir), "socket_start")
	fx.pin = pi_integration_for_test(t) // the desk extension and the deckhand-desk skill
	fx.old_root = core.home_root
	fx.old_home = os.get_env("HOME", context.allocator)
	os.set_env("HOME", fx.home)
	core.home_root = fx.data
	core.jobs_reset()
	fx.saved = state.settings
	state.settings.home_dir = fx.notes
	state.settings.jobs_paused = false
	state.settings.job_limits = {}
	state.settings.jobs_path = "/usr/bin:/bin"
	return
}

@(private = "file")
fx_done :: proc(fx: Fx) {
	core.jobs_shutdown()
	for _ in 0 ..< 200 {
		core.inbox_drain()
		if !core.jobs_any_running() do break
		time.sleep(20 * time.Millisecond)
	}
	core.jobs_reset()
	core.jobs_rows_free_all()
	core.socket_stop(proc() {core.inbox_drain()})
	core.events_reset()
	pi_integration_test_done(fx.pin)
	state.settings = fx.saved
	core.home_root = fx.old_root
	os.set_env("HOME", fx.old_home)
	if fx.old_rt != "" do os.set_env("DECKHAND_RUNTIME_DIR", fx.old_rt)
	else do os.unset_env("DECKHAND_RUNTIME_DIR")
	os.remove_all(fx.dir)
}

@(private = "file")
note :: proc(fx: Fx, id, access: string, extra: ..string) {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "---\nid: %s\nenabled: false\nschedule: manual\naccess: %s\n", id, access)
	for l in extra do fmt.sbprintf(&b, "%s\n", l)
	fmt.sbprintf(&b, "---\n# Job %s\n\n## Prompt\nGo.\n", id)
	_ = os.write_entire_file(fmt.tprintf("%s/jobs/%s.md", fx.notes, id), transmute([]u8)strings.to_string(b))
}

// A fake pi that writes whether it got DECKHAND_SOCKET and a control token (never the token)
// and its arguments to fx.out, then runs `then`.
@(private = "file")
fake_pi :: proc(fx: Fx, then: string) {
	p := fmt.aprintf("%s/pi-%d", fx.dir, time.now()._nsec % 1_000_000)
	script := fmt.tprintf(`#!/bin/sh
{{ [ -n "$DECKHAND_SOCKET" ] && echo socket; [ -n "$DECKHAND_CONTROL_TOKEN" ] && echo control-token; [ -n "$PI_DESK_CONTROL_TOKEN" ] && echo pi-desk-token; for a in "$@"; do echo "arg:$a"; done; }} > %s.tmp && mv %s.tmp %s
echo '{{"type":"agent_start"}}'
%s
`, fx.out, fx.out, fx.out, then)
	_ = os.write_entire_file(p, transmute([]u8)script)
	os.chmod(p, {.Read_User, .Write_User, .Execute_User})
	state.settings.pi_path = p
}

@(private = "file")
sync_rows :: proc() {
	core.jobs_scan(true)
	core.run_command(core.Jobs_Sync{})
}

@(private = "file")
row :: proc(id: string) -> ^core.Job_Row {
	for &r in state.jobs do if r.id == id do return &r
	return nil
}

@(private = "file")
wait_done :: proc(t: ^testing.T, id: string, ms := 15000) -> bool {
	for _ in 0 ..< ms / 20 {
		core.inbox_drain()
		core.jobs_watch_all()
		core.run_command(core.Jobs_Sync{})
		if r := row(id); r != nil && !r.running && r.last_status != "" do return true
		time.sleep(20 * time.Millisecond)
	}
	testing.expectf(t, false, "%s: the run did not end", id)
	return false
}

// fx.out once the fake pi wrote it ("" = it never did).
@(private = "file")
wait_out :: proc(fx: Fx) -> string {
	for _ in 0 ..< 500 {
		core.inbox_drain()
		if data, err := os.read_entire_file(fx.out, context.temp_allocator); err == nil do return string(data)
		time.sleep(10 * time.Millisecond)
	}
	return ""
}

@(private = "file")
last_run_file :: proc(fx: Fx, id, name: string) -> string {
	r := row(id)
	if r == nil do return ""
	data, _ := os.read_entire_file(fmt.tprintf("%s/jobs/%s/runs/%s/%s", fx.data, id, r.last_run, name), context.temp_allocator)
	return string(data)
}

@(private = "file")
UI :: core.Caller{kind = .UI}

// A read run gets no connection; a full one gets DECKHAND_SOCKET and a single-use control token
// (never the PI_DESK_ twin), `-e …/extensions/desk` and `--skill …/deckhand-desk`, and its
// preamble says it has Deckhand control.
@(test)
jobs_control_only_full_runs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	fake_pi(fx, "exit 0")
	note(fx, "r1", "read")
	note(fx, "f1", "full")
	sync_rows()

	testing.expect(t, core.run_command(core.Job_Run_Now{job = "r1"}, UI).ok)
	out := wait_out(fx)
	wait_done(t, "r1")
	testing.expectf(t, out != "" && !strings.contains(out, "socket") && !strings.contains(out, "control-token"), "read: no connection: %q", out)
	testing.expectf(t, !strings.contains(out, "extensions/desk") && !strings.contains(out, "deckhand-desk"), "read: no desk: %q", out)
	testing.expect(t, !strings.contains(last_run_file(fx, "r1", "preamble.md"), "Deckhand control"))
	testing.expect_value(t, core.socket_job_token_count(0), 0)

	os.remove(fx.out)
	testing.expect(t, core.run_command(core.Job_Run_Now{job = "f1"}, UI).ok)
	out = wait_out(fx)
	wait_done(t, "f1")
	testing.expectf(t, strings.contains(out, "socket\n") && strings.contains(out, "control-token\n"), "full: the connection: %q", out)
	testing.expectf(t, !strings.contains(out, "pi-desk-token"), "never the old PI_DESK_CONTROL_TOKEN: %q", out)
	testing.expectf(t, strings.contains(out, fmt.tprintf("arg:-e\narg:%s/extensions/desk\n", fx.pin)), "full: the desk extension: %q", out)
	testing.expectf(t, strings.contains(out, fmt.tprintf("arg:--skill\narg:%s/skills/deckhand-desk\n", fx.pin)), "full: the desk skill: %q", out)
	pre := last_run_file(fx, "f1", "preamble.md")
	testing.expectf(t, strings.contains(pre, "Deckhand control") && strings.contains(pre, "keep running after this run exits"), "the preamble says so: %q", pre)
	testing.expect_value(t, row("f1").last_status, "ok")
	testing.expect_value(t, core.socket_job_token_count(0), 0) // revoked when it ended
	meta := last_run_file(fx, "f1", "meta.json")
	testing.expectf(t, strings.contains(meta, `"opened":[]`), "meta.json lists what it opened (nothing): %s", meta)
}

// The token (and its reconnect token) goes on every end path: ok, failed, timeout, stopped,
// quit, a core's handover, and a pi that never started.
@(test)
jobs_control_revoked_on_every_end_path :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	Path :: struct {
		name, then, status, extra: string,
	}
	paths := []Path{
		{"ok", "exit 0", "ok", ""},
		{"failed", "exit 3", "failed", ""},
		{"timeout", "exec sleep 30", "timeout", "timeout: 1s"},
		{"stopped", "exec sleep 30", "failed", ""},
		{"quit", "exec sleep 30", "stopped (quit)", ""},
		{"update", "exec sleep 30", "stopped (update)", ""},
	}
	for p, i in paths {
		id := fmt.tprintf("e%d", i)
		os.remove(fx.out)
		fake_pi(fx, p.then)
		if p.extra != "" do note(fx, id, "full", p.extra)
		else do note(fx, id, "full")
		sync_rows()
		testing.expectf(t, core.run_command(core.Job_Run_Now{job = id}, UI).ok, "%s: started", p.name)
		out := wait_out(fx)
		testing.expectf(t, strings.contains(out, "control-token"), "%s: pi got a token", p.name)
		ref := core.jobs_run_ref(id)
		if p.then != "exit 0" && p.then != "exit 3" do testing.expectf(t, ref != 0 && core.socket_job_token_count(ref) == 1, "%s: the run's token is there while it runs", p.name)
		switch p.name {
		case "stopped": core.run_command(core.Job_Stop{job = id}, UI)
		case "quit":    core.jobs_shutdown()
		case "update":  core.jobs_shutdown(.Update)
		}
		wait_done(t, id)
		testing.expectf(t, row(id).last_status == p.status, "%s: status %q", p.name, row(id).last_status)
		testing.expectf(t, core.socket_job_token_count(0) == 0, "%s: no job token is left", p.name)
	}
	// pi could not start: minted, then revoked by the same job_finish
	state.settings.pi_path = fmt.tprintf("%s/no-such-pi", fx.dir)
	note(fx, "nopi", "full")
	sync_rows()
	core.run_command(core.Job_Run_Now{job = "nopi"}, UI)
	wait_done(t, "nopi")
	testing.expect_value(t, row("nopi").last_status, "failed")
	testing.expect_value(t, core.socket_job_token_count(0), 0)
}

// Each step of a full-access run gets its own token, revoked when that step ends: the first pi
// step's token is revoked before the script step mints its own (count stays 1, never leaks to 2),
// the script step's token is revoked before the second pi step mints a fresh one, and 0 remain at end.
@(test)
jobs_control_token_per_pi_step :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	fake_pi(fx, "exit 0")
	started := fmt.tprintf("%s/script.started", fx.dir)
	go := fmt.tprintf("%s/script.go", fx.dir)
	text := fmt.tprintf("---\nid: ps\nenabled: false\nschedule: manual\naccess: full\n---\n# Job ps\n\n## Prompt\nGo.\n\n## Script\n```sh\ntouch %s; while [ ! -f %s ]; do sleep 0.02; done; echo x\n```\n\n## Prompt\nAgain.\n", started, go)
	_ = os.write_entire_file(fmt.tprintf("%s/jobs/ps.md", fx.notes), transmute([]u8)text)
	sync_rows()
	testing.expect(t, core.run_command(core.Job_Run_Now{job = "ps"}, UI).ok, "started")
	testing.expect(t, strings.contains(wait_out(fx), "control-token"), "the first pi got a token")
	for _ in 0 ..< 500 {
		core.inbox_drain()
		core.jobs_watch_all()
		if os.exists(started) do break
		time.sleep(20 * time.Millisecond)
	}
	ref := core.jobs_run_ref("ps")
	testing.expect(t, ref != 0 && os.exists(started), "the script step runs")
	testing.expect_value(t, core.socket_job_token_count(ref), 1)
	os.remove(fx.out)
	_ = os.write_entire_file(go, transmute([]u8)string("1"))
	testing.expect(t, strings.contains(wait_out(fx), "control-token"), "the second pi got a token of its own")
	wait_done(t, "ps")
	testing.expect_value(t, row("ps").last_status, "ok")
	testing.expect_value(t, core.socket_job_token_count(0), 0)
}

// A minimal socket client: lines answering one id (events skipped), pumping the inbox.
@(private = "file")
Jc :: struct {
	fd:     core.Sock_Fd,
	buf:    [dynamic]u8,
	closed: bool,
}

@(private = "file")
jc_line :: proc(c: ^Jc, ms := 3000) -> string {
	start := time.tick_now()
	for {
		if i := strings.index_byte(string(c.buf[:]), '\n'); i >= 0 {
			l := strings.clone(string(c.buf[:i]), context.temp_allocator)
			remove_range(&c.buf, 0, i + 1)
			return l
		}
		if c.closed || time.tick_since(start) > time.Duration(ms) * time.Millisecond do return ""
		core.inbox_drain()
		if core.sock_wait_readable(c.fd, 5) {
			chunk: [16 * 1024]u8
			n := core.sock_read(c.fd, chunk[:])
			if n <= 0 do c.closed = true
			else do append(&c.buf, ..chunk[:n])
		}
	}
}

@(private = "file")
jc_req :: proc(c: ^Jc, id, line: string) -> string {
	core.sock_write_all(c.fd, transmute([]u8)strings.concatenate({line, "\n"}, context.temp_allocator))
	for {
		l := jc_line(c)
		if l == "" || core.json_path(l, "id") == id do return l
	}
}

@(private = "file")
jc_hello :: proc(token: string, as_mod := false) -> (^Jc, string) {
	fd, ok := core.sock_connect(core.socket_path())
	if !ok do return nil, ""
	c := new(Jc)
	c.fd = fd
	return c, jc_req(c, "h", fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"%s}}`, token, as_mod ? `,"as_mod":true` : ""))
}

@(private = "file")
jc_close :: proc(c: ^Jc) {
	core.sock_close(c.fd)
	delete(c.buf)
	free(c)
}

// A job caller: no jobs from jobs (over the socket too, and list_commands leaves them out), no
// writes in jobs/, no as_mod; a confirmation fails at once (nothing parked) and the run lists it
// under Needs you; what it opens is the job's (the session's origin, the sidebar's tag,
// get_state, meta.json opened[], summary.md); attributed in command events; refused once the run
// ended, its connection closed.
@(test)
jobs_control_caller_rules :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	gate := fmt.tprintf("%s/go", fx.dir)
	fake_pi(fx, fmt.tprintf("while [ ! -f %s ]; do sleep 0.05; done; exit 0", gate))
	note(fx, "c1", "full")
	proj := fmt.tprintf("%s/proj", fx.dir)
	os.make_directory_all(proj)
	victim := fmt.tprintf("%s/f.txt", proj)
	_ = os.write_entire_file(victim, transmute([]u8)string("x"))
	sync_rows()
	testing.expect(t, core.run_command(core.Job_Run_Now{job = "c1"}, UI).ok)
	wait_out(fx)
	ref := core.jobs_run_ref("c1")
	testing.expect(t, ref != 0, "running")
	JC := core.Caller{kind = .Control, job_run = ref}

	// over the socket: a token of the run's (pi's own was single-use and is pi's)
	env := core.socket_job_env(ref)
	tok := ""
	for e in env do if strings.has_prefix(e, "DECKHAND_CONTROL_TOKEN=") do tok = e[len("DECKHAND_CONTROL_TOKEN="):]
	m, refused := jc_hello(tok, as_mod = true)
	testing.expectf(t, strings.contains(refused, "cannot downgrade"), "no as_mod for a job token: %s", refused)
	if m != nil do jc_close(m)
	c, hello := jc_hello(tok)
	testing.expect_value(t, core.json_path(hello, "result.data.caller"), "control")
	testing.expect_value(t, core.json_path(hello, "result.data.tab_id"), "0")
	testing.expect(t, core.json_path(hello, "result.data.reconnect_token") != "", "single-use: a reconnect token")
	for cmd in ([]string{`{"type":"job_create","name":"again"}`, `{"type":"jobs_pause"}`, `{"type":"job_run_now","job":"c1"}`, `{"type":"job_delete","job":"c1"}`}) {
		r := jc_req(c, "q", fmt.tprintf(`{{"id":"q","v":1,"type":"command","command":%s}}`, cmd))
		testing.expectf(t, strings.contains(core.json_path(r, "result.error"), "a job run cannot"), "%s: %s", cmd, r)
	}
	testing.expect_value(t, core.json_path(jc_req(c, "q", `{"id":"q","v":1,"type":"command","command":{"type":"job_list"}}`), "result.ok"), "true")
	for x in core.JOB_COMMANDS do testing.expectf(t, core.command_spec(x) != nil, "%s: a command", x)
	lc := jc_req(c, "q", `{"id":"q","v":1,"type":"command","command":{"type":"list_commands"}}`)
	testing.expect(t, strings.contains(lc, `"get_state"`) && !strings.contains(lc, `"job_create"`) && !strings.contains(lc, `"jobs_pause"`), "list_commands: no job commands")
	jobs_dir := fmt.tprintf("%s/jobs", fx.notes)
	before, _ := os.read_all_directory_by_path(jobs_dir, context.temp_allocator)

	// no writes in the jobs folder, even when the notes folder is a project
	testing.expect(t, core.run_command(core.Add_Project{cwd = fx.notes}, UI).ok)
	r := core.run_command(core.Create_File{path = fmt.tprintf("%s/evil.md", jobs_dir)}, JC)
	testing.expect_value(t, r.error, core.JOB_CALLER_WRITE_REFUSED)
	r = core.run_command(core.Rename_Path{from = fmt.tprintf("%s/c1.md", jobs_dir), to = fmt.tprintf("%s/c1.md", fx.notes)}, JC)
	testing.expect_value(t, r.error, core.JOB_CALLER_WRITE_REFUSED)
	after, _ := os.read_all_directory_by_path(jobs_dir, context.temp_allocator)
	testing.expect_value(t, len(after), len(before))

	// a confirmation: refused at once, nothing parked
	testing.expect(t, core.run_command(core.Add_Project{cwd = proj}, UI).ok)
	parked := len(state.pending_confirmations)
	start := time.tick_now()
	r = core.run_command(core.Delete_Path{path = victim}, JC)
	testing.expect_value(t, r.error, core.NEEDS_CONFIRMATION_UNATTENDED)
	testing.expectf(t, strings.contains(r.data, "Job Job c1 asks") && strings.contains(r.data, "Trash"), "its summary: %s", r.data)
	testing.expect(t, time.tick_since(start) < time.Second, "at once")
	testing.expect_value(t, len(state.pending_confirmations), parked)
	testing.expect(t, os.exists(victim), "nothing deleted")

	// what it opens is the job's: a project by a command, a session by core code (job_run_opened)
	other := fmt.tprintf("%s/other", fx.dir)
	os.make_directory_all(other)
	r = core.run_command(core.Add_Project{cwd = other}, JC)
	testing.expect(t, r.ok && r.created_id != 0, r.error)
	r2 := core.run_command(core.Add_Project{cwd = other}, JC) // found again: not opened twice
	testing.expect_value(t, r2.created_id, r.created_id)
	testing.expect_value(t, core.run_command(core.Add_Project{cwd = other, machine = 3}, JC).error, "a job run acts on this machine only")
	sid: u64 = 9_100_001
	append(&state.open_sessions, core.Open_Session{id = sid, cwd = strings.clone(other), pi_session_id = strings.clone("sess-1")})
	defer for o, i in state.open_sessions do if o.id == sid {
		ordered_remove(&state.open_sessions, i)
		break
	}
	run, name := core.job_run_by_ref(ref)
	testing.expect_value(t, name, "Job c1")
	core.job_run_opened(run, session = sid)
	s := core.find_session(sid)
	testing.expect(t, s != nil && s.origin_job == "c1" && s.origin_run == run.name)
	testing.expect_value(t, core.open_session_origin_label(s), "from job Job c1")
	// attributed: the command event names the job and the run
	ev := core.event_json(core.Command_Event{caller = JC, command = core.Get_State{}, result = {ok = true}})
	testing.expect_value(t, core.json_path(ev, "caller_job"), "c1")
	testing.expect_value(t, core.json_path(ev, "caller_run"), run.name)
	run_name := strings.clone(run.name, context.temp_allocator)

	// it ends: its record lists what it opened and the confirmation it could not get
	_ = os.write_entire_file(gate, transmute([]u8)string("go"))
	wait_done(t, "c1")
	testing.expect_value(t, row("c1").last_status, "needs_you")
	meta := last_run_file(fx, "c1", "meta.json")
	testing.expectf(t, strings.contains(meta, fmt.tprintf(`{{"kind":"project","id":%d,"cwd":"`, r.created_id)) && strings.contains(meta, `/other"}`), "meta.json opened: the project: %s", meta)
	testing.expectf(t, strings.contains(meta, fmt.tprintf(`{{"kind":"session","id":%d,"cwd":"%s","pi_session_id":"sess-1"}}`, sid, other)), "meta.json opened: the session: %s", meta)
	testing.expect_value(t, strings.count(meta, `"kind":"project"`), 1) // found again: listed once
	testing.expectf(t, strings.contains(meta, "needs your confirmation: Job Job c1 asks"), "needs_you: %s", meta)
	sum := last_run_file(fx, "c1", "summary.md")
	testing.expectf(t, strings.contains(sum, "## Opened") && strings.contains(sum, "- project ") && strings.contains(sum, "keeps running"), "summary.md: %s", sum)
	testing.expectf(t, !strings.contains(meta, tok) && !strings.contains(sum, tok), "the token is in no record")
	testing.expect(t, s.origin_run == run_name, "the session keeps its origin after the run")

	// ended: its tokens are gone, its connection closed, its commands refused
	testing.expect_value(t, core.socket_job_token_count(0), 0)
	for !c.closed do if jc_line(c, 2000) == "" do break
	testing.expect(t, c.closed, "the run's connection is closed")
	jc_close(c)
	testing.expect_value(t, core.run_command(core.Job_List{}, JC).error, "this job run has ended")
	lc2, late := jc_hello(tok)
	testing.expect_value(t, core.json_path(late, "result.error"), "unknown token")
	if lc2 != nil do jc_close(lc2)
}

// A full run of a new job `id` that waits until its gate file exists: its ref and the gate.
@(private = "file")
start_gated :: proc(t: ^testing.T, fx: Fx, id: string) -> (ref: u64, gate: string) {
	gate = fmt.tprintf("%s/go-%s", fx.dir, id)
	os.remove(fx.out)
	fake_pi(fx, fmt.tprintf("while [ ! -f %s ]; do sleep 0.05; done; exit 0", gate))
	note(fx, id, "full")
	sync_rows()
	testing.expect(t, core.run_command(core.Job_Run_Now{job = id}, UI).ok)
	wait_out(fx)
	ref = core.jobs_run_ref(id)
	testing.expectf(t, ref != 0, "%s: running", id)
	return
}

@(private = "file")
end_gated :: proc(t: ^testing.T, id, gate: string) {
	_ = os.write_entire_file(gate, transmute([]u8)string("go"))
	wait_done(t, id)
}

// An open session (and its pi tab) for a test; gone at the end.
@(private = "file")
add_session :: proc(id, tab: u64, cwd: string, home := false) -> ^core.Open_Session {
	s := core.Open_Session{id = id, cwd = strings.clone(cwd), pi_session_id = strings.clone(""), home = home}
	append(&s.tabs, core.Tab{id = tab, kind = core.Pi_Tab{}})
	append(&state.open_sessions, s)
	return core.find_session(id)
}

@(private = "file")
drop_session :: proc(id: u64) {
	for o, i in state.open_sessions do if o.id == id {
		ordered_remove(&state.open_sessions, i)
		return
	}
}

// Atlas's control connection, with the plan's rules on top: what it may do beyond jobs is what
// Atlas may (start Atlas, prompt the user's sessions), and its memory_write goes through core's
// checks, attributed to the job in the ledger (job:<id>).
@(test)
jobs_control_as_atlas :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	ref, gate := start_gated(t, fx, "m1")
	JC := core.Caller{kind = .Control, job_run = ref}
	ATLAS :: core.Caller{kind = .Control}

	// listed and allowed as for Atlas, except job commands, interactive-only .User_Control commands, and peer_* commands
	for s in core.COMMAND_SPECS {
		if core.job_command_type(s.type) || s.who == .User_Control || strings.has_prefix(s.type, "peer_") {
			testing.expectf(t, !core.caller_may_list(JC, s), "%s: not listed for a job run", s.type)
			continue
		}
		testing.expectf(t, core.caller_may_list(JC, s) == core.caller_may_list(ATLAS, s), "%s: listed for a job run as for Atlas", s.type)
	}
	testing.expect(t, core.home_caller_allowed(JC, allow_control_open = true) == core.home_caller_allowed(ATLAS, allow_control_open = true), "Home as for Atlas")
	testing.expect(t, core.memory_caller_may_search(JC, core.Memory_Search{all_accounts = true}) == core.memory_caller_may_search(ATLAS, core.Memory_Search{all_accounts = true}), "memory scope as for Atlas")

	// a user's session: prompted as Atlas would (past the job rules; no pi there: the command says so)
	add_session(9_200_011, 9_200_012, fx.dir)
	defer drop_session(9_200_011)
	r := core.run_command(core.Pi_Prompt{tab_id = 9_200_012, text = "hi"}, JC)
	testing.expect_value(t, r.error, core.run_command(core.Pi_Prompt{tab_id = 9_200_012, text = "hi"}, ATLAS).error)

	// memory_write: core's checks (learning on), and the ledger names the job
	ddir := fmt.tprintf("%s/mem-data", fx.dir)
	os.make_directory_all(ddir)
	old_data := os.get_env("DECKHAND_DATA_DIR", context.allocator)
	defer {
		if old_data != "" do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		delete(old_data)
		core.memory_sync_reset()
		core.ledger_reset()
	}
	os.set_env("DECKHAND_DATA_DIR", ddir)
	core.memory_sync_reset()
	core.ledger_reset(ddir)
	state.settings.dial_atlas_memory = .Balanced
	r = core.run_command(core.Memory_Write{op = "add", text = "Nightly sweep checks the release notes"}, JC)
	testing.expect(t, !r.ok && strings.contains(r.error, "Agent memory is off"))
	testing.expect(t, core.run_command(core.Set_Atlas_Learns{on = true}, UI).ok)
	r = core.run_command(core.Memory_Write{op = "add", text = "Nightly sweep checks the release notes"}, JC)
	testing.expectf(t, r.ok, "memory_write as Atlas: %q", r.error)
	l := core.run_command(core.Ledger_List{kind = "memory"}, UI)
	testing.expectf(t, strings.contains(l.data, `"who":"job:m1"`), "the ledger names the job: %s", l.data)
	end_gated(t, "m1", gate)
}

// The jobs folder by another spelling (APFS is case-insensitive) or by a folder it is in: no
// rename, trash or write; a file next to it is fine.
@(test)
jobs_control_jobs_folder_any_spelling :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	ref, gate := start_gated(t, fx, "p1")
	JC := core.Caller{kind = .Control, job_run = ref}
	testing.expect(t, core.run_command(core.Add_Project{cwd = fx.dir}, UI).ok) // the notes folder is inside a project
	jobs := fmt.tprintf("%s/jobs", fx.notes)
	upper := fmt.tprintf("%s/JOBS", fx.notes)
	refused :: proc(t: ^testing.T, r: core.Result, what: string) {
		testing.expectf(t, r.error == core.JOB_CALLER_WRITE_REFUSED, "%s: %q", what, r.error)
	}
	refused(t, core.run_command(core.Rename_Path{from = upper, to = fmt.tprintf("%s/old", fx.notes)}, JC), "rename JOBS")
	refused(t, core.run_command(core.Create_File{path = fmt.tprintf("%s/evil.md", upper)}, JC), "a file in JOBS")
	refused(t, core.run_command(core.Delete_Path{path = upper}, JC), "trash JOBS")
	refused(t, core.run_command(core.Delete_Path{path = fx.notes}, JC), "trash the folder it is in")
	refused(t, core.run_command(core.Rename_Path{from = fx.notes, to = fmt.tprintf("%s/notes2", fx.dir)}, JC), "rename the folder it is in")
	refused(t, core.run_command(core.Rename_Path{from = fmt.tprintf("%s/NOTES", fx.dir), to = fmt.tprintf("%s/notes2", fx.dir)}, JC), "rename the folder it is in, another spelling")
	staged := fmt.tprintf("%s/staged", fx.dir)
	os.make_directory_all(staged)
	refused(t, core.run_command(core.Rename_Path{from = staged, to = fmt.tprintf("%s/Jobs", fx.notes)}, JC), "a tree into its place")
	testing.expect(t, os.is_dir(jobs) && os.exists(fmt.tprintf("%s/p1.md", jobs)), "the jobs folder is where it was")
	testing.expect(t, core.job_caller_write_allowed(JC, fmt.tprintf("%s/jobs-notes.md", fx.notes)), "a file next to it")
	testing.expect(t, core.job_caller_write_allowed(JC, fmt.tprintf("%s/Jobs2/x.md", fx.notes)), "a folder whose name starts so")
	end_gated(t, "p1", gate)
}

// Every command of a job's connection is activity for its run's stall watchdog (a desk_wait on a
// session it opened prints nothing in pi's JSON mode).
@(test)
jobs_control_command_is_activity :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	ref, gate := start_gated(t, fx, "a1")
	JC := core.Caller{kind = .Control, job_run = ref}
	run, _ := core.job_run_by_ref(ref)
	stale := time.tick_now()
	time.sleep(30 * time.Millisecond)
	run.last_event = stale // as if pi had been silent
	core.run_command(core.Job_List{}, JC)
	testing.expect(t, time.tick_diff(stale, run.last_event) > 0, "the run's last event is its command")
	stale = run.last_event
	time.sleep(30 * time.Millisecond)
	core.run_command(core.Job_Create{}, JC) // refused, still activity
	testing.expect(t, time.tick_diff(stale, run.last_event) > 0, "a refused command too")
	end_gated(t, "a1", gate)
}

// Attribution: only what the command itself created (its created_id), never a project's Files
// session or anything else that appeared meanwhile; a session's conversation id as it is when the
// run ends (none: no field); a command finishing after the run ended still names it; the
// sidebar's tag shows the job with an account's; what a Trusted policy lets through goes on.
@(test)
jobs_control_attribution :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := fx_setup(t)
	defer fx_done(fx)
	ref, gate := start_gated(t, fx, "t1")
	JC := core.Caller{kind = .Control, job_run = ref}
	run, _ := core.job_run_by_ref(ref)

	before := core.job_caller_before(JC)
	files := core.Open_Session{id = 9_300_001, agent = .Files, cwd = strings.clone(fx.dir)}
	append(&state.open_sessions, files)
	defer drop_session(9_300_001)
	add_session(9_300_011, 9_300_012, fx.dir) // appeared meanwhile, not the command's
	defer drop_session(9_300_011)
	add_session(9_300_021, 9_300_022, fx.dir) // the command's (a Claude session: no id yet)
	defer drop_session(9_300_021)
	add_session(9_300_031, 9_300_032, fx.dir) // the command's too, never gets one
	defer drop_session(9_300_031)
	core.job_caller_after(JC, before, {ok = true, created_id = 9_300_001})
	core.job_caller_after(JC, before, {ok = true})
	testing.expect_value(t, len(run.opened), 0)
	core.job_caller_after(JC, before, {ok = true, created_id = 9_300_022}) // its tab
	core.job_caller_after(JC, before, {ok = true, created_id = 9_300_031})
	testing.expect_value(t, len(run.opened), 2)
	testing.expect(t, core.find_session(9_300_011).origin_job == "", "not the run's")
	testing.expect(t, core.find_session(9_300_001).origin_job == "", "never a Files session")
	s := core.find_session(9_300_021)
	testing.expect_value(t, s.origin_job, "t1")
	testing.expect_value(t, core.open_session_row_tag(s, "work"), "from job Job t1 · work")
	testing.expect_value(t, core.open_session_row_tag(s, ""), "from job Job t1")
	testing.expect_value(t, core.open_session_row_tag(core.find_session(9_300_011), "work"), "work")
	delete(s.pi_session_id)
	s.pi_session_id = strings.clone("claude-123") // reported after it opened

	// Trusted for control callers (non-Delete): it goes on, while Delete is NEVER auto-run for unattended jobs even under Free.
	saved_fs := state.settings.confirm[.Control][.Fs_Write]
	saved_del := state.settings.confirm[.Control][.Delete]
	defer {
		state.settings.confirm[.Control][.Fs_Write] = saved_fs
		state.settings.confirm[.Control][.Delete] = saved_del
	}
	state.settings.confirm[.Control][.Fs_Write] = .Trusted
	_, proceed, _ := core.confirm_gate(core.Get_State{}, .Fs_Write, JC, "", "Save notes.txt")
	testing.expect(t, proceed, "trusted: non-Delete goes on")
	state.settings.confirm[.Control][.Delete] = .Auto
	r_del, proceed_del, _ := core.confirm_gate(core.Get_State{}, .Delete, JC, "", "Trash notes.txt")
	testing.expect(t, !proceed_del && !r_del.ok, "unattended job never auto-runs Delete even under Auto/Free")

	end_gated(t, "t1", gate)
	meta := last_run_file(fx, "t1", "meta.json")
	testing.expectf(t, strings.contains(meta, fmt.tprintf(`{{"kind":"session","id":9300021,"cwd":"%s","pi_session_id":"claude-123"}}`, fx.dir)), "its id as it is now: %s", meta)
	testing.expectf(t, strings.contains(meta, fmt.tprintf(`{{"kind":"session","id":9300031,"cwd":"%s"}}`, fx.dir)), "no id: no field: %s", meta)
	// ended: a late command's event still names it, and it is still refused
	ev := core.event_json(core.Command_Event{caller = JC, command = core.Get_State{}, result = {ok = true}})
	testing.expect_value(t, core.json_path(ev, "caller_job"), "t1")
	testing.expect(t, core.json_path(ev, "caller_run") != "", "and its run")
	testing.expect_value(t, core.run_command(core.Job_List{}, JC).error, "this job run has ended")
}
