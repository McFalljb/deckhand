package core

// The window's job form (window/defaults/panels/jobs/steps.js) reads, checks and writes a note's steps
// itself. Each case of tests/job-notes/cases.json is a note, its steps as the window lists them, that
// list edited, and what the window says of it: whether it can be saved, and the note it writes. The
// core's own form (jobs_form.odin) and parser say the same, but for a list that was not touched: the
// window then leaves the steps byte for byte, and the core's form ends the last line and drops an
// empty step. The window's test writes the file (window/defaults/tests/jobs_steps.test.ts).

import "core:encoding/json"
import "core:testing"

@(private = "file")
Case_Step :: struct {
	kind, name, text: string,
	from:             int,
}

@(private = "file")
Case :: struct {
	note:      string,
	read:      []Case_Step, // none: it cannot be listed (out is empty then)
	steps:     []Case_Step,
	untouched: bool,
	access:    string,
	out:       string,
	ok:        bool,
}

@(private = "file")
JOB_NOTE_CASES :: #load("../../tests/job-notes/cases.json")

@(test)
jobs_form_js_agrees :: proc(t: ^testing.T) {
	cases: []Case
	jerr := json.unmarshal(JOB_NOTE_CASES, &cases, allocator = context.temp_allocator)
	testing.expectf(t, jerr == nil && len(cases) > 100, "the cases: %v, %d", jerr, len(cases))
	saved := 0
	for c, n in cases {
		f, err := job_form_from_note(c.note)
		testing.expectf(t, (err == "") == (c.out != ""), "%d: read: %q\n%s", n, err, c.note)
		if err != "" || c.out == "" do continue
		f = job_form_steps(f, c.note)
		same := f.n_steps == len(c.read)
		if same do for s, i in c.read {
			g := f.steps[i]
			same &&= JOB_STEP_NAMES[g.kind] == s.kind && g.name == s.name && g.text == s.text && g.from == s.from
		}
		testing.expectf(t, same, "%d: the steps read: %v\n%v", n, f.steps[:f.n_steps], c.read)

		f.access, f.n_steps, f.steps = c.access, len(c.steps), {}
		for s, i in c.steps {
			f.steps[i] = {name = s.name, text = s.text, from = s.from}
			for word, kind in JOB_STEP_NAMES do if word == s.kind do f.steps[i].kind = kind
		}
		out, _ := job_note_apply_form(c.note, f, check = false)
		testing.expectf(t, c.untouched || out == c.out, "%d: written:\n%s\n--- the window:\n%s", n, out, c.out)
		_, why := job_note_apply_form(c.note, f)
		if why == "" do why = job_parse(out, "/n/jobs/st1.md", context.temp_allocator).err
		testing.expectf(t, (why == "") == c.ok, "%d: the window says it can be saved: %v; the core: %q\n%v", n, c.ok, why, c.steps)
		if c.ok do saved += 1
	}
	testing.expect(t, saved > 50, "some can be saved")
}
