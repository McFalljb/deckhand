package core

// The job sheet's form (ui_job_sheet.odin) and the note it writes. The note
// stays the source of truth: the form is read from a note and written into
// one, changing only the frontmatter keys it shows (script_timeout, script_env, max_sessions and
// handoff_model too), the `# Title` line and the `## Prompt`, `## Script` and `## Handoff`
// sections. Every other line (unknown keys, comments, `id`, run_agent, `## Recent runs`) stays as
// it is, and so does a key or section whose value did not change; an empty `## Prompt` or
// `## Handoff` the form leaves empty goes. A note's `## Check` (the old name of `## Script`) is the
// form's script too, and keeps its heading. Only a note of at most one Script, Prompt and Handoff,
// none of them named, reads as a form (job_form_from_note says why not): a job of more steps (a
// second Prompt or Script, a Follow-up: docs/ATLAS.md §3.9) stays a note, as does one with two
// Handoffs or both a Script and a Check.
//
// Schedule presets → schedule strings (schedule_parse reads them):
//   manual → "manual"; hourly → "0 * * * *"; every N hours → "every Nh";
//   daily at HH:MM → "MM HH * * *"; weekdays at HH:MM → "MM HH * * 1-5";
//   custom → the text as typed (cron, "every …", "at …").

import "core:fmt"
import "core:strconv"
import "core:strings"

Job_Form :: struct {
	name:        string,
	for_project: string, // the owner: a project's folder (~/…) or name, atlas, chats, none; "" = none set
	folder:      string, // as written (~/… or absolute)
	schedule:    string,
	prompt:      string,
	access:      string, // read | full
	notify:      string, // always | attention | never
	model:       string, // the advanced ones: "" = not set
	hours:       string,
	max_cost:    string,
	timeout:     string,
	max_turns:   string,
	disabled:    bool,   // false = enabled: true (default for new jobs); true = enabled: false or no enabled line
	touches:     string, // comma-separated paths/areas, an item holding a comma in double quotes (touches_split); written as a YAML [a, b] list
	worktree:    string, // "" | "false" | "true"
	check:       string, // the ## Script (or ## Check) section's command ("" = none)
	script_timeout: string, // "" = not set (5m)
	script_env:  string, // names, comma-separated (values: Deckhand's environment, never in the note); a YAML [A, B] list
	handoff:     string, // the ## Handoff section's prompt ("" = none)
	max_sessions: string, // "" = not set (5)
	handoff_model: string, // "" = pi's default
}

// The frontmatter keys the form writes, in the order new ones are added.
JOB_FORM_KEYS := [?]string{"summary", "enabled", "schedule", "folder", "for_project", "access", "worktree", "notify", "touches", "model", "hours", "max_cost", "timeout", "max_turns", "script_timeout", "script_env", "max_sessions", "handoff_model"}

// The keys written as a YAML [a, b] list (compared as items: an unchanged list keeps its line).
@(private = "file")
form_list_key :: proc(k: string) -> bool {return k == "touches" || k == "script_env"}

// The form's text of a list key.
@(private = "file")
form_list_text :: proc(f: Job_Form, k: string) -> string {return k == "touches" ? f.touches : f.script_env}

// The form's touches text as items: split at commas outside double quotes; a quoted item keeps
// its commas ("" inside quotes is a quote). Empty items go.
touches_split :: proc(s: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	quoted, in_q := false, false
	flush :: proc(out: ^[dynamic]string, b: ^strings.Builder, quoted: bool) {
		item := strings.to_string(b^)
		if !quoted do item = strings.trim_space(item)
		if item != "" do append(out, strings.clone(item, context.temp_allocator))
		strings.builder_reset(b)
	}
	for i := 0; i < len(s); i += 1 {
		c := s[i]
		switch {
		case in_q && c == '"' && i + 1 < len(s) && s[i + 1] == '"':
			strings.write_byte(&b, '"')
			i += 1
		case c == '"' && (in_q || strings.trim_space(strings.to_string(b)) == ""):
			if !in_q do strings.builder_reset(&b) // spaces before the opening quote
			in_q, quoted = !in_q, true
		case c == ',' && !in_q:
			flush(&out, &b, quoted)
			quoted = false
		case quoted && !in_q && (c == ' ' || c == '\t'): // spaces after the closing quote
		case:
			strings.write_byte(&b, c)
		}
	}
	flush(&out, &b, quoted)
	return out[:]
}

// The items as the form shows them: comma-separated, an item holding a comma or a quote (or
// edge spaces) in double quotes.
touches_join :: proc(items: []string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for it, i in items {
		if i > 0 do strings.write_string(&b, ", ")
		if strings.contains_any(it, ",\"") || it != strings.trim_space(it) {
			strings.write_byte(&b, '"')
			for c in transmute([]u8)it {
				if c == '"' do strings.write_byte(&b, '"')
				strings.write_byte(&b, c)
			}
			strings.write_byte(&b, '"')
		} else {
			strings.write_string(&b, it)
		}
	}
	return strings.to_string(b)
}

@(private = "file")
format_touches_yaml :: proc(s: string) -> string {
	items := touches_split(s)
	if len(items) == 0 do return ""
	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '[')
	for p, n in items {
		if n > 0 do strings.write_string(&b, ", ")
		strings.write_string(&b, yaml_quote(p))
	}
	strings.write_byte(&b, ']')
	return strings.to_string(b)
}

// The form's value for a key.
@(private = "file")
form_value :: proc(f: Job_Form, key: string, summary := "") -> string {
	switch key {
	case "summary":     return summary != "" ? summary : f.name
	case "enabled":     return f.disabled ? "false" : "true"
	case "schedule":    return f.schedule
	case "folder":      return f.folder
	case "for_project": return f.for_project
	case "access":      return f.access
	case "worktree":    return f.worktree
	case "notify":      return f.notify
	case "touches":     return format_touches_yaml(f.touches)
	case "model":       return f.model
	case "hours":       return f.hours
	case "max_cost":    return f.max_cost
	case "timeout":     return f.timeout
	case "max_turns":   return f.max_turns
	case "script_timeout": return f.script_timeout
	case "script_env":  return format_touches_yaml(f.script_env)
	case "max_sessions": return f.max_sessions
	case "handoff_model": return f.handoff_model
	}
	return ""
}

// The index of the note's title line: its first `# ` line before the first
// `## ` (one inside a section, say ## Check, is not it); -1 when none.
@(private = "file")
title_index :: proc(lines: []string) -> int {
	for l, i in lines {
		if strings.has_prefix(l, "## ") do break
		if strings.has_prefix(l, "# ") do return i
	}
	return -1
}

// The note's title: its title line, else its summary.
@(private = "file")
note_title :: proc(body: string, summary: string) -> string {
	lines := strings.split_lines(body, context.temp_allocator)
	if i := title_index(lines); i >= 0 do return strings.trim_space(strings.trim_right(lines[i][2:], "\r"))
	return summary
}

// The form from a note (temp allocator); err when it cannot be read as one.
job_form_from_note :: proc(text: string) -> (f: Job_Form, err: string) {
	vals, ferr, ok := note_front_values(text)
	if !ok do return f, ferr
	_, body, _, _ := note_split(text)
	// two of a section the form edits: which one it would write is a guess (a ## Check is a
	// Script); steps in order (or named ones) the form has no fields for yet
	shape := note_steps_shape(body)
	switch {
	case shape.counts[.Handoff] > 1: return f, "it has two ## Handoff sections"
	case shape.script_and_check:     return f, "it has two ## Script sections"
	case shape.named && shape.n == 1: return f, "this job names its step: edit it in the note"
	case shape.named:                return f, "this job names its steps: edit it in the note"
	case !shape.legacy && shape.n != 1: return f, fmt.tprintf("this job has %d steps: edit it in the note", shape.n)
	case !shape.legacy:              return f, "this job's one step is a ## Follow-up: edit it in the note"
	}
	f.name = note_title(body, vals["summary"])
	f.for_project = vals["for_project"]
	f.folder = vals["folder"]
	f.schedule = vals["schedule"]
	prompt, _ := note_section(body, "prompt")
	f.prompt = strings.trim_space(prompt)
	f.access = vals["access"] != "" ? vals["access"] : "read"
	f.notify = vals["notify"] != "" ? vals["notify"] : "always"
	f.model, f.hours, f.max_cost, f.timeout, f.max_turns = vals["model"], vals["hours"], vals["max_cost"], vals["timeout"], vals["max_turns"]
	f.disabled = vals["enabled"] != "true" // as job_parse: only enabled: true runs
	if list, has_t := note_front_list_values(text, "touches"); has_t && len(list) > 0 {
		f.touches = touches_join(list)
	}
	f.worktree = vals["worktree"]
	chk_sec, has_chk := note_section(body, "script")
	if !has_chk do chk_sec, has_chk = note_section(body, "check")
	if has_chk do f.check = note_fenced(chk_sec)
	f.script_timeout, f.max_sessions, f.handoff_model = vals["script_timeout"], vals["max_sessions"], vals["handoff_model"]
	if list, has_e := note_front_list_values(text, "script_env"); has_e && len(list) > 0 do f.script_env = touches_join(list)
	if ho, has_ho := note_section(body, "handoff"); has_ho do f.handoff = strings.trim_space(ho)
	return f, ""
}

// What is wrong with the form before it becomes a note ("" = nothing).
job_form_check :: proc(f: Job_Form) -> string {
	if strings.trim_space(f.name) == "" do return "Name: give the job a name"
	if strings.contains_any(f.name, "\r\n") do return "Name: one line"
	// no prompt: the script's changes are the report (docs/ATLAS.md §3.3)
	if strings.trim_space(f.prompt) == "" && strings.trim_space(f.check) == "" do return "Prompt: say what the job should do"
	for l in strings.split_lines(f.prompt, context.temp_allocator) do if note_known_heading(l) do return "Prompt: it cannot hold a " + NOTE_HEADINGS
	if chk := strings.trim_space(f.check); chk != "" {
		for l in strings.split_lines(chk, context.temp_allocator) {
			if note_known_heading(l) do return "Script: it cannot hold a " + NOTE_HEADINGS
			if strings.has_prefix(strings.trim_space(l), "```") do return "Script: do not include ``` fence lines"
		}
	}
	for l in strings.split_lines(f.handoff, context.temp_allocator) do if note_known_heading(l) do return "Handoff: it cannot hold a " + NOTE_HEADINGS
	// names only (the parser says which one is not a name; a ] or a quote would break the list)
	for n in touches_split(f.script_env) do if strings.contains_any(n, "[]\"'\r\n") do return fmt.tprintf("Script env: %q is not an environment variable name", n)
	for k in JOB_FORM_KEYS do if strings.contains_any(form_value(f, k), "\r\n") do return fmt.tprintf("%s: one line", k)
	return ""
}

// base with the form written into it (temp allocator). base must have
// frontmatter (a new note starts from job_template). Keys the form leaves
// empty are removed (the required ones parse as errors then); a key whose
// value did not change keeps its line as it was.
job_note_apply_form :: proc(base: string, f: Job_Form, check := true) -> (text: string, err: string) {
	if check do if e := job_form_check(f); e != "" do return "", e
	vals, ferr, ok := note_front_values(base)
	if !ok do return "", ferr
	eol := note_eol(base)
	_, body, front_end, _ := note_split(base)
	head := base[:front_end]
	// summary: a summary of its own stays; one that was the title follows the name
	summary := ""
	if old, has := vals["summary"]; has && old != note_title(body, old) do summary = old
	b := strings.builder_make(context.temp_allocator)
	done := make(map[string]bool, context.temp_allocator)
	lines := strings.split_after(head, "\n", context.temp_allocator)
	closing := -1
	for l, i in lines do if i > 0 && strings.trim_right(l, "\r\n") == "---" do closing = i
	for l, i in lines {
		bare := strings.trim_right(l, "\r\n")
		if i == closing {
			// the closing line: the form's keys that were not there go before it
			for k in JOB_FORM_KEYS {
				if done[k] do continue
				if k == "enabled" && f.disabled do continue // no enabled line already means disabled
				v := strings.trim_space(form_value(f, k, summary))
				if v == "" do continue
				if form_list_key(k) {
					fmt.sbprintf(&b, "%s: %s%s", k, v, eol)
				} else {
					fmt.sbprintf(&b, "%s: %s%s", k, yaml_quote(v), eol)
				}
			}
			strings.write_string(&b, l)
			continue
		}
		key := ""
		if i > 0 && !strings.has_prefix(bare, "#") && !strings.has_prefix(bare, " ") {
			if c := strings.index_byte(bare, ':'); c > 0 do key = bare[:c]
		}
		managed := false
		for k in JOB_FORM_KEYS do if k == key do managed = true
		if !managed || done[key] {
			strings.write_string(&b, l)
			continue
		}
		done[key] = true
		v := strings.trim_space(form_value(f, key, summary))
		if v == "" do continue // cleared: the line goes
		if form_list_key(key) {
			// the same items (compared as items, never as text): its line stays as it was
			old_items, has_old := note_front_list_values(base, key)
			new_items := touches_split(form_list_text(f, key))
			same := has_old && len(new_items) == len(old_items)
			if same do for it, n in new_items do if it != old_items[n] do same = false
			if same {
				strings.write_string(&b, l)
				continue
			}
			fmt.sbprintf(&b, "%s: %s%s", key, v, eol)
			continue
		}
		if old, has := vals[key]; has && old == v {
			strings.write_string(&b, l) // unchanged: its quoting and comment stay
			continue
		}
		fmt.sbprintf(&b, "%s: %s%s", key, yaml_quote(v), eol)
	}
	// the body: the title, then the Prompt section, then optional Check section
	name := strings.trim_space(one_line(f.name, context.temp_allocator))
	prompt := strings.trim_space(f.prompt)
	blines := strings.split_lines(body, context.temp_allocator)
	out := make([dynamic]string, context.temp_allocator)
	append(&out, ..blines)
	if ti := title_index(blines); ti >= 0 do out[ti] = fmt.tprintf("# %s", name)
	else {
		// no title: one after the frontmatter
		at := 0
		for at < len(out) && strings.trim_space(out[at]) == "" do at += 1
		inject_at(&out, at, fmt.tprintf("# %s", name), "")
	}
	start, end := -1, len(out)
	for l, i in out {
		n := strings.trim_right(l, "\r")
		if start >= 0 && note_known_heading(n) {
			end = i
			break
		}
		if start < 0 && strings.has_prefix(n, "## ") && strings.equal_fold(strings.trim_space(n[3:]), "prompt") do start = i
	}
	section := make([dynamic]string, context.temp_allocator)
	for l in strings.split_lines(prompt, context.temp_allocator) do append(&section, strings.trim_right(l, "\r"))
	final := make([dynamic]string, context.temp_allocator)
	if start < 0 && prompt == "" {
		// no Prompt section and none wanted (a script's job): none is added
		append(&final, ..out[:])
	} else if start < 0 {
		// no Prompt section: after the title
		at := title_index(out[:]) + 1
		append(&final, ..out[:at])
		append(&final, "", "## Prompt")
		append(&final, ..section[:])
		append(&final, "")
		rest := out[at:]
		for len(rest) > 0 && strings.trim_space(rest[0]) == "" do rest = rest[1:]
		append(&final, ..rest)
	} else if prompt == "" && strings.trim_space(strings.join(out[start + 1:end], "\n", context.temp_allocator)) == "" {
		// an empty Prompt section, still empty (a script's job, a new one from the template): it goes
		append(&final, ..out[:start])
		if end >= len(out) do for len(final) > 0 && strings.trim_space(final[len(final) - 1]) == "" do pop(&final)
		append(&final, ..out[end:])
	} else {
		append(&final, ..out[:start + 1])
		append(&final, ..section[:])
		if end < len(out) do append(&final, "")
		append(&final, ..out[end:])
	}

	// Update or insert/remove the ## Script section (a ## Check one keeps its heading) when f.check is set or a fenced one was cleared.
	chk_want := strings.trim_space(f.check)
	c_start, c_end := -1, len(final)
	c_head := "## Script"
	for l, i in final {
		n := strings.trim_right(l, "\r")
		if c_start >= 0 && note_known_heading(n) {
			c_end = i
			break
		}
		if c_start < 0 && strings.has_prefix(n, "## ") && (strings.equal_fold(strings.trim_space(n[3:]), "script") || strings.equal_fold(strings.trim_space(n[3:]), "check")) {
			c_start = i
			c_head = n
		}
	}
	existing_chk_fenced := ""
	if c_start >= 0 {
		existing_chk_fenced = note_fenced(strings.join(final[c_start + 1:c_end], "\n", context.temp_allocator))
	}
	if chk_want != existing_chk_fenced {
		next_final := make([dynamic]string, context.temp_allocator)
		if chk_want != "" {
			chk_lines := make([dynamic]string, context.temp_allocator)
			append(&chk_lines, c_head, "```sh")
			for l in strings.split_lines(chk_want, context.temp_allocator) do append(&chk_lines, strings.trim_right(l, "\r"))
			append(&chk_lines, "```")
			if c_start >= 0 {
				append(&next_final, ..final[:c_start])
				append(&next_final, ..chk_lines[:])
				if c_end < len(final) do append(&next_final, "")
				append(&next_final, ..final[c_end:])
			} else {
				// Insert before ## Recent runs if present, else at end
				rec_at := -1
				for l, i in final {
					n := strings.trim_right(l, "\r")
					if strings.has_prefix(n, "## ") && strings.equal_fold(strings.trim_space(n[3:]), "recent runs") {
						rec_at = i
						break
					}
				}
				if rec_at >= 0 {
					append(&next_final, ..final[:rec_at])
					if len(next_final) > 0 && strings.trim_space(next_final[len(next_final) - 1]) != "" do append(&next_final, "")
					append(&next_final, ..chk_lines[:])
					append(&next_final, "")
					append(&next_final, ..final[rec_at:])
				} else {
					append(&next_final, ..final[:])
					if len(next_final) > 0 && strings.trim_space(next_final[len(next_final) - 1]) != "" do append(&next_final, "")
					append(&next_final, ..chk_lines[:])
				}
			}
		} else if c_start >= 0 && existing_chk_fenced != "" {
			// User cleared a fenced ## Script section: drop it cleanly
			append(&next_final, ..final[:c_start])
			for len(next_final) > 0 && strings.trim_space(next_final[len(next_final) - 1]) == "" && c_end >= len(final) {
				pop(&next_final)
			}
			append(&next_final, ..final[c_end:])
		} else {
			append(&next_final, ..final[:])
		}
		final = next_final
	}

	final = form_set_handoff(final, strings.trim_space(f.handoff))

	for l, i in final {
		if i > 0 do strings.write_string(&b, eol)
		strings.write_string(&b, strings.trim_right(l, "\r"))
	}
	text = strings.to_string(b)
	if !strings.has_suffix(text, "\n") do text = strings.concatenate({text, eol}, context.temp_allocator)
	return text, ""
}

// lines with the ## Handoff section's text set to want (temp): an unchanged one stays as it was;
// a new one goes before ## Recent runs (else at the end); "" drops the section (an empty one too).
@(private = "file")
form_set_handoff :: proc(lines: [dynamic]string, want: string) -> [dynamic]string {
	start, end := -1, len(lines)
	for l, i in lines {
		n := strings.trim_right(l, "\r")
		if start >= 0 && note_known_heading(n) {
			end = i
			break
		}
		if start < 0 && strings.has_prefix(n, "## ") && strings.equal_fold(strings.trim_space(n[3:]), "handoff") do start = i
	}
	if start >= 0 && want != "" && strings.trim_space(strings.join(lines[start + 1:end], "\n", context.temp_allocator)) == want do return lines
	if start < 0 && want == "" do return lines
	out := make([dynamic]string, context.temp_allocator)
	sec := make([dynamic]string, context.temp_allocator)
	if want != "" {
		append(&sec, start >= 0 ? strings.trim_right(lines[start], "\r") : "## Handoff")
		for l in strings.split_lines(want, context.temp_allocator) do append(&sec, strings.trim_right(l, "\r"))
	}
	if start >= 0 {
		append(&out, ..lines[:start])
		if want == "" {
			// dropped: no blank lines left where it was at the end
			if end >= len(lines) do for len(out) > 0 && strings.trim_space(out[len(out) - 1]) == "" do pop(&out)
		} else {
			append(&out, ..sec[:])
			if end < len(lines) do append(&out, "")
		}
		append(&out, ..lines[end:])
		return out
	}
	at := len(lines)
	for l, i in lines {
		n := strings.trim_right(l, "\r")
		if strings.has_prefix(n, "## ") && strings.equal_fold(strings.trim_space(n[3:]), "recent runs") {
			at = i
			break
		}
	}
	append(&out, ..lines[:at])
	for len(out) > 0 && strings.trim_space(out[len(out) - 1]) == "" do pop(&out)
	if len(out) > 0 do append(&out, "")
	append(&out, ..sec[:])
	if at < len(lines) do append(&out, "")
	append(&out, ..lines[at:])
	return out
}

// A new note from the form: the template (id, date; its Prompt empty: the form's, or none for a
// script's job), with the form in it.
job_form_new_note :: proc(f: Job_Form, id, date: string, check := true) -> (string, string) {
	base := job_template(id, one_line(strings.trim_space(f.name) != "" ? f.name : "New job", context.temp_allocator), "manual", "", "~", date, f.for_project)
	return job_note_apply_form(base, f, check)
}

// ---- schedule presets ----

Sched_Preset :: enum u8 {
	Manual,
	Hourly,
	Every_Hours,
	Daily,
	Weekdays,
	Custom,
}
SCHED_PRESET_LABELS := [Sched_Preset]string {
	.Manual      = "Manual",
	.Hourly      = "Hourly",
	.Every_Hours = "Every N hours",
	.Daily       = "Daily",
	.Weekdays    = "Weekdays",
	.Custom      = "Custom",
}

// "HH:MM" → hour, minute.
@(private = "file")
parse_hhmm :: proc(s: string) -> (h, m: int, ok: bool) {
	a, _, b := strings.partition(strings.trim_space(s), ":")
	hh, ok1 := strconv.parse_int(a, 10)
	mm, ok2 := strconv.parse_int(b, 10)
	if !ok1 || !ok2 || len(b) != 2 || hh < 0 || hh > 23 || mm < 0 || mm > 59 do return 0, 0, false
	return hh, mm, true
}

EVERY_HOURS_MAX :: 168 // a week

// The schedule string of a preset (temp); err when its value is not right.
sched_preset_text :: proc(p: Sched_Preset, every_n, at, custom: string) -> (string, string) {
	switch p {
	case .Manual: return "manual", ""
	case .Hourly: return "0 * * * *", ""
	case .Every_Hours:
		n, ok := strconv.parse_int(strings.trim_space(every_n), 10)
		if !ok || n < 1 || n > EVERY_HOURS_MAX do return "", fmt.tprintf("Every N hours: a number of hours, 1 to %d", EVERY_HOURS_MAX)
		return fmt.tprintf("every %dh", n), ""
	case .Daily, .Weekdays:
		h, m, ok := parse_hhmm(at)
		if !ok do return "", "At: a time as HH:MM (24 h), e.g. 07:30"
		return fmt.tprintf("%d %d * * %s", m, h, p == .Daily ? "*" : "1-5"), ""
	case .Custom: return strings.trim_space(custom), ""
	}
	return "", ""
}

// The preset a schedule string is (Custom when none), with its values.
sched_preset_detect :: proc(s: string) -> (p: Sched_Preset, every_n, at: string) {
	t := strings.trim_space(s)
	if t == "manual" || t == "" do return .Manual, "", ""
	if t == "0 * * * *" do return .Hourly, "", ""
	if strings.has_prefix(t, "every ") && strings.has_suffix(t, "h") {
		n, ok := strconv.parse_int(t[6:len(t) - 1], 10)
		if ok && n >= 1 && n <= EVERY_HOURS_MAX do return .Every_Hours, fmt.tprintf("%d", n), ""
	}
	f := strings.fields(t, context.temp_allocator)
	if len(f) == 5 && f[2] == "*" && f[3] == "*" && (f[4] == "*" || f[4] == "1-5") {
		m, ok1 := strconv.parse_int(f[0], 10)
		h, ok2 := strconv.parse_int(f[1], 10)
		if ok1 && ok2 && m >= 0 && m < 60 && h >= 0 && h < 24 do return f[4] == "*" ? .Daily : .Weekdays, "", fmt.tprintf("%02d:%02d", h, m)
	}
	return .Custom, "", ""
}

// "next run: Mon 03 Nov 07:00 (local)", "runs only when you click Run now",
// or why the schedule does not parse.
sched_next_text :: proc(s: string) -> (text: string, ok: bool) {
	sc, err := schedule_parse(s)
	if err != "" do return fmt.tprintf("Schedule: %s", err), false
	if sc.kind == .Manual do return "Runs only when you click Run now", true
	now := jobs_now()
	next := schedule_next(sc, now, 0)
	if next <= 0 do return "No next run", true
	if sc.kind == .At && next <= now do return "That time has passed", false
	c, wday := unix_to_local(next)
	days := [7]string{"Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"}
	return fmt.tprintf("Next run: %s %04d-%02d-%02d %02d:%02d", days[wday % 7], c.year, c.month, c.day, c.hour, c.minute), true
}
