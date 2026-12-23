package core

// Jobs (docs/ATLAS.md §9 step 1, unit acceptance): the flat-YAML subset,
// cron next-due incl. DST, grace window clamps, the note writers for
// `enabled` and `## Recent runs`, approval keys in a note are errors,
// summary/Needs-you extraction and its fallback, redaction; no approvals.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"

@(private = "file")
NOTE :: `---
type: job
project: atlas                 # notes frontmatter field
date: 2026-11-01
summary: "Morning triage: open PRs"
tags: [job, triage]
id: 7f3a2c
enabled: true
schedule: "0 7 * * 1-5"
hours: "07-22"
model: anthropic/claude-sonnet-4-5
folder: ~/workspace
access: read
touches: [outside, 'private']
notify: attention
# optional limits
max_cost: 0.50
timeout: 20m
max_turns: 40
---
# Morning PR triage

## Prompt
List open PRs that wait on me.

## Output format
(a heading inside the prompt stays in it)

## Check
` + "```sh\ngh pr list\n```" + `

## Recent runs
<!-- written by Deckhand; edits here are overwritten -->
- 2026-11-01 07:00 ✅ ok 1m12s $0.08 — 3 PRs
`

@(private = "file")
parse :: proc(text: string, path := "/n/jobs/triage.md") -> Job_Def {
	return job_parse(text, path, context.temp_allocator)
}

@(test)
jobs_note_parse :: proc(t: ^testing.T) {
	d := parse(NOTE)
	testing.expect_value(t, d.err, "")
	testing.expect_value(t, d.id, "7f3a2c")
	testing.expect_value(t, d.name, "Morning PR triage")
	testing.expect_value(t, d.slug, "triage")
	testing.expect(t, d.enabled)
	testing.expect_value(t, d.schedule.kind, Schedule_Kind.Cron)
	testing.expect_value(t, d.hours_from, 7)
	testing.expect_value(t, d.hours_to, 22)
	testing.expect_value(t, d.model, "anthropic/claude-sonnet-4-5")
	testing.expect(t, strings.has_suffix(d.folder, "/workspace") && strings.has_prefix(d.folder, "/"), d.folder)
	testing.expect_value(t, d.access, Job_Access.Read)
	testing.expect_value(t, d.notify, Job_Notify.Attention)
	testing.expect_value(t, len(d.touches), 2)
	testing.expect_value(t, d.touches[1], "private")
	testing.expect_value(t, d.max_cost, 0.5)
	testing.expect_value(t, d.timeout, 20 * 60)
	testing.expect_value(t, d.max_turns, 40)
	testing.expect(t, strings.contains(d.prompt, "List open PRs") && strings.contains(d.prompt, "## Output format"), d.prompt)
	testing.expect_value(t, d.script, "gh pr list")
}

// Approval was never a frontmatter key (it lived in state.json): an
// `approved: true` an agent writes into a note is an unknown key, an error.
@(test)
jobs_note_approval_keys_are_errors :: proc(t: ^testing.T) {
	for k in ([]string{"approved", "approved_hash", "approved_mac", "approved_on", "approval"}) {
		text := strings.concatenate({"---\nid: a1\nenabled: true\nschedule: manual\n", k, ": true\n---\n## Prompt\nhi\n"}, context.temp_allocator)
		d := parse(text)
		testing.expectf(t, strings.contains(d.err, "not a job setting"), "%s: %q", k, d.err)
	}
	// a typo is an error too
	testing.expect(t, parse("---\nid: a1\nschedule: manual\naproved: true\n---\n## Prompt\nhi\n").err != "")
}

@(test)
jobs_note_yaml_errors :: proc(t: ^testing.T) {
	base :: "---\nid: a1\nschedule: manual\n%s\n---\n## Prompt\nhi\n"
	bad := []string{
		"nested:\n  child: 1", // indented
		"list:\n- a", // block list
		"x: {a: 1}", // flow map
		"x: |", // block scalar
		"x: \"never ends", // open quote
		"x: [a, b", // open list
		"x: \"a\" tail", // text after a quote
		"id: again", // twice
		"no colon here",
		"access: workspace", // a later step
		"worktree: true",
		"enabled: yes",
		"notify: sometimes",
		"hours: 7 to 22",
		"folder: relative/path",
	}
	for b in bad {
		text := strings.concatenate({"---\nid: a1\nschedule: manual\n", b, "\n---\n## Prompt\nhi\n"}, context.temp_allocator)
		d := parse(text)
		testing.expectf(t, d.err != "", "accepted: %q", b)
	}
	_ = base
	testing.expect(t, parse("no frontmatter\n## Prompt\nhi").err != "")
	testing.expect(t, parse("---\nid: a1\nschedule: manual\n---\n## Prompt\n\n").err != "", "empty prompt")
	testing.expect(t, parse("---\nschedule: manual\n---\n## Prompt\nhi\n").err != "", "no id")
	testing.expect(t, parse("---\nid: ../x\nschedule: manual\n---\n## Prompt\nhi\n").err != "", "unsafe id")
	ok := parse("---\nid: a1\nschedule: manual\nsummary: 'it''s fine' # c\nstatus: plain value # comment\n---\n## Prompt\nhi\n")
	testing.expect_value(t, ok.err, "")
	testing.expect(t, strings.contains(parse("---\nid: a1\nschedule: manual\nx: 1\n---\n## Prompt\nhi\n").err, "not a job setting"), "unknown keys: errors")
}

@(test)
jobs_note_writers_enabled_and_recent :: proc(t: ^testing.T) {
	a := parse(NOTE)
	b := parse(job_note_set_enabled(NOTE, false))
	testing.expect(t, !b.enabled)
	testing.expect_value(t, b.prompt, a.prompt)
	c := parse(job_note_set_recent(NOTE, {"- 2026-11-02 07:00 ❌ failed 3s — boom"}))
	testing.expect_value(t, c.prompt, a.prompt)
	testing.expect_value(t, c.err, "")
	testing.expect(t, strings.contains(job_note_set_recent(NOTE, {"- new line"}), "- new line"))
	testing.expect(t, !strings.contains(job_note_set_recent(NOTE, {"- new line"}), "3 PRs"))
	// the writer adds the section when it is missing and keeps the rest
	plain := "---\nid: a1\nschedule: manual\n---\n# T\n\n## Prompt\nhi\n"
	out := job_note_set_recent(plain, {"- one"})
	testing.expect(t, strings.has_suffix(out, "## Recent runs\n" + RECENT_MARKER + "\n- one\n"), out)
	testing.expect_value(t, parse(out).prompt, parse(plain).prompt)
	// enabled added when missing
	en := job_note_set_enabled(plain, true)
	testing.expect(t, parse(en).enabled, en)
}

@(test)
jobs_cron_next_and_dst :: proc(t: ^testing.T) {
	testing.cleanup(t, proc(_: rawptr) {posix.tzset()}, nil)
	tk_env(t, "TZ", "America/New_York")
	posix.tzset()
	at :: proc(s: string) -> i64 {v, _ := parse_local_minute(s); return v}
	s, err := schedule_parse("0 7 * * 1-5")
	testing.expect_value(t, err, "")
	// Friday 2026-10-30 08:00 -> Monday 07:00
	testing.expect_value(t, cron_next(s.cron, at("2026-10-30 08:00")), at("2026-11-02 07:00"))
	// spring forward: 2026-03-08 02:30 does not exist -> skipped to the next day
	s2, _ := schedule_parse("30 2 * * *")
	_, exists := parse_local_minute("2026-03-08 02:30")
	testing.expect(t, !exists, "02:30 on the spring-forward day exists?")
	testing.expect_value(t, cron_next(s2.cron, at("2026-03-08 00:00")), at("2026-03-09 02:30"))
	// fall back: 01:30 happens twice on 2026-11-01; it runs once
	s3, _ := schedule_parse("30 1 * * *")
	first := cron_next(s3.cron, at("2026-11-01 00:00"))
	c, _ := unix_to_local(first)
	testing.expect_value(t, c, Civil{2026, 11, 1, 1, 30})
	second := cron_next(s3.cron, first)
	c2, _ := unix_to_local(second)
	testing.expect_value(t, c2, Civil{2026, 11, 2, 1, 30})
	// every 15 minutes through the repeated hour: no minute twice
	s4, _ := schedule_parse("*/15 * * * *")
	seen := make(map[Civil]bool, context.temp_allocator)
	x := at("2026-11-01 00:50")
	for _ in 0 ..< 12 {
		x = cron_next(s4.cron, x)
		cv, _ := unix_to_local(x)
		testing.expectf(t, !seen[cv], "%v twice", cv)
		seen[cv] = true
	}
	// day fields: both restricted = either
	s5, _ := schedule_parse("0 9 1 * 1")
	testing.expect_value(t, cron_next(s5.cron, at("2026-10-31 10:00")), at("2026-11-01 09:00")) // the 1st (a Sunday)
	testing.expect_value(t, cron_next(s5.cron, at("2026-11-01 10:00")), at("2026-11-02 09:00")) // a Monday
	for b in ([]string{"* * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "*/0 * * * *", "every 10s", "at 2026-13-01 09:00", "at tomorrow"}) {
		_, e := schedule_parse(b)
		testing.expectf(t, e != "", "accepted %q", b)
	}
	m, _ := schedule_parse("manual")
	testing.expect_value(t, schedule_next(m, 100, 0), 0)
	ev, _ := schedule_parse("every 30m")
	testing.expect_value(t, schedule_next(ev, 1000, 900), 900 + 1800)
}

@(test)
jobs_grace_window :: proc(t: ^testing.T) {
	ev := Schedule{kind = .Every, every = 30 * 60}
	testing.expect_value(t, grace_window(ev, 0), 15 * 60)
	testing.expect_value(t, grace_window(Schedule{kind = .Every, every = 60}, 0), GRACE_MIN) // clamped up
	testing.expect_value(t, grace_window(Schedule{kind = .Every, every = 86400}, 0), GRACE_MAX) // clamped down
	testing.expect_value(t, grace_window(Schedule{kind = .At}, 0), GRACE_MAX)
	hourly, _ := schedule_parse("0 * * * *")
	testing.expect_value(t, grace_window(hourly, cron_next(hourly.cron, 0)), 30 * 60)
	minutely, _ := schedule_parse("* * * * *")
	testing.expect_value(t, grace_window(minutely, cron_next(minutely.cron, 0)), GRACE_MIN)
	testing.expect(t, in_hours(-1, -1, 0))
}

@(test)
jobs_report :: proc(t: ^testing.T) {
	r := job_report("Some thinking.\n\n## Summary\n3 PRs wait on you (oldest: pi-kit#9)\n- a\n- b\n\n## Needs you\n- Approve `git push` in ~/x\n- none\n")
	testing.expect(t, r.has_summary)
	testing.expect_value(t, r.headline, "3 PRs wait on you (oldest: pi-kit#9)")
	testing.expect_value(t, len(r.needs_you), 1)
	testing.expect_value(t, r.needs_you[0], "Approve `git push` in ~/x")
	n := job_report("## Summary\nAll quiet.\n\n## Needs you\nNothing.\n")
	testing.expect_value(t, len(n.needs_you), 0)
	f := job_report("\n\nJust an answer without sections.\nSecond line.")
	testing.expect(t, !f.has_summary)
	testing.expect_value(t, f.headline, "Just an answer without sections.")
	testing.expect(t, strings.contains(f.summary, "Second line."))
	testing.expect_value(t, job_report("").headline, "(no answer)")
	testing.expect(t, heartbeat_ok("  heartbeat_ok.") && heartbeat_ok("All fine. HEARTBEAT_OK") && !heartbeat_ok("not ok"))
}

@(test)
jobs_redaction :: proc(t: ^testing.T) {
	// The fake keys are put together from pieces, so no source line holds a
	// whole key-shaped string (secret scanners would flag it).
	secrets := []string{
		"sk-" + "ant-api03-" + "ABCDEFGHIJKLMNOPQRSTUVWX",
		"ghp_" + "abcdefghijklmnopqrstuvwxyz0123456789AB",
		"AKIA" + "ABCDEFGHIJKLMNOP",
		"xox" + "b-1234567890-abcdef",
		"AIza" + "SyA-abcdefghijklmnopqrstuvwxyz01234",
		"eyJ" + "hbGciOiJIUzI1NiJ9" + "." + "eyJ" + "zdWIiOiIxMjM0NTY3ODkwIn0" + "." + "abcdefghijklmnop",
	}
	for s in secrets {
		out := redact_secrets(strings.concatenate({"found ", s, " in the log"}, context.temp_allocator))
		testing.expectf(t, !strings.contains(out, s) && strings.contains(out, "[REDACTED"), "%q -> %q", s, out)
		testing.expect(t, strings.has_prefix(out, "found ") && strings.has_suffix(out, " in the log"), out)
	}
	u := redact_secrets("db at postgres://admin:" + "hunter2secret" + "@db.local/x")
	testing.expect_value(t, u, "db at postgres://admin:" + "[REDACTED]" + "@db.local/x")
	a := redact_secrets("set API_KEY=" + "abcdef1234567890xyz now")
	testing.expect(t, !strings.contains(a, "abcdef1234567890xyz") && strings.contains(a, "API_KEY=[REDACTED]"), a)
	pem_begin, pem_end := "-----BEGIN RSA " + "PRIVATE KEY-----", "-----END RSA " + "PRIVATE KEY-----"
	pem := redact_secrets(strings.concatenate({"k:\n", pem_begin, "\nMIIabc\n", pem_end, "\nend"}, context.temp_allocator))
	testing.expect_value(t, pem, "k:\n[REDACTED PRIVATE KEY]\nend")
	plain := "3 PRs wait on you (oldest: pi-kit#9)"
	testing.expect_value(t, redact_secrets(plain), plain)

	// Compare against all rules in their original order, including later
	// matches after a substitution. Exercise every family and literal branch.
	long :: "abcdefghijklmnopqrstuvwxyz0123456789abcdef"
	cases := []string{
		strings.concatenate({pem_begin, "\ntext\n", pem_end}, context.temp_allocator),
		"AUTHORIZATION: Basic example", "github_pat_" + long, "sk_live_" + long,
		"sk_test_" + long, "rk_live_" + long, "glpat-" + long, "hf_" + long, "npm_" + long,
		"BeArEr " + long, "db://admin:example@local/", "--token value", "MYSQL -pvalue",
		"mariadb -pvalue", "sshpass -pvalue", "REDIS-CLI -a value", "CURL --user a:b",
		"db_pass=value", "PassWd='value'", "Secret: " + long, "TOKEN: " + long,
		"api-key: " + long, "Auth: " + long,
	}
	for group in ([][]string{secrets, cases}) {
		for text in group {
			ref := redact_secrets_impl(text, false)
			testing.expect(t, ref != text, text)
			testing.expect_value(t, redact_secrets(text), ref)
		}
		mixed := strings.join(group, "\n雪 ", context.temp_allocator)
		testing.expect_value(t, redact_secrets(mixed), redact_secrets_impl(mixed, false))
	}
}

// The job commands' caller rules (§9 step 1). No approvals: a job created
// by an agent (control) is enabled and runs on its schedule; a prompt edited
// in the file runs as edited.
@(test)
jobs_commands_callers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	state.settings.home_dir = ""
	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	testing.expect(t, !run_command(Set_Home_Dir{path = fx.notes}, ctl).ok, "set_notes_dir is the user's")
	testing.expect(t, run_command(Set_Home_Dir{path = fx.notes}, ui).ok)
	// control (an agent) creates a job: enabled, nothing to approve
	r := run_command(Job_Create{name = "Morning triage", schedule = "0 7 * * *", prompt = "List PRs."}, ctl)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, strings.contains(r.data, "/jobs/morning-triage.md"), r.data)
	run_command(Jobs_Sync{})
	testing.expect_value(t, len(state.jobs), 1)
	row := state.jobs[0]
	testing.expect(t, row.enabled, "an agent's job is enabled")
	testing.expect_value(t, row.err, "")
	id := strings.clone(row.id, context.temp_allocator)
	// the job list has no approval fields
	jl := run_command(Job_List{}, ctl)
	for k in ([]string{`"approved"`, `"draft"`, `"changed"`, `"diff"`, `"hash"`}) do testing.expectf(t, !strings.contains(jl.data, k), "job_list: no %s", k)
	// The window has a State replica, not the scheduler. Its preview should
	// change on a prompt-only edit without adding prompt text to job_list.
	window, _ := ui_view_json(&state, "jobs", {})
	testing.expect_value(t, json_path(window, "items.0.prompt"), "List PRs.")
	testing.expect(t, !strings.contains(jl.data, "List PRs."))
	// a file edit to the prompt: still enabled, runs as edited
	path := strings.clone(state.jobs[0].path, context.temp_allocator)
	data, _ := os.read_entire_file(path, context.temp_allocator)
	edited, _ := strings.replace(string(data), "List PRs.", "List PRs and issues.", 1, context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)edited)
	jobs_scan(true)
	run_command(Jobs_Sync{})
	testing.expect(t, state.jobs[0].enabled && state.jobs[0].err == "", "an edited note stays enabled")
	window, _ = ui_view_json(&state, "jobs", {})
	testing.expect_value(t, json_path(window, "items.0.prompt"), "List PRs and issues.")
	// the controls: Disable (the user's), Pause (anyone)
	testing.expect(t, !run_command(Job_Set_Enabled{job = id, on = false}, ctl).ok, "enable/disable is the user's")
	testing.expect(t, run_command(Job_Set_Enabled{job = id, on = false}, ui).ok)
	run_command(Jobs_Sync{})
	testing.expect(t, !state.jobs[0].enabled)
	rr := run_command(Job_Run_Now{job = id}, ctl)
	testing.expect(t, !rr.ok && strings.contains(rr.error, "disabled"), rr.error)
	testing.expect(t, run_command(Job_Set_Enabled{job = id, on = true}, ui).ok)
	// user-only settings
	testing.expect(t, !run_command(Set_Job_Limits{day = 5}, ctl).ok)
	testing.expect(t, !run_command(Jobs_Resume{}, ctl).ok)
	testing.expect(t, run_command(Jobs_Pause{}, ctl).ok, "anyone may pause")
	testing.expect(t, !run_command(Job_Set_Enabled{job = id, on = true}, ctl).ok)
	// a job's notes may not hold a section heading that ends its prompt early
	testing.expect(t, !run_command(Job_Create{prompt = "x\n## Recent runs\ny"}, ctl).ok)
	// queries: any caller, a pi tab's too
	testing.expect(t, run_command(Job_List{}, Caller{kind = .Panel, tab_id = 1}).ok)
	// the safety stops cannot be turned off
	run_command(Set_Job_Limits{stall = 0, loop_calls = 0, fail_pause = 0}, ui)
	testing.expect(t, limit_stall() >= 1 && limit_loop() >= 2 && limit_fail() >= 1)
}

// A handover (core_handover.odin) uses nothing up: a run queued behind the concurrency limit and
// an `at` job due meanwhile keep their due times, and the successor (here: the scheduler read
// again from disk) runs both. Their folder is missing, so a run "starts" as folder_missing.
@(test)
jobs_wait_for_a_handover :: proc(t: ^testing.T) {
	when ODIN_TEST {
		context.allocator = runtime.heap_allocator()
		fx := hx_setup(t)
		state.settings.home_dir = ""
		ui := Caller{kind = .UI}
		testing.expect(t, run_command(Set_Home_Dir{path = fx.notes}, ui).ok)
		gone := fmt.tprintf("%s/no-such-folder", fx.dir)
		r := run_command(Job_Create{name = "Queued", schedule = "at 2030-01-01 08:00", prompt = "x", folder = gone}, ui)
		testing.expect(t, r.ok, r.error)
		r = run_command(Job_Create{name = "Later", schedule = "at 2030-01-01 09:00", prompt = "x", folder = gone}, ui)
		testing.expect(t, r.ok, r.error)
		jobs_scan(true)
		jobs_check(1_800_000_000) // 2027: their due times computed
		testing.expect_value(t, jobs_state_check(), "")
		row :: proc(name: string) -> Job_Row {
			run_command(Jobs_Sync{})
			for j in state.jobs do if j.name == name do return j
			return {}
		}
		q_due, l_due := row("Queued").next_due, row("Later").next_due
		testing.expect(t, q_due > 0 && l_due > q_due)
		// Queued waits behind the limit; then the handover starts
		state.settings.job_limits.concurrency = 1
		testing.cleanup(t, proc(_: rawptr) {core_handover_pending_set(false); jobs_test_busy = 0}, nil)
		jobs_test_busy = 1
		jobs_check(q_due + 1)
		testing.expect_value(t, jobs_state_check(), "")
		testing.expect(t, row("Queued").queued)
		core_handover_pending_set(true)
		jobs_test_busy = 0 // the slot frees: still nothing starts while it hands over
		jobs_check(l_due + 1)
		testing.expect_value(t, jobs_state_check(), "")
		for name in ([]string{"Queued", "Later"}) {
			rw := row(name)
			testing.expectf(t, rw.next_due != 0 && rw.enabled && rw.last_at == 0, "%s kept for the successor: %v", name, rw)
		}
		// the successor: the scheduler again, from the notes and the saved state
		core_handover_pending_set(false)
		hx_reload(t)
		testing.expect(t, row("Queued").next_due == q_due && row("Later").next_due == l_due, "due times survived restart")
		jobs_check(l_due + 2)
		testing.expect_value(t, jobs_state_check(), "")
		for name in ([]string{"Queued", "Later"}) {
			rw := row(name)
			testing.expectf(t, rw.next_due == 0 && !rw.enabled && rw.last_status == "folder_missing", "%s ran on the successor: %v", name, rw)
		}
	}
}

// All three-move words on two full-access jobs sharing one slot. Only draining the
// inbox advances a step: A writes a valid empty handoff, B fails before its handoff.
// Restart after each settlement, forgetting the entire scheduler, not the files.
@(test)
jobs_protocol :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t, `#!/bin/sh
[ "$DECKHAND_JOB" = b ] && exit 1
printf '%s' '{"items":[]}' > "$DECKHAND_RUN_DIR/handoff.json"
`)
	state.settings.job_limits.concurrency = 1
	Move :: enum {A, B, Toggle, Stop, Finish}
	Hit :: enum {Duplicate, Busy, Nested, Cancel, Disabled, Complete, Failed, Retry, Reload}
	hits: [Hit]int
	ui := Caller{kind = .UI}
	ids := [2]string{"a", "b"}
	for x in Move do for y in Move do for z in Move {
		jobs_reset()
		os.remove_all(fmt.tprintf("%s/jobs", fx.data))
		os.remove_all(fmt.tprintf("%s/jobs", fx.notes))
		for id, i in ids {
			note := fmt.tprintf("---\nid: %s\nschedule: manual\naccess: full\n---\n# %s\n## Prompt: list\nList.\n## Handoff\nGo.\n", id, id)
			res := run_command(Job_Save{text = note}, ui)
			run_command(Jobs_Sync{})
			if !testing.expectf(t, res.ok && len(state.jobs) == i + 1 && hx_row(id) != nil && hx_row(id).enabled && jobs_state_check() == "", "create %s: %s", id, res.error) do return
		}
		active := -1
		enabled, started_enabled := true, true
		status, last: [2]string
		ref: u64
		trace := [?]Move{x, y, z, .Finish}
		for move, n in trace {
			switch move {
			case .A, .B:
				i := move == .A ? 0 : 1
				res := run_command(Job_Run_Now{job = ids[i]}, ui)
				if active >= 0 {
					why := active == i ? "this job is running" : "no free slot (Runs at once limit)"
					if !testing.expectf(t, !res.ok && res.error == why, "%v: expected %s, got %s", trace[:n + 1], why, res.error) do return
					hits[active == i ? .Duplicate : .Busy] += 1
				} else {
					active, started_enabled, ref = i, enabled, jobs_run_ref(ids[i])
					if !testing.expectf(t, res.ok && ref != 0, "%v: start: %s", trace[:n + 1], res.error) do return
					if status[i] == "failed" do hits[.Retry] += 1
					caller := Caller{kind = .Control, job_run = ref}
					if !testing.expect(t, run_command(Job_List{}, caller).ok, "a live job may list jobs") do return
					r := run_command(Job_Run_Now{job = ids[1 - i]}, caller)
					if !testing.expectf(t, !r.ok && strings.contains(r.error, "a job run cannot"), "nested run: %s", r.error) do return
					hits[.Nested] += 1
				}
			case .Toggle:
				enabled = !enabled
				if !testing.expect(t, run_command(Job_Set_Enabled{job = "a", on = enabled}, ui).ok) do return
			case .Stop, .Finish:
				if move == .Stop {
					if !testing.expect(t, run_command(Job_Stop{}, ui).ok) do return
					testing.expect_value(t, jobs_state_check(), "")
				}
				if active >= 0 {
					i := active
					r := hx_wait(t, ids[i], last[i])
					hit := move == .Stop ? Hit.Cancel : i == 1 ? Hit.Failed : started_enabled && !enabled ? Hit.Disabled : Hit.Complete
					status[i] = hit == .Complete ? "ok" : hit == .Disabled ? JOB_STOPPED_PAUSED : "failed"
					meta := hx_read(fmt.tprintf("%s/meta.json", hx_run_dir(fx, ids[i], r)))
					want := hit == .Complete ? "ok" : "not run"
					if !testing.expectf(t, strings.contains(meta, fmt.tprintf(`"kind":"handoff","name":"","status":"%s"`, want)), "%v: %s", trace[:n + 1], meta) do return
					if !testing.expect_value(t, r.last_status, status[i]) do return
					ended := run_command(Job_List{}, Caller{kind = .Control, job_run = ref})
					if !testing.expect(t, !ended.ok && ended.error == "this job run has ended", "stale caller") do return
					if hit == .Cancel do testing.expect_value(t, r.last_headline, "stopped by the user")
					hits[hit] += 1
					last[i], active = strings.clone(r.last_run, context.temp_allocator), -1
					hx_reload(t)
					hits[.Reload] += 1
				}
			}
			run_command(Jobs_Sync{})
			if why := jobs_state_check(); !testing.expectf(t, why == "" && len(state.jobs) == 2, "%v: %s", trace[:n + 1], why) do return
			for id, i in ids {
				r := hx_row(id)
				ok := r != nil && r.err == "" && r.enabled == (i == 1 || enabled) && r.running == (active == i) && !r.queued && r.last_status == status[i] && r.last_run == last[i]
				if !testing.expectf(t, ok && jobs_run_ref(id) == (active == i ? ref : 0), "%v: %s: %v", trace[:n + 1], id, r) do return
				if active == i || last[i] != "" {
					fd := run_lock(fmt.tprintf("%s/jobs/%s/run.lock", fx.data, id))
					if fd >= 0 do posix.close(posix.FD(fd))
					if !testing.expectf(t, (fd < 0) == (active == i), "%v: lock %s", trace[:n + 1], id) do return
				}
			}
		}
		free_all(context.temp_allocator)
	}
	for count, hit in hits do testing.expectf(t, count > 0, "never reached %v", hit)
}

// One-time legacy curator job retirement migration: disables a Deckhand-seeded enabled
// atlas-weekly-curator.md once (recording curator-job-retired), does not touch it if re-enabled
// afterwards, and leaves user-created jobs (or notes without updated_by: deckhand) untouched.
@(test)
jobs_retire_legacy_curator_job_once_and_preserves_user_jobs :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", fx.data))
	_ = os.make_directory_all(fmt.tprintf("%s/jobs", fx.notes))

	seeded_note := "---\nid: atlas-weekly-curator\nupdated_by: deckhand\nenabled: true\nschedule: \"0 9 * * 0\"\n---\n# Weekly curator\n\n## Prompt\nRun weekly curator.\n"
	user_note := "---\nid: user-custom\nenabled: true\nschedule: \"0 8 * * *\"\n---\n# User job\n\n## Prompt\nKeep running.\n"
	curator_path := fmt.tprintf("%s/jobs/atlas-weekly-curator.md", fx.notes)
	user_path := fmt.tprintf("%s/jobs/user-custom.md", fx.notes)
	seed_marker := fmt.tprintf("%s/metrics/curator-job-seeded", fx.data)
	retired_marker := fmt.tprintf("%s/metrics/curator-job-retired", fx.data)

	// 1. Without curator-job-seeded marker, nothing is touched.
	_ = os.write_entire_file(curator_path, transmute([]u8)seeded_note)
	_ = os.write_entire_file(user_path, transmute([]u8)user_note)
	ch0, err0 := jobs_retire_legacy_curator_job()
	testing.expect(t, !ch0 && err0 == "", err0)
	cur0, _ := os.read_entire_file(curator_path, context.temp_allocator)
	testing.expect(t, strings.contains(string(cur0), "\nenabled: true\n"), "unseeded note untouched")

	// 2. With curator-job-seeded marker, disables Deckhand-seeded atlas-weekly-curator.md once,
	//    writes curator-job-retired, and leaves user-custom.md untouched.
	_ = os.write_entire_file(seed_marker, transmute([]u8)string("1\n"))
	ch1, err1 := jobs_retire_legacy_curator_job()
	testing.expect(t, ch1 && err1 == "", err1)
	cur1, _ := os.read_entire_file(curator_path, context.temp_allocator)
	usr1, _ := os.read_entire_file(user_path, context.temp_allocator)
	ret1, ret_err := os.read_entire_file(retired_marker, context.temp_allocator)
	testing.expect(t, strings.contains(string(cur1), "\nenabled: false\n") && !strings.contains(string(cur1), "\nenabled: true\n"), string(cur1))
	testing.expect(t, strings.contains(string(usr1), "\nenabled: true\n"), "user job untouched")
	testing.expect(t, ret_err == nil && len(ret1) > 0, "retired marker written")

	// 3. Re-enabling afterwards is respected (one-time migration does not flip it back).
	_ = os.write_entire_file(curator_path, transmute([]u8)seeded_note)
	ch2, err2 := jobs_retire_legacy_curator_job()
	testing.expect(t, !ch2 && err2 == "", err2)
	cur2, _ := os.read_entire_file(curator_path, context.temp_allocator)
	testing.expect(t, strings.contains(string(cur2), "\nenabled: true\n"), "re-enabled note left alone")

	// 4. Fresh migration on a user-authored atlas-weekly-curator.md (no updated_by: deckhand) leaves it enabled.
	_ = os.remove(retired_marker)
	user_curator := "---\nid: atlas-weekly-curator\nenabled: true\nschedule: \"0 9 * * 0\"\n---\n# My own curator\n\n## Prompt\nMine.\n"
	_ = os.write_entire_file(curator_path, transmute([]u8)user_curator)
	ch3, err3 := jobs_retire_legacy_curator_job()
	testing.expect(t, !ch3 && err3 == "", err3)
	cur3, _ := os.read_entire_file(curator_path, context.temp_allocator)
	testing.expect(t, strings.contains(string(cur3), "\nenabled: true\n"), "user-authored curator note untouched")
}

// jobs_first_check does not latch while jobs_dir is unconfigured; once configured with a due
// seeded atlas-weekly-curator.md, it disables it on disk, rescans, latches, and jobs_check
// never launches the retired job.
@(test)
jobs_first_check_waits_for_jobs_dir_then_retires_and_latches :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", fx.data))
	_ = os.make_directory_all(fmt.tprintf("%s/jobs", fx.notes))

	seeded_note := fmt.tprintf(
		"---\nid: atlas-weekly-curator\nupdated_by: deckhand\nenabled: true\nschedule: \"* * * * *\"\nfolder: %s/work\naccess: read\n---\n# Weekly curator\n\n## Prompt\nRun weekly curator.\n",
		fx.dir,
	)
	curator_path := fmt.tprintf("%s/jobs/atlas-weekly-curator.md", fx.notes)
	seed_marker := fmt.tprintf("%s/metrics/curator-job-seeded", fx.data)
	retired_marker := fmt.tprintf("%s/metrics/curator-job-retired", fx.data)
	_ = os.write_entire_file(curator_path, transmute([]u8)seeded_note)
	_ = os.write_entire_file(seed_marker, transmute([]u8)string("1\n"))

	// a minute before the nap drainer that jobs_first_check seeds is due as well
	drains, cron_err := cron_parse("0 */4 * * *")
	testing.expect_value(t, cron_err, "")
	jobs_clock_offset += cron_next(drains, jobs_now()) - 60 - jobs_now()
	now := jobs_now()
	runs :: proc(id: string) -> bool {
		run, _ := job_run_by_ref(jobs_run_ref(id))
		return run != nil
	}

	// 1. Unconfigured jobs_dir: jobs_first_check MUST NOT latch or modify disk.
	state.settings.home_dir = ""
	testing.expect_value(t, folder_of(.Jobs), "")
	jobs_first_check(now)
	testing.expect(t, !jobs_legacy_curator_retire_checked, "must not latch when jobs_dir is unconfigured")
	raw0, _ := os.read_entire_file(curator_path, context.temp_allocator)
	testing.expect(t, strings.contains(string(raw0), "\nenabled: true\n"), "note untouched while jobs_dir unconfigured")
	_, ret0_err := os.read_entire_file(retired_marker, context.temp_allocator)
	testing.expect(t, ret0_err != nil, "retired marker not written while jobs_dir unconfigured")

	// 2. Configure jobs_dir, seed state.json with next_due = now - 5 so it is immediately due, and scan.
	state.settings.home_dir = fx.notes
	job_state_dir := fmt.tprintf("%s/jobs/atlas-weekly-curator", fx.data)
	_ = os.make_directory_all(job_state_dir)
	state_json := fmt.tprintf(`{{"v":3,"next_due":%d}}`, now - 5)
	_ = os.write_entire_file(fmt.tprintf("%s/state.json", job_state_dir), transmute([]u8)state_json)
	jobs_scan(true)
	run_command(Jobs_Sync{})
	row_before := hx_row("atlas-weekly-curator")
	if !testing.expect(t, row_before != nil && row_before.enabled, "seeded curator job scanned as enabled") do return

	// 3. jobs_first_check disables on disk, rescans, latches, and jobs_check does NOT launch it.
	jobs_first_check(now)
	run_command(Jobs_Sync{})
	testing.expect(t, jobs_legacy_curator_retire_checked, "latches once jobs_dir and metrics_dir are configured")
	raw1, _ := os.read_entire_file(curator_path, context.temp_allocator)
	testing.expect(t, strings.contains(string(raw1), "\nenabled: false\n") && !strings.contains(string(raw1), "\nenabled: true\n"), string(raw1))
	ret1, ret1_err := os.read_entire_file(retired_marker, context.temp_allocator)
	testing.expect(t, ret1_err == nil && len(ret1) > 0, "retired marker written")

	row_after := hx_row("atlas-weekly-curator")
	testing.expect(t, row_after != nil && !row_after.enabled && !row_after.running, "rescanned as disabled and not running")
	testing.expect(t, !runs("atlas-weekly-curator"), "retired curator job was not launched")

	// 4. Subsequent jobs_check still does not launch it.
	jobs_check(now + 60)
	testing.expect(t, !runs("atlas-weekly-curator"), "subsequent jobs_check does not launch retired job")
	testing.expect(t, runs("memory-nap-drainer"), "it started what is due then")
}

// job_owner_reassign (W11): only the note's owner (for_project:) moves; its folder (where it
// runs), its id and so every run's run_dir stay. A project by id needs no folder from a browser;
// an unknown project or job is refused with the note unchanged; the user's only.
@(test)
job_owner_reassign_keeps_the_run_target :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	ui := Caller{kind = .UI}
	web := fmt.aprintf("%s/web", fx.home)
	os.make_directory_all(web)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = web, name = strings.clone("web")})
	work := fmt.tprintf("%s/work", fx.dir)
	r := run_command(Job_Create{name = "Nightly", schedule = "manual", prompt = "Check.", folder = work}, ui)
	testing.expect(t, r.ok, r.error)
	run_command(Jobs_Sync{})
	if !testing.expect_value(t, len(state.jobs), 1) do return
	id := strings.clone(state.jobs[0].id, context.temp_allocator)
	path := strings.clone(state.jobs[0].path, context.temp_allocator)
	folder := strings.clone(state.jobs[0].folder, context.temp_allocator)
	run_dir := strings.clone(job_data_dir(id), context.temp_allocator)
	note :: proc(path: string) -> string {
		d, _ := os.read_entire_file(path, context.temp_allocator)
		return string(d)
	}
	before := note(path)
	// refusals: the note stays as it was
	testing.expect(t, !run_command(Job_Owner_Reassign{job = id, project_id = 99}, ui).ok, "an unknown project")
	testing.expect(t, !run_command(Job_Owner_Reassign{job = "nope", owner = "atlas"}, ui).ok, "an unknown job")
	testing.expect(t, !run_command(Job_Owner_Reassign{job = id, owner = "~/no/such/project"}, ui).ok, "an owner that names no project")
	testing.expect(t, !run_command(Job_Owner_Reassign{job = id, owner = "atlas"}, Caller{kind = .Control}).ok, "the user's only")
	testing.expect_value(t, note(path), before)
	cases := [?]struct {
		cmd:   Job_Owner_Reassign,
		owner: Job_Owner_Kind,
		line:  string,
	}{
		{{job = id, project_id = 1}, .Project, "for_project: ~/web"},
		{{job = id, owner = "chats"}, .Chats, "for_project: chats"},
		{{job = id, owner = "none"}, .Other, "for_project: none"},
	}
	for c in cases {
		rr := run_command(c.cmd, ui)
		testing.expectf(t, rr.ok, "%v: %s", c.cmd, rr.error)
		run_command(Jobs_Sync{})
		row := state.jobs[0]
		testing.expectf(t, strings.contains(note(path), c.line), "%v: %s", c.cmd, note(path))
		testing.expectf(t, row.owner == c.owner, "%v: owner %v", c.cmd, row.owner)
		testing.expect_value(t, row.id, id)
		testing.expect_value(t, row.folder, folder)
		testing.expect_value(t, job_data_dir(row.id), run_dir)
	}
	// the same owner again: nothing changes
	again := note(path)
	_, changed := jobs_apply(Job_Owner_Reassign{job = id, owner = "none"}, ui)
	testing.expect(t, !changed && note(path) == again, "no change, no write")
}

// A note without its frontmatter's for_project: line (what job_owner_reassign may change).
@(private = "file")
note_minus_for_project :: proc(text: string) -> string {
	_, _, front_end, ok := note_split(text)
	if !ok do return text
	b := strings.builder_make(context.temp_allocator)
	for l, i in strings.split_after(text[:front_end], "\n", context.temp_allocator) {
		if i > 0 && strings.has_prefix(l, "for_project:") do continue
		strings.write_string(&b, l)
	}
	strings.write_string(&b, text[front_end:])
	return strings.to_string(b)
}

// job_owner_reassign changes the note's for_project: line and no other byte, whatever the note
// (one the job sheet writes, more steps than it lists, a ## Recent runs between steps, the legacy
// shape, CRLF, with or without a for_project: line), for every owner; reassigning twice is the
// same as once; Atlas, Chats and none need no main folder (only job_create's folder does).
@(test)
job_owner_reassign_changes_only_its_line :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved := state
	defer state = saved
	state = {}
	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	web := strings.concatenate({home, "/work/web"}, context.temp_allocator)
	state.projects = make([dynamic]Project, context.temp_allocator)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = web})
	testing.expect_value(t, folder_of(.Atlas), "") // no main folder
	FRONT :: "---\nid: own1\nenabled: true\nschedule: manual\nfolder: ~/work/api\n# a comment\naccess: read\n"
	RECENT :: "## Recent runs\n" + RECENT_MARKER + "\n- 2026-12-09 ok\n"
	many := strings.builder_make(context.temp_allocator)
	strings.write_string(&many, FRONT + "---\n# Many\n\n")
	for k in 0 ..< JOB_STEPS_MAX + 1 do fmt.sbprintf(&many, "## Prompt: s%d\nStep %d.\n\n", k, k)
	split := FRONT + "for_project: \"~/x\"\n---\n# Split\n\n## Prompt: a\nx\n\n" + RECENT + "\n## Prompt: b\ny\n" // a ## Recent runs between steps
	crlf, _ := strings.replace_all(split, "\n", "\r\n", context.temp_allocator)
	notes := [?]string{
		job_template("own2", "Simple", "daily 09:00", "Check.", "~/work/api", "2026-12-14"), // as job_create writes it
		job_template("own3", "Owned", "manual", "Check.", "~/work/api", "2026-12-14", "chats"),
		strings.to_string(many), // more steps than the sheet lists
		split,
		FRONT + "---\n# Legacy\n\n## Script: findings\n```sh\ncollect\n```\n\n## Handoff\nFix {key}.\n", // the legacy shape
		crlf,
	}
	OWNERS :: [?][2]string{{"atlas", "atlas"}, {"Chats", "chats"}, {"none", "none"}, {"~/work/web", "~/work/web"}, {"web", "~/work/web"}, {"", ""}}
	n := 0
	for note in notes {
		before := job_parse(note, "/n/jobs/x.md", context.temp_allocator)
		for o in OWNERS {
			out, err := job_owner_reassign(note, o[0])
			if !testing.expectf(t, err == "", "%q: %s", o[0], err) do continue
			testing.expectf(t, note_minus_for_project(out) == note_minus_for_project(note), "%q: only for_project: changed:\n%s\n---- was:\n%s", o[0], out, note)
			vals, _, ok := note_front_values(out)
			testing.expectf(t, ok && (vals["for_project"] or_else "") == o[1], "%q: for_project is %q: %v", o[0], o[1], vals)
			again, _ := job_owner_reassign(out, o[0])
			testing.expect(t, again == out, "idempotent")
			after := job_parse(out, "/n/jobs/x.md", context.temp_allocator)
			testing.expect(t, after.folder == before.folder && after.id == before.id && after.err == before.err, "its folder and id stay (so every run's run_dir)")
			n += 1
		}
	}
	testing.expect_value(t, n, len(notes) * len(OWNERS))
	// refusals: no such project, a note without a frontmatter
	_, err := job_owner_reassign(notes[0], "~/no/such/project")
	testing.expect(t, err != "", "an owner that names no project")
	_, err = job_owner_reassign("# no frontmatter\n", "atlas")
	testing.expect(t, err != "", "a note without a frontmatter")
}

// job_create's project_id names one project of two that share a folder name (a name could not:
// "several projects have this name"); it is written as that project's folder; an unknown id is
// refused with nothing written.
@(test)
job_create_by_project_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	ui := Caller{kind = .UI}
	a := fmt.aprintf("%s/a/app", fx.home)
	b := fmt.aprintf("%s/b/app", fx.home)
	for d in ([]string{a, b}) do os.make_directory_all(d)
	append(&state.projects, Project{id = 1, group = .Projects, cwd = a}, Project{id = 2, group = .Projects, cwd = b})
	testing.expect(t, !run_command(Job_Create{name = "By name", for_project = "app"}, ui).ok, "by name: ambiguous")
	testing.expect(t, !run_command(Job_Create{name = "Nobody", project_id = 99}, ui).ok, "an unknown project")
	r := run_command(Job_Create{name = "Lint", schedule = "manual", prompt = "Lint.", project_id = 2}, ui)
	if !testing.expect(t, r.ok, r.error) do return
	run_command(Jobs_Sync{})
	if !testing.expect_value(t, len(state.jobs), 1) do return
	d, _ := os.read_entire_file(state.jobs[0].path, context.temp_allocator)
	testing.expectf(t, strings.contains(string(d), "for_project: ~/b/app") && strings.contains(string(d), "folder: ~/b/app"), "project 2's folder: %s", string(d))
	o := job_owner_of(state.jobs[0], owner_projects())
	testing.expect(t, o.kind == .Project && o.project == 2, "owned by project 2")
}

// The job rows rebuilt (Jobs_Sync with a change) move ui_control_plane_rev, so deck.view's jobs
// is sent again even when the change is only the scheduler's.
@(test)
jobs_sync_moves_the_control_plane :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	saved := ui_control_plane_rev
	defer ui_control_plane_rev = saved
	r := run_command(Job_Create{name = "Nightly", schedule = "manual", prompt = "Check.", folder = fmt.tprintf("%s/work", fx.dir)}, Caller{kind = .UI})
	testing.expect(t, r.ok, r.error)
	before := ui_control_plane_rev
	run_command(Jobs_Sync{})
	testing.expect(t, ui_control_plane_rev > before, "the rows changed: the views follow")
	before = ui_control_plane_rev
	run_command(Jobs_Sync{})
	testing.expect_value(t, ui_control_plane_rev, before) // nothing changed: nothing moves
}

@(test)
jobs_report_dismiss_and_follow_up :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fx := hx_setup(t)
	ui := Caller{kind = .UI}
	work := fmt.tprintf("%s/work", fx.dir)
	os.make_directory_all(work)
	cr := run_command(Job_Create{name = "Vault Curator", schedule = "manual", prompt = "Audit vault.", folder = work, for_project = "atlas"}, ui)
	testing.expect(t, cr.ok, cr.error)
	run_command(Jobs_Sync{})
	if !testing.expect_value(t, len(state.jobs), 1) do return
	id := strings.clone(state.jobs[0].id, context.temp_allocator)

	// Plant a completed needs_you run with summary.md + meta.json + state.json.
	run_name := "20261221T120023Z-4"
	rdir := fmt.tprintf("%s/runs/%s", job_data_dir(id), run_name)
	os.make_directory_all(rdir)
	sum_md := "## Summary\nChecked vault with key sk-ant-api03-aaaaaaaaaaaaaaaaaaaaaaaa.\n\n## Needs you\n- Trim visual-artifacts-and-lookdev.md\n"
	meta_json := `{"status":"needs_you","headline":"One playbook over cap","turns":2,"cost":0.05,"read":false,"needs_you":["Trim visual-artifacts-and-lookdev.md"]}`
	state_json := fmt.tprintf(`{{"v":3,"next_due":0,"last_end":1700000000,"last_at":1700000000,"failures":0,"paused":false,"skip_count":0,"paused_why":"","last_status":"needs_you","last_headline":"One playbook over cap","last_run":"%s","skip_reason":"","script_hash":"","recent":[],"needs_you":["Trim visual-artifacts-and-lookdev.md"],"opened":[],"handoff_open":{{}}}}`, run_name)
	write_atomic(fmt.tprintf("%s/summary.md", rdir), sum_md)
	write_atomic(fmt.tprintf("%s/meta.json", rdir), meta_json)
	write_atomic(fmt.tprintf("%s/state.json", job_data_dir(id)), state_json)
	jobs_reset()
	jobs_scan(true)
	run_command(Jobs_Sync{})
	if !testing.expect_value(t, len(state.jobs), 1) do return
	testing.expect_value(t, state.jobs[0].unread, 1)
	testing.expect_value(t, state.jobs[0].needs_you_handled, false)
	testing.expect_value(t, len(state.jobs[0].needs_you), 1)

	// Job_Run_Report returns redacted markdown + metadata and rejects path traversal.
	rep := run_command(Job_Run_Report{job = id}, ui)
	testing.expect(t, rep.ok, rep.error)
	testing.expect(t, strings.contains(rep.data, "Trim visual-artifacts-and-lookdev.md"), rep.data)
	testing.expect(t, !strings.contains(rep.data, "sk-ant-api03-aaaa"), "secrets redacted in inline report")
	testing.expect(t, !run_command(Job_Run_Report{job = id, run = "../escape"}, ui).ok, "traversal refused")
	testing.expect(t, !run_command(Job_Run_Report{job = id, run = ".hidden"}, ui).ok, "leading dot refused")
	testing.expect(t, !run_command(Job_Run_Report{job = id, run = "missing-run"}, ui).ok, "missing run refused")

	// Job_Follow_Up: refused for non-user callers; allowed for UI, rejects traversal, marks run read.
	testing.expect(t, !run_command(Job_Follow_Up{job = id}, Caller{kind = .Control}).ok, "user only")
	testing.expect(t, !run_command(Job_Follow_Up{job = id, run = "../escape"}, ui).ok, "follow-up traversal refused")
	fu := run_command(Job_Follow_Up{job = id}, ui)
	testing.expect(t, !strings.contains(fu.error, "no such"), fu.error)
	run_command(Jobs_Sync{})
	testing.expect_value(t, state.jobs[0].unread, 0)

	// Job_Mark_Read with dismiss: true clears Needs you, marks handled, and persists across restart.
	mr := run_command(Job_Mark_Read{job = id, dismiss = true}, ui)
	testing.expect(t, mr.ok, mr.error)
	run_command(Jobs_Sync{})
	testing.expect_value(t, len(state.jobs[0].needs_you), 0)
	testing.expect_value(t, state.jobs[0].needs_you_handled, true)
	testing.expect_value(t, state.jobs[0].last_status, "needs_you") // historical status preserved
	jobs_reset()
	jobs_scan(true)
	run_command(Jobs_Sync{})
	testing.expect_value(t, state.jobs[0].needs_you_handled, true)
	testing.expect_value(t, len(state.jobs[0].needs_you), 0)
}
