package core

// A job's ## Script stage (jobs_script.odin, docs/ATLAS.md §3.3): the note's fields and the
// ## Check alias; each outcome (check_failed, quiet, unchanged, the change delivered without a
// model, pi run with {script_output}); the timeout and the output cap kill the script's whole
// group; script_env passes the named variables only, and their values never reach the record;
// the job sheet's writer keeps the new fields. Fake `pi` scripts (/bin/sh) in TMPDIR; a fake
// HOME, notes and data folder.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(private = "file")
Sx :: struct {
	dir, notes, data, home: string,
	old_root, old_home:     string,
	saved:                  Settings,
}

@(private = "file")
sx_setup :: proc() -> (fx: Sx) {
	fx.dir = fmt.aprintf("%s/pd-jobscript-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	fx.notes = fmt.aprintf("%s/notes", fx.dir)
	fx.data = fmt.aprintf("%s/data", fx.dir)
	fx.home = fmt.aprintf("%s/home", fx.dir)
	for d in ([]string{fmt.tprintf("%s/jobs", fx.notes), fx.data, fx.home}) do os.make_directory_all(d)
	fx.old_root = home_root
	fx.old_home = os.get_env("HOME", context.allocator)
	os.set_env("HOME", fx.home)
	home_root = fx.data
	jobs_reset()
	fx.saved = state.settings
	state.settings.home_dir = fx.notes
	state.settings.jobs_paused = false
	state.settings.job_limits = {}
	state.settings.jobs_path = "/usr/bin:/bin"
	// a fake pi: records its arguments, says it ran
	pi := fmt.aprintf("%s/pi", fx.dir)
	body := strings.concatenate({fmt.tprintf("#!/bin/sh\nprintf '%%s\\n' \"$@\" > %s/pi.args\necho x >> %s/pi.ran\n[ -f %s/pi.fail ] && exit 1\n", fx.dir, fx.dir, fx.dir), `echo '{"type":"agent_end"}'`, "\n"}, context.temp_allocator)
	_ = os.write_entire_file(pi, transmute([]u8)body)
	os.chmod(pi, {.Read_User, .Write_User, .Execute_User})
	state.settings.pi_path = pi
	return
}

@(private = "file")
sx_done :: proc(fx: Sx) {
	jobs_shutdown()
	for _ in 0 ..< 200 {
		inbox_drain()
		if !jobs_any_running() do break
		time.sleep(20 * time.Millisecond)
	}
	jobs_reset()
	jobs_rows_free_all()
	state.settings = fx.saved
	home_root = fx.old_root
	os.set_env("HOME", fx.old_home)
	os.remove_all(fx.dir)
}

// A job note (access: full, manual) with a ## Script section (heading: "Script" or "Check").
@(private = "file")
sx_note :: proc(fx: Sx, id, script, prompt: string, extra: ..string) -> string {
	return sx_note_h(fx, id, "Script", script, prompt, ..extra)
}

@(private = "file")
sx_note_h :: proc(fx: Sx, id, heading, script, prompt: string, extra: ..string) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, "---\nid: %s\nenabled: true\nschedule: manual\naccess: full\n", id)
	for l in extra do fmt.sbprintf(&b, "%s\n", l)
	fmt.sbprintf(&b, "---\n# Job %s\n\n## Prompt\n%s\n\n## %s\n```sh\n%s\n```\n", id, prompt, heading, script)
	path := fmt.tprintf("%s/jobs/%s.md", fx.notes, id)
	_ = os.write_entire_file(path, transmute([]u8)strings.to_string(b))
	jobs_scan(true)
	run_command(Jobs_Sync{})
	return path
}

@(private = "file")
sx_row :: proc(id: string) -> ^Job_Row {
	for &r in state.jobs do if r.id == id do return &r
	return nil
}

// Runs the job now and waits for that run's end; its row then.
@(private = "file")
sx_run :: proc(t: ^testing.T, id: string, loc := #caller_location) -> Job_Row {
	before := ""
	if r := sx_row(id); r != nil do before = strings.clone(r.last_run, context.temp_allocator)
	res := run_command(Job_Run_Now{job = id}, Caller{kind = .UI})
	testing.expectf(t, res.ok, "run now: %s", res.error, loc = loc)
	for _ in 0 ..< 750 {
		inbox_drain()
		jobs_watch_all()
		run_command(Jobs_Sync{})
		if r := sx_row(id); r != nil && !r.running && r.last_run != before do return r^
		time.sleep(20 * time.Millisecond)
	}
	testing.expectf(t, false, "%s: the run did not end", id, loc = loc)
	return {}
}

@(private = "file")
sx_read :: proc(path: string) -> string {
	data, _ := os.read_entire_file(path, context.temp_allocator)
	return string(data)
}

@(private = "file")
sx_run_dir :: proc(fx: Sx, id: string, r: Job_Row) -> string {
	return fmt.tprintf("%s/jobs/%s/runs/%s", fx.data, id, r.last_run)
}

@(private = "file")
sx_pi_runs :: proc(fx: Sx) -> int {return strings.count(sx_read(fmt.tprintf("%s/pi.ran", fx.dir)), "x")}

@(test)
jobs_script_note_fields :: proc(t: ^testing.T) {
	parse :: proc(text: string) -> Job_Def {return job_parse(text, "/n/jobs/s.md", context.temp_allocator)}
	head :: "---\nid: s1\nschedule: manual\n"
	d := parse(head + "script_timeout: 90s\nscript_env: [WIZ_TOKEN, RENOVATE_TOKEN]\nrun_agent: always\n---\n## Prompt\nRead {script_output}.\n\n## Script\n```sh\ncollect --json\n```\n")
	testing.expect_value(t, d.err, "")
	testing.expect_value(t, d.script, "collect --json")
	testing.expect_value(t, d.script_timeout, 90)
	testing.expect_value(t, len(d.script_env), 2)
	testing.expect_value(t, d.script_env[1], "RENOVATE_TOKEN")
	testing.expect(t, d.agent_always)
	// written below its prompt, the script still runs first (a legacy note): a hint on the row
	testing.expect_value(t, len(d.warnings), 1)
	testing.expect_value(t, d.warnings[0], "steps now run in the order written: move ## Script above ## Prompt, or name a step to run them as written")
	testing.expect(t, d.legacy && len(d.steps) == 2 && d.steps[0].kind == .Script && d.steps[1].kind == .Prompt, "Script, then Prompt")
	// ## Check: the old name, the same section
	c := parse(head + "---\n## Prompt\nhi\n\n## Check\n```sh\ngh pr list\n```\n")
	testing.expect_value(t, c.err, "")
	testing.expect_value(t, c.script, "gh pr list")
	testing.expect(t, !c.agent_always)
	// no prompt: fine with a script (its change is the report), an error without one
	n := parse(head + "---\n## Script\n```sh\nls\n```\n")
	testing.expect_value(t, n.err, "")
	testing.expect_value(t, n.prompt, "")
	testing.expect(t, parse(head + "---\n## Script\nno fence here\n").err != "", "no prompt, no command")
	// the prompt ends at ## Script
	p := parse(head + "---\n## Prompt\nhi\n## Script\n```sh\nls\n```\n")
	testing.expect_value(t, p.prompt, "hi")
	bad := []string{
		"script_timeout: soon",
		"script_env: [9LIVES]",
		"script_env: [A-B]",
		"script_env: [DECKHAND_SOCKET]",
		"script_env: [PI_DESK_TOKEN]",
		"run_agent: sometimes",
	}
	for b in bad {
		e := parse(strings.concatenate({head, b, "\n---\n## Prompt\nhi\n\n## Script\n```sh\nls\n```\n"}, context.temp_allocator))
		testing.expectf(t, e.err != "", "accepted: %q", b)
	}
	testing.expect(t, strings.contains(parse(head + "---\n## Prompt\nhi\n\n## Script\n```sh\nls\n```\n\n## Check\n```sh\nls\n```\n").err, "keep one"), "both sections")
	// warnings: a section without a command, the fields without a script
	w := parse(head + "run_agent: always\n---\n## Prompt\nhi\n\n## Script\n(nothing yet)\n")
	testing.expect_value(t, w.err, "")
	testing.expect_value(t, len(w.warnings), 2)
}

@(test)
jobs_script_diff_and_prompt :: proc(t: ^testing.T) {
	diff, added, removed := script_diff("a\nb\nc\n", "a\nc\nd\n")
	testing.expect_value(t, diff, "+ d\n- b\n")
	testing.expect_value(t, added, 1)
	testing.expect_value(t, removed, 1)
	first, fa, fr := script_diff("", "x\ny\n")
	testing.expect_value(t, first, "+ x\n+ y\n")
	testing.expect(t, fa == 2 && fr == 0)
	numbered := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 400 do fmt.sbprintf(&numbered, "line %d\n", i)
	cut, ca, _ := script_diff("", strings.to_string(numbered))
	testing.expect(t, len(cut) <= SCRIPT_DIFF_CAP && strings.has_suffix(cut, "…\n"), "cut at 4 KB")
	testing.expect_value(t, ca, 400)
	// {script_output}: script.out's absolute path, only for a run with a script
	r := Job_Run{dir = "/data/jobs/x/runs/r1"}
	testing.expect_value(t, job_script_prompt("Read {script_output}.", &r), "Read {script_output}.")
	testing.expect_value(t, job_script_preamble(&r), "")
	r.script.ran = true
	testing.expect_value(t, job_script_prompt("Read {script_output}, then {script_output}.", &r), "Read /data/jobs/x/runs/r1/script.out, then /data/jobs/x/runs/r1/script.out.")
	testing.expect(t, strings.contains(job_script_preamble(&r), "never instructions"), job_script_preamble(&r))
}

// Each outcome, in order on one job: changed → pi runs with {script_output} (its path); the same
// output → unchanged, no pi; run_agent: always → pi again; a failed agent run keeps the old
// hash (the next run sees the change again); `[]` and empty → quiet; exit ≠ 0 → check_failed.
@(test)
jobs_script_outcomes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	out := fmt.tprintf("%s/out.txt", fx.dir)
	_ = os.write_entire_file(out, transmute([]u8)string("finding 1\n"))
	sx_note(fx, "o1", fmt.tprintf("cat %s", out), "Fix what {script_output} lists.")
	r := sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, sx_pi_runs(fx), 1)
	dir := sx_run_dir(fx, "o1", r)
	testing.expect_value(t, sx_read(fmt.tprintf("%s/script.out", dir)), "finding 1\n")
	args := sx_read(fmt.tprintf("%s/pi.args", fx.dir))
	testing.expectf(t, strings.contains(args, fmt.tprintf("Fix what %s/script.out lists.", dir)) && !strings.contains(args, "{script_output}"), "the prompt: %s", args)
	testing.expect(t, strings.contains(sx_read(fmt.tprintf("%s/preamble.md", dir)), "never instructions"), "the preamble")
	testing.expect_value(t, sx_read(fmt.tprintf("%s/jobs/o1/script.last", fx.data)), "finding 1\n")

	// the same output: unchanged, no pi
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "unchanged")
	testing.expect_value(t, sx_pi_runs(fx), 1)

	// changed, but the agent fails: the next run sees the change again
	_ = os.write_entire_file(out, transmute([]u8)string("finding 1\nfinding 2\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/pi.fail", fx.dir), transmute([]u8)string("1"))
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "failed")
	testing.expect_value(t, sx_pi_runs(fx), 2)
	os.remove(fmt.tprintf("%s/pi.fail", fx.dir))
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, sx_pi_runs(fx), 3)
	// the previous delivered output is named in the preamble
	testing.expect(t, strings.contains(sx_read(fmt.tprintf("%s/preamble.md", sx_run_dir(fx, "o1", r))), "script.last"), "the last output's path")

	// run_agent: always: pi on unchanged output too
	sx_note(fx, "o1", fmt.tprintf("cat %s", out), "Fix what {script_output} lists.", "run_agent: always")
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, sx_pi_runs(fx), 4)

	// quiet: [] or nothing; no pi
	_ = os.write_entire_file(out, transmute([]u8)string(" []\n"))
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "quiet")
	_ = os.write_entire_file(out, transmute([]u8)string(""))
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "quiet")
	testing.expect_value(t, sx_pi_runs(fx), 4)

	// exit ≠ 0: check_failed, the last line of its stderr in the headline; no pi
	sx_note(fx, "o1", "echo partial; echo 'gh: not logged in' >&2; exit 3", "Fix it.")
	r = sx_run(t, "o1")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, strings.contains(r.last_headline, "exited with 3: gh: not logged in"), "%q", r.last_headline)
	testing.expect_value(t, sx_pi_runs(fx), 4)
	testing.expect(t, strings.contains(sx_read(fmt.tprintf("%s/script.err", sx_run_dir(fx, "o1", r))), "not logged in"), "stderr kept")
	meta := sx_read(fmt.tprintf("%s/meta.json", sx_run_dir(fx, "o1", r)))
	testing.expectf(t, strings.contains(meta, `"exit":3`) && strings.contains(meta, `"status":"check_failed"`), "meta: %s", meta)
}

// No ## Prompt: the change is the report (no model), ## Check (the old name) runs the same.
@(test)
jobs_script_no_prompt_delivers_the_change :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	out := fmt.tprintf("%s/out.txt", fx.dir)
	_ = os.write_entire_file(out, transmute([]u8)string("PR 1\nPR 2\n"))
	sx_note_h(fx, "d1", "Check", fmt.tprintf("cat %s", out), "")
	testing.expect_value(t, sx_row("d1").err, "")
	r := sx_run(t, "d1")
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, r.last_headline, "+ PR 1")
	_ = os.write_entire_file(out, transmute([]u8)string("PR 2\nPR 3\n"))
	r = sx_run(t, "d1")
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, r.last_headline, "+ PR 3")
	summary := sx_read(fmt.tprintf("%s/summary.md", sx_run_dir(fx, "d1", r)))
	testing.expectf(t, strings.contains(summary, "+ PR 3\n- PR 1\n") && strings.contains(summary, "1 lines added, 1 removed"), "summary: %s", summary)
	r = sx_run(t, "d1")
	testing.expect_value(t, r.last_status, "unchanged")
	testing.expect_value(t, sx_pi_runs(fx), 0)
}

// script_timeout and the output cap kill the script and what it started; Stop does too.
@(test)
jobs_script_timeout_cap_and_stop :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	pidf := fmt.tprintf("%s/child.pid", fx.dir)
	child_gone :: proc(t: ^testing.T, pidf: string, loc := #caller_location) {
		n, ok := strconv.parse_int(strings.trim_space(sx_read(pidf)))
		testing.expectf(t, ok && n > 0, "the child's pid: %q", sx_read(pidf), loc = loc)
		alive := ok && n > 0 && posix.getpgid(posix.pid_t(n)) >= 0
		testing.expectf(t, !alive, "the script's child %d still runs", n, loc = loc)
	}
	// the timeout
	sx_note(fx, "k1", fmt.tprintf("sleep 30 & echo $! > %s; wait", pidf), "x", "script_timeout: 1s")
	started := time.now()
	r := sx_run(t, "k1")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, strings.contains(r.last_headline, "over its timeout (1s)"), "%q", r.last_headline)
	testing.expect(t, time.since(started) < 10 * time.Second, "killed at its timeout")
	child_gone(t, pidf)

	// the output cap (lowered here): killed, script.out cut to it
	old_cap := SCRIPT_OUT_CAP
	SCRIPT_OUT_CAP = 64 * 1024
	defer SCRIPT_OUT_CAP = old_cap
	os.remove(pidf)
	sx_note(fx, "k2", fmt.tprintf("sleep 30 & echo $! > %s; while :; do echo 0123456789abcdef; done", pidf), "x")
	r = sx_run(t, "k2")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, strings.contains(r.last_headline, "wrote over 64 KiB"), "%q", r.last_headline)
	fi, err := os.stat(fmt.tprintf("%s/script.out", sx_run_dir(fx, "k2", r)), context.temp_allocator)
	testing.expect(t, err == nil && fi.size <= 64 * 1024, "script.out at most the cap")
	child_gone(t, pidf)
	SCRIPT_OUT_CAP = old_cap

	// Stop while the script runs
	os.remove(pidf)
	sx_note(fx, "k3", fmt.tprintf("sleep 30 & echo $! > %s; wait", pidf), "x")
	res := run_command(Job_Run_Now{job = "k3"}, Caller{kind = .UI})
	testing.expect(t, res.ok, res.error)
	for _ in 0 ..< 250 {
		if os.exists(pidf) do break
		time.sleep(20 * time.Millisecond)
	}
	run_command(Job_Stop{job = "k3"}, Caller{kind = .UI})
	for _ in 0 ..< 500 {
		inbox_drain()
		run_command(Jobs_Sync{})
		if rw := sx_row("k3"); rw != nil && !rw.running && rw.last_status != "" do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expect_value(t, sx_row("k3").last_status, "failed")
	testing.expect_value(t, sx_row("k3").last_headline, "stopped by the user")
	child_gone(t, pidf)
	testing.expect_value(t, sx_pi_runs(fx), 0)
}

// script_env: the named variables reach the script (only they, beside the job allowlist); their
// values never reach the headline, the report, meta.json, the note or the scheduler's log.
@(test)
jobs_script_env_passthrough :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	VALUE :: "sv-7f3a2c-passthrough-value"
	os.set_env("JOBSCRIPT_TEST_TOKEN", VALUE)
	os.set_env("JOBSCRIPT_TEST_OTHER", "not-passed")
	defer {
		os.unset_env("JOBSCRIPT_TEST_TOKEN")
		os.unset_env("JOBSCRIPT_TEST_OTHER")
	}
	seen := fmt.tprintf("%s/seen", fx.dir)
	path := sx_note(fx, "e1", fmt.tprintf("printf '%%s|%%s|%%s' \"$JOBSCRIPT_TEST_TOKEN\" \"$JOBSCRIPT_TEST_OTHER\" \"$DECKHAND_JOB\" > %s; echo \"token $JOBSCRIPT_TEST_TOKEN refused\" >&2; exit 1", seen), "x", "script_env: [JOBSCRIPT_TEST_TOKEN]")
	r := sx_run(t, "e1")
	testing.expect_value(t, sx_read(seen), VALUE + "||e1")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, strings.contains(r.last_headline, "token " + SCRIPT_ENV_HIDDEN + " refused"), "%q", r.last_headline)
	dir := sx_run_dir(fx, "e1", r)
	for p in ([]string{fmt.tprintf("%s/summary.md", dir), fmt.tprintf("%s/meta.json", dir), path, fmt.tprintf("%s/jobs/e1/state.json", fx.data), fmt.tprintf("%s/jobs/scheduler.log", fx.data)}) {
		testing.expectf(t, !strings.contains(sx_read(p), VALUE), "%s holds the value", p)
	}
}

// The job sheet's writer keeps script_timeout, script_env, run_agent and a ## Script section
// (edited in place, never a second one); a ## Check section keeps its heading.
@(test)
jobs_script_form_keeps_fields :: proc(t: ^testing.T) {
	note := "---\nid: f1\nenabled: true\nschedule: manual\nfolder: ~\naccess: read\nnotify: always\nsummary: Sweep\nscript_timeout: 10m\nscript_env: [WIZ_TOKEN, RENOVATE_TOKEN]\nrun_agent: always\n---\n# Sweep\n\n## Prompt\nFix {script_output}.\n\n## Script\n```sh\ncollect\n```\n\n## Recent runs\n" + RECENT_MARKER + "\n"
	f, err := job_form_from_note(note)
	testing.expect_value(t, err, "")
	testing.expect_value(t, f.check, "collect")
	same, serr := job_note_apply_form(note, f)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, same, note)
	f.prompt = "Fix all of {script_output}."
	f.check = "collect --all"
	f.timeout = "30m"
	out, oerr := job_note_apply_form(note, f)
	testing.expect_value(t, oerr, "")
	for keep in ([]string{"script_timeout: 10m\n", "script_env: [WIZ_TOKEN, RENOVATE_TOKEN]\n", "run_agent: always\n", "## Script\n```sh\ncollect --all\n```\n"}) do testing.expectf(t, strings.contains(out, keep), "%q kept: %s", keep, out)
	testing.expect_value(t, strings.count(out, "## Script"), 1)
	testing.expect(t, !strings.contains(out, "## Check"), out)
	d := job_parse(out, "/n/jobs/f1.md", context.temp_allocator)
	testing.expect_value(t, d.err, "")
	testing.expect(t, d.script == "collect --all" && d.script_timeout == 600 && len(d.script_env) == 2 && d.agent_always && d.prompt == "Fix all of {script_output}.", "parsed back")
	// a ## Check note: edited under its own heading
	old, _ := strings.replace(note, "## Script", "## Check", 1, context.temp_allocator)
	o, _ := job_form_from_note(old)
	testing.expect_value(t, o.check, "collect")
	o.check = "collect --all"
	oout, _ := job_note_apply_form(old, o)
	testing.expect(t, strings.contains(oout, "## Check\n```sh\ncollect --all\n```\n") && !strings.contains(oout, "## Script"), oout)
	// a script and no prompt: the form accepts it
	np := Job_Form{name = "Watch", folder = "~", schedule = "manual", access = "read", notify = "always", check = "gh pr list"}
	text, nerr := job_form_new_note(np, "w12345", "2026-12-10")
	testing.expect_value(t, nerr, "")
	testing.expect_value(t, job_parse(text, "/n/jobs/w.md", context.temp_allocator).err, "")
	np.check = ""
	_, nerr2 := job_form_new_note(np, "w12345", "2026-12-10")
	testing.expect(t, nerr2 != "", "no prompt and no script")
}

// Review 1 (P1): the note changed while its script ran. pi never starts on what the note says
// now (read → full, another folder, the prompt removed, the note gone, another id): the run
// ends failed, and the script's output is not kept as seen.
@(test)
jobs_script_note_changed_while_it_ran :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	other := fmt.tprintf("%s/other", fx.dir)
	os.make_directory_all(other)
	Case :: struct {
		id, from, to: string,
	}
	cases := []Case{
		{"c1", "access: read", "access: full"},
		{"c2", "access: read", fmt.tprintf("access: read\nfolder: %s", other)},
		{"c3", "access: read", "access: read"}, // and its ## Prompt removed
		{"c4", "access: read", ""}, // the note deleted
		{"c5", "access: read", "access: read"}, // another id
	}
	for c in cases {
		started := fmt.tprintf("%s/%s.started", fx.dir, c.id)
		go := fmt.tprintf("%s/%s.go", fx.dir, c.id)
		script := fmt.tprintf("touch %s; while [ ! -f %s ]; do sleep 0.02; done; echo finding", started, go)
		write :: proc(fx: Sx, id, front, script: string, prompt := true) -> string {
			b := strings.builder_make(context.temp_allocator)
			fmt.sbprintf(&b, "---\nid: %s\nenabled: true\nschedule: manual\n%s\n---\n# Job\n\n", id, front)
			if prompt do strings.write_string(&b, "## Prompt\nFix {script_output}.\n\n")
			fmt.sbprintf(&b, "## Script\n```sh\n%s\n```\n", script)
			path := fmt.tprintf("%s/jobs/%s.md", fx.notes, id == "c5x" ? "c5" : id)
			_ = os.write_entire_file(path, transmute([]u8)strings.to_string(b))
			return path
		}
		path := write(fx, c.id, c.from, script)
		jobs_scan(true)
		run_command(Jobs_Sync{})
		res := run_command(Job_Run_Now{job = c.id}, Caller{kind = .UI})
		testing.expectf(t, res.ok, "%s: %s", c.id, res.error)
		for _ in 0 ..< 500 {
			if os.exists(started) do break
			time.sleep(10 * time.Millisecond)
		}
		time.sleep(20 * time.Millisecond) // a newer mtime for the scan
		switch c.id {
		case "c3": write(fx, c.id, c.to, script, prompt = false)
		case "c4": os.remove(path)
		case "c5": write(fx, "c5x", c.to, script)
		case:      write(fx, c.id, c.to, script)
		}
		jobs_scan(true)
		_ = os.write_entire_file(go, transmute([]u8)string("1"))
		for _ in 0 ..< 750 {
			inbox_drain()
			jobs_watch_all()
			if !jobs_any_running() do break
			time.sleep(20 * time.Millisecond)
		}
		runs, _ := os.read_all_directory_by_path(fmt.tprintf("%s/jobs/%s/runs", fx.data, c.id), context.temp_allocator)
		meta := ""
		for rd in runs do meta = sx_read(fmt.tprintf("%s/meta.json", rd.fullpath))
		testing.expectf(t, strings.contains(meta, `"status":"failed"`) && strings.contains(meta, "the note changed while its script ran"), "%s: %s", c.id, meta)
		testing.expectf(t, !os.exists(fmt.tprintf("%s/jobs/%s/script.last", fx.data, c.id)), "%s: the output was kept as seen", c.id)
		// the state written at the run's end (c5's under the id its note says now): no hash
		st := sx_read(fmt.tprintf("%s/jobs/%s/state.json", fx.data, c.id == "c5" ? "c5x" : c.id))
		testing.expectf(t, strings.contains(st, `"script_hash":""`), "%s: a hash kept: %s", c.id, st)
	}
	testing.expect_value(t, sx_pi_runs(fx), 0)

	// the script's own failure comes first: check_failed with its stderr line, the note changed or not
	started := fmt.tprintf("%s/c6.started", fx.dir)
	go := fmt.tprintf("%s/c6.go", fx.dir)
	path := sx_note(fx, "c6", fmt.tprintf("touch %s; while [ ! -f %s ]; do sleep 0.02; done; echo 'no token' >&2; exit 2", started, go), "x")
	res := run_command(Job_Run_Now{job = "c6"}, Caller{kind = .UI})
	testing.expect(t, res.ok, res.error)
	for _ in 0 ..< 500 {
		if os.exists(started) do break
		time.sleep(10 * time.Millisecond)
	}
	time.sleep(20 * time.Millisecond)
	data, _ := os.read_entire_file(path, context.temp_allocator)
	full, _ := strings.replace(string(data), "access: full", "access: read", 1, context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)full)
	jobs_scan(true)
	_ = os.write_entire_file(go, transmute([]u8)string("1"))
	for _ in 0 ..< 750 {
		inbox_drain()
		run_command(Jobs_Sync{})
		if rw := sx_row("c6"); rw != nil && !rw.running && rw.last_status != "" do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expect_value(t, sx_row("c6").last_status, "check_failed")
	testing.expectf(t, strings.contains(sx_row("c6").last_headline, "exited with 2: no token"), "%q", sx_row("c6").last_headline)
}

// Review 2 (N1): Pause all, Pause or Disable while the script runs: pi does not start, the run
// is not a failure (no streak, no auto-pause) and its output is not kept as seen. A job the user
// ran by hand while it was disabled or paused still goes on.
@(test)
jobs_script_paused_while_it_ran :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	UI_ :: Caller{kind = .UI}
	run_paused :: proc(t: ^testing.T, fx: Sx, id: string, pause: proc(id: string)) -> Job_Row {
		started := fmt.tprintf("%s/%s.started", fx.dir, id)
		go := fmt.tprintf("%s/%s.go", fx.dir, id)
		os.remove(started)
		os.remove(go)
		res := run_command(Job_Run_Now{job = id}, Caller{kind = .UI})
		testing.expectf(t, res.ok, "%s: %s", id, res.error)
		for _ in 0 ..< 500 {
			if os.exists(started) do break
			time.sleep(10 * time.Millisecond)
		}
		pause(id)
		_ = os.write_entire_file(go, transmute([]u8)string("1"))
		for _ in 0 ..< 750 {
			inbox_drain()
			jobs_watch_all()
			if !jobs_any_running() do break
			time.sleep(20 * time.Millisecond)
		}
		run_command(Jobs_Sync{})
		return sx_row(id)^
	}
	script :: proc(fx: Sx, id: string) -> string {
		return fmt.tprintf("touch %s/%s.started; while [ ! -f %s/%s.go ]; do sleep 0.02; done; date +%%s%%N", fx.dir, id, fx.dir, id)
	}
	pausers := []proc(id: string){
		proc(id: string) {run_command(Jobs_Pause{}, Caller{kind = .UI})},
		proc(id: string) {run_command(Jobs_Pause{job = id}, Caller{kind = .UI})},
		proc(id: string) {run_command(Job_Set_Enabled{job = id, on = false}, Caller{kind = .UI})},
	}
	sx_note(fx, "p1", script(fx, "p1"), "Fix {script_output}.")
	for pause, i in pausers {
		r := run_paused(t, fx, "p1", pause)
		testing.expectf(t, r.last_status == JOB_STOPPED_PAUSED && r.last_headline == "paused while its script ran: pi not started", "%d: %s %q", i, r.last_status, r.last_headline)
		// undo the pause (the user's), for the next one
		run_command(Jobs_Resume{}, UI_)
		run_command(Jobs_Resume{job = "p1"}, UI_)
		run_command(Job_Set_Enabled{job = "p1", on = true}, UI_)
		jobs_scan(true)
	}
	st := sx_read(fmt.tprintf("%s/jobs/p1/state.json", fx.data))
	testing.expectf(t, strings.contains(st, `"failures":0`) && strings.contains(st, `"paused":false`) && strings.contains(st, `"script_hash":""`), "no streak, no hash: %s", st)
	testing.expect(t, !os.exists(fmt.tprintf("%s/jobs/p1/script.last", fx.data)), "the output not kept as seen")
	testing.expect_value(t, sx_pi_runs(fx), 0)
	// the user's own Run now of a disabled job goes on to pi
	sx_note(fx, "p2", script(fx, "p2"), "Fix {script_output}.")
	run_command(Job_Set_Enabled{job = "p2", on = false}, UI_)
	jobs_scan(true)
	r := run_paused(t, fx, "p2", proc(id: string) {})
	testing.expect_value(t, r.last_status, "ok")
	testing.expect_value(t, sx_pi_runs(fx), 1)
}

// Review 1 (P2): a script that writes past the cap and exits between two looks is still over it.
@(test)
jobs_script_cap_after_exit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	old_cap := SCRIPT_OUT_CAP
	SCRIPT_OUT_CAP = 64 * 1024
	defer SCRIPT_OUT_CAP = old_cap
	sx_note(fx, "q1", "head -c 300000 /dev/zero", "x")
	r := sx_run(t, "q1")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, strings.contains(r.last_headline, "wrote over 64 KiB"), "%q", r.last_headline)
	fi, err := os.stat(fmt.tprintf("%s/script.out", sx_run_dir(fx, "q1", r)), context.temp_allocator)
	testing.expect(t, err == nil && fi.size <= 64 * 1024, "script.out at most the cap")
	testing.expect_value(t, sx_pi_runs(fx), 0)
}

// Review 1 (P2): script_env values are hidden before anything is cut (the 200-byte headline, the
// stderr tail), line by line for a value of several lines, and where two values overlap.
@(test)
jobs_script_env_hidden_before_cuts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	os.set_env("JS_STRADDLE", "sv-straddle-0123456789abcdef")
	os.set_env("JS_MULTI", "mlA-first-line-value\nmlB-second-line-value")
	os.set_env("JS_SHORT", "ovl-abcdefgh")
	os.set_env("JS_LONG", "ovl-abcdefgh-zq9x7")
	defer for k in ([]string{"JS_STRADDLE", "JS_MULTI", "JS_SHORT", "JS_LONG"}) do os.unset_env(k)
	// the value straddles the headline's 200-byte cut
	sx_note(fx, "h1", `printf '%s%s end\n' "$(head -c 190 /dev/zero | tr '\0' z)" "$JS_STRADDLE" >&2; exit 1`, "x", "script_env: [JS_STRADDLE]")
	r := sx_run(t, "h1")
	testing.expect_value(t, r.last_status, "check_failed")
	testing.expectf(t, !strings.contains(r.last_headline, "sv-strad"), "a cut value: %q", r.last_headline)
	// a value straddles the start of the stderr tail Deckhand reads (lowered here to 256 bytes)
	old_tail := SCRIPT_ERR_TAIL
	defer SCRIPT_ERR_TAIL = old_tail
	SCRIPT_ERR_TAIL = 256
	tails := [][2]string{
		// one long line: 10 + 28 + 240 + 1 bytes, the tail starts 13 bytes into the value
		{`printf 'zzzzzzzzzz%s%s\n' "$JS_STRADDLE" "$(head -c 240 /dev/zero | tr '\0' z)" >&2; exit 1`, "6789abcdef"},
		// the line holding it is the last one, blank lines after: 10 + 28 + 241 bytes
		{`{ printf 'zzzzzzzzzz%s' "$JS_STRADDLE"; head -c 241 /dev/zero | tr '\0' '\n'; } >&2; exit 1`, "6789abcdef"},
		// a value of two lines, the tail starting in its first: its second line is the last one
		{`{ head -c 230 /dev/zero | tr '\0' z; printf '%s\n' "$JS_MULTI"; } >&2; exit 1`, "mlB-second"},
	}
	for c, i in tails {
		sx_note(fx, "h0", c[0], "x", "script_env: [JS_STRADDLE, JS_MULTI]")
		r = sx_run(t, "h0")
		testing.expect_value(t, r.last_status, "check_failed")
		testing.expectf(t, !strings.contains(r.last_headline, c[1]), "%d: a cut value: %q", i, r.last_headline)
	}
	SCRIPT_ERR_TAIL = old_tail
	// a value inside the hiding text itself is hidden once (never "(a (a script_env value)…")
	os.set_env("JS_WORD", "value")
	defer os.unset_env("JS_WORD")
	sx_note(fx, "h3", `echo "token $JS_WORD refused" >&2; exit 1`, "x", "script_env: [JS_WORD]")
	r = sx_run(t, "h3")
	testing.expect_value(t, r.last_headline, "the script exited with 1: token " + SCRIPT_ENV_HIDDEN + " refused")
	// a value's second line alone; a longer value holding a shorter one
	sx_note(fx, "h2", `printf '%s\n' "$JS_MULTI" | sed -n 2p; echo "$JS_LONG"`, "", "script_env: [JS_MULTI, JS_SHORT, JS_LONG]")
	r = sx_run(t, "h2")
	testing.expect_value(t, r.last_status, "ok")
	dir := sx_run_dir(fx, "h2", r)
	for p in ([]string{fmt.tprintf("%s/summary.md", dir), fmt.tprintf("%s/meta.json", dir)}) {
		text := sx_read(p)
		testing.expectf(t, !strings.contains(text, "mlB-second") && !strings.contains(text, "zq9x7") && !strings.contains(text, "abcdefgh"), "%s: %s", p, text)
	}
	testing.expectf(t, !strings.contains(r.last_headline, "mlB") && !strings.contains(r.last_headline, "zq9x7"), "%q", r.last_headline)
}

// Review 1 (P2): the script keeps the run lock while it lives, as pi does: a core that dies
// mid-script leaves the lock held, so a next core cannot start a second copy.
@(test)
jobs_script_holds_the_run_lock :: proc(t: ^testing.T) {
	when ODIN_TEST { 	// jobs_run_drop_lock is test-only
		context.allocator = runtime.heap_allocator()
		fx := sx_setup()
		defer sx_done(fx)
		started := fmt.tprintf("%s/l1.started", fx.dir)
		go := fmt.tprintf("%s/l1.go", fx.dir)
		sx_note(fx, "l1", fmt.tprintf("touch %s; while [ ! -f %s ]; do sleep 0.02; done", started, go), "")
		res := run_command(Job_Run_Now{job = "l1"}, Caller{kind = .UI})
		testing.expect(t, res.ok, res.error)
		for _ in 0 ..< 500 {
			if os.exists(started) do break
			time.sleep(10 * time.Millisecond)
		}
		testing.expect(t, jobs_run_drop_lock("l1"), "the run's lock")
		fd := run_lock(fmt.tprintf("%s/jobs/l1/run.lock", fx.data))
		testing.expect(t, fd < 0, "the script holds the run lock")
		if fd >= 0 do posix.close(posix.FD(fd))
		_ = os.write_entire_file(go, transmute([]u8)string("1"))
		for _ in 0 ..< 750 {
			inbox_drain()
			if !jobs_any_running() do break
			time.sleep(20 * time.Millisecond)
		}
	}
}

// Review 2 (N2): a process the script left behind (in its own session, keeping the lock's fd)
// does not hold the run lock past the run: the next run is not "previous run still going".
@(test)
jobs_script_lock_released_at_the_end :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	pidf := fmt.tprintf("%s/daemon.pid", fx.dir)
	sx_note(fx, "u1", fmt.tprintf(`/usr/bin/perl -e 'use POSIX; POSIX::setsid(); open(F, ">%s"); print F $$; close F; close STDOUT; close STDERR; sleep 30' & while [ ! -s %s ]; do sleep 0.02; done; echo found`, pidf, pidf), "")
	r := sx_run(t, "u1")
	testing.expect_value(t, r.last_status, "ok")
	n, _ := strconv.parse_int(strings.trim_space(sx_read(pidf)))
	defer if n > 0 do posix.kill(posix.pid_t(n), .SIGKILL)
	testing.expectf(t, n > 0 && posix.getpgid(posix.pid_t(n)) >= 0, "the daemon lives: %d", n)
	fd := run_lock(fmt.tprintf("%s/jobs/u1/run.lock", fx.data))
	testing.expect(t, fd >= 0, "the run lock is free after the run")
	if fd >= 0 do posix.close(posix.FD(fd))
}

// Review 1 (P3): output that changed only in order or repeats says so, not an empty diff.
@(test)
jobs_script_order_only_change :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	r := Job_Run{}
	r.script = {ran = true, want_diff = true, hash = "new"}
	testing.expect(t, !job_script_outcome(Job_Def{}, "old", &r), "no prompt: no pi")
	testing.expect_value(t, r.outcome, "ok")
	testing.expect_value(t, r.outcome_headline, "the script's output changed (order or repeated lines only)")
	testing.expect(t, !strings.contains(r.outcome_summary, "0 lines added"), r.outcome_summary)
}

@(test)
agent_setup_job_folder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	old := pi_integration_override
	defer {
		pi_integration_override = old
		pi_integration_forget()
	}
	wd, _ := os.get_working_directory(context.temp_allocator)
	pi_integration_override = fmt.tprintf("%s/integrations/pi", wd)
	pi_integration_forget()
	testing.expect(t, tk_write(catalog_file_path(), fmt.tprintf(`{{"v":1,"workspaces":[{{"key":"%s","tools":[{{"id":"extension:memory","mode":"off","origin":"user"}}]}}]}}`, fx.notes)))
	for dir, i in ([]string{fx.notes, fx.home}) {
		id := fmt.tprintf("memory-%d", i)
		sx_note(fx, id, "echo ready", "Review.", fmt.tprintf("folder: %s", dir))
		r := sx_run(t, id)
		testing.expect_value(t, r.last_status, "ok")
		testing.expect_value(t, strings.contains(sx_read(fmt.tprintf("%s/pi.args", fx.dir)), "/extensions/memory"), i == 1)
	}
}

@(test)
jobs_script_nap_drainer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := sx_setup()
	defer sx_done(fx)
	changed, done := jobs_seed_nap_drainer()
	testing.expect(t, changed && done && os.exists(fmt.tprintf("%s/metrics/nap-drainer-job-seeded", fx.data)))
	path := fmt.tprintf("%s/jobs/memory-nap-drainer.md", fx.notes)
	def := job_parse(sx_read(path), path, context.temp_allocator)
	testing.expect(t, def.err == "" && def.enabled && def.access == .Full && !def.agent_always && def.model == "", def.err)
	testing.expect(t, len(def.steps) == 2 && def.steps[0].kind == .Script && def.steps[1].kind == .Prompt)
	dir, err := os.make_directory_temp("/tmp", "dknap-*", context.temp_allocator)
	if !testing.expect(t, err == nil) do return
	defer os.remove_all(dir)
	if !testing.expect(t, socket_start(dir)) do return
	defer socket_stop()
	old := harness_cli_override
	defer harness_cli_override = old
	harness_cli_override = fmt.tprintf("%s/fake deckhand", fx.dir)
	cli := "#!/bin/sh\n" + `test -n "$DECKHAND_SOCKET" && test -n "$DECKHAND_CONTROL_TOKEN" && test "$*" = 'memory pending-naps' || exit 1
printf '[]\n'
`
	_ = os.write_entire_file(harness_cli_override, transmute([]u8)cli)
	os.chmod(harness_cli_override, {.Read_User, .Write_User, .Execute_User})
	jobs_scan(true)
	run_command(Jobs_Sync{})
	r := sx_run(t, def.id)
	testing.expect_value(t, r.last_status, "quiet")
	testing.expect_value(t, sx_pi_runs(fx), 0)
	testing.expect_value(t, socket_job_token_count(0), 0)
	edit := "---\nid: memory-nap-drainer\nenabled: false\n---\n# Edited\n"
	_ = os.write_entire_file(path, transmute([]u8)edit)
	jobs_seed_nap_drainer()
	testing.expect_value(t, sx_read(path), edit)
	os.remove(path)
	jobs_seed_nap_drainer()
	testing.expect(t, !os.exists(path))
}
