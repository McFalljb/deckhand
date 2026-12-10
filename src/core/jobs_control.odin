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
//     pauses jobs is refused (job_command), and so is a file write that is, is inside or holds
//     the notes folder's jobs/ (job_caller_write_allowed, from fs_check_write and fs_copy's target;
//     save_file);
//   - no self-improvement (ATLAS §6: a job's memory is queued for review): no command that writes
//     memory, skills, rules, instructions, harness overlays or mods (JOB_SELF_COMMANDS), and it is
//     never Atlas for memory's scope (memory_caller_is_atlas);
//   - not Atlas's, nor the user's sessions: no start_home or set_home, nothing that names the Home
//     session, and text, prompts, keys or clicks only into sessions this run opened
//     (job_caller_target_refusal, JOB_INPUT_COMMANDS);
//   - each of its commands is activity for the run's stall watchdog (job_caller_refusal);
//   - it never parks: a command that would ask the user answers needs_confirmation_unattended at
//     once (confirm_gate), and the run lists it under "Needs you"; where a control caller may
//     confirm its own token (trusted), it goes on, and the run lists it under "Done without
//     asking (trusted)";
//   - attribution: every command event says caller_job and caller_run (also when the command
//     finishes after its run ended: job_ended); a session or project a command of its creates
//     (its created_id; never a project's Files session) carries origin_job / origin_run (the
//     sidebar's "from job X"), and the run's record lists what it opened (meta.json opened[],
//     summary.md "## Opened").
//
// For core code acting for a run (a handoff that opens sessions without a model): run commands as
// job_caller(r), or call job_run_opened(r, session = id) after opening one as .Internal.

import "base:runtime"
import "core:fmt"
import "core:path/filepath"
import "core:reflect"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

// The error a job caller gets instead of a confirmation nobody could give (docs/PROTOCOL.md).
NEEDS_CONFIRMATION_UNATTENDED :: "needs_confirmation_unattended"
// At most this many opened entries and asked confirmations are kept per run.
JOB_OPENED_MAX :: 200
JOB_ASKED_MAX :: 20

// Appended to a full run's preamble when its connection is set up.
JOB_CONTROL_PREAMBLE :: `- You have Deckhand control: the desk tools (desk_state, desk_run, desk_prompt, desk_wait). You may open projects and sessions in Deckhand with them; each is marked as opened by this job and listed in this run's report. Sessions you open keep running after this run exits.
- Nobody can confirm anything for you: a Deckhand command that needs the user's confirmation is refused at once (needs_confirmation_unattended) and listed under "## Needs you" for you. Do not retry it.
- You can prompt, type into or click in only the sessions this run opened; never Atlas's Home session or the user's other sessions.
- Through Deckhand you cannot create, edit, delete, run, stop or pause jobs, nor write in the jobs folder, nor write memory, skills, rules, instructions, harness overlays or mods (your memory is queued for review).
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

// Runs that ended, newest last, for attribution only: a command finishing after its run ended
// still names it (job_caller_ids). Never makes the run live again (job_caller_refusal).
JOB_ENDED_MAX :: 32
@(private = "file")
Job_Ended :: struct {
	ref:      u64,
	job, run: string,
}
@(private = "file")
job_ended: [JOB_ENDED_MAX]Job_Ended
@(private = "file")
job_ended_next: int

@(private = "file")
job_run_ended :: proc(r: ^Job_Run) {
	if r.ref == 0 do return
	e := &job_ended[job_ended_next % JOB_ENDED_MAX]
	delete(e.job)
	delete(e.run)
	e^ = {r.ref, strings.clone(r.job_id), strings.clone(r.name)}
	job_ended_next += 1
}

// The job's id and the run's name for a job caller ("" = not one, or a run too long gone).
job_caller_ids :: proc(c: Caller) -> (job, run: string) {
	if c.job_run == 0 do return "", ""
	if r, _ := job_run_by_ref(c.job_run); r != nil do return r.job_id, r.name
	for e in job_ended do if e.ref == c.job_run do return e.job, e.run
	return "", ""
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

// The commands that write memory, skills, rules, instructions, harness overlays or mods: a job's
// connection never does (ATLAS §6: its memory goes to memory-pending.json for review; a proposed
// mod could run processes, so jobs, on the Free dial). From command_table.odin: every command such
// a caller could otherwise send (Anyone, Own_Session) that writes one of them. A test checks that
// every command of those names is in this list or known to be harmless.
JOB_SELF_COMMANDS := [?]string{
	"memory_write", "remember", "memory_rebuild", "papercut_report",
	"skill_write", "skill_record_use", "skill_set_scope", "skill_trust_assets", "skill_adopt", "skills_adopt_all", "skills_trust_all",
	"rule_propose", "instructions_set", "instructions_adopt", "policy_trigger_record",
	"harness_overlay_set", "harness_overlay_remove", "mod_propose",
}
// Atlas's Home session: a job's connection never starts, shows or uses it (Atlas may create jobs).
JOB_HOME_COMMANDS := [?]string{"start_home", "set_home"}
// The commands that put text, prompts, keys, clicks or a panel's action into a tab: a job's
// connection only into sessions its run opened (job_caller_target_refusal).
JOB_INPUT_COMMANDS := [?]string{
	"pi_prompt", "claude_prompt", "send_text", "pi_tab_send", "pi_reload", "pi_restart", "claude_restart",
	"comments_send_now", "comments_clear", "comment_edit", "comment_delete", "comment_resolve",
	"app_input", "app_call", "markdown_link",
	"browser_open", "browser_navigate", "browser_back", "browser_forward", "browser_reload", "browser_stop",
	"browser_click", "browser_type", "browser_press", "browser_scroll", "browser_select", "browser_hover", "browser_upload",
}

JOB_SELF_REFUSED :: "a job run cannot write memory, skills, rules, instructions, harness overlays or mods (its memory is queued for review)"
JOB_HOME_REFUSED :: "a job run cannot start or use Atlas's Home session"
JOB_INPUT_REFUSED :: "a job run can prompt or send input only to sessions it opened"

job_command :: proc(cmd: Command) -> bool {return job_command_type(command_type(cmd))}

// Why a job caller may never send a command of this type ("" = it may): caller_may and
// list_commands leave these out.
job_type_refusal :: proc(type: string) -> string {
	if job_command_type(type) do return "a job run cannot create, edit, delete, run, stop or pause jobs"
	for x in JOB_SELF_COMMANDS do if x == type do return JOB_SELF_REFUSED
	for x in JOB_HOME_COMMANDS do if x == type do return JOB_HOME_REFUSED
	return ""
}

// Why run_command refuses a job caller's command ("" = it does not): its run ended, a job, self-
// improvement or Home command (job_type_refusal), a target that is not the run's
// (job_caller_target_refusal), or one for another machine (there it would be a control caller
// without these rules, and what it opened not the run's). Every command from a live run, refused
// or not, is activity: the stall watchdog does not stop a run that waits on a session over its
// connection.
job_caller_refusal :: proc(c: Caller, cmd: Command) -> string {
	if c.job_run == 0 do return ""
	r, _ := job_run_by_ref(c.job_run)
	if r == nil do return "this job run has ended"
	sync.lock(&r.mu)
	r.last_event = time.tick_now()
	sync.unlock(&r.mu)
	if why := job_type_refusal(command_type(cmd)); why != "" do return why
	if why := job_caller_target_refusal(r, cmd); why != "" do return why
	no, mixed := command_machine(cmd)
	if ap, is := cmd.(Add_Project); is do no = ap.machine
	if no != 0 || mixed do return "a job run acts on this machine only"
	return ""
}

// Whether run r opened open session s (job_run_opened).
job_run_owns :: proc(r: ^Job_Run, s: ^Open_Session) -> bool {
	if r == nil || s == nil do return false
	if s.origin_job != "" && s.origin_job == r.job_id && s.origin_run == r.name do return true
	for o in r.opened do if !o.project && o.id == s.id do return true
	return false
}

// A job caller's command that names Atlas's Home session (by a tab, session or comment id), or an
// input command (JOB_INPUT_COMMANDS) into a session its run did not open: why it is refused.
@(private = "file")
job_caller_target_refusal :: proc(r: ^Job_Run, cmd: Command) -> string {
	type := command_type(cmd)
	input := false
	for x in JOB_INPUT_COMMANDS do if x == type do input = true
	cmd := cmd
	v := reflect.get_union_variant(cmd)
	if v.data == nil do return ""
	st, ok := runtime.type_info_base(type_info_of(v.id)).variant.(runtime.Type_Info_Struct)
	if !ok do return ""
	named := false
	for k in 0 ..< int(st.field_count) {
		if st.types[k].id != typeid_of(u64) do continue
		id := (^u64)(uintptr(v.data) + st.offsets[k])^
		if id == 0 do continue
		s: ^Open_Session
		switch st.names[k] {
		case "tab_id", "tab", "opener":   s, _, _ = find_tab(id)
		case "session", "session_id":     s = find_session(id)
		case "comment_id":                s, _, _ = comment_find(id)
		case "pane", "pane_id":           s, _ = pane_find(id)
		case:                             continue
		}
		if s == nil do continue
		named = true
		if s.home do return JOB_HOME_REFUSED
		if input && !job_run_owns(r, s) do return JOB_INPUT_REFUSED
	}
	// an input command that names none of its sessions (none, or no such one): the current
	// session would be the user's
	if input && !named do return JOB_INPUT_REFUSED
	return ""
}

// A file write at path (fs_check_write: create, rename's from and to, delete, restore; fs_copy's
// target; save_file): never the notes folder's jobs/, inside it, nor a folder that holds it (a
// rename or trash of it moves the jobs) for a job caller. By name, case-insensitively (APFS is),
// and by identity (device and inode, as fs_root_at), so another spelling of a path is no way in.
job_caller_write_allowed :: proc(c: Caller, path: string) -> bool {
	if c.job_run == 0 || path == "" do return true
	jobs := folder_of(.Jobs)
	if jobs == "" do return true
	cleaned, _ := filepath.clean(path, context.temp_allocator)
	parent := fs_real(filepath.dir(cleaned))
	// the path itself is not resolved: a symlink to the jobs folder is not the folder
	rp := parent != "" ? strings.concatenate({strings.trim_right(parent, "/"), "/", filepath.base(cleaned)}, context.temp_allocator) : cleaned
	rj := fs_real(jobs)
	if rj == "" do rj = jobs
	related :: proc(a, b: string) -> bool {
		a, b := strings.to_lower(a, context.temp_allocator), strings.to_lower(b, context.temp_allocator)
		return within(a, b) || within(b, a)
	}
	if related(rp, rj) || related(cleaned, jobs) do return false
	same :: proc(x: posix.stat_t, p: string, follow: bool) -> bool {
		st: posix.stat_t
		cp := strings.clone_to_cstring(p, context.temp_allocator)
		ok := follow ? posix.stat(cp, &st) == .OK : posix.lstat(cp, &st) == .OK
		return ok && st.st_dev == x.st_dev && st.st_ino == x.st_ino
	}
	up :: proc(p: string) -> string {
		i := strings.last_index_byte(p, '/')
		return i <= 0 ? "/" : p[:i]
	}
	js: posix.stat_t
	if posix.stat(strings.clone_to_cstring(rj, context.temp_allocator), &js) != .OK do return true // no jobs folder yet: by name only
	// the path, or a folder it is in, is the jobs folder
	if same(js, rp, false) do return false
	for p := up(rp); ; p = up(p) {
		if same(js, p, true) do return false
		if p == "/" do break
	}
	// the path is a folder the jobs folder is in
	ps: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(rp, context.temp_allocator), &ps) == .OK && posix.S_ISDIR(ps.st_mode) {
		for q := up(rj); ; q = up(q) {
			if same(ps, q, true) do return false
			if q == "/" do break
		}
	}
	return true
}

JOB_CALLER_WRITE_REFUSED :: "a job run cannot write in the jobs folder"

// A confirmation a job caller did not need because the user's policy trusts control callers for
// its class (confirm_gate): kept for the run's summary.md "Done without asking (trusted)".
job_caller_trusted :: proc(c: Caller, summary: string) {
	r, _ := job_run_by_ref(c.job_run)
	if r == nil || len(r.trusted) >= JOB_ASKED_MAX do return
	for a in r.trusted do if a == summary do return
	append(&r.trusted, strings.clone(summary))
}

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

// After a job caller's command: what the command itself created (its created_id: a project, a
// session, or a tab of a new session), when it was not there before, is the run's
// (job_run_opened). Nothing else that appeared meanwhile is (a project's Files session an
// open_file made, another command run inline while it waited), and never a Files session.
job_caller_after :: proc(c: Caller, before: Job_Opened_Before, res: Result) {
	if c.job_run == 0 || !res.ok || res.created_id == 0 do return
	r, _ := job_run_by_ref(c.job_run)
	if r == nil do return
	has :: proc(l: []u64, id: u64) -> bool {
		for x in l do if x == id do return true
		return false
	}
	id := res.created_id
	if p := find_project(id); p != nil {
		if p.machine == 0 && !has(before.projects, id) do job_run_opened(r, project = id)
		return
	}
	s := find_session(id)
	if s == nil do s, _, _ = find_tab(id)
	if s == nil || s.machine != 0 || s.home || s.agent == .Files || has(before.sessions, s.id) do return
	job_run_opened(r, session = s.id)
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

// meta.json's `,"opened":[{kind, id, cwd, pi_session_id?}]` (always there, [] = nothing). A
// session's conversation id as it is now (a Claude, Codex or Antigravity session's comes after it
// opened), else as it was when it opened; none while it has none.
job_opened_meta :: proc(b: ^strings.Builder, r: ^Job_Run) {
	strings.write_string(b, `,"opened":[`)
	for o, i in r.opened {
		if i > 0 do strings.write_byte(b, ',')
		fmt.sbprintf(b, `{{"kind":"%s","id":%d,"cwd":`, o.project ? "project" : "session", o.id)
		json_quote(b, o.cwd)
		if !o.project {
			sid := o.pi_session_id
			if s := find_session(o.id); s != nil && s.pi_session_id != "" do sid = s.pi_session_id
			if sid != "" {
				strings.write_string(b, `,"pi_session_id":`)
				json_quote(b, sid)
			}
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

// summary.md's "## Done without asking (trusted)": what the user's Trusted policy let its
// connection do without a confirmation (nothing when none).
job_trusted_summary :: proc(b: ^strings.Builder, r: ^Job_Run) {
	if len(r.trusted) == 0 do return
	strings.write_string(b, "\n## Done without asking (trusted)\n")
	for a in r.trusted do fmt.sbprintf(b, "- %s\n", one_line(a, context.temp_allocator))
}

// The sidebar row's tag of s: "from job X" (a job run opened it) before its account's tag, so
// neither hides the other ("" = none).
open_session_row_tag :: proc(s: ^Open_Session, account: string) -> string {
	origin := open_session_origin_label(s)
	if origin == "" do return account
	if account == "" do return origin
	return fmt.tprintf("%s · %s", origin, account)
}

// run_free's part (the run is kept for attribution: job_caller_ids).
job_run_control_free :: proc(r: ^Job_Run) {
	job_run_ended(r)
	for o in r.opened {
		delete(o.cwd)
		delete(o.pi_session_id)
	}
	delete(r.opened)
	for a in r.asked do delete(a)
	delete(r.asked)
	for a in r.trusted do delete(a)
	delete(r.trusted)
}
