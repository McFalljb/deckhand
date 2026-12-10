package core

// Deckhand control for `access: full` job runs (docs/ATLAS.md §3.7, §4.1; docs/PROTOCOL.md §2).
//
// A full run gets a connection of its own: DECKHAND_SOCKET and a single-use control token in
// DECKHAND_CONTROL_TOKEN (socket_job_env), whose caller is {kind = .Control, job_run = the run's
// ref}, and pi loads the desk extension and the deckhand-desk skill (pi_job_desk_args). `read` and
// `workspace` runs get none. The token (and the reconnect token its hello gets) is revoked when the
// run ends, whatever ended it (job_finish; jobs_shutdown at once for quit and a core's handover),
// and a command from a run that has ended is refused.
//
// What a job caller is (every rule keys on Caller.job_run, never on the token):
//   - never more than a control caller: caller_may as for any .Control, and no as_mod downgrade;
//   - no jobs from jobs (Decision 2): every command that creates, edits, deletes, runs, stops or
//     pauses jobs is refused (job_command), and so is a file write under the notes folder's jobs/
//     (job_caller_write_allowed, from fs_check_write and fs_copy's target; save_file);
//   - it never parks: a command that would ask the user answers needs_confirmation_unattended at
//     once (confirm_gate), and the run lists it under "Needs you"; where a control caller may
//     confirm its own token (trusted), it goes on;
//   - attribution: every command event says caller_job and caller_run; a session it opens carries
//     origin_job / origin_run (the sidebar's "from job X"), and the run's record lists what it
//     opened (meta.json opened[], summary.md "## Opened").
//
// For core code acting for a run (a handoff that opens sessions without a model): run commands as
// job_caller(r), or call job_run_opened(r, session = id) after opening one as .Internal.

import "core:fmt"
import "core:path/filepath"
import "core:strings"

// The error a job caller gets instead of a confirmation nobody could give (docs/PROTOCOL.md).
NEEDS_CONFIRMATION_UNATTENDED :: "needs_confirmation_unattended"
// At most this many opened entries and asked confirmations are kept per run.
JOB_OPENED_MAX :: 200
JOB_ASKED_MAX :: 20

// Appended to a full run's preamble when its connection is set up.
JOB_CONTROL_PREAMBLE :: `- You have Deckhand control: the desk tools (desk_state, desk_run, desk_prompt, desk_wait). You may open projects and sessions in Deckhand with them; each is marked as opened by this job and listed in this run's report. Sessions you open keep running after this run exits.
- Nobody can confirm anything for you: a Deckhand command that needs the user's confirmation is refused at once (needs_confirmation_unattended) and listed under "## Needs you" for you. Do not retry it.
- Through Deckhand you cannot create, edit, delete, run, stop or pause jobs, nor write in the jobs folder.
`

Job_Opened :: struct {
	project:       bool, // a project (add_project), else an open session
	id:            u64, // its runtime id
	cwd:           string,
	pi_session_id: string, // a session's
}

@(private = "file")
job_run_refs: u64

// A fresh ref for a run (Job_Run.ref, Caller.job_run): never 0, never reused in this process.
job_run_ref_next :: proc() -> u64 {
	job_run_refs += 1
	return job_run_refs
}

// The caller a run's own commands are (its connection's, or core code's acting for it).
job_caller :: proc(r: ^Job_Run) -> Caller {return {kind = .Control, job_run = r.ref}}

// A full run's Deckhand control: pi's extra arguments and the environment (temp; both nil for
// other runs, or when the socket or the integration is not there: then the run has none).
job_control_start :: proc(r: ^Job_Run, access: Job_Access) -> (args, env: []string) {
	if access != .Full do return nil, nil
	args = pi_job_desk_args()
	if len(args) == 0 do return nil, nil
	env = socket_job_env(r.ref)
	if env == nil do return nil, nil
	return args, env
}

// The job's id and the run's name for a job caller ("" = not one, or its run ended).
job_caller_ids :: proc(c: Caller) -> (job, run: string) {
	r, _ := job_run_by_ref(c.job_run)
	if r == nil do return "", ""
	return r.job_id, r.name
}

// "<job name>" for a job caller (a confirmation's summary).
job_caller_label :: proc(c: Caller) -> string {
	r, name := job_run_by_ref(c.job_run)
	if r == nil do return "(ended run)"
	return name != "" ? name : r.job_id
}

// The commands that create, edit, delete, run, stop or pause jobs (Decision 2: a job's Deckhand
// connection never does). Reading them (job_list, job_runs, job_open, job_draft) stays allowed.
JOB_COMMANDS := [?]string{"job_create", "job_save", "job_delete", "job_set_enabled", "job_run_now", "job_stop", "jobs_pause", "jobs_resume", "job_mark_read", "job_sheet", "set_pi_path", "set_job_limits"}

job_command_type :: proc(type: string) -> bool {
	for x in JOB_COMMANDS do if x == type do return true
	return false
}

job_command :: proc(cmd: Command) -> bool {return job_command_type(command_type(cmd))}

// Why run_command refuses a job caller's command ("" = it does not): its run ended, a job command
// (caller_may refuses those too, so list_commands leaves them out), or one for another machine
// (there it would be a control caller without these rules, and what it opened not the run's).
job_caller_refusal :: proc(c: Caller, cmd: Command) -> string {
	if c.job_run == 0 do return ""
	if r, _ := job_run_by_ref(c.job_run); r == nil do return "this job run has ended"
	if job_command(cmd) do return "a job run cannot create, edit, delete, run, stop or pause jobs"
	no, mixed := command_machine(cmd)
	if ap, is := cmd.(Add_Project); is do no = ap.machine
	if no != 0 || mixed do return "a job run acts on this machine only"
	return ""
}

// A file write at path (fs_check_write; fs_copy's target): never under the notes folder's jobs/
// for a job caller (no job writes itself a new job).
job_caller_write_allowed :: proc(c: Caller, path: string) -> bool {
	if c.job_run == 0 || path == "" do return true
	jobs := folder_of(.Jobs)
	if jobs == "" do return true
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	parent := fs_real(filepath.dir(cleaned))
	rp := parent != "" ? strings.concatenate({strings.trim_right(parent, "/"), "/", filepath.base(cleaned)}, context.temp_allocator) : cleaned
	rj := fs_real(jobs)
	if rj == "" do rj = jobs
	return !within(rp, rj) && !within(cleaned, jobs)
}

JOB_CALLER_WRITE_REFUSED :: "a job run cannot write in the jobs folder"

// A confirmation a job caller would need: refused at once, kept for the run's Needs you.
job_caller_unattended :: proc(c: Caller, summary: string) -> Result {
	if r, _ := job_run_by_ref(c.job_run); r != nil && len(r.asked) < JOB_ASKED_MAX {
		seen := false
		for a in r.asked do if a == summary do seen = true
		if !seen do append(&r.asked, strings.clone(summary))
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"summary":`)
	json_quote(&b, summary)
	strings.write_byte(&b, '}')
	return {error = NEEDS_CONFIRMATION_UNATTENDED, data = strings.to_string(b)}
}

// What was there before a job caller's command (run_command): its open sessions and projects.
Job_Opened_Before :: struct {
	sessions, projects: []u64,
}

job_caller_before :: proc(c: Caller) -> Job_Opened_Before {
	if c.job_run == 0 do return {}
	s := make([]u64, len(state.open_sessions), context.temp_allocator)
	for o, i in state.open_sessions do s[i] = o.id
	p := make([]u64, len(state.projects), context.temp_allocator)
	for x, i in state.projects do p[i] = x.id
	return {s, p}
}

// After a job caller's command: what is new is the run's (job_run_opened).
job_caller_after :: proc(c: Caller, before: Job_Opened_Before) {
	if c.job_run == 0 do return
	r, _ := job_run_by_ref(c.job_run)
	if r == nil do return
	has :: proc(l: []u64, id: u64) -> bool {
		for x in l do if x == id do return true
		return false
	}
	// ids first: job_run_opened may not move the lists, but take no pointers across it
	new_s := make([dynamic]u64, context.temp_allocator)
	for o in state.open_sessions do if o.machine == 0 && !o.home && !has(before.sessions, o.id) do append(&new_s, o.id)
	new_p := make([dynamic]u64, context.temp_allocator)
	for x in state.projects do if x.machine == 0 && !has(before.projects, x.id) do append(&new_p, x.id)
	for id in new_p do job_run_opened(r, project = id)
	for id in new_s do job_run_opened(r, session = id)
}

// Records that run r opened a session or a project: the session carries the origin (the
// sidebar's "from job X", get_state's origin) and the run's record lists it. For core code that
// opens one for a run itself (not as job_caller(r)).
job_run_opened :: proc(r: ^Job_Run, session: u64 = 0, project: u64 = 0) {
	if r == nil do return
	if session != 0 {
		s := find_session(session)
		if s == nil do return
		if s.origin_job == "" {
			s.origin_job = strings.clone(r.job_id)
			s.origin_run = strings.clone(r.name)
		}
		for o in r.opened do if !o.project && o.id == session do return
		if len(r.opened) >= JOB_OPENED_MAX do return
		append(&r.opened, Job_Opened{id = session, cwd = strings.clone(s.cwd), pi_session_id = strings.clone(s.pi_session_id)})
	}
	if project != 0 {
		p := find_project(project)
		if p == nil do return
		for o in r.opened do if o.project && o.id == project do return
		if len(r.opened) >= JOB_OPENED_MAX do return
		append(&r.opened, Job_Opened{project = true, id = project, cwd = strings.clone(p.cwd)})
	}
}

// The sidebar's tag for a session a job run opened: "from job <name>" ("" = none). The job's
// name from the Jobs rows, else its id.
open_session_origin_label :: proc(s: ^Open_Session) -> string {
	if s == nil || s.origin_job == "" do return ""
	name := s.origin_job
	for row in state.jobs do if row.machine == 0 && row.id == s.origin_job && row.name != "" do name = row.name
	return fmt.tprintf("from job %s", one_line(name, context.temp_allocator))
}

// meta.json's `,"opened":[{kind, id, cwd, pi_session_id?}]` (always there, [] = nothing).
job_opened_meta :: proc(b: ^strings.Builder, r: ^Job_Run) {
	strings.write_string(b, `,"opened":[`)
	for o, i in r.opened {
		if i > 0 do strings.write_byte(b, ',')
		fmt.sbprintf(b, `{{"kind":"%s","id":%d,"cwd":`, o.project ? "project" : "session", o.id)
		json_quote(b, o.cwd)
		if !o.project {
			strings.write_string(b, `,"pi_session_id":`)
			json_quote(b, o.pi_session_id)
		}
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

// summary.md's "## Opened" (nothing when it opened nothing).
job_opened_summary :: proc(b: ^strings.Builder, r: ^Job_Run) {
	if len(r.opened) == 0 do return
	strings.write_string(b, "\n## Opened\n")
	for o in r.opened {
		if o.project do fmt.sbprintf(b, "- project %s\n", fs_display(o.cwd))
		else do fmt.sbprintf(b, "- session in %s (keeps running)\n", fs_display(o.cwd))
	}
}

// run_free's part.
job_run_control_free :: proc(r: ^Job_Run) {
	for o in r.opened {
		delete(o.cwd)
		delete(o.pi_session_id)
	}
	delete(r.opened)
	for a in r.asked do delete(a)
	delete(r.asked)
}
