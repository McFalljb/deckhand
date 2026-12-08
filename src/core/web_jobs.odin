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
//                 warnings (the parser's, about the note as written)}
//   op "read"  (text: Edit as note's) → {form (null: it stays a note), form_err, err (the parse's)}
//
// The form also carries the note's settings the window's form leaves as they are (its Advanced
// section): enabled, touches, worktree and the ## Check section's command. Each is written only
// when sent (an older page sends none: the note's own stay), and only when it differs from what
// the note says (its line stays as it was otherwise).
//
// A new job (no path) is always created enabled (job_save: Create writes enabled: true, whatever
// its text says), so for one `enabled` is not the form's: the note written and the form read say
// enabled: true whatever was sent or typed, and the preview is the note Create writes.

import "core:fmt"
import "core:slice"
import "core:strings"
import "core:sys/posix"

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
	touches:      Maybe(string) `cmd:"omit,red=bytes"`, // paths, comma-separated ("" = none: the line goes)
	worktree:     Maybe(string) `cmd:"omit,red=bytes"`, // "" (no line) | false | true (the parser refuses it: not supported yet)
	check:        Maybe(string) `cmd:"omit,red=bytes"`, // the ## Check section's command ("" = no section)
}

// The note's settings the Advanced section shows beside the form's (job_draft_extra_of).
@(private = "file")
Job_Draft_Extra :: struct {
	enabled:  bool,
	touches:  string, // comma-separated
	worktree: string, // as written ("" = no line)
	check:    string,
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
		x := Job_Draft_Extra{enabled = true} // a new note: enabled: true (job_template)
		if c.job != "" {
			for r in state.jobs do if r.id == c.job do path = r.path
			if path == "" do return fail("no such job")
			data, ok := job_note_read_no_link(path)
			if !ok do return fail(fmt.tprintf("could not read %s", fs_display(path)))
			text = string(data)
			x = job_draft_extra_of(text, path)
			ferr: string
			f, ferr = job_form_from_note(text)
			if ferr != "" {
				f = {access = "read", notify = "always"}
				note_err = fmt.tprintf("The note does not read as a form (%s): edit it as a note", ferr)
			}
		} else {
			owner, folder, oerr := job_owner_for_create(c.for_project)
			if oerr != "" || c.for_project == "" do owner, folder = "none", "~"
			f = {for_project = owner, folder = folder, schedule = "manual", access = "read", notify = "always"}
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
		job_draft_form_json(&b, f, x)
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
		fmt.sbprintf(&b, `,"next_ok":%v,"warnings":[`, next_ok)
		for w, i in job_parse(text, check, context.temp_allocator).warnings {
			if i > 0 do strings.write_byte(&b, ',')
			json_quote(&b, w)
		}
		strings.write_string(&b, "]}")
	case "read":
		f, ferr := job_form_from_note(c.text)
		if ferr == "" do ferr = job_form_check(f)
		strings.write_string(&b, `{"form":`)
		if ferr == "" do job_draft_form_json(&b, f, job_draft_extra_of(c.text, c.path))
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
	p := Sched_Preset.Manual
	for name, x in JOB_DRAFT_PRESETS do if name == c.preset do p = x
	f.schedule, err = sched_preset_text(p, c.every_n, c.at, c.custom)
	return
}

// The note the form writes (as the window's job_sheet_note), then the Advanced settings sent.
@(private = "file")
job_draft_note :: proc(c: Job_Draft, form: Job_Form, lenient: bool) -> (text: string, err: string) {
	f := form
	if f.schedule == "" do f.schedule = "manual"
	if c.base != "" do text, err = job_note_apply_form(c.base, f, check = !lenient)
	else do text, err = job_form_new_note(f, c.id, c.date, check = !lenient)
	if err != "" || text == "" do return
	return job_draft_extra_apply(text, c, lenient)
}

// What a note says for the Advanced section: the parser's own reading of it (job_parse), and
// worktree as written.
@(private = "file")
job_draft_extra_of :: proc(text, path: string) -> (x: Job_Draft_Extra) {
	d := job_parse(text, job_draft_path(path), context.temp_allocator)
	x.enabled = d.enabled || path == "" // a new job: created enabled (job_note_save)
	x.touches = strings.join(d.touches, ", ", context.temp_allocator)
	x.check = d.check
	if vals, _, ok := note_front_values(text); ok do x.worktree = vals["worktree"]
	return
}

// text with the Advanced settings c sends written into it (temp allocator). Each only when it
// differs from what the note says: an unchanged one keeps its line, quoting and comment. err: one
// that is not right (lenient: it is left as the note has it, for the preview).
@(private = "file")
job_draft_extra_apply :: proc(text_: string, c: Job_Draft, lenient: bool) -> (text: string, err: string) {
	text = text_
	now := job_draft_extra_of(text, c.path)
	if c.path == "" {
		// a new job: Create writes enabled: true whatever the note says (job_note_save), so the
		// note shown says it too
		if !job_parse(text, job_draft_path(""), context.temp_allocator).enabled {
			if t := job_note_set_enabled(text, true); t != "" do text = t
		}
	} else if v, ok := c.enabled.?; ok {
		on := strings.trim_space(v)
		switch on {
		case "true", "false":
			if (on == "true") != now.enabled {
				if t := job_note_set_enabled(text, on == "true"); t != "" do text = t
			}
		case:
			if !lenient do return text, "Enabled: true or false"
		}
	}
	if v, ok := c.worktree.?; ok {
		w := strings.trim_space(v)
		switch w {
		case "", "false", "true":
			if w != now.worktree do text = job_draft_front_set(text, "worktree", w)
		case:
			if !lenient do return text, "Worktree: true or false"
		}
	}
	if v, ok := c.touches.?; ok {
		items := make([dynamic]string, context.temp_allocator)
		bad := false
		for part in strings.split(v, ",", context.temp_allocator) {
			p := strings.trim_space(part)
			if p == "" do continue
			if strings.contains_any(p, "]\r\n") do bad = true
			append(&items, p)
		}
		switch {
		case bad:
			if !lenient do return text, "Touches: a path cannot hold ] or a line break"
		case strings.join(items[:], ", ", context.temp_allocator) != now.touches:
			b := strings.builder_make(context.temp_allocator)
			for p, i in items {
				strings.write_string(&b, i == 0 ? "[" : ", ")
				// a list item is plain or double-quoted (jobs_note.odin fm_value)
				if strings.index_any(p, "[]{}:#\"'\\") >= 0 do strings.write_string(&b, job_draft_quote(p))
				else do strings.write_string(&b, p)
			}
			if len(items) > 0 do strings.write_byte(&b, ']')
			text = job_draft_front_set(text, "touches", strings.to_string(b))
		}
	}
	if v, ok := c.check.?; ok {
		cmd := strings.trim_space(v)
		bad := false
		for l in strings.split_lines(cmd, context.temp_allocator) {
			if strings.has_prefix(strings.trim_space(l), "```") || note_known_heading(l) do bad = true
		}
		switch {
		case bad:
			if !lenient do return text, "Check: it cannot hold a ``` line or a ## Prompt, ## Check or ## Recent runs heading"
		case cmd != now.check:
			text = job_draft_check_set(text, cmd)
		}
	}
	return text, ""
}

// s as a double-quoted frontmatter string (the escapes jobs_note.odin's fm_quoted reads).
@(private = "file")
job_draft_quote :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '"')
	for i in 0 ..< len(s) {
		switch s[i] {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\t': strings.write_string(&b, `\t`)
		case:      strings.write_byte(&b, s[i])
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

// text with the frontmatter's `key:` line set to value (added before the closing --- when
// missing; "" = the line goes); the rest stays (temp allocator). No frontmatter: text as it is.
@(private = "file")
job_draft_front_set :: proc(text, key, value: string) -> string {
	_, _, front_end, ok := note_split(text)
	if !ok do return text
	head := text[:front_end]
	lines := strings.split_after(head, "\n", context.temp_allocator)
	closing := -1
	for l, i in lines do if i > 0 && strings.trim_right(l, "\r\n") == "---" do closing = i
	b := strings.builder_make(context.temp_allocator)
	done := false
	for l, i in lines {
		bare := strings.trim_right(l, "\r\n")
		if !done && i > 0 && i < closing && strings.has_prefix(bare, key) && strings.has_prefix(bare[len(key):], ":") {
			done = true
			if value == "" do continue
			fmt.sbprintf(&b, "%s: %s%s", key, value, l[len(bare):])
			continue
		}
		if !done && i == closing {
			done = true
			if value != "" do fmt.sbprintf(&b, "%s: %s%s", key, value, note_eol(text))
		}
		strings.write_string(&b, l)
	}
	strings.write_string(&b, text[front_end:])
	return strings.to_string(b)
}

// text with its `## Check` section holding cmd in a fenced block ("" = the section goes): put
// before `## Recent runs` when missing (else at the end). The rest stays (temp allocator).
@(private = "file")
job_draft_check_set :: proc(text, cmd: string) -> string {
	_, body, front_end, ok := note_split(text)
	if !ok do return text
	eol := note_eol(text)
	lines := strings.split_lines(strings.trim_suffix(body, "\n"), context.temp_allocator)
	heading_is :: proc(line, name: string) -> bool {
		l := strings.trim_right(line, "\r")
		return strings.has_prefix(l, "## ") && strings.equal_fold(strings.trim_space(l[3:]), name)
	}
	start, end, recent := -1, len(lines), -1
	for l, i in lines {
		if start >= 0 && end == len(lines) && i > start && note_known_heading(l) do end = i
		if start < 0 && heading_is(l, "check") do start = i
		if recent < 0 && heading_is(l, "recent runs") do recent = i
	}
	section := make([dynamic]string, context.temp_allocator)
	if cmd != "" {
		append(&section, "## Check", "```sh")
		for l in strings.split_lines(cmd, context.temp_allocator) do append(&section, strings.trim_right(l, "\r"))
		append(&section, "```", "")
	}
	out := make([dynamic]string, context.temp_allocator)
	switch {
	case start >= 0:
		append(&out, ..lines[:start])
		append(&out, ..section[:end == len(lines) ? max(len(section) - 1, 0) : len(section)]) // the last section: no blank line after it
		append(&out, ..lines[end:])
	case recent >= 0:
		append(&out, ..lines[:recent])
		append(&out, ..section[:])
		append(&out, ..lines[recent:])
	case:
		append(&out, ..lines)
		if len(section) > 0 {
			if len(out) > 0 && strings.trim_space(out[len(out) - 1]) != "" do append(&out, "")
			append(&out, ..section[:len(section) - 1])
		}
	}
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, text[:front_end])
	for l in out {
		strings.write_string(&b, strings.trim_right(l, "\r"))
		strings.write_string(&b, eol)
	}
	return strings.to_string(b)
}

@(private = "file")
job_draft_form_json :: proc(b: ^strings.Builder, f: Job_Form, x: Job_Draft_Extra) {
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
	kv(b, "enabled", x.enabled ? "true" : "false")
	kv(b, "touches", x.touches)
	kv(b, "worktree", x.worktree)
	strings.write_string(b, `"check":`)
	json_quote(b, x.check)
	strings.write_byte(b, '}')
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
