package core

// J3: the job sheet's step list (jobs_form.odin): a note's steps read as a list and written back
// changing only what changed; a note as notes were before steps keeps its layout, headings and
// unknown lines unless the list is reordered or grows; the list's own checks say the parser's
// text; what each step can say; the browser's job_draft carries the list; a running job's row
// says its step (job_run_progress).

import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:testing"

@(private = "file")
FRONT :: "---\nid: st1\nenabled: true\nschedule: manual\nfolder: ~\naccess: full\nnotify: always\n# a comment the form never shows\nrun_agent: always\nsummary: Steps\n---\n# Steps\n\nIntro line, no step's.\n\n"
@(private = "file")
RECENT :: "## Recent runs\n" + RECENT_MARKER + "\n- 2026-12-09 ok\n"

// The form a sheet edits: the note's, its steps as a list (as both sheets open it).
@(private = "file")
sheet_form_of :: proc(t: ^testing.T, note: string) -> Job_Form {
	f, err := job_form_from_note(note)
	testing.expectf(t, err == "", "reads as a form: %s", err)
	return job_form_steps(f, note)
}

@(private = "file")
kinds_of :: proc(f: Job_Form) -> string {
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< f.n_steps {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, JOB_STEP_NAMES[f.steps[i].kind])
		if f.steps[i].name != "" do fmt.sbprintf(&b, ":%s", f.steps[i].name)
	}
	return strings.to_string(b)
}

// Legacy notes (before steps) opened in the step editor and saved untouched: byte for byte, also
// through the browser's job_draft (open, then write with the list), and they stay legacy.
@(test)
jobs_form_steps_legacy_saves_unchanged :: proc(t: ^testing.T) {
	SCRIPT :: "## Script\n```sh\ncollect --json\n```\n\n"
	notes := []string{
		FRONT + "## Prompt\nSay hi.\n\n" + RECENT, // prompt only
		FRONT + SCRIPT + RECENT, // script only
		FRONT + SCRIPT + "## Prompt\nFix {script_output}.\n## Answer with\n- a list\n\n" + RECENT, // a heading of the prompt's own
		FRONT + "## Prompt\nFix {script_output}.\n\n" + SCRIPT + RECENT, // the Script below its Prompt
		FRONT + "## Check\nWhat it checks, in prose.\n```sh\ngit status --porcelain | grep .\n```\nMore prose.\n\n## Prompt\nLook.\n\n" + RECENT, // ## Check, prose around the fence
		FRONT + SCRIPT + "## Handoff\nFix {key} in {folder}.\n\n" + RECENT,
		FRONT + "## Handoff\nFix {key}.\n\n## Prompt\nList them into handoff.json.\n\n" + SCRIPT + RECENT, // all three, any order
		FRONT + SCRIPT + RECENT + "\n## Handoff\nAfter the runs.\n", // a Handoff after ## Recent runs
		FRONT + "## Script: findings\n```sh\ncollect\n```\n\n## Handoff\nFix {key} with {findings}.\n", // named, the legacy shape
		FRONT + "## Prompt\n\n" + SCRIPT + RECENT, // an empty ## Prompt
	}
	for note in notes {
		f := sheet_form_of(t, note)
		testing.expectf(t, f.stepped && f.n_steps > 0, "a list: %s", note)
		out, err := job_note_apply_form(note, f)
		testing.expectf(t, err == "", "%s: %s", err, note)
		if strings.has_suffix(note, "## Prompt\n\n" + SCRIPT + RECENT) {
			// the empty ## Prompt goes, as before steps (the form's rule)
			testing.expect_value(t, out, strings.concatenate({FRONT, SCRIPT, RECENT}, context.temp_allocator))
		} else {
			testing.expect_value(t, out, note)
		}
		d0 := job_parse(note, "/n/jobs/st1.md", context.temp_allocator)
		d1 := job_parse(out, "/n/jobs/st1.md", context.temp_allocator)
		testing.expectf(t, d1.legacy == d0.legacy && d1.err == d0.err && job_steps_digest(d1.steps) == job_steps_digest(d0.steps), "runs as before: %s", out)
		// CRLF too
		crlf, _ := strings.replace_all(note, "\n", "\r\n", context.temp_allocator)
		cout, _ := job_note_apply_form(crlf, sheet_form_of(t, crlf))
		if !strings.has_suffix(note, "## Prompt\n\n" + SCRIPT + RECENT) do testing.expect_value(t, cout, crlf)
	}
	// the Script below its Prompt: the list says the order it runs in (Script, Prompt); the
	// parser's hint (the sheet shows it) stays until the list is reordered or grows
	below := notes[3]
	f := sheet_form_of(t, below)
	testing.expect_value(t, kinds_of(f), "script,prompt")
	hint := "steps now run in the order written: move ## Script above ## Prompt, or name a step to run them as written"
	has_hint :: proc(text, hint: string) -> bool {
		for w in job_parse(text, "/n/jobs/st1.md", context.temp_allocator).warnings do if w == hint do return true
		return false
	}
	testing.expect(t, has_hint(below, hint), "the row's hint")
	// a text edit: that section only, in place
	e := f
	e.steps[1].text = "Fix all of {script_output}."
	eo, _ := job_note_apply_form(below, e)
	want, _ := strings.replace(below, "Fix {script_output}.", "Fix all of {script_output}.", 1, context.temp_allocator)
	testing.expect_value(t, eo, want)
	// moved to the order the note has (scenario B: Up on the Prompt): refused, it would still run
	// its Script first (the preview, leniently, is the note as it is)
	m := f
	testing.expect(t, job_form_step_move(&m, 0, 1), "moved")
	_, merr := job_note_apply_form(below, m)
	testing.expect_value(t, merr, JOB_FORM_ERR_LEGACY_ORDER)
	mo, _ := job_note_apply_form(below, m, check = false)
	testing.expect_value(t, mo, below)
	// grown (+ Handoff): written again in the list's order, the hint gone; the rest stays
	g := f
	at, aerr := job_form_step_add(&g, .Handoff)
	testing.expect(t, at == 2 && aerr == "", aerr)
	g.steps[2].text = "Fix {key}."
	go_, gerr := job_note_apply_form(below, g)
	testing.expect_value(t, gerr, "")
	testing.expect_value(t, go_, FRONT + SCRIPT + "## Prompt\nFix {script_output}.\n\n## Handoff\nFix {key}.\n\n" + RECENT)
	testing.expect(t, !has_hint(go_, hint), "no hint")
	// named (J1: a name runs the steps in the order written): written again in the list's order,
	// so it still runs its Script first; the sheet says so first (job_form_steps_notice)
	nm := f
	nm.steps[1].name = "fix"
	testing.expect_value(t, job_form_steps_notice(below, nm), JOB_FORM_NOTICE_STEPS)
	no, nerr := job_note_apply_form(below, nm)
	testing.expect_value(t, nerr, "")
	testing.expect_value(t, no, FRONT + SCRIPT + "## Prompt: fix\nFix {script_output}.\n\n" + RECENT)
	nd := job_parse(no, "/n/jobs/st1.md", context.temp_allocator)
	testing.expect(t, nd.err == "" && !nd.legacy && len(nd.steps) == 2 && nd.steps[0].kind == .Script && !has_hint(no, hint), nd.err)
}

// A note of steps in order: edited in place (a name: its heading only; a new step next to the one
// above it in the list; a removed one goes), reordered: written again in the list's order where
// the first step was, a ## Check keeping its heading.
@(test)
jobs_form_steps_edit_in_place_and_reorder :: proc(t: ^testing.T) {
	note := FRONT + "## Check\n```sh\ncollect\n```\n\n## Prompt: triage\nGroup {prev} by repo.\nWrite it to {out}.\n\n## Follow-up\nDouble-check the riskiest two.\n\n" + RECENT
	f := sheet_form_of(t, note)
	testing.expect_value(t, kinds_of(f), "script,prompt:triage,follow-up")
	testing.expect_value(t, f.steps[0].text, "collect")
	testing.expect_value(t, f.steps[1].text, "Group {prev} by repo.\nWrite it to {out}.")
	same, _ := job_note_apply_form(note, f)
	testing.expect_value(t, same, note)

	// a name: the heading only
	n := f
	n.steps[0].name = "findings"
	no, nerr := job_note_apply_form(note, n)
	testing.expect_value(t, nerr, "")
	want, _ := strings.replace(note, "## Check\n", "## Check: findings\n", 1, context.temp_allocator) // (the note's word)
	testing.expect_value(t, no, want)

	// + Script after the Prompt (moved up from the end): between them, nothing else changes; a
	// note that says ## Check says it for the new one too
	a := f
	i, _ := job_form_step_add(&a, .Script)
	testing.expect_value(t, i, 3)
	testing.expect(t, job_form_step_move(&a, 3, -1), "up")
	a.steps[2].text = "summarize {prev}"
	ao, _ := job_note_apply_form(note, a)
	want, _ = strings.replace(note, "## Follow-up\n", "## Check\n```sh\nsummarize {prev}\n```\n\n## Follow-up\n", 1, context.temp_allocator) // the note's word: job_parse refuses both
	testing.expect_value(t, ao, want)
	testing.expect_value(t, job_parse(ao, "/n/jobs/st1.md", context.temp_allocator).err, "")

	// removed: its section goes
	r := f
	job_form_step_remove(&r, 2)
	ro, _ := job_note_apply_form(note, r)
	want, _ = strings.replace(note, "## Follow-up\nDouble-check the riskiest two.\n\n", "", 1, context.temp_allocator)
	testing.expect_value(t, ro, want)

	// reordered: the steps again, in the list's order, where the first was; ## Check kept
	o := f
	testing.expect(t, job_form_step_move(&o, 1, -1), "up")
	testing.expect_value(t, kinds_of(o), "prompt:triage,script,follow-up")
	o.steps[0].text = "Group the findings by repo.\nWrite it to {out}." // ({prev}: none above it now)
	oo, oerr := job_note_apply_form(note, o)
	testing.expect_value(t, oerr, "")
	testing.expect_value(t, oo, FRONT + "## Prompt: triage\nGroup the findings by repo.\nWrite it to {out}.\n\n## Check\n```sh\ncollect\n```\n\n## Follow-up\nDouble-check the riskiest two.\n\n" + RECENT)
	d := job_parse(oo, "/n/jobs/st1.md", context.temp_allocator)
	testing.expect(t, d.err == "" && !d.legacy && len(d.warnings) == 0 && d.steps[0].kind == .Prompt, d.err)
	// one Script and one Prompt with the Prompt above, the Prompt named (J1: a name runs them in
	// the order written): saved in that order, and it runs so
	o2 := f
	job_form_step_remove(&o2, 2)
	testing.expect(t, job_form_step_move(&o2, 1, -1), "up")
	o2.steps[0].text = "List what to collect.\nWrite it to {out}."
	o2o, o2err := job_note_apply_form(note, o2)
	testing.expect_value(t, o2err, "")
	testing.expect_value(t, o2o, FRONT + "## Prompt: triage\nList what to collect.\nWrite it to {out}.\n\n## Check\n```sh\ncollect\n```\n\n" + RECENT)
	d2 := job_parse(o2o, "/n/jobs/st1.md", context.temp_allocator)
	testing.expect(t, d2.err == "" && !d2.legacy && len(d2.steps) == 2 && d2.steps[0].kind == .Prompt && d2.steps[1].kind == .Script && len(d2.warnings) == 0, d2.err)
	// unnamed (the legacy shape, which runs its Script first): refused
	o2.steps[0].name = ""
	_, o3err := job_note_apply_form(note, o2)
	testing.expect_value(t, o3err, JOB_FORM_ERR_LEGACY_ORDER)

	// scenario A: a Prompt, a Script and a Prompt (they run as written); the last one removed, the
	// two left would run Script first: refused, not saved in an order it does not run in
	three := FRONT + "## Prompt\nList the repos.\n\n## Script\n```sh\ncollect\n```\n\n## Prompt\nFix {prev}.\n\n" + RECENT
	tf := sheet_form_of(t, three)
	testing.expect_value(t, kinds_of(tf), "prompt,script,prompt")
	job_form_step_remove(&tf, 2)
	_, terr0 := job_note_apply_form(three, tf)
	testing.expect_value(t, terr0, JOB_FORM_ERR_LEGACY_ORDER)
	// scenario C: a Script above its Prompt, the Script moved down: refused (it would rewrite the
	// steps for an order that does not run)
	sp := FRONT + "## Script\n```sh\ncollect\n```\n\n## Prompt\nFix {script_output}.\n\n" + RECENT
	sf := sheet_form_of(t, sp)
	testing.expect(t, job_form_step_move(&sf, 0, 1), "down")
	_, serr := job_note_apply_form(sp, sf)
	testing.expect_value(t, serr, JOB_FORM_ERR_LEGACY_ORDER)
	// and with a Handoff: the same rule (Script, Prompt, Handoff)
	testing.expect_value(t, job_form_check(Job_Form{name = "x", stepped = true, n_steps = 3, steps = {0 = {kind = .Prompt, text = "a"}, 1 = {kind = .Script, text = "ls"}, 2 = {kind = .Handoff, text = "h"}}}), JOB_FORM_ERR_LEGACY_ORDER)

	// a new job from the list: the steps where the template's empty Prompt was
	nf := Job_Form{name = "New", for_project = "none", folder = "~", schedule = "manual", access = "full", notify = "always"}
	job_form_step_add(&nf, .Script)
	nf.steps[0] = {kind = .Script, name = "found", text = "collect"}
	job_form_step_add(&nf, .Prompt)
	nf.steps[1].text = "Read {found}; write to {out}."
	text, terr := job_form_new_note(nf, "nw1234", "2026-12-11")
	testing.expect_value(t, terr, "")
	testing.expect(t, strings.contains(text, "# New\n\n## Script: found\n```sh\ncollect\n```\n\n## Prompt\nRead {found}; write to {out}.\n\n## Recent runs\n"), text)
	testing.expect_value(t, job_parse(text, "/n/jobs/nw.md", context.temp_allocator).err, "")
}

// The list's checks: the parser's own text for its order; names and texts before that.
@(test)
jobs_form_steps_checks :: proc(t: ^testing.T) {
	base := Job_Form{name = "C", for_project = "none", folder = "~", schedule = "manual", access = "full", notify = "always", stepped = true}
	check :: proc(base: Job_Form, steps: []Job_Form_Step) -> string {
		f := base
		for st, i in steps do f.steps[i] = st
		f.n_steps = len(steps)
		return job_form_check(f)
	}
	P :: Job_Step_Kind.Prompt
	testing.expect_value(t, check(base, {}), "Steps: add one (a Prompt says what pi should do)")
	testing.expect_value(t, check(base, {{kind = P, text = "a"}}), "")
	testing.expect_value(t, check(base, {{kind = P, text = "  "}}), "Step 1 (Prompt): empty: write it, or remove the step")
	testing.expect_value(t, check(base, {{kind = P, text = "a", name = "two words"}}), fmt.tprintf("Step 1 (Prompt): a name is letters, digits, _ and - (not only digits), at most %d", JOB_STEP_NAME_MAX))
	testing.expect_value(t, check(base, {{kind = P, text = "a", name = "42"}}), fmt.tprintf("Step 1 (Prompt): a name is letters, digits, _ and - (not only digits), at most %d", JOB_STEP_NAME_MAX))
	testing.expect_value(t, check(base, {{kind = P, text = "a", name = "Prev"}}), "a step named Prev: that name is a placeholder's; name it otherwise")
	testing.expect_value(t, check(base, {{kind = P, text = "a", name = "x"}, {kind = P, text = "b", name = "X"}}), "two steps are named X (names are unique, ignoring case)")
	testing.expect_value(t, check(base, {{kind = P, text = "a\n## Script\nb"}}), "Step 1 (Prompt): it cannot hold a " + NOTE_HEADINGS)
	testing.expect_value(t, check(base, {{kind = .Script, text = "```\nls"}}), "Step 1 (Script): do not include ``` fence lines")
	testing.expect_value(t, check(base, {{kind = .Follow_Up, text = "a"}, {kind = P, text = "b"}}), "step 1: a ## Follow-up continues the conversation of a ## Prompt above it")
	testing.expect_value(t, check(base, {{kind = .Script, text = "ls"}, {kind = .Handoff, text = "h"}, {kind = P, text = "b"}}), "## Handoff must be the last step")
	testing.expect_value(t, check(base, {{kind = .Script, text = "ls"}, {kind = .Handoff, text = "h"}, {kind = .Handoff, text = "i"}}), "two ## Handoff steps: keep one, the last step")
	testing.expect_value(t, check(base, {{kind = P, text = "read {later}"}, {kind = .Script, text = "ls", name = "later"}, {kind = .Follow_Up, text = "c"}}), "step 1: {later} names step 2, which has not run yet (a step reads only the outputs of the steps above it)")
	// one Script and one Prompt, the Prompt above: unnamed it would run the Script first; a name
	// runs them as shown (here the parser's forward reference)
	testing.expect_value(t, check(base, {{kind = P, text = "read it"}, {kind = .Script, text = "ls"}}), JOB_FORM_ERR_LEGACY_ORDER)
	testing.expect_value(t, check(base, {{kind = P, text = "read it"}, {kind = .Script, text = "ls", name = "after"}}), "")
	testing.expect_value(t, check(base, {{kind = P, text = "read {later}"}, {kind = .Script, text = "ls", name = "later"}}), "step 1: {later} names step 2, which has not run yet (a step reads only the outputs of the steps above it)")
	// the same texts as job_parse's on the note written (steps in the order written: a list of the
	// legacy shape runs Script, Prompt, Handoff, and the list is stricter: its order is the one shown)
	for steps in ([][]Job_Form_Step{
		{{kind = .Follow_Up, text = "a"}, {kind = P, text = "b"}},
		{{kind = .Script, text = "ls"}, {kind = .Handoff, text = "h"}, {kind = P, text = "b"}, {kind = P, text = "c"}},
		{{kind = P, text = "read {later}"}, {kind = P, text = "x"}, {kind = .Script, text = "ls", name = "later"}},
	}) {
		f := base
		for st, i in steps do f.steps[i] = st
		f.n_steps = len(steps)
		text, _ := job_form_new_note(f, "ck1234", "2026-12-11", check = false)
		testing.expect_value(t, job_form_check(f), job_parse(text, "/n/jobs/ck.md", context.temp_allocator).err)
	}
	// at most JOB_STEPS_MAX: + says so
	full := base
	for _ in 0 ..< JOB_STEPS_MAX do job_form_step_add(&full, .Prompt)
	at, err := job_form_step_add(&full, .Script)
	testing.expect(t, at == -1 && err == fmt.tprintf("at most %d steps", JOB_STEPS_MAX), err)
	// + before a Handoff that ends the list; a Handoff at the end
	h := base
	job_form_step_add(&h, .Script)
	job_form_step_add(&h, .Handoff)
	i, _ := job_form_step_add(&h, .Prompt)
	testing.expect_value(t, i, 1)
	testing.expect_value(t, kinds_of(h), "script,prompt,handoff")
	// what stays a note: a ## Recent runs between steps, more than the list holds
	_, berr := job_form_from_note(FRONT + "## Prompt: a\nx\n\n" + RECENT + "\n## Prompt: b\ny\n")
	testing.expect_value(t, berr, "it has a ## Recent runs section between its steps: edit it in the note")
	many := strings.builder_make(context.temp_allocator)
	strings.write_string(&many, FRONT)
	for k in 0 ..< JOB_STEPS_MAX + 1 do fmt.sbprintf(&many, "## Prompt\nStep %d.\n\n", k)
	_, merr := job_form_from_note(strings.to_string(many))
	testing.expect_value(t, merr, fmt.tprintf("it has %d steps, more than %d: edit it in the note", JOB_STEPS_MAX + 1, JOB_STEPS_MAX))
}

// What a step can say, under it.
@(test)
jobs_form_steps_hints :: proc(t: ^testing.T) {
	f := Job_Form{stepped = true}
	job_form_step_add(&f, .Script)
	job_form_step_add(&f, .Prompt)
	job_form_step_add(&f, .Handoff)
	// the legacy shape, no names: as before steps
	testing.expect_value(t, job_form_step_hint(f, 0), "")
	testing.expect_value(t, job_form_step_hint(f, 1), "It can say {script_output}: the path of the script's output")
	testing.expect_value(t, job_form_step_hint(f, 2), "One pi session per item, each with this prompt. It can say {key} {folder} {title} {item_file}")
	// named: {prev}, {out}, the names above
	f.steps[0].name = "findings"
	testing.expect_value(t, job_form_step_hint(f, 1), "It can say {out} (where its output goes), {prev} (the step above's output), {findings}, {script_output} (the first script's output)")
	testing.expect_value(t, job_form_step_hint(f, 2), "One pi session per item, each with this prompt. It can say {key} {folder} {title} {item_file}, {prev} (the step above's output), {findings}")
	// first, no script above
	g := Job_Form{stepped = true}
	job_form_step_add(&g, .Prompt)
	job_form_step_add(&g, .Follow_Up)
	g.steps[0].name = "ask"
	testing.expect_value(t, job_form_step_hint(g, 0), "It can say {out} (where its output goes)")
	testing.expect_value(t, job_form_step_hint(g, 1), "It can say {out} (where its output goes), {prev} (the step above's output), {ask}")
}

// The browser's sheet: job_draft open answers the list (a legacy note's in the order it runs), write
// takes it back as JSON with each step's hint, read answers it; a list that is not one is said.
@(test)
jobs_draft_steps :: proc(t: ^testing.T) {
	obj :: proc(data: string) -> json.Object {
		v, _ := json.parse_string(data, allocator = context.temp_allocator)
		o, _ := v.(json.Object)
		return o
	}
	str :: proc(o: json.Object, k: string) -> string {s, _ := o[k].(json.String); return string(s)}
	note := FRONT + "## Prompt\nFix {script_output}.\n\n## Script\n```sh\ncollect\n```\n\n" + RECENT
	rd := obj(job_draft_apply(Job_Draft{op = "read", text = note, path = "/n/jobs/st1.md"}).data)
	form, _ := rd["form"].(json.Object)
	steps, _ := form["steps"].(json.Array)
	if !testing.expect_value(t, len(steps), 2) do return
	s0, _ := steps[0].(json.Object)
	s1, _ := steps[1].(json.Object)
	testing.expect(t, str(s0, "kind") == "script" && str(s0, "text") == "collect" && s0["from"].(json.Float) == 2, "the Script first (it runs first)")
	testing.expect(t, str(s1, "kind") == "prompt" && s1["from"].(json.Float) == 1, "then the Prompt")
	// write the list as it came: the note as it is
	list := `[{"kind":"script","name":"","text":"collect","from":2},{"kind":"prompt","name":"","text":"Fix {script_output}.","from":1}]`
	w := Job_Draft{op = "write", base = note, path = "/n/jobs/st1.md", name = "Steps", preset = "manual", access = "full", notify = "always", folder = "~", steps = list}
	wo := obj(job_draft_apply(w).data)
	testing.expect_value(t, str(wo, "text"), note)
	testing.expect_value(t, str(wo, "err"), "")
	hints, _ := wo["hints"].(json.Array)
	testing.expect(t, len(hints) == 2 && string(hints[1].(json.String)) == "It can say {script_output}: the path of the script's output", "hints")
	// grown and renamed: written again in the list's order, where the first step was
	w.steps = `[{"kind":"script","name":"found","text":"collect","from":2},{"kind":"prompt","name":"","text":"Fix {found}.","from":1},{"kind":"script","name":"after","text":"ls {x}","from":0}]`
	wo = obj(job_draft_apply(w).data)
	testing.expect_value(t, str(wo, "err"), "")
	testing.expect(t, strings.contains(str(wo, "text"), "Intro line, no step's.\n\n## Script: found\n```sh\ncollect\n```\n\n## Prompt\nFix {found}.\n\n## Script: after\n```sh\nls {x}\n```\n\n## Recent runs"), str(wo, "text"))
	// a forward reference: the parser's text
	w.steps = `[{"kind":"prompt","name":"","text":"Read {b}.","from":0},{"kind":"script","name":"b","text":"ls","from":0},{"kind":"follow-up","name":"","text":"More.","from":0}]`
	testing.expect_value(t, str(obj(job_draft_apply(w).data), "err"), "step 1: {b} names step 2, which has not run yet (a step reads only the outputs of the steps above it)")
	w.steps = `[{"kind":"loop","text":"x"}]`
	testing.expect_value(t, str(obj(job_draft_apply(w).data), "err"), "Step 1: its kind is script, prompt, follow-up or handoff")
	// a new job opens with a Prompt step
	// (open needs a jobs folder: covered by the window's sheet test and the jobs scene)
	// the wire: steps are never in the redacted log
	cmd, perr := parse_command(`{"type":"job_draft","op":"write","steps":"[{\"kind\":\"prompt\",\"text\":\"SECRET-STEP\"}]"}`, context.temp_allocator)
	jd, is := cmd.(Job_Draft)
	if testing.expect(t, perr == "" && is, perr) {
		_, has := jd.steps.?
		testing.expect(t, has, "parsed")
		testing.expect(t, !strings.contains(command_json(cmd, redact = true), "SECRET-STEP"), "redacted")
	}
}

// A running job's row: its step, a Handoff's sessions once they are open.
@(test)
jobs_run_progress :: proc(t: ^testing.T) {
	testing.expect_value(t, job_run_progress(nil), "")
	steps := []Job_Step_Run{{kind = .Script}, {kind = .Prompt, name = "triage"}, {kind = .Follow_Up}, {kind = .Handoff}}
	r := Job_Run{steps = steps, step = -1}
	testing.expect_value(t, job_run_progress(&r), "")
	r.step = 1
	testing.expect_value(t, job_run_progress(&r), "step 2/4: Prompt triage")
	r.step = 0
	testing.expect_value(t, job_run_progress(&r), "step 1/4: Script")
	r.step = 3
	testing.expect_value(t, job_run_progress(&r), "step 4/4: Handoff")
	items := make([dynamic]Handoff_Item, context.temp_allocator)
	append(&items, Handoff_Item{session = 7}, Handoff_Item{session = 9}, Handoff_Item{}, Handoff_Item{session = 3})
	r.handoff.items = items
	testing.expect_value(t, job_run_progress(&r), "step 4/4: Handoff") // the worker's: not counted yet
	r.handoff.waiting = true
	testing.expect_value(t, job_run_progress(&r), "step 4/4: Handoff: 3 opened…")
	one := Job_Run{steps = steps[:1], step = 0}
	testing.expect_value(t, job_run_progress(&one), "Script")
}

// Review fixes: a kept Script's new command goes between its own fence lines (its prose, the
// fence's info string, a second block and a heading of its own stay); a Script whose command was
// cleared is refused, never dropped; the notice when a plain note becomes one of steps.
@(test)
jobs_form_steps_script_edit_cleared_and_notice :: proc(t: ^testing.T) {
	note := FRONT + "## Script: found\nWhat it collects, in prose.\n```bash\ncollect --json\n```\nThen, by hand:\n```sh\nnot-run\n```\n## Notes\nMy own notes.\n\n## Prompt\nFix {found}.\n\n## Follow-up\nAnd the rest.\n\n" + RECENT
	f := sheet_form_of(t, note)
	testing.expect_value(t, kinds_of(f), "script:found,prompt,follow-up")
	e := f
	e.steps[0].text = "collect --json --all\ncount"
	out, err := job_note_apply_form(note, e)
	testing.expect_value(t, err, "")
	want, _ := strings.replace(note, "```bash\ncollect --json\n```", "```bash\ncollect --json --all\ncount\n```", 1, context.temp_allocator)
	testing.expect_value(t, out, want)
	// a legacy note's ## Check too, CRLF kept
	legacy := FRONT + "## Check\nProse.\n```sh\ngit status\n```\nAfter.\n\n## Prompt\nLook.\n\n" + RECENT
	crlf, _ := strings.replace_all(legacy, "\n", "\r\n", context.temp_allocator)
	lf := sheet_form_of(t, crlf)
	lf.steps[0].text = "git status --short"
	lout, lerr := job_note_apply_form(crlf, lf)
	testing.expect_value(t, lerr, "")
	lwant, _ := strings.replace(crlf, "git status\r\n", "git status --short\r\n", 1, context.temp_allocator)
	testing.expect_value(t, lout, lwant)

	// cleared: refused (the card stays; the note would lose the step)
	c := f
	c.steps[0].text = "  "
	_, cerr := job_note_apply_form(note, c)
	testing.expect_value(t, cerr, fmt.tprintf(JOB_FORM_ERR_SCRIPT_EMPTY, 1))
	// a new Script with no command too; a note's Script that had none stays as it is
	n := f
	job_form_step_add(&n, .Script)
	_, nerr := job_note_apply_form(note, n)
	testing.expect_value(t, nerr, fmt.tprintf(JOB_FORM_ERR_SCRIPT_EMPTY, 4))
	bare := FRONT + "## Script\nTo do.\n\n## Prompt\nLook.\n\n" + RECENT
	bout, berr := job_note_apply_form(bare, sheet_form_of(t, bare))
	testing.expect(t, berr == "" && bout == bare, berr)

	// the notice: a plain note (the legacy shape, no names) the list makes one of steps
	plain := FRONT + "## Script\n```sh\ncollect\n```\n\n## Prompt\nFix {script_output}; {out} stays as written.\n\n" + RECENT
	pf := sheet_form_of(t, plain)
	testing.expect_value(t, job_form_steps_notice(plain, pf), "")
	named := pf
	named.steps[1].name = "fix"
	testing.expect_value(t, job_form_steps_notice(plain, named), JOB_FORM_NOTICE_STEPS)
	grown := pf
	job_form_step_add(&grown, .Follow_Up)
	testing.expect_value(t, job_form_steps_notice(plain, grown), JOB_FORM_NOTICE_STEPS)
	// a note of steps already, or a new one: none
	testing.expect_value(t, job_form_steps_notice(note, e), "")
	testing.expect_value(t, job_form_steps_notice("", grown), "")
	// the browser's job_draft says it with the parser's warnings
	steps_json :: proc(f: Job_Form) -> string {
		f := f
		b := strings.builder_make(context.temp_allocator)
		strings.write_byte(&b, '[')
		for st, i in f.steps[:f.n_steps] {
			if i > 0 do strings.write_byte(&b, ',')
			fmt.sbprintf(&b, `{{"kind":%q,"name":%q,"text":%q,"from":%d}}`, JOB_STEP_NAMES[st.kind], st.name, st.text, st.from)
		}
		strings.write_byte(&b, ']')
		return strings.to_string(b)
	}
	r := job_draft_apply(Job_Draft{op = "write", base = plain, path = "/n/jobs/st1.md", name = "Steps", preset = "manual", folder = "~", access = "full", notify = "always", steps = steps_json(named)})
	testing.expect(t, r.ok, r.error)
	v, _ := json.parse_string(r.data, allocator = context.temp_allocator)
	warns, _ := v.(json.Object)["warnings"].(json.Array)
	found := false
	for w in warns do if s, _ := w.(json.String); string(s) == JOB_FORM_NOTICE_STEPS do found = true
	testing.expectf(t, found, "the notice in job_draft's warnings: %s", r.data)
}
