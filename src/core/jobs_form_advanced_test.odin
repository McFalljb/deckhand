package core

// The job sheet's Advanced fields (PR 6): enabled, touches, worktree and the ## Script block round
// trip through job_form_new_note / job_note_apply_form / job_form_from_note; a new job is always
// written enabled: true; a note without an enabled line reads as disabled (as job_parse); the web
// form (Job_Draft), which does not show these fields, keeps them as the note has them.

import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:testing"

@(test)
jobs_form_advanced_fields_round_trip :: proc(t: ^testing.T) {
	f := Job_Form{name = "Nightly", for_project = "~/code/api", folder = "~/code/api", schedule = "manual", prompt = "Run the suite.", access = "read", notify = "always", touches = "src/, docs/", worktree = "false", check = "make test"}
	text, err := job_form_new_note(f, "adv123", "2026-12-01")
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(text, "\nenabled: true\n"), text)
	testing.expect(t, strings.contains(text, "\ntouches: [src/, docs/]\n"), text)
	testing.expect(t, strings.contains(text, "\nworktree: false\n"), text)
	testing.expect(t, strings.contains(text, "## Script\n```sh\nmake test\n```"), text)
	d := job_parse(text, "/n/jobs/adv.md", context.temp_allocator)
	testing.expect_value(t, d.err, "")
	testing.expect(t, d.enabled, "a new job runs")
	testing.expect_value(t, d.script, "make test")
	testing.expect_value(t, len(d.touches), 2)

	g, gerr := job_form_from_note(text)
	testing.expect_value(t, gerr, "")
	testing.expect_value(t, g, f)
	again, _ := job_note_apply_form(text, g)
	testing.expect_value(t, again, text) // nothing changed: nothing rewritten

	// disable, then enable again
	g.disabled = true
	off, oerr := job_note_apply_form(text, g)
	testing.expect_value(t, oerr, "")
	testing.expect(t, strings.contains(off, "\nenabled: false\n"), off)
	testing.expect(t, !job_parse(off, "/n/jobs/adv.md", context.temp_allocator).enabled, "disabled")
	h, _ := job_form_from_note(off)
	testing.expect(t, h.disabled, "reads back disabled")
	h.disabled = false
	on, _ := job_note_apply_form(off, h)
	testing.expect(t, strings.contains(on, "\nenabled: true\n"), on)

	// clearing the script drops the ## Script block; changing touches rewrites the list
	h.check = ""
	h.touches = "lib/"
	cleared, cerr := job_note_apply_form(on, h)
	testing.expect_value(t, cerr, "")
	testing.expect(t, !strings.contains(cleared, "## Script"), cleared)
	testing.expect(t, strings.contains(cleared, "\ntouches: [lib/]\n"), cleared)
	testing.expect(t, strings.contains(cleared, "## Recent runs"), "the runs section stays")

	// a check holding a fence line is refused
	bad := h
	bad.check = "```\nrm -rf /\n```"
	_, berr := job_note_apply_form(on, bad)
	testing.expect(t, berr != "", "fence lines in the check")
}

@(test)
jobs_form_missing_enabled_reads_disabled :: proc(t: ^testing.T) {
	note := "---\nid: n1\nschedule: manual\nsummary: No line\n---\n# No line\n\n## Prompt\nhi\n"
	testing.expect(t, !job_parse(note, "/n/jobs/n1.md", context.temp_allocator).enabled, "job_parse: no enabled line = disabled")
	f, err := job_form_from_note(note)
	testing.expect_value(t, err, "")
	testing.expect(t, f.disabled, "the form shows what runs: disabled")
	same, _ := job_note_apply_form(note, f, check = false)
	testing.expect(t, !strings.contains(same, "enabled:"), same) // left as it was
	f.disabled = false
	on, _ := job_note_apply_form(note, f, check = false)
	testing.expect(t, strings.contains(on, "\nenabled: true\n"), on)
}

@(test)
jobs_draft_write_keeps_fields_it_does_not_show :: proc(t: ^testing.T) {
	base := "---\ntype: job\nid: w1\nenabled: false\nschedule: manual\nfolder: ~\naccess: read\nnotify: always\ntouches: [src/]\nworktree: false\nsummary: Web\n---\n# Web\n\n## Prompt\nold\n\n## Check\n```sh\nmake lint\n```\n\n## Recent runs\n"
	r := job_draft_apply(Job_Draft{op = "write", base = base, path = "/n/jobs/w1.md", name = "Web", preset = "manual", prompt = "new", access = "read", notify = "always", folder = "~"})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, strings.contains(r.data, `enabled: false`), r.data)
	testing.expect(t, strings.contains(r.data, `touches: [src/]`), r.data)
	testing.expect(t, strings.contains(r.data, `worktree: false`), r.data)
	testing.expect(t, strings.contains(r.data, "make lint"), r.data)
	testing.expect(t, strings.contains(r.data, "new"), r.data)
}

// PR 6 review (data): a touches item holding a comma keeps its boundaries. The sheet shows it
// quoted ("src/foo,bar", docs/), an untouched list is never rewritten (even by another field's
// edit), and editing the text round-trips back to the same two items.
@(test)
jobs_form_touches_with_commas_round_trip :: proc(t: ^testing.T) {
	note := "---\ntype: job\nid: tch123\nenabled: true\nschedule: manual\nfolder: ~\nfor_project: none\naccess: read\nnotify: always\ntouches: [\"src/foo,bar\", docs/]\nsummary: Commas\n---\n\n# Commas\n\n## Prompt\n\nCheck.\n"
	d0 := job_parse(note, "/n/jobs/tch.md", context.temp_allocator)
	testing.expect_value(t, d0.err, "")
	if !testing.expect_value(t, len(d0.touches), 2) do return
	f, ferr := job_form_from_note(note)
	testing.expect_value(t, ferr, "")
	testing.expect_value(t, f.touches, `"src/foo,bar", docs/`)
	same, _ := job_note_apply_form(note, f) // (the writer tidies the prompt's blank lines once)
	testing.expect(t, strings.contains(same, "\ntouches: [\"src/foo,bar\", docs/]\n"), same)
	again, _ := job_note_apply_form(same, f)
	testing.expect_value(t, again, same) // nothing changed: nothing rewritten
	f.prompt = "Check again." // another field's edit keeps the list's line as it was
	other, oerr := job_note_apply_form(note, f)
	testing.expect_value(t, oerr, "")
	testing.expect(t, strings.contains(other, "\ntouches: [\"src/foo,bar\", docs/]\n"), other)
	d1 := job_parse(other, "/n/jobs/tch.md", context.temp_allocator)
	if testing.expect_value(t, len(d1.touches), 2) {
		testing.expect_value(t, d1.touches[0], "src/foo,bar")
		testing.expect_value(t, d1.touches[1], "docs/")
	}
	// an edit to the list writes each item once, the comma kept inside its item
	f.touches = `"src/foo,bar", docs/, lib/`
	edited, eerr := job_note_apply_form(note, f)
	testing.expect_value(t, eerr, "")
	d2 := job_parse(edited, "/n/jobs/tch.md", context.temp_allocator)
	if testing.expect_value(t, len(d2.touches), 3) {
		testing.expect_value(t, d2.touches[0], "src/foo,bar")
		testing.expect_value(t, d2.touches[2], "lib/")
	}
	g, _ := job_form_from_note(edited)
	testing.expect_value(t, g.touches, `"src/foo,bar", docs/, lib/`)
}

// PR E: the sheet's Script and Handoff fields (script_timeout, script_env, ## Handoff,
// max_sessions, handoff_model) round trip; a job with a script and no prompt gets no empty
// ## Prompt; editing one field rewrites only its line or section, never the note's other content
// or its order; clearing one drops it.
@(test)
jobs_form_script_and_handoff_round_trip :: proc(t: ^testing.T) {
	f := Job_Form{name = "Sweep", for_project = "none", folder = "~", schedule = "manual", access = "read", notify = "always", check = "collect --json", script_timeout = "2m", script_env = "WIZ_CLIENT_ID, WIZ_CLIENT_SECRET", handoff = "Fix {key} in {folder}: {item_file}.", max_sessions = "3", handoff_model = "openai/gpt-5:high"}
	text, err := job_form_new_note(f, "sw1234", "2026-12-10")
	testing.expect_value(t, err, "")
	for want in ([]string{"\nscript_timeout: 2m\n", "\nscript_env: [WIZ_CLIENT_ID, WIZ_CLIENT_SECRET]\n", "\nmax_sessions: 3\n", "\nhandoff_model: \"openai/gpt-5:high\"\n", "## Script\n```sh\ncollect --json\n```\n\n## Handoff\nFix {key} in {folder}: {item_file}.\n"}) do testing.expectf(t, strings.contains(text, want), "%q in: %s", want, text)
	d := job_parse(text, "/n/jobs/sw.md", context.temp_allocator)
	testing.expect_value(t, d.err, "")
	testing.expect_value(t, len(d.warnings), 0)
	testing.expect(t, d.script_timeout == 120 && len(d.script_env) == 2 && d.max_sessions == 3 && d.handoff_model == "openai/gpt-5:high" && d.handoff == "Fix {key} in {folder}: {item_file}.", "parsed")
	g, gerr := job_form_from_note(text)
	testing.expect_value(t, gerr, "")
	testing.expect_value(t, g, f)
	again, _ := job_note_apply_form(text, g)
	testing.expect_value(t, again, text) // nothing changed: nothing rewritten

	// a hand-written note: its comments, unknown-to-the-form lines, list spacing and sections stay
	note := "---\nid: h9\nenabled: true\nschedule: manual\n# the sweep's own comment\naccess: read\nnotify: always\nscript_env: [ A_TOKEN,B_TOKEN ]\nrun_agent: always\nmax_sessions: 2\nsummary: Mine\n---\n# Mine\n\nIntro line.\n\n## Script\n```sh\nlist\n```\n\n## Handoff\nOld {key}.\n\nSecond paragraph.\n\n## Recent runs\n" + RECENT_MARKER + "\n- 2026-12-09 ok\n"
	h, herr := job_form_from_note(note)
	testing.expect_value(t, herr, "")
	testing.expect_value(t, h.script_env, "A_TOKEN, B_TOKEN")
	testing.expect_value(t, h.handoff, "Old {key}.\n\nSecond paragraph.")
	same, _ := job_note_apply_form(note, h)
	testing.expect_value(t, same, note)
	h.handoff = "New {key}."
	h.max_sessions = "7"
	ed, eerr := job_note_apply_form(note, h)
	testing.expect_value(t, eerr, "")
	want := "---\nid: h9\nenabled: true\nschedule: manual\n# the sweep's own comment\naccess: read\nnotify: always\nscript_env: [ A_TOKEN,B_TOKEN ]\nrun_agent: always\nmax_sessions: 7\nsummary: Mine\n---\n# Mine\n\nIntro line.\n\n## Script\n```sh\nlist\n```\n\n## Handoff\nNew {key}.\n\n## Recent runs\n" + RECENT_MARKER + "\n- 2026-12-09 ok\n"
	testing.expect_value(t, ed, want)
	// cleared: the section and the lines go, the rest stays
	h.handoff, h.max_sessions, h.script_env = "", "", ""
	cl, _ := job_note_apply_form(note, h)
	testing.expect(t, !strings.contains(cl, "## Handoff") && !strings.contains(cl, "max_sessions") && !strings.contains(cl, "script_env"), cl)
	testing.expect(t, strings.contains(cl, "# the sweep's own comment\naccess: read\nnotify: always\nrun_agent: always\nsummary: Mine\n") && strings.contains(cl, "```\n\n## Recent runs\n"), cl)
	testing.expect_value(t, job_parse(cl, "/n/jobs/h9.md", context.temp_allocator).err, "")
	// a new section goes before ## Recent runs
	plain := "---\nid: p1\nenabled: true\nschedule: manual\naccess: read\nnotify: always\nsummary: P\n---\n# P\n\n## Script\n```sh\nlist\n```\n\n## Recent runs\n" + RECENT_MARKER + "\n"
	p, _ := job_form_from_note(plain)
	p.handoff = "Go {key}."
	pn, _ := job_note_apply_form(plain, p)
	testing.expect(t, strings.contains(pn, "# P\n\n## Script\n```sh\nlist\n```\n\n## Handoff\nGo {key}.\n\n## Recent runs\n"), pn) // and no empty ## Prompt is added
	// what the form refuses itself; what the parser says (the sheet shows both)
	bad := f
	bad.handoff = "a\n## Prompt\nb"
	_, berr := job_note_apply_form(text, bad)
	testing.expect(t, strings.has_prefix(berr, "Handoff: "), berr)
	bad = f
	bad.script_env = "A]B"
	_, berr = job_note_apply_form(text, bad)
	testing.expect(t, strings.has_prefix(berr, "Script env: "), berr)
	pr := f
	pr.prompt = "List them into handoff.json."
	pt, _ := job_note_apply_form(text, pr) // read access: the parser refuses a handoff with a prompt
	testing.expect(t, strings.contains(job_parse(pt, "/n/jobs/sw.md", context.temp_allocator).err, "access: full"), "handoff + prompt + read")
	nos := f
	nos.check = ""
	nos.prompt = ""
	_, nerr := job_note_apply_form(text, nos)
	testing.expect(t, nerr != "", "neither script nor prompt")
	ms := f
	ms.max_sessions = "21"
	mt, _ := job_note_apply_form(text, ms)
	testing.expect(t, strings.contains(job_parse(mt, "/n/jobs/sw.md", context.temp_allocator).err, "max_sessions"), "max_sessions 21")
}

// PR E: the browser's sheet (job_draft) carries the Script and Handoff fields: not sent, the
// note's own stay; sent, they are written; read back in the form; the parser's refusal is the
// preview's err; the wire's log never holds them.
@(test)
jobs_draft_script_and_handoff_fields :: proc(t: ^testing.T) {
	str :: proc(data, k: string) -> string {
		v, _ := json.parse_string(data, allocator = context.temp_allocator)
		o, _ := v.(json.Object)
		s, _ := o[k].(json.String)
		return string(s)
	}
	base := "---\ntype: job\nid: w2\nenabled: true\nschedule: manual\nfolder: ~\naccess: read\nnotify: always\nscript_env: [A_TOKEN]\nmax_sessions: 2\nsummary: Web\n---\n# Web\n\n## Script\n```sh\nlist\n```\n\n## Handoff\nFix {key}.\n\n## Recent runs\n"
	w := Job_Draft{op = "write", base = base, path = "/n/jobs/w2.md", name = "Web", preset = "manual", access = "read", notify = "always", folder = "~"}
	r := job_draft_apply(w)
	testing.expect(t, r.ok, r.error)
	kept := str(r.data, "text")
	testing.expect_value(t, str(r.data, "err"), "")
	testing.expect(t, strings.contains(kept, "script_env: [A_TOKEN]\nmax_sessions: 2\n") && strings.contains(kept, "## Handoff\nFix {key}.\n"), kept)
	// sent: written
	w.handoff, w.max_sessions, w.handoff_model, w.script_env, w.script_timeout = "Fix {key} in {folder}.", "4", "openai/gpt-5", "A_TOKEN, B_TOKEN", "90s"
	r = job_draft_apply(w)
	text := str(r.data, "text")
	testing.expect_value(t, str(r.data, "err"), "")
	for want in ([]string{"script_env: [A_TOKEN, B_TOKEN]\n", "max_sessions: 4\n", "handoff_model: openai/gpt-5\n", "script_timeout: 90s\n", "## Handoff\nFix {key} in {folder}.\n\n## Recent runs"}) do testing.expectf(t, strings.contains(text, want), "%q in: %s", want, text)
	// read back into the form
	rd := job_draft_apply(Job_Draft{op = "read", text = text, path = "/n/jobs/w2.md"})
	v, _ := json.parse_string(rd.data, allocator = context.temp_allocator)
	o, _ := v.(json.Object)
	form, _ := o["form"].(json.Object)
	for kv in ([][2]string{{"handoff", "Fix {key} in {folder}."}, {"max_sessions", "4"}, {"handoff_model", "openai/gpt-5"}, {"script_env", "A_TOKEN, B_TOKEN"}, {"script_timeout", "90s"}}) {
		got, _ := form[kv[0]].(json.String)
		testing.expectf(t, string(got) == kv[1], "%s: %q", kv[0], string(got))
	}
	// the parser's refusals are the preview's err (as the window's sheet shows them)
	bad := w
	bad.max_sessions = "21"
	testing.expect(t, strings.contains(str(job_draft_apply(bad).data, "err"), "max_sessions"), "max_sessions 21")
	bad = w
	bad.prompt = "List them."
	testing.expect(t, strings.contains(str(job_draft_apply(bad).data, "err"), "access: full"), "handoff + prompt + read")
	bad = w
	bad.handoff = "x\n## Script\ny"
	testing.expect(t, strings.has_prefix(str(job_draft_apply(bad).data, "err"), "Handoff: "), "a heading in the handoff")
	bad = w
	bad.script_env = "A]B"
	testing.expect_value(t, str(job_draft_apply(bad).data, "err"), "Script env: variable names, comma-separated")
	// the wire: optional, and never in the redacted log
	cmd, perr := parse_command(`{"type":"job_draft","op":"write","handoff":"SECRET-HANDOFF","script_env":"SECRET_ENV","handoff_model":"x/y","max_sessions":"3","script_timeout":"1m"}`, context.temp_allocator)
	jd, is := cmd.(Job_Draft)
	if testing.expect(t, perr == "" && is, perr) {
		ho, has := jd.handoff.?
		testing.expect(t, has && ho == "SECRET-HANDOFF", "parsed")
		red := command_json(cmd, redact = true)
		testing.expect(t, !strings.contains(red, "SECRET-HANDOFF") && !strings.contains(red, "SECRET_ENV"), red)
	}
}

// PR E review round 1: a new script-only job gets no empty ## Prompt (and an empty one goes when
// the prompt stays empty); an empty ## Handoff heading goes when the field is empty; a note with
// two of a section the form edits stays a note and says why (window and browser); a CRLF note and
// a ## Handoff after ## Recent runs round-trip and are edited in place.
@(test)
jobs_form_sections_in_place :: proc(t: ^testing.T) {
	FRONT :: "---\nid: s1\nenabled: true\nschedule: manual\naccess: read\nnotify: always\nsummary: S\n---\n# S\n\n"
	SCRIPT :: "## Script\n```sh\nlist\n```\n\n"
	RECENT :: "## Recent runs\n" + RECENT_MARKER + "\n"
	// a new job with only a script
	f := Job_Form{name = "Only a script", for_project = "none", folder = "~", schedule = "manual", access = "read", notify = "always", check = "list"}
	text, err := job_form_new_note(f, "os1234", "2026-12-10")
	testing.expect_value(t, err, "")
	testing.expectf(t, !strings.contains(text, "## Prompt"), "no empty ## Prompt: %s", text)
	testing.expect(t, strings.contains(text, "# Only a script\n\n" + SCRIPT + RECENT), text)
	testing.expect_value(t, job_parse(text, "/n/jobs/os.md", context.temp_allocator).err, "")
	// an empty ## Prompt, the prompt still empty: it goes
	ep := FRONT + "## Prompt\n\n" + SCRIPT + RECENT
	g, gerr := job_form_from_note(ep)
	testing.expect_value(t, gerr, "")
	en, _ := job_note_apply_form(ep, g)
	testing.expect_value(t, en, FRONT + SCRIPT + RECENT)

	// an empty ## Handoff heading, the field empty: it goes (before ## Recent runs, and at the end)
	for n in ([][2]string{{FRONT + SCRIPT + "## Handoff\n\n" + RECENT, FRONT + SCRIPT + RECENT}, {FRONT + SCRIPT + "## Handoff\n", FRONT + "## Script\n```sh\nlist\n```\n"}}) {
		h, herr := job_form_from_note(n[0])
		testing.expect(t, herr == "" && h.handoff == "", herr)
		hn, _ := job_note_apply_form(n[0], h)
		testing.expect_value(t, hn, n[1])
	}

	// two of a section the form edits: a note, and why
	read_err :: proc(text: string) -> string {
		r := job_draft_apply(Job_Draft{op = "read", text = text, path = "/n/jobs/s1.md"})
		v, _ := json.parse_string(r.data, allocator = context.temp_allocator)
		o, _ := v.(json.Object)
		e, _ := o["form_err"].(json.String)
		return string(e)
	}
	for d in ([][2]string{{FRONT + SCRIPT + "## Handoff\nA.\n\n## Handoff\nB.\n", "## Handoff"}, {FRONT + SCRIPT + "## Check\n```sh\nother\n```\n", "## Script"}}) {
		_, derr := job_form_from_note(d[0])
		testing.expect_value(t, derr, fmt.tprintf("it has two %s sections", d[1]))
		testing.expect_value(t, read_err(d[0]), fmt.tprintf("Stays a note: it has two %s sections", d[1]))
	}
	// steps in order (two of a kind, a Follow-up, a name): the form has no fields for them yet
	for d in ([][2]string{
		{FRONT + "## Prompt\nA.\n\n## prompt\nB.\n", "this job has 2 steps"},
		{FRONT + SCRIPT + "## Prompt\nA.\n\n## Follow-up\nB.\n", "this job has 3 steps"},
		{FRONT + "## Script: list\n```sh\nls\n```\n\n## Prompt\nRead {list}.\n", "this job names its steps"},
		{FRONT + "## Prompt: ask\nA.\n", "this job names its step"},
	}) {
		_, derr := job_form_from_note(d[0])
		testing.expect_value(t, derr, fmt.tprintf("%s: edit it in the note", d[1]))
		testing.expect_value(t, read_err(d[0]), fmt.tprintf("Stays a note: %s: edit it in the note", d[1]))
	}
	// a heading that is not a step's (## Prompts, ## Script: two words) is the prompt's text, as
	// before steps: the form reads the note
	nm, nerr := job_form_from_note(FRONT + "## Prompt\nAnswer with:\n## Prompts\n## Script: what to run\n")
	testing.expect_value(t, nerr, "")
	testing.expect_value(t, nm.prompt, "Answer with:\n## Prompts\n## Script: what to run")

	// CRLF, with a Handoff: unchanged stays byte for byte; an edit keeps CRLF
	lf := FRONT + SCRIPT + "## Handoff\nOld {key}.\n\n" + RECENT + "- 2026-12-09 ok\n"
	crlf, _ := strings.replace_all(lf, "\n", "\r\n", context.temp_allocator)
	c, cerr := job_form_from_note(crlf)
	testing.expect(t, cerr == "" && c.handoff == "Old {key}.", c.handoff)
	same, _ := job_note_apply_form(crlf, c)
	testing.expect_value(t, same, crlf)
	c.handoff = "New {key}.\nLine two."
	ce, _ := job_note_apply_form(crlf, c)
	want, _ := strings.replace_all(FRONT + SCRIPT + "## Handoff\nNew {key}.\nLine two.\n\n" + RECENT + "- 2026-12-09 ok\n", "\n", "\r\n", context.temp_allocator)
	testing.expect_value(t, ce, want)

	// a ## Handoff after ## Recent runs: it stays there, edited in place
	after := FRONT + SCRIPT + RECENT + "- 2026-12-09 ok\n\n## Handoff\nOld.\n"
	a, aerr := job_form_from_note(after)
	testing.expect(t, aerr == "" && a.handoff == "Old.", a.handoff)
	as, _ := job_note_apply_form(after, a)
	testing.expect_value(t, as, after)
	a.handoff = "New."
	ae, _ := job_note_apply_form(after, a)
	testing.expect_value(t, ae, FRONT + SCRIPT + RECENT + "- 2026-12-09 ok\n\n## Handoff\nNew.\n")
}
