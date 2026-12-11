package core

// A browser's job sheet (#148, web/src/app/JobSheet.tsx): the window's New job / Edit job form
// (src/ui_job_sheet.odin), with the form and the note it writes computed here by the same procs
// (jobs_form.odin), so the browser shows the same note, the same next run and the same messages.
// job_draft changes nothing: Create and Save are job_save, as the window's sheet sends it.
//
//   op "open"  (job: edit that job; else a new one, for_project preselected)
//              → {path, text, based_on, id, date, note (the note does not read as a form), err,
//                 form, owners [{label, value, folder}], models [{id, thinking}], atlas_model, default_model}
//   op "write" (the form's fields, base: the note it is written into ("" new: id, date), path)
//              → {text (as the preview shows it), err (what Create/Save would refuse), next, next_ok,
//                 warnings (the parser's, about the note as written; and job_form_steps_notice's)}
//   op "read"  (text: Edit as note's) → {form (null: it stays a note), form_err, err (the parse's)}
//
// The form's steps are a list, `steps: [{kind (script, prompt, follow-up, handoff), name, text,
// from}]` (jobs_form.odin Job_Form_Step; from: the note's step it was read from, 0 = a new one),
// in the order they run; a note as notes were before steps reads as its Script, Prompt and Handoff
// (job_form_steps). "write" takes them back as `steps`, the list as a JSON string, and answers
// each step's placeholder hint (`hints`, job_form_step_hint). Not sent (an older page): the
// prompt, check and handoff fields are the steps, as before.
//
// The form also carries the note's settings the window's form leaves as they are (its Advanced
// section): enabled, touches, worktree, the ## Script section's command (`check`; a note's
// ## Check, the old name, is it too), script_timeout, script_env (names only: a value is never in
// the note nor on this wire), the ## Handoff section (`handoff`), max_sessions and handoff_model.
// Each is written only
// when sent (an older page sends none: the note's own stay), and only when it differs from what
// the note says (its line stays as it was otherwise).
//
// A new job (no path) is always created enabled (job_save: Create writes enabled: true, whatever
// its text says), so for one `enabled` is not the form's: the note written and the form read say
// enabled: true whatever was sent or typed, and the preview is the note Create writes.

import "core:encoding/json"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import jg "../jsonguard"

JOB_DRAFT_OWNERS_MAX :: 40 // projects listed in the picker, as the window's

Job_Draft :: struct {
	op:           string `cmd:"omit,req"`,
	job:          string `cmd:"omit"`,
	for_project:  string `cmd:"omit,red=bytes"`, // open: the owner preselected; write: the form's
	folder:       string `cmd:"omit,red=bytes"`,
	name:         string `cmd:"omit,red=bytes"`,
	preset:       string `cmd:"omit,red=bytes"`, // manual | hourly | every_hours | daily | weekdays | custom
	every_n:      string `cmd:"omit,red=bytes"`,
	at:           string `cmd:"omit,red=bytes"`,
	custom:       string `cmd:"omit,red=bytes"`,
	prompt:       string `cmd:"omit,red=bytes"`,
	access:       string `cmd:"omit,red=bytes"`,
	notify:       string `cmd:"omit,red=bytes"`,
	model:        string `cmd:"omit,red=bytes"`,
	hours:        string `cmd:"omit,red=bytes"`,
	max_cost:     string `cmd:"omit,red=bytes"`,
	timeout:      string `cmd:"omit,red=bytes"`,
	max_turns:    string `cmd:"omit,red=bytes"`,
	base:         string `cmd:"omit,red=bytes"`,
	id:           string `cmd:"omit,red=bytes"`,
	date:         string `cmd:"omit,red=bytes"`,
	path:         string `cmd:"omit,red=bytes"`,
	text:         string `cmd:"omit,red=bytes"`,
	// write: the Advanced settings (not sent: the note's own stay)
	enabled:      Maybe(string) `cmd:"omit,red=bytes"`, // true | false (a new job, no path: always true, as job_save creates it)
	touches:      Maybe(string) `cmd:"omit,red=bytes"`, // paths, comma-separated, one holding a comma in double quotes ("" = none: the line goes)
	worktree:     Maybe(string) `cmd:"omit,red=bytes"`, // "" (no line) | false | true (the parser refuses it: not supported yet)
	check:        Maybe(string) `cmd:"omit,red=bytes"`, // the ## Script (or ## Check) section's command ("" = no section)
	script_timeout: Maybe(string) `cmd:"omit,red=bytes"`, // "" = no line (5m)
	script_env:   Maybe(string) `cmd:"omit,red=bytes"`, // variable names, comma-separated ("" = no line)
	handoff:      Maybe(string) `cmd:"omit,red=bytes"`, // the ## Handoff section's prompt ("" = no section)
	max_sessions: Maybe(string) `cmd:"omit,red=bytes"`, // "" = no line (5)
	handoff_model: Maybe(string) `cmd:"omit,red=bytes"`, // "" = no line (pi's default)
	steps:        Maybe(string) `cmd:"omit,red=bytes"`, // write: the step list, a JSON array of {kind, name, text, from} (not sent: prompt, check and handoff are)
}

JOB_DRAFT_PRESETS := [Sched_Preset]string {
	.Manual      = "manual",
	.Hourly      = "hourly",
	.Every_Hours = "every_hours",
	.Daily       = "daily",
	.Weekdays    = "weekdays",
	.Custom      = "custom",
}

job_draft_apply :: proc(c: Job_Draft) -> Result {
	b := strings.builder_make(context.temp_allocator)
	switch c.op {
	case "open":
		if folder_of(.Jobs) == "" do return fail("no main folder (Set up Deckhand…, in the Jobs tab)")
		id, date := job_new_id_date()
		path, text, note_err := "", "", ""
		f: Job_Form
		if c.job != "" {
			for r in state.jobs do if r.id == c.job do path = r.path
			if path == "" do return fail("no such job")
			data, ok := job_note_read_no_link(path)
			if !ok do return fail(fmt.tprintf("could not read %s", fs_display(path)))
			text = string(data)
			ferr: string
			f, ferr = job_form_from_note(text)
			if ferr != "" {
				f = {access = "read", notify = "always", stepped = true}
				note_err = fmt.tprintf("The note does not read as a form (%s): edit it as a note", ferr)
			}
			f = job_form_steps(f, text)
		} else {
			owner, folder, oerr := job_owner_for_create(c.for_project)
			if oerr != "" || c.for_project == "" do owner, folder = "none", "~"
			f = {for_project = owner, folder = folder, schedule = "manual", access = "read", notify = "always"}
			job_form_step_add(&f, .Prompt) // a new job starts with a prompt
		}
		if f.folder == "" do f.folder = "~"
		pi_models_refresh()
		strings.write_string(&b, `{"path":`)
		json_quote(&b, path)
		strings.write_string(&b, `,"text":`)
		json_quote(&b, text)
		strings.write_string(&b, `,"shown":`)
		json_quote(&b, path != "" ? fs_display(path) : "")
		strings.write_string(&b, `,"based_on":`)
		json_quote(&b, path != "" ? job_note_hash(text) : "")
		strings.write_string(&b, `,"id":`)
		json_quote(&b, id)
		strings.write_string(&b, `,"date":`)
		json_quote(&b, date)
		fmt.sbprintf(&b, `,"note":%v,"err":`, note_err != "")
		json_quote(&b, note_err)
		strings.write_string(&b, `,"form":`)
		job_draft_form_json(&b, f)
		strings.write_string(&b, `,"owners":`)
		job_draft_owners_json(&b, f.for_project, f.folder)
		strings.write_string(&b, `,"models":`)
		job_draft_models_json(&b)
		strings.write_string(&b, `,"atlas_model":`)
		json_quote(&b, agent_model())
		strings.write_string(&b, `,"default_model":`)
		json_quote(&b, pi_default_model())
		strings.write_byte(&b, '}')
	case "write":
		f, ferr := job_draft_form(c)
		check := job_draft_path(c.path)
		// as the preview shows it: leniently (the form's own checks skipped)
		text, _ := job_draft_note(c, f, lenient = true)
		err := ferr
		if err == "" {
			_, err = job_draft_note(c, f, lenient = false)
			if err == "" do err = job_parse(text, check, context.temp_allocator).err
		}
		next, next_ok := "", false
		if ferr != "" do next = ferr
		else do next, next_ok = sched_next_text(f.schedule)
		strings.write_string(&b, `{"text":`)
		json_quote(&b, text)
		strings.write_string(&b, `,"err":`)
		json_quote(&b, err)
		strings.write_string(&b, `,"next":`)
		json_quote(&b, next)
		strings.write_string(&b, `,"hints":[`)
		for i in 0 ..< f.n_steps {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, job_form_step_hint(f, i))
		}
		fmt.sbprintf(&b, `],"next_ok":%v,"warnings":[`, next_ok)
		n_warn := 0
		for w in job_parse(text, check, context.temp_allocator).warnings {
			if n_warn > 0 do strings.write_byte(&b, ',')
			json_quote(&b, w)
			n_warn += 1
		}
		// a note whose prompts get only {script_output} that the list makes one of steps
		if notice := job_form_steps_notice(c.base, f); notice != "" {
			if n_warn > 0 do strings.write_byte(&b, ',')
			json_quote(&b, notice)
		}
		strings.write_string(&b, "]}")
	case "read":
		f, ferr := job_form_from_note(c.text)
		if ferr == "" do f = job_form_steps(f, c.text)
		if ferr == "" do ferr = job_form_check(f)
		strings.write_string(&b, `{"form":`)
		if c.path == "" do f.disabled = false // a new job: created enabled (job_note_save)
		if ferr == "" do job_draft_form_json(&b, f)
		else do strings.write_string(&b, "null")
		strings.write_string(&b, `,"form_err":`)
		json_quote(&b, ferr != "" ? fmt.tprintf("Stays a note: %s", ferr) : "")
		strings.write_string(&b, `,"err":`)
		json_quote(&b, job_parse(c.text, job_draft_path(c.path), context.temp_allocator).err)
		if ferr == "" {
			strings.write_string(&b, `,"owners":`)
			job_draft_owners_json(&b, f.for_project, f.folder)
		}
		strings.write_byte(&b, '}')
	case:
		return fail("op: open, write or read")
	}
	return {ok = true, data = strings.to_string(b)}
}

@(private = "file")
job_draft_path :: proc(path: string) -> string {return path != "" ? path : "/new.md"}

// The form from the fields (as the window's job_sheet_form); err: a field that is not right.
@(private = "file")
job_draft_form :: proc(c: Job_Draft) -> (f: Job_Form, err: string) {
	f.name = strings.trim_space(c.name)
	f.for_project = c.for_project
	f.folder = c.folder
	f.prompt = c.prompt
	f.access = c.access == "full" ? "full" : "read"
	f.notify = c.notify == "attention" || c.notify == "never" ? c.notify : "always"
	f.model, f.hours, f.max_cost = strings.trim_space(c.model), strings.trim_space(c.hours), strings.trim_space(c.max_cost)
	f.timeout, f.max_turns = strings.trim_space(c.timeout), strings.trim_space(c.max_turns)
	// the Advanced fields (enabled, touches, worktree, the script's and the handoff's) stay as the
	// note has them unless sent (job_draft_advanced)
	if c.base != "" {
		if g, gerr := job_form_from_note(c.base); gerr == "" {
			f.disabled, f.touches, f.worktree, f.check = g.disabled, g.touches, g.worktree, g.check
			f.script_timeout, f.script_env, f.handoff, f.max_sessions, f.handoff_model = g.script_timeout, g.script_env, g.handoff, g.max_sessions, g.handoff_model
			// steps an older page cannot show stay as the note has them
			if g.stepped do f.stepped, f.n_steps, f.steps = true, g.n_steps, g.steps
		}
	}
	if v, ok := c.steps.?; ok {
		f.stepped, f.n_steps, f.steps = true, 0, {}
		if e := job_draft_steps(v, &f); e != "" do err = e
	}
	p := Sched_Preset.Manual
	for name, x in JOB_DRAFT_PRESETS do if name == c.preset do p = x
	serr: string
	f.schedule, serr = sched_preset_text(p, c.every_n, c.at, c.custom)
	if err == "" do err = serr
	return
}

// The step list a page sends (a JSON array of {kind, name, text, from}) into f; err: why it is not
// one (f keeps the steps read until then).
@(private = "file")
job_draft_steps :: proc(text: string, f: ^Job_Form) -> string {
	v, jerr := jg.parse_string(text, .JSON, false, context.temp_allocator)
	list, is := v.(json.Array)
	if jerr != nil || !is do return "Steps: not a list"
	if len(list) > JOB_STEPS_MAX do return fmt.tprintf("at most %d steps", JOB_STEPS_MAX)
	for x, i in list {
		o, oo := x.(json.Object)
		kind, _ := o["kind"].(json.String)
		name, _ := o["name"].(json.String)
		body, _ := o["text"].(json.String)
		from, _ := o["from"].(json.Float)
		k := -1
		for n, kk in JOB_STEP_NAMES do if n == string(kind) do k = int(kk)
		if !oo || k < 0 do return fmt.tprintf("Step %d: its kind is script, prompt, follow-up or handoff", i + 1)
		f.steps[i] = {kind = Job_Step_Kind(k), name = strings.trim_space(string(name)), text = string(body), from = clamp(int(from), 0, JOB_STEPS_MAX + 1)}
		f.n_steps = i + 1
	}
	return ""
}

// The note the form writes (as the window's job_sheet_note), with the Advanced settings sent.
@(private = "file")
job_draft_note :: proc(c: Job_Draft, form: Job_Form, lenient: bool) -> (text: string, err: string) {
	f := form
	if f.schedule == "" do f.schedule = "manual"
	if aerr := job_draft_advanced(c, &f); aerr != "" && !lenient do return "", aerr
	if c.base != "" do return job_note_apply_form(c.base, f, check = !lenient)
	return job_form_new_note(f, c.id, c.date, check = !lenient)
}

// The Advanced settings c sends, into f (which holds the note's own: job_draft_form); written by
// job_note_apply_form, which keeps an unchanged one's line as it was. A new job (no path) is
// created enabled (job_note_save), whatever was sent. err: the first one that is not right (it
// stays as the note has it, so the preview shows the note without it).
@(private = "file")
job_draft_advanced :: proc(c: Job_Draft, f: ^Job_Form) -> (err: string) {
	if c.path == "" do f.disabled = false
	else if v, ok := c.enabled.?; ok {
		switch on := strings.trim_space(v); on {
		case "true", "false": f.disabled = on == "false"
		case: if err == "" do err = "Enabled: true or false"
		}
	}
	if v, ok := c.worktree.?; ok {
		switch w := strings.trim_space(v); w {
		case "", "false", "true": f.worktree = w
		case: if err == "" do err = "Worktree: true or false"
		}
	}
	if v, ok := c.touches.?; ok {
		// the form's text (touches_split: an item holding a comma is double-quoted), as the form shows it
		items := touches_split(v)
		bad := false
		for p in items do if strings.contains_any(p, "]\r\n") do bad = true
		if bad {
			if err == "" do err = "Touches: a path cannot hold ] or a line break"
		} else do f.touches = touches_join(items)
	}
	if v, ok := c.check.?; ok {
		cmd := strings.trim_space(v)
		bad := false
		for l in strings.split_lines(cmd, context.temp_allocator) {
			if strings.has_prefix(strings.trim_space(l), "```") || note_known_heading(l) do bad = true
		}
		if bad {
			if err == "" do err = "Script: it cannot hold a ``` line or a " + NOTE_HEADINGS
		} else do f.check = cmd
	}
	if v, ok := c.handoff.?; ok {
		text := strings.trim_space(v)
		bad := false
		for l in strings.split_lines(text, context.temp_allocator) do if note_known_heading(l) do bad = true
		if bad {
			if err == "" do err = "Handoff: it cannot hold a " + NOTE_HEADINGS
		} else do f.handoff = text
	}
	if v, ok := c.script_env.?; ok {
		items := touches_split(v)
		bad := false
		for n in items do if strings.contains_any(n, "[]\"'\r\n") do bad = true
		if bad {
			if err == "" do err = "Script env: variable names, comma-separated"
		} else do f.script_env = touches_join(items)
	}
	// one-line values: job_form_check says which is not; the parser checks what they say
	if v, ok := c.script_timeout.?; ok do f.script_timeout = strings.trim_space(v)
	if v, ok := c.max_sessions.?; ok do f.max_sessions = strings.trim_space(v)
	if v, ok := c.handoff_model.?; ok do f.handoff_model = strings.trim_space(v)
	return
}

@(private = "file")
job_draft_form_json :: proc(b: ^strings.Builder, f: Job_Form) {
	p, n, at := sched_preset_detect(f.schedule)
	kv :: proc(b: ^strings.Builder, k, v: string) {
		fmt.sbprintf(b, `"%s":`, k)
		json_quote(b, v)
		strings.write_byte(b, ',')
	}
	strings.write_byte(b, '{')
	kv(b, "name", f.name)
	kv(b, "for_project", f.for_project)
	kv(b, "folder", f.folder != "" ? f.folder : "~")
	kv(b, "preset", JOB_DRAFT_PRESETS[p])
	kv(b, "every_n", n != "" ? n : "2")
	kv(b, "at", at != "" ? at : "07:00")
	kv(b, "custom", p == .Custom ? f.schedule : "")
	kv(b, "prompt", f.prompt)
	kv(b, "access", f.access == "full" ? "full" : "read")
	kv(b, "notify", f.notify != "" ? f.notify : "always")
	kv(b, "model", f.model)
	kv(b, "hours", f.hours)
	kv(b, "max_cost", f.max_cost)
	kv(b, "timeout", f.timeout)
	kv(b, "max_turns", f.max_turns)
	kv(b, "enabled", f.disabled ? "false" : "true")
	kv(b, "touches", f.touches)
	kv(b, "worktree", f.worktree)
	kv(b, "script_timeout", f.script_timeout)
	kv(b, "script_env", f.script_env)
	kv(b, "handoff", f.handoff)
	kv(b, "max_sessions", f.max_sessions)
	kv(b, "handoff_model", f.handoff_model)
	strings.write_string(b, `"check":`)
	json_quote(b, f.check)
	// the steps (job_form_steps: a form of the fields as its list)
	strings.write_string(b, `,"steps":[`)
	for i in 0 ..< f.n_steps {
		st := f.steps[i]
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"kind":`)
		json_quote(b, JOB_STEP_NAMES[st.kind])
		strings.write_string(b, `,"name":`)
		json_quote(b, st.name)
		strings.write_string(b, `,"text":`)
		json_quote(b, st.text)
		fmt.sbprintf(b, `,"from":%d}}`, st.from)
	}
	strings.write_string(b, "]}")
}

// The owner choices, as the window's (ui_job_sheet.odin sheet_owners_build): the shown projects,
// the selected first, then by recent activity; the note's own when it is not among them; then
// Atlas, Chats, None.
@(private = "file")
job_draft_owners_json :: proc(b: ^strings.Builder, owner, folder: string) {
	Owner :: struct {
		label, value, folder: string,
	}
	out := make([dynamic]Owner, context.temp_allocator)
	ps := make([dynamic]^Project, context.temp_allocator)
	for &p in state.projects do if p.group == .Projects && p.machine == 0 && project_hide_reason(p) == .None do append(&ps, &p)
	slice.sort_by(ps[:], proc(a, b: ^Project) -> bool {
		if (a.id == state.selected_project) != (b.id == state.selected_project) do return a.id == state.selected_project
		return project_active(a^) > project_active(b^)
	})
	found := false
	for p, i in ps {
		if i >= JOB_DRAFT_OWNERS_MAX do break
		t := path_tilde(p.cwd)
		if t == owner do found = true
		append(&out, Owner{project_display(p^), t, t})
	}
	if !found && owner != "" && !slice.contains([]string{"atlas", "chats", "none"}, strings.to_lower(owner, context.temp_allocator)) {
		label := owner
		if pp, _ := owner_project_named(owner, owner_projects()); pp != nil do label = pp.shown
		inject_at(&out, 0, Owner{label, owner, folder})
	}
	if a := folder_of(.Atlas); a != "" do append(&out, Owner{agent_name(), "atlas", path_tilde(a)})
	append(&out, Owner{"Chats", "chats", path_tilde(folder_of(.Chats))})
	append(&out, Owner{"None", "none", "~"})
	strings.write_byte(b, '[')
	for o, i in out {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"label":`)
		json_quote(b, o.label)
		strings.write_string(b, `,"value":`)
		json_quote(b, o.value)
		strings.write_string(b, `,"folder":`)
		json_quote(b, o.folder)
		strings.write_byte(b, '}')
	}
	strings.write_byte(b, ']')
}

@(private = "file")
job_draft_models_json :: proc(b: ^strings.Builder) {
	models := pi_models_snapshot(context.temp_allocator)
	n := min(len(models), PI_MODELS_WIRE_MAX)
	strings.write_byte(b, '[')
	for m, i in models[:n] {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_string(b, `{"id":`)
		json_quote(b, m.id)
		fmt.sbprintf(b, `,"thinking":%v}`, m.thinking)
	}
	strings.write_byte(b, ']')
}

// ---- the commands' plumbing (inbox.odin, json_write.odin): both view commands of a browser ----

web_extra_apply :: proc(cmd: Command, caller: Caller) -> (Result, bool) {
	#partial switch c in cmd {
	case Job_Draft:    return job_draft_apply(c), false
	case Web_Settings: return web_settings_apply(c, caller), false
	}
	return fail("not a browser view command"), false
}

// A job's note: a regular file, never through a link put in its place (as file_read), at most
// JOB_NOTE_MAX.
@(private = "file")
job_note_read_no_link :: proc(path: string) -> ([]u8, bool) {
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 do return nil, false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) || i64(st.st_size) > JOB_NOTE_MAX do return nil, false
	buf := make([]u8, int(st.st_size) + 1, context.temp_allocator)
	n := 0
	for n < len(buf) {
		rem := len(buf) - n
		k := posix.read(fd, raw_data(buf[n:]), uint(rem))
		if k < 0 {
			if posix.errno() == .EINTR do continue
			return nil, false
		}
		if k == 0 do break
		n += int(k)
	}
	if n > JOB_NOTE_MAX do return nil, false
	return buf[:n], true
}
