package core

// The job sheet's form (ui_job_sheet.odin) and the note it writes. The note
// stays the source of truth: the form is read from a note and written into
// one, changing only the frontmatter keys it shows (script_timeout, script_env, max_sessions and
// handoff_model too), the `# Title` line and the steps (`## Script`, `## Prompt`, `## Follow-up`,
// `## Handoff`, each optionally named: docs/ATLAS.md §3.9). Every other line (unknown keys,
// comments, `id`, run_agent, `## Recent runs`, the text before the first step) stays as it is, and
// so does a key or a step whose value did not change; an empty `## Prompt` or `## Handoff` the
// form leaves empty goes. A note's `## Check` (the old name of `## Script`) is a Script, and keeps
// its heading.
//
// The steps are a list (Job_Form.steps; the sheets add, remove, move and name them). Each step
// read from the note remembers which one it was (`from`), so Save edits a changed step in place
// and adds a new one next to the step above it in the list; only a list in another order than the
// note's rewrites the steps, together, where the first one was. A note as notes were before steps
// (at most one Script, Prompt and Handoff, no names: `legacy`) reads as the fields prompt, check and
// handoff (job_form_steps makes them a list, in the order they run: Script, Prompt, Handoff), and
// keeps its layout unless the list grows or a step is named (then it runs in the order written:
// the list's). Unnamed, its order may not change: it runs Script, Prompt, Handoff wherever
// written, so form_steps_check refuses another. A note with two Handoffs, both a Script
// and a Check, a ## Recent runs between its steps or more than JOB_STEPS_MAX steps does not read
// as a form (job_form_from_note says why): it stays a note.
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
	// the steps as a list (stepped), in the order they run; not stepped: prompt, check and handoff
	// are its steps, as before steps (job_form_steps)
	stepped:     bool,
	n_steps:     int,
	steps:       [JOB_STEPS_MAX]Job_Form_Step,
}

// A step of the form's list: its kind, name and text, and the step of the note it was read from
// (`from`: note_step_spans' index + 1; 0 = a new one), so Save rewrites only what changed.
Job_Form_Step :: struct {
	kind: Job_Step_Kind,
	name: string, // "" = none
	text: string, // a Script's command (no ``` lines); else its text
	from: int,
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
	// Script); lines between steps that are no step's, and more steps than the list holds
	shape := note_steps_shape(body)
	spans, between := note_step_spans(strings.split_lines(body, context.temp_allocator))
	switch {
	case shape.counts[.Handoff] > 1: return f, "it has two ## Handoff sections"
	case shape.script_and_check:     return f, "it has two ## Script sections"
	case len(spans) > JOB_STEPS_MAX: return f, fmt.tprintf("it has %d steps, more than %d: edit it in the note", len(spans), JOB_STEPS_MAX)
	case between && !shape.legacy:   return f, "it has a ## Recent runs section between its steps: edit it in the note"
	}
	f.name = note_title(body, vals["summary"])
	f.for_project = vals["for_project"]
	f.folder = vals["folder"]
	f.schedule = vals["schedule"]
	f.access = vals["access"] != "" ? vals["access"] : "read"
	f.notify = vals["notify"] != "" ? vals["notify"] : "always"
	f.model, f.hours, f.max_cost, f.timeout, f.max_turns = vals["model"], vals["hours"], vals["max_cost"], vals["timeout"], vals["max_turns"]
	f.disabled = vals["enabled"] != "true" // as job_parse: only enabled: true runs
	if list, has_t := note_front_list_values(text, "touches"); has_t && len(list) > 0 {
		f.touches = touches_join(list)
	}
	f.worktree = vals["worktree"]
	f.script_timeout, f.max_sessions, f.handoff_model = vals["script_timeout"], vals["max_sessions"], vals["handoff_model"]
	if list, has_e := note_front_list_values(text, "script_env"); has_e && len(list) > 0 do f.script_env = touches_join(list)
	if shape.legacy {
		// as before steps (no step named): the fields
		prompt, _ := note_section(body, "prompt")
		f.prompt = strings.trim_space(prompt)
		chk_sec, has_chk := note_section(body, "script")
		if !has_chk do chk_sec, has_chk = note_section(body, "check")
		if has_chk do f.check = note_fenced(chk_sec)
		if ho, has_ho := note_section(body, "handoff"); has_ho do f.handoff = strings.trim_space(ho)
		return f, ""
	}
	// the steps, in the order they run: as written (a step named, or more than the legacy shape)
	f.stepped = true
	for s, i in spans {
		f.steps[f.n_steps] = {kind = s.kind, name = s.name, text = s.text, from = i + 1}
		f.n_steps += 1
	}
	return f, ""
}

// f with its steps as a list (temp): a form of the fields (as before steps) gets its Script, Prompt
// and Handoff, in the order they run, each the base note's step of its kind if it has one (an empty
// Prompt or Handoff is none: it goes). The sheets edit this list; job_note_apply_form writes it.
job_form_steps :: proc(f: Job_Form, base: string) -> Job_Form {
	if f.stepped do return f
	g := f
	g.stepped = true
	_, body, _, _ := note_split(base)
	spans, _ := note_step_spans(strings.split_lines(body, context.temp_allocator))
	for kind in ([]Job_Step_Kind{.Script, .Prompt, .Handoff}) {
		want := strings.trim_space(kind == .Script ? f.check : kind == .Prompt ? f.prompt : f.handoff)
		from := 0
		for s, i in spans do if s.kind == kind && from == 0 do from = i + 1
		if want == "" && (from == 0 || kind != .Script) do continue
		g.steps[g.n_steps] = {kind = kind, name = from > 0 ? spans[from - 1].name : "", text = want, from = from}
		g.n_steps += 1
	}
	return g
}

// Adds an empty step of kind to the list (after the others; before a Handoff that ends it, unless
// it is one): its index, or why not (-1).
job_form_step_add :: proc(f: ^Job_Form, kind: Job_Step_Kind) -> (int, string) {
	if f.n_steps >= JOB_STEPS_MAX do return -1, fmt.tprintf("at most %d steps", JOB_STEPS_MAX)
	at := f.n_steps
	if kind != .Handoff && at > 0 && f.steps[at - 1].kind == .Handoff do at -= 1
	for i := f.n_steps; i > at; i -= 1 do f.steps[i] = f.steps[i - 1]
	f.steps[at] = {kind = kind}
	f.n_steps += 1
	f.stepped = true
	return at, ""
}

job_form_step_remove :: proc(f: ^Job_Form, i: int) {
	if i < 0 || i >= f.n_steps do return
	for k in i ..< f.n_steps - 1 do f.steps[k] = f.steps[k + 1]
	f.n_steps -= 1
	f.steps[f.n_steps] = {}
}

// Moves step i up (-1) or down (1); false: it is first or last already.
job_form_step_move :: proc(f: ^Job_Form, i, by: int) -> bool {
	to := i + by
	if i < 0 || i >= f.n_steps || to < 0 || to >= f.n_steps do return false
	f.steps[i], f.steps[to] = f.steps[to], f.steps[i]
	return true
}

// What step i of the list can say, as its hint under it (temp; "" = nothing: a Script, whose
// text is shell). A list of the legacy shape with no names fills only {script_output} in a
// prompt and the item's own in the Handoff, as notes did before steps (a legacy run).
job_form_step_hint :: proc(f: Job_Form, i: int) -> string {
	f := f // (its list sliced)
	if i < 0 || i >= f.n_steps do return ""
	st := f.steps[i]
	counts: [Job_Step_Kind]int
	named, script_above, script := false, false, false
	for s, k in f.steps[:f.n_steps] {
		counts[s.kind] += 1
		if s.name != "" do named = true
		if s.kind == .Script {
			script = true
			if k < i do script_above = true
		}
	}
	plain := job_steps_legacy(counts, named)
	b := strings.builder_make(context.temp_allocator)
	switch st.kind {
	case .Script: return ""
	case .Prompt, .Follow_Up:
		if plain {
			if !script do return ""
			return "It can say {script_output}: the path of the script's output"
		}
		strings.write_string(&b, "It can say {out} (where its output goes)")
		if i > 0 do strings.write_string(&b, ", {prev} (the step above's output)")
	case .Handoff:
		strings.write_string(&b, "One pi session per item, each with this prompt. It can say {key} {folder} {title} {item_file}")
		if plain do return strings.to_string(b)
		if i > 0 do strings.write_string(&b, ", {prev} (the step above's output)")
	}
	for s in f.steps[:i] do if s.name != "" do fmt.sbprintf(&b, ", {{%s}}", s.name)
	if st.kind != .Handoff && script_above do strings.write_string(&b, ", {script_output} (the first script's output)")
	return strings.to_string(b)
}

// The steps' list check (job_form_check): each step's name and text, then their order, as
// job_parse says it.
@(private = "file")
form_steps_check :: proc(f: Job_Form) -> string {
	f := f // (its list sliced)
	if f.n_steps == 0 do return "Steps: add one (a Prompt says what pi should do)"
	steps := make([]Job_Step, f.n_steps, context.temp_allocator)
	names := make(map[string]bool, context.temp_allocator)
	for st, i in f.steps[:f.n_steps] {
		label := fmt.tprintf("Step %d (%s)", i + 1, JOB_STEP_HEADINGS[st.kind])
		if st.name != "" {
			if !step_name_valid(st.name) do return fmt.tprintf("%s: a name is letters, digits, _ and - (not only digits), at most %d", label, JOB_STEP_NAME_MAX)
			if job_step_name_taken(st.name) do return fmt.tprintf(JOB_STEP_ERR_PLACEHOLDER, st.name)
			low := strings.to_lower(st.name, context.temp_allocator)
			if names[low] do return fmt.tprintf(JOB_STEP_ERR_TWO_NAMES, st.name)
			names[low] = true
		}
		text := strings.trim_space(st.text)
		// (a Script the note has with no command stays as it is, job_parse warns; one whose command
		// was cleared: job_note_apply_form)
		if text == "" && st.kind == .Script && st.from == 0 do return fmt.tprintf(JOB_FORM_ERR_SCRIPT_EMPTY, i + 1)
		if text == "" && st.kind != .Script do return fmt.tprintf("%s: empty: write it, or remove the step", label)
		for l in strings.split_lines(text, context.temp_allocator) {
			if note_known_heading(l) do return fmt.tprintf("%s: it cannot hold a %s", label, NOTE_HEADINGS)
			if st.kind == .Script && strings.has_prefix(strings.trim_space(l), "```") do return fmt.tprintf("%s: do not include ``` fence lines", label)
		}
		steps[i] = {st.kind, st.name, text}
	}
	prompt_seen, handoffs := false, 0
	for st in steps do if st.kind == .Handoff do handoffs += 1
	for st, i in steps {
		#partial switch st.kind {
		case .Prompt:    prompt_seen = true
		case .Follow_Up: if !prompt_seen do return fmt.tprintf(JOB_STEP_ERR_FOLLOW_UP, i + 1)
		case .Handoff:
			if handoffs > 1 do return JOB_STEP_ERR_TWO_HANDOFFS
			if i != len(steps) - 1 do return JOB_STEP_ERR_HANDOFF_LAST
		}
	}
	// at most one Script, Prompt and Handoff, none named: job_parse runs them Script, Prompt,
	// Handoff wherever written (a note as notes were before steps), so the list must show that
	// order (a name runs them in the order written)
	counts: [Job_Step_Kind]int
	named := false
	for st in steps {
		counts[st.kind] += 1
		if st.name != "" do named = true
	}
	if job_steps_legacy(counts, named) do for k in 1 ..< len(steps) do if steps[k].kind < steps[k - 1].kind do return JOB_FORM_ERR_LEGACY_ORDER
	for _, i in steps do if e := job_step_forward_ref(steps, i); e != "" do return e
	return ""
}

// The notice a sheet shows under the steps when saving changes how a job runs ("" = none): base
// (the note edited; "" = a new one) is legacy (Script, Prompt, Handoff wherever written; only
// {script_output} filled) and f's list would not be (a step named, or past that shape): its steps
// then run in the order shown, and its prompts' placeholders are filled.
job_form_steps_notice :: proc(base: string, f: Job_Form) -> string {
	if base == "" do return ""
	_, body, _, _ := note_split(base)
	if !note_steps_shape(body).legacy do return ""
	g := job_form_steps(f, base)
	counts: [Job_Step_Kind]int
	named := false
	for st in g.steps[:g.n_steps] {
		counts[st.kind] += 1
		if strings.trim_space(st.name) != "" do named = true
	}
	return job_steps_legacy(counts, named) ? "" : JOB_FORM_NOTICE_STEPS
}
JOB_FORM_NOTICE_STEPS :: "Saving runs this job as steps, in the order shown: {out}, {prev} and step names in prompts become paths"

// A Script step of the list with no command (form_steps_check; job_note_apply_form: one cleared).
JOB_FORM_ERR_SCRIPT_EMPTY :: "Step %d (Script): a Script step needs a command: write one, or remove the step"

// A list of the legacy shape in another order than it runs in (form_steps_check).
JOB_FORM_ERR_LEGACY_ORDER :: "a job with one Script and one Prompt runs the Script first: keep the Script above the Prompt, or add or name a step to run them in the order shown"

// What is wrong with the form before it becomes a note ("" = nothing).
job_form_check :: proc(f: Job_Form) -> string {
	if strings.trim_space(f.name) == "" do return "Name: give the job a name"
	if strings.contains_any(f.name, "\r\n") do return "Name: one line"
	if f.stepped {
		if e := form_steps_check(f); e != "" do return e
	}
	// no prompt: the script's changes are the report (docs/ATLAS.md §3.3)
	if !f.stepped && strings.trim_space(f.prompt) == "" && strings.trim_space(f.check) == "" do return "Prompt: say what the job should do"
	if !f.stepped do for l in strings.split_lines(f.prompt, context.temp_allocator) do if note_known_heading(l) do return "Prompt: it cannot hold a " + NOTE_HEADINGS
	if chk := strings.trim_space(f.check); !f.stepped && chk != "" {
		for l in strings.split_lines(chk, context.temp_allocator) {
			if note_known_heading(l) do return "Script: it cannot hold a " + NOTE_HEADINGS
			if strings.has_prefix(strings.trim_space(l), "```") do return "Script: do not include ``` fence lines"
		}
	}
	if !f.stepped do for l in strings.split_lines(f.handoff, context.temp_allocator) do if note_known_heading(l) do return "Handoff: it cannot hold a " + NOTE_HEADINGS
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
	// a Script of the note whose command the list cleared: never dropped silently
	if check && f.stepped {
		ff := f
		spans, _ := note_step_spans(strings.split_lines(body, context.temp_allocator))
		for st, i in ff.steps[:ff.n_steps] do if st.kind == .Script && st.from > 0 && st.from <= len(spans) && spans[st.from - 1].kind == .Script && spans[st.from - 1].text != "" && strings.trim_space(st.text) == "" {
			return "", fmt.tprintf(JOB_FORM_ERR_SCRIPT_EMPTY, i + 1)
		}
	}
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
	// the body: the title, then the steps
	name := strings.trim_space(one_line(f.name, context.temp_allocator))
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
	final := form_write_steps(out, job_form_steps(f, base))

	for l, i in final {
		if i > 0 do strings.write_string(&b, eol)
		strings.write_string(&b, strings.trim_right(l, "\r"))
	}
	text = strings.to_string(b)
	if !strings.has_suffix(text, "\n") do text = strings.concatenate({text, eol}, context.temp_allocator)
	return text, ""
}

// lines (a note's body, its title set) with the form's steps written into them (temp). A step of
// the note the list keeps stays as written (its heading too: ## Check, its case) unless its text
// changed (its section is written again) or its name did (its heading is). A step the list does
// not keep goes, with its section; an empty Prompt, Follow-up or Handoff is none. When the kept
// steps are in the note's order (or, in a legacy note, in the order they run, nothing added) a
// new step goes next to the one above it in the list (else before the one below it; else where
// the note's first step was, before ## Recent runs, or at the end); otherwise every step is
// written again, in the list's order, where the note's first step was.
@(private = "file")
form_write_steps :: proc(lines: [dynamic]string, f: Job_Form) -> [dynamic]string {
	f := f // (its list sliced)
	spans, _ := note_step_spans(lines[:])
	// the steps written, and each one's step of the note (-1 = new)
	Wr :: struct {
		st: Job_Form_Step,
		k:  int,
	}
	ws := make([dynamic]Wr, context.temp_allocator)
	kept := make([]int, len(spans), context.temp_allocator) // the note's step → its ws index (-1 = goes)
	for &x in kept do x = -1
	for st in f.steps[:f.n_steps] {
		k := st.from - 1
		if k < 0 || k >= len(spans) || spans[k].kind != st.kind || kept[k] >= 0 do k = -1
		text := strings.trim_space(st.text)
		// empty: none (a Script the note has with no command stays as it is; one cleared goes)
		if text == "" && (k < 0 || st.kind != .Script || spans[k].text != "") do continue
		if k >= 0 do kept[k] = len(ws)
		append(&ws, Wr{Job_Form_Step{st.kind, strings.trim_space(st.name), text, st.from}, k})
	}
	// the note written runs as the legacy shape (no step named: Script, Prompt, Handoff wherever
	// written), so its order need not change; else it runs as written, in the list's order
	counts: [Job_Step_Kind]int
	named := false
	for w in ws {
		counts[w.st.kind] += 1
		if w.st.name != "" do named = true
	}
	in_order, by_kind, added := true, true, false
	last_k, last_kind := -1, Job_Step_Kind(0)
	for w in ws {
		if w.k < 0 {
			added = true
			continue
		}
		if w.k < last_k do in_order = false
		if w.st.kind < last_kind do by_kind = false
		last_k, last_kind = w.k, w.st.kind
	}
	in_place := in_order || (by_kind && !added && job_steps_legacy(counts, named))
	// a note that says ## Check (the old name of ## Script) for a script it keeps: its new or
	// renamed scripts say it too (job_parse refuses both words in one note)
	check_word := false
	for w in ws do if w.k >= 0 && w.st.kind == .Script do check_word = check_word || span_says_check(lines[spans[w.k].head])

	// a step's section (no blank lines after it)
	section :: proc(w: Wr, spans: []Note_Step_Span, lines: []string, check_word: bool) -> []string {
		out := make([dynamic]string, context.temp_allocator)
		word := JOB_STEP_HEADINGS[w.st.kind]
		if w.st.kind == .Script && (w.k >= 0 ? span_says_check(lines[spans[w.k].head]) : check_word) do word = "Check"
		head := w.st.name != "" ? fmt.tprintf("## %s: %s", word, w.st.name) : fmt.tprintf("## %s", word)
		if w.k >= 0 && spans[w.k].name == w.st.name do head = strings.trim_right(lines[spans[w.k].head], "\r")
		append(&out, head)
		if w.k >= 0 && spans[w.k].text == w.st.text {
			sp := spans[w.k]
			e := sp.end
			for e > sp.head + 1 && strings.trim_space(lines[e - 1]) == "" do e -= 1
			append(&out, ..lines[sp.head + 1:e])
			return out[:]
		}
		// a kept Script's new command: only the lines between its fence lines (its prose, the
		// fence's info string, another block and headings of its own stay)
		if w.k >= 0 && w.st.kind == .Script {
			sp := spans[w.k]
			open, close := -1, -1
			for l, i in lines[sp.head + 1:sp.end] do if strings.has_prefix(strings.trim_space(l), "```") {
				if open < 0 do open = sp.head + 1 + i
				else {
					close = sp.head + 1 + i
					break
				}
			}
			if close > 0 {
				e := sp.end
				for e > close + 1 && strings.trim_space(lines[e - 1]) == "" do e -= 1
				append(&out, ..lines[sp.head + 1:open + 1])
				for l in strings.split_lines(w.st.text, context.temp_allocator) do append(&out, strings.trim_right(l, "\r"))
				append(&out, ..lines[close:e])
				return out[:]
			}
		}
		if w.st.kind == .Script do append(&out, "```sh")
		for l in strings.split_lines(w.st.text, context.temp_allocator) do append(&out, strings.trim_right(l, "\r"))
		if w.st.kind == .Script do append(&out, "```")
		return out[:]
	}
	// a new block: a blank line before it and after it
	block :: proc(res: ^[dynamic]string, sec: []string) {
		if len(res) > 0 && strings.trim_space(res[len(res) - 1]) != "" do append(res, "")
		append(res, ..sec)
		append(res, "")
	}

	// where new steps go: after the kept step above them in the list, else before the one below,
	// else (no step kept) at dflt
	after := make([][dynamic]int, len(spans), context.temp_allocator)
	before := make([][dynamic]int, len(spans), context.temp_allocator)
	for &a in after do a.allocator = context.temp_allocator
	for &b in before do b.allocator = context.temp_allocator
	dflt := make([dynamic]int, context.temp_allocator)
	dflt_at := len(lines)
	if len(spans) > 0 {
		dflt_at = spans[0].head
	} else {
		for l, i in lines do if n := strings.trim_right(l, "\r"); strings.has_prefix(n, "## ") && strings.equal_fold(strings.trim_space(n[3:]), "recent runs") {
			dflt_at = i
			break
		}
	}
	if in_place {
		for w, i in ws {
			if w.k >= 0 do continue
			placed := false
			for j := i - 1; j >= 0 && !placed; j -= 1 do if ws[j].k >= 0 {
				append(&after[ws[j].k], i)
				placed = true
			}
			for j := i + 1; j < len(ws) && !placed; j += 1 do if ws[j].k >= 0 {
				append(&before[ws[j].k], i)
				placed = true
			}
			if !placed do append(&dflt, i)
		}
	} else {
		for _, i in ws do append(&dflt, i) // every step, in the list's order, where the first one was
	}

	res := make([dynamic]string, context.temp_allocator)
	at := make([]int, len(lines) + 1, context.temp_allocator) // a span's index + 1 at its heading's line
	for sp, k in spans do at[sp.head] = k + 1
	tail_gone := false
	for i := 0; i <= len(lines); {
		if i == dflt_at do for x in dflt do block(&res, section(ws[x], spans, lines[:], check_word))
		if i == len(lines) do break
		k := at[i] - 1
		if k < 0 {
			append(&res, lines[i])
			i += 1
			continue
		}
		sp := spans[k]
		for x in before[k] do block(&res, section(ws[x], spans, lines[:], check_word))
		if w := kept[k]; w >= 0 && in_place {
			st := ws[w].st
			switch {
			case sp.text == st.text && sp.name == st.name:
				append(&res, ..lines[sp.head:sp.end]) // as it is
			case sp.text == st.text:
				append(&res, ..section(ws[w], spans, lines[:], check_word))
				for e := sp.end - 1; e > sp.head && strings.trim_space(lines[e]) == ""; e -= 1 do append(&res, lines[e]) // its blank lines after
			case:
				append(&res, ..section(ws[w], spans, lines[:], check_word))
				if sp.end < len(lines) do append(&res, "")
			}
			tail_gone = false
		} else {
			tail_gone = sp.end == len(lines)
		}
		for x in after[k] do block(&res, section(ws[x], spans, lines[:], check_word))
		if len(after[k]) > 0 do tail_gone = false
		i = sp.end
	}
	// a step gone at the end: no blank lines where it was
	if tail_gone do for len(res) > 0 && strings.trim_space(res[len(res) - 1]) == "" do pop(&res)
	return res
}

// Whether a step's heading line says ## Check (the old name of ## Script).
@(private = "file")
span_says_check :: proc(line: string) -> bool {
	n := strings.trim_space(strings.trim_prefix(strings.trim_right(line, "\r"), "## "))
	return len(n) >= 5 && strings.equal_fold(n[:5], "check")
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
