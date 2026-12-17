package core

// Job notes (docs/ATLAS.md §3.1): `<notes>/jobs/<slug>.md`, one job each.
// The definition is the frontmatter (a strict flat YAML subset: `key:
// value`, quoted strings, `[a, b]` lists, `#` comments) plus its steps: the `##
// Prompt`, `## Follow-up`, `## Script` (`## Check`: its old name, same meaning) and `## Handoff`
// (jobs_handoff.odin) sections, each optionally named (`## Script: findings`). They run in the
// order written (docs/ATLAS.md §3.9), except a note of at most one Script, Prompt and Handoff, no
// Follow-up and no step named (`legacy`): that runs Script, Prompt, Handoff wherever they are, as
// before steps. Naming a step opts such a note into the order written.
// `## Recent runs` is Deckhand's, written by the scheduler only (job_note_set_recent). Anything the parser does not
// know is an error on the job's row, and the job does not run: a job never
// runs with a key Deckhand does not understand (an `approved: true` too:
// approval was never a note key, and jobs need none).
//
// Also here: the run report (§7: `## Summary`, `## Needs you`) and the
// redaction of summaries (the guardrails patterns, §2 Git).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:text/regex"

Job_Access :: enum u8 {
	Read, // PI_KIT_READONLY=1
	Workspace, // step 4 (PI_KIT_WRITE_ROOTS): refused for now
	Full,
}

// A step of a job (jobs.odin job_step_start).
Job_Step_Kind :: enum u8 {
	Script,
	Prompt, // a fresh pi
	Follow_Up, // the previous Prompt's pi conversation, a next turn
	Handoff, // the last step only (jobs_handoff.odin)
}
JOB_STEP_NAMES := [Job_Step_Kind]string {
	.Script    = "script",
	.Prompt    = "prompt",
	.Follow_Up = "follow-up",
	.Handoff   = "handoff",
}
JOB_STEP_HEADINGS := [Job_Step_Kind]string {
	.Script    = "Script",
	.Prompt    = "Prompt",
	.Follow_Up = "Follow-up",
	.Handoff   = "Handoff",
}
JOB_STEPS_MAX :: 12
JOB_STEP_NAME_MAX :: 32

Job_Step :: struct {
	kind: Job_Step_Kind,
	name: string, // "" = none (its output is steps/<n>.out)
	text: string, // a Script's fenced command; else the section's text
}

Job_Notify :: enum u8 {
	Always,
	Attention, // needs_you, failures and safety stops, folder_missing
	Never,
}

// A job's definition as parsed from its note. Strings live in the
// allocator job_parse was given (the job's own arena).
Job_Def :: struct {
	id:          string,
	name:        string, // the note's `# Title`, else its summary, else the file name
	slug:        string, // the file name without .md
	enabled:     bool,
	schedule:    Schedule,
	sched_text:  string,
	hours_from:  int, // -1 = any hour
	hours_to:    int,
	model:       string,
	folder:      string, // absolute, ~ expanded ("" = the home folder)
	for_project: string,
	access:      Job_Access,
	notify:      Job_Notify,
	touches:     []string,
	max_cost:    f64, // 0 = the global limit (if any)
	timeout:     i64, // seconds; 0 = the global limit
	max_turns:   int,
	steps:       []Job_Step, // in the order they run
	legacy:      bool, // at most one Script, Prompt and Handoff, no Follow-up, no name: Script, Prompt, Handoff, wherever written
	prompt:      string, // the first ## Prompt ("" = none: with a script, its changes are delivered as they are)
	script:      string, // the first ## Script (or ## Check) section's command ("" = none; jobs_script.odin)
	script_timeout: i64, // seconds; 0 = SCRIPT_TIMEOUT_DEFAULT
	script_env:     []string, // names passed through from Deckhand's environment to the script only
	agent_always:   bool, // run_agent: always (pi runs on unchanged output too)
	handoff:        string, // the ## Handoff step: the prompt each handed-off session gets ("" = none; jobs_handoff.odin)
	max_sessions:   int, // sessions a handoff opens per run at most; 0 = HANDOFF_SESSIONS_DEFAULT
	handoff_model:  string, // the handed-off sessions' --model ("" = pi's default)
	err:         string, // why it cannot run ("" = fine)
	warnings:    []string,
}

JOB_ID_MAX :: 64

// The frontmatter keys a job note may have: the notes vault's fields, then
// the job's (docs/ATLAS.md §3.1).
JOB_KEYS := [?]string{"type", "project", "date", "status", "summary", "tags", "aliases", "updated_by", "id", "enabled", "schedule", "hours", "model", "folder", "for_project", "access", "worktree", "notify", "touches", "max_cost", "timeout", "max_turns", "script_timeout", "script_env", "run_agent", "max_sessions", "handoff_model"}

// A frontmatter value: a scalar or a list.
@(private = "file")
Fm_Value :: struct {
	s:       string,
	list:    []string,
	is_list: bool,
}

// Splits a note into its frontmatter lines and its body (after the closing
// ---). ok = false when there is no frontmatter.
note_split :: proc(text: string) -> (front: string, body: string, front_end: int, ok: bool) {
	t := strings.trim_prefix(text, "\xef\xbb\xbf")
	skip := len(text) - len(t)
	first, _, rest_ := strings.partition(t, "\n")
	if strings.trim_right(first, "\r") != "---" do return "", text, 0, false
	start := len(first) + 1
	at := start
	rest := rest_
	for len(rest) > 0 || at <= len(t) {
		nl := strings.index_byte(rest, '\n')
		line := nl < 0 ? rest : rest[:nl]
		if strings.trim_right(line, "\r") == "---" {
			end := at + len(line) + (nl < 0 ? 0 : 1)
			return t[start:at], t[end:], skip + end, true
		}
		if nl < 0 do break
		at += nl + 1
		rest = rest[nl + 1:]
	}
	return "", text, 0, false
}

// Parses the flat YAML subset (temp allocator for the values).
@(private = "file")
fm_parse :: proc(front: string) -> (vals: map[string]Fm_Value, keys: [dynamic]string, err: string) {
	vals = make(map[string]Fm_Value, context.temp_allocator)
	keys = make([dynamic]string, context.temp_allocator)
	n := 0
	it := front
	for raw in strings.split_lines_iterator(&it) {
		n += 1
		line := strings.trim_right(raw, "\r")
		if strings.trim_space(line) == "" || strings.has_prefix(line, "#") do continue
		if line[0] == ' ' || line[0] == '\t' do return vals, keys, fmt.tprintf("frontmatter line %d: indented lines are not supported (flat key: value only)", n)
		colon := strings.index_byte(line, ':')
		if colon <= 0 do return vals, keys, fmt.tprintf("frontmatter line %d: expected key: value", n)
		key := line[:colon]
		for c in key do if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-') do return vals, keys, fmt.tprintf("frontmatter line %d: bad key %q", n, key)
		rest := line[colon + 1:]
		if len(rest) > 0 && rest[0] != ' ' && rest[0] != '\t' do return vals, keys, fmt.tprintf("frontmatter line %d: expected a space after %s:", n, key)
		if key in vals do return vals, keys, fmt.tprintf("frontmatter line %d: %s is set twice", n, key)
		v, verr := fm_value(strings.trim_space(rest))
		if verr != "" do return vals, keys, fmt.tprintf("frontmatter line %d (%s): %s", n, key, verr)
		vals[key] = v
		append(&keys, key)
	}
	return vals, keys, ""
}

// After a value: nothing, or a ` # comment`.
@(private = "file")
fm_tail_ok :: proc(s: string) -> bool {
	t := strings.trim_left(s, " \t")
	return t == "" || (strings.has_prefix(t, "#") && len(t) < len(s))
}

@(private = "file")
fm_quoted :: proc(s: string) -> (val: string, rest: string, err: string) {
	q := s[0]
	b := strings.builder_make(context.temp_allocator)
	i := 1
	for i < len(s) {
		c := s[i]
		if q == '\'' {
			if c == '\'' {
				if i + 1 < len(s) && s[i + 1] == '\'' {
					strings.write_byte(&b, '\'')
					i += 2
					continue
				}
				return strings.to_string(b), s[i + 1:], ""
			}
		} else {
			if c == '"' do return strings.to_string(b), s[i + 1:], ""
			if c == '\\' && i + 1 < len(s) {
				switch s[i + 1] {
				case 'n':  strings.write_byte(&b, '\n')
				case 't':  strings.write_byte(&b, '\t')
				case '"':  strings.write_byte(&b, '"')
				case '\\': strings.write_byte(&b, '\\')
				case:      return "", "", "unsupported escape in a quoted string"
				}
				i += 2
				continue
			}
		}
		strings.write_byte(&b, c)
		i += 1
	}
	return "", "", "a quoted string that never ends"
}

@(private = "file")
fm_value :: proc(s: string) -> (v: Fm_Value, err: string) {
	if s == "" do return {}, ""
	switch s[0] {
	case '"', '\'':
		val, rest, e := fm_quoted(s)
		if e != "" do return {}, e
		if !fm_tail_ok(rest) do return {}, "text after a quoted string"
		return {s = val}, ""
	case '[':
		// the items: split at commas outside quotes ("src/foo,bar" is one item); the list ends
		// at the first ] outside quotes
		parts := make([dynamic]string, context.temp_allocator)
		end, start := -1, 1
		q: u8 = 0
		scan: for i := 1; i < len(s); i += 1 {
			c := s[i]
			switch {
			case q == '"' && c == '\\':
				i += 1
			case q != 0 && c == q:
				if q == '\'' && i + 1 < len(s) && s[i + 1] == '\'' do i += 1
				else do q = 0
			case q != 0:
			case (c == '"' || c == '\'') && strings.trim_space(s[start:i]) == "":
				q = c
			case c == ',':
				append(&parts, s[start:i])
				start = i + 1
			case c == ']':
				end = i
				break scan
			}
		}
		if end < 0 do return {}, "a list that never ends (lists stay on one line)"
		if !fm_tail_ok(s[end + 1:]) do return {}, "text after a list"
		append(&parts, s[start:end])
		inner := strings.trim_space(s[1:end])
		items := make([dynamic]string, context.temp_allocator)
		if inner != "" {
			for part in parts {
				p := strings.trim_space(part)
				if p == "" do return {}, "an empty list item"
				if p[0] == '"' || p[0] == '\'' {
					val, rest, e := fm_quoted(p)
					if e != "" do return {}, e
					if strings.trim_space(rest) != "" do return {}, "text after a quoted list item"
					p = val
				} else if strings.index_any(p, "[]{}:#") >= 0 do return {}, "nested values are not supported"
				append(&items, p)
			}
		}
		return {list = items[:], is_list = true}, ""
	case '{', '|', '>', '&', '*', '!', '%', '@', '`':
		return {}, "only plain values, quoted strings and [a, b] lists are supported"
	}
	val := s
	if i := strings.index(s, " #"); i >= 0 do val = s[:i]
	if i := strings.index(val, "\t#"); i >= 0 do val = val[:i]
	val = strings.trim_space(val)
	if strings.has_prefix(val, "- ") do return {}, "block lists are not supported (use [a, b])"
	return {s = val}, ""
}

// A level-2 heading's name, or "".
@(private = "file")
h2 :: proc(line: string) -> string {
	l := strings.trim_right(line, "\r")
	if !strings.has_prefix(l, "## ") do return ""
	return strings.trim_space(l[3:])
}

// The sections Deckhand reads (the steps, Recent runs); any other `## ` heading belongs to the
// section above it (a prompt may ask for its own headings).
@(private = "file")
known_section :: proc(name: string) -> bool {
	if strings.equal_fold(name, "recent runs") do return true
	_, _, ok := step_heading(name)
	return ok
}

// A level-2 heading's step: its kind and name (`## Script: findings`; `## Check` is a Script).
// Only `## <Kind>` and `## <Kind>: <name>` with a valid name (step_name_valid) are steps; any
// other heading (`## Prompts`, `## Followup`, `## Script: what to run`) is the text of the step
// above it, as every heading but the steps' was before steps.
@(private = "file")
step_heading :: proc(h: string) -> (kind: Job_Step_Kind, name: string, ok: bool) {
	word, sep, rest := strings.partition(h, ":")
	switch strings.to_lower(strings.trim_space(word), context.temp_allocator) {
	case "script", "check": kind = .Script
	case "prompt":          kind = .Prompt
	case "follow-up":       kind = .Follow_Up
	case "handoff":         kind = .Handoff
	case:                   return {}, "", false
	}
	if sep == "" do return kind, "", true
	name = strings.trim_space(rest)
	if !step_name_valid(name) do return {}, "", false
	return kind, name, true
}

// A step's name: [A-Za-z0-9_-], not only digits (an unnamed step's output is steps/<n>.out).
step_name_valid :: proc(s: string) -> bool {
	if s == "" || len(s) > JOB_STEP_NAME_MAX do return false
	digits := true
	for c in transmute([]u8)s {
		if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-') do return false
		if c < '0' || c > '9' do digits = false
	}
	return !digits
}

// A step as written: its heading's kind and name, and its section's lines (temp).
@(private = "file")
Raw_Step :: struct {
	kind:  Job_Step_Kind,
	name:  string,
	check: bool, // written ## Check
	lines: [dynamic]string,
}

// The steps of a note's body in the order written (temp). A step's section runs to the next
// step's heading or ## Recent runs; other ## headings belong to it.
@(private = "file")
note_steps_raw :: proc(body: string) -> []Raw_Step {
	out := make([dynamic]Raw_Step, context.temp_allocator)
	cur := -1
	for l in strings.split_lines(body, context.temp_allocator) {
		if n := h2(l); n != "" {
			if strings.equal_fold(n, "recent runs") {
				cur = -1
				continue
			}
			if kind, name, ok := step_heading(n); ok {
				append(&out, Raw_Step{kind = kind, name = name, check = strings.has_prefix(strings.to_lower(n, context.temp_allocator), "check"), lines = make([dynamic]string, context.temp_allocator)})
				cur = len(out) - 1
				continue
			}
		}
		if cur >= 0 do append(&out[cur].lines, l)
	}
	return out[:]
}

// The parser's messages about steps that the job sheet's form says too (jobs_form.odin
// job_form_check), in its own list's order.
JOB_STEP_ERR_PLACEHOLDER :: "a step named %s: that name is a placeholder's; name it otherwise"
JOB_STEP_ERR_TWO_NAMES :: "two steps are named %s (names are unique, ignoring case)"
JOB_STEP_ERR_TOO_MANY :: "at most %d steps (this note has %d)"
JOB_STEP_ERR_FOLLOW_UP :: "step %d: a ## Follow-up continues the conversation of a ## Prompt above it"
JOB_STEP_ERR_TWO_HANDOFFS :: "two ## Handoff steps: keep one, the last step"
JOB_STEP_ERR_HANDOFF_LAST :: "## Handoff must be the last step"

// The names a step cannot have: the placeholders' (job_script_prompt, job_handoff_render).
job_step_name_taken :: proc(name: string) -> bool {
	switch strings.to_lower(name, context.temp_allocator) {
	case "prev", "out", "script_output", "key", "folder", "title", "item_file": return true
	}
	return false
}

// Step i's first {name} that names it or a step below it, whose output is not there yet when it
// runs: the parser's message ("" = none). A script's text is shell, never filled in.
job_step_forward_ref :: proc(steps: []Job_Step, i: int) -> string {
	st := steps[i]
	if st.kind == .Script do return ""
	for at := strings.index_byte(st.text, '{'); at >= 0; {
		rest := st.text[at + 1:]
		end := strings.index_byte(rest, '}')
		if end < 0 do break
		for later, k in steps[i:] do if later.name != "" && strings.equal_fold(later.name, rest[:end]) {
			return fmt.tprintf("step %d: {{%s}} names step %d, which has not run yet (a step reads only the outputs of the steps above it)", i + 1, rest[:end], i + k + 1)
		}
		next := strings.index_byte(rest, '{')
		at = next < 0 ? -1 : at + 1 + next
	}
	return ""
}

// A step's place in a note's body lines (jobs_form.odin writes the form's steps in place): its
// heading's line, the line after its section (the next step's heading, ## Recent runs, or the
// end), and its text as job_parse reads it (a Script's fenced command; lines without their \r).
Note_Step_Span :: struct {
	kind:      Job_Step_Kind,
	name:      string,
	head, end: int,
	text:      string,
}

// The steps of body lines in the order written (temp). between: a ## Recent runs section sits
// between two steps (its lines belong to no step).
note_step_spans :: proc(lines: []string) -> (spans: []Note_Step_Span, between: bool) {
	out := make([dynamic]Note_Step_Span, context.temp_allocator)
	recent := false
	for l, i in lines {
		n := h2(l)
		if n == "" do continue
		if strings.equal_fold(n, "recent runs") {
			if len(out) > 0 && out[len(out) - 1].end == len(lines) do out[len(out) - 1].end = i
			recent = true
			continue
		}
		kind, name, ok := step_heading(n)
		if !ok do continue
		if len(out) > 0 && out[len(out) - 1].end == len(lines) do out[len(out) - 1].end = i
		if recent && len(out) > 0 do between = true
		append(&out, Note_Step_Span{kind = kind, name = name, head = i, end = len(lines)})
	}
	for &s in out {
		sec := make([]string, s.end - s.head - 1, context.temp_allocator)
		for l, k in lines[s.head + 1:s.end] do sec[k] = strings.trim_right(l, "\r")
		text := strings.join(sec, "\n", context.temp_allocator)
		s.text = s.kind == .Script ? note_fenced(text) : strings.trim_space(text)
	}
	return out[:], between
}

// What the form needs to know of a note's steps (jobs_form.odin).
Note_Steps_Shape :: struct {
	n:                int,
	counts:           [Job_Step_Kind]int,
	legacy:           bool, // job_steps_legacy
	named:            bool, // a step has a name
	script_and_check: bool, // a ## Script and a ## Check (an error)
}

note_steps_shape :: proc(body: string) -> (s: Note_Steps_Shape) {
	raw := note_steps_raw(body)
	s.n = len(raw)
	script, check := false, false
	for r in raw {
		s.counts[r.kind] += 1
		if r.name != "" do s.named = true
		if r.kind == .Script {
			if r.check do check = true
			else do script = true
		}
	}
	s.legacy = job_steps_legacy(s.counts, s.named)
	s.script_and_check = script && check
	return
}

// The shape every note had before steps: at most one Script, Prompt and Handoff, no Follow-up, and
// no step named (a named heading was never a section before steps: naming a step opts a note into
// the order written).
job_steps_legacy :: proc(counts: [Job_Step_Kind]int, named: bool) -> bool {
	return counts[.Script] <= 1 && counts[.Prompt] <= 1 && counts[.Handoff] <= 1 && counts[.Follow_Up] == 0 && !named
}

// The text of section `name` in body (between its heading and the next
// known heading), and whether it is there.
note_section :: proc(body, name: string) -> (text: string, found: bool) {
	lines := strings.split_lines(body, context.temp_allocator)
	start := -1
	for l, i in lines {
		n := h2(l)
		if n == "" do continue
		if start >= 0 && known_section(n) {
			return strings.join(lines[start:i], "\n", context.temp_allocator), true
		}
		if start < 0 && strings.equal_fold(n, name) do start = i + 1
	}
	if start < 0 do return "", false
	return strings.join(lines[start:], "\n", context.temp_allocator), true
}

// The fenced code block in a Script (or Check) section ("" = none).
note_fenced :: proc(s: string) -> string {
	lines := strings.split_lines(s, context.temp_allocator)
	open := -1
	for l, i in lines {
		if !strings.has_prefix(strings.trim_space(l), "```") do continue
		if open < 0 {
			open = i
			continue
		}
		return strings.trim_space(strings.join(lines[open + 1:i], "\n", context.temp_allocator))
	}
	return ""
}

// "20m", "90s", "1h", "2d" in seconds; -1 = not a duration.
parse_duration :: proc(s: string) -> i64 {
	if len(s) < 2 do return -1
	n, ok := strconv.parse_i64(s[:len(s) - 1])
	if !ok || n <= 0 do return -1
	switch s[len(s) - 1] {
	case 's': return n
	case 'm': return n * 60
	case 'h': return n * 3600
	case 'd': return n * 86400
	}
	return -1
}

// A job id: short, safe as a folder name.
job_id_valid :: proc(id: string) -> bool {
	if id == "" || len(id) > JOB_ID_MAX do return false
	for c, i in id {
		ok := (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || ((c == '-' || c == '_') && i > 0)
		if !ok do return false
	}
	return true
}

// Parses a job note. path: the note's file (its name is the slug).
job_parse :: proc(text, path: string, allocator: runtime.Allocator) -> (d: Job_Def) {
	context.allocator = allocator
	base := path[strings.last_index_byte(path, '/') + 1:]
	d.slug = strings.clone(strings.trim_suffix(base, ".md"))
	d.name = d.slug
	d.hours_from, d.hours_to = -1, -1
	warns := make([dynamic]string) // d.warnings at the end (a defer cannot set a named result)
	bad :: proc(d: ^Job_Def, msg: string) {if d.err == "" do d.err = strings.clone(msg)}

	front, body, _, ok := note_split(text)
	// the title, also for a broken note
	for l in strings.split_lines(body, context.temp_allocator) {
		if strings.has_prefix(l, "# ") {
			if t := strings.trim_space(l[2:]); t != "" do d.name = strings.clone(cut_utf8(one_line(t, context.temp_allocator), 120))
			break
		}
	}
	if !ok {
		bad(&d, "no frontmatter (the note must start with ---)")
		return
	}
	vals, keys, ferr := fm_parse(front)
	if ferr != "" {
		bad(&d, ferr)
		return
	}
	str :: proc(vals: map[string]Fm_Value, k: string) -> (string, bool) {
		v, has := vals[k]
		if !has || v.is_list do return "", has && !v.is_list
		return v.s, true
	}
	if v, has := vals["summary"]; has && !v.is_list && v.s != "" && d.name == d.slug do d.name = strings.clone(cut_utf8(one_line(v.s, context.temp_allocator), 120))
	for k in keys {
		known := false
		for x in JOB_KEYS do if x == k do known = true
		if !known do bad(&d, fmt.tprintf("%s: not a job setting (check the spelling; see docs/ATLAS.md §3.1)", k))
	}
	for k in keys do if vals[k].is_list && k != "touches" && k != "tags" && k != "aliases" && k != "script_env" do bad(&d, fmt.tprintf("%s: a list where one value is expected", k))

	id, _ := str(vals, "id")
	if id == "" do bad(&d, "id: missing (a short stable id, e.g. id: 7f3a2c)")
	else if !job_id_valid(id) do bad(&d, "id: use a-z, 0-9, - and _ (at most 64)")
	d.id = strings.clone(id)

	en, has_en := str(vals, "enabled")
	switch {
	case !has_en || en == "" || en == "false": d.enabled = false
	case en == "true":                         d.enabled = true
	case:                                      bad(&d, "enabled: true or false")
	}

	sc, _ := str(vals, "schedule")
	d.sched_text = strings.clone(sc)
	if sc == "" do bad(&d, `schedule: missing (cron "0 7 * * 1-5", "every 30m", "at 2026-11-03 09:00" or "manual")`)
	else {
		s, serr := schedule_parse(sc)
		if serr != "" do bad(&d, fmt.tprintf("schedule: %s", serr))
		d.schedule = s
		if s.kind == .Every && s.every < 30 * 60 do append(&warns, "runs more often than every 30 minutes (cost)")
		if s.kind == .Cron && s.min_gap < 30 * 60 do append(&warns, "runs more often than every 30 minutes (cost)")
	}
	if h, _ := str(vals, "hours"); h != "" {
		a, _, b := strings.partition(h, "-")
		x, ok1 := strconv.parse_int(a)
		y, ok2 := strconv.parse_int(b)
		if !ok1 || !ok2 || x < 0 || x > 23 || y < 0 || y > 23 do bad(&d, `hours: "HH-HH" in local time, e.g. "07-22"`)
		else do d.hours_from, d.hours_to = x, y
	}
	if m, _ := str(vals, "model"); m != "" {
		if !agent_model_valid(m) do bad(&d, `model: "provider/id" (optionally ":thinking")`)
		d.model = strings.clone(m)
	}
	folder, _ := str(vals, "folder")
	home := os.get_env("HOME", context.temp_allocator)
	switch {
	case folder == "" || folder == "~": d.folder = strings.clone(home)
	case strings.has_prefix(folder, "~/"): d.folder = strings.concatenate({home, folder[1:]})
	case strings.has_prefix(folder, "/"):  d.folder = strings.clone(strings.trim_right(folder, "/") != "" ? strings.trim_right(folder, "/") : "/")
	case: bad(&d, "folder: an absolute path or ~/…")
	}
	fp, _ := str(vals, "for_project")
	d.for_project = strings.clone(fp)
	acc, _ := str(vals, "access")
	switch acc {
	case "", "read": d.access = .Read
	case "full":     d.access = .Full
	case "workspace":
		d.access = .Workspace
		bad(&d, "access: workspace is not supported yet (a later Deckhand step); use read or full")
	case: bad(&d, "access: read or full")
	}
	if wt, _ := str(vals, "worktree"); wt == "true" do bad(&d, "worktree: true is not supported yet (a later Deckhand step)")
	else if wt != "" && wt != "false" do bad(&d, "worktree: true or false")
	nt, _ := str(vals, "notify")
	switch nt {
	case "", "always": d.notify = .Always
	case "attention":  d.notify = .Attention
	case "never":      d.notify = .Never
	case:              bad(&d, "notify: always, attention or never")
	}
	if v, has := vals["touches"]; has {
		list := v.is_list ? v.list : (v.s != "" ? []string{v.s} : nil)
		out := make([]string, len(list))
		for x, i in list do out[i] = strings.clone(x)
		d.touches = out
	}
	if mc, _ := str(vals, "max_cost"); mc != "" {
		f, fok := strconv.parse_f64(strings.trim_prefix(mc, "$"))
		if !fok || f <= 0 do bad(&d, "max_cost: a USD amount, e.g. 0.50")
		d.max_cost = f
	}
	if to, _ := str(vals, "timeout"); to != "" {
		s := parse_duration(to)
		if s <= 0 do bad(&d, `timeout: e.g. "20m", "90s", "1h"`)
		d.timeout = max(s, 0)
	}
	if mt, _ := str(vals, "max_turns"); mt != "" {
		n, nok := strconv.parse_int(mt)
		if !nok || n <= 0 do bad(&d, "max_turns: a positive number")
		d.max_turns = max(n, 0)
	}

	// the script (jobs_script.odin): ## Script, or ## Check (its old name)
	if st, _ := str(vals, "script_timeout"); st != "" {
		s := parse_duration(st)
		if s <= 0 do bad(&d, `script_timeout: e.g. "5m", "90s", "1h"`)
		d.script_timeout = max(s, 0)
	}
	if v, has := vals["script_env"]; has {
		list := v.is_list ? v.list : (v.s != "" ? []string{v.s} : nil)
		out := make([]string, len(list))
		for x, i in list {
			if !env_name_valid(x) do bad(&d, fmt.tprintf("script_env: %q is not an environment variable name", x))
			else if strings.has_prefix(x, "DECKHAND_") || strings.has_prefix(x, "PI_DESK_") do bad(&d, fmt.tprintf("script_env: %s is Deckhand's own (never passed to a script)", x))
			out[i] = strings.clone(x)
		}
		d.script_env = out
	}
	ra, _ := str(vals, "run_agent")
	switch ra {
	case "", "changed": d.agent_always = false
	case "always":      d.agent_always = true
	case:               bad(&d, "run_agent: changed or always")
	}
	// the steps, in the order written (docs/ATLAS.md §3.9)
	raw := note_steps_raw(body)
	counts: [Job_Step_Kind]int
	has_script, has_check, named := false, false, false
	names := make(map[string]bool, context.temp_allocator)
	for s in raw {
		counts[s.kind] += 1
		if s.kind == .Script {
			if s.check do has_check = true
			else do has_script = true
		}
		if s.name == "" do continue
		named = true
		low := strings.to_lower(s.name, context.temp_allocator)
		if job_step_name_taken(low) do bad(&d, fmt.tprintf(JOB_STEP_ERR_PLACEHOLDER, s.name))
		if names[low] do bad(&d, fmt.tprintf(JOB_STEP_ERR_TWO_NAMES, s.name))
		names[low] = true
	}
	if has_script && has_check do bad(&d, "## Script and ## Check: keep one (## Check is the old name of ## Script)")
	step_text :: proc(s: Raw_Step) -> string {
		sec := strings.join(s.lines[:], "\n", context.temp_allocator)
		return s.kind == .Script ? note_fenced(sec) : strings.trim_space(sec)
	}
	steps := make([dynamic]Job_Step)
	hint := false // a legacy note's Script below its Prompt: it still runs first (no step is named in one)
	d.legacy = job_steps_legacy(counts, named)
	if d.legacy {
		// as before steps: Script, Prompt, Handoff, wherever they are in the note (an empty Prompt,
		// a Script with no command: none)
		script_at, prompt_at := -1, -1
		for kind in ([]Job_Step_Kind{.Script, .Prompt, .Handoff}) do for s, i in raw do if s.kind == kind {
			text := step_text(s)
			switch {
			case kind == .Script && text == "":
				append(&warns, fmt.tprintf("## %s has no fenced command: nothing runs before the prompt", s.check ? "Check" : "Script"))
				continue
			case kind == .Prompt && text == "":
				continue
			case kind == .Script: script_at = i
			case kind == .Prompt: prompt_at = i
			}
			append(&steps, Job_Step{kind, strings.clone(s.name), strings.clone(text)})
		}
		hint = script_at > prompt_at && prompt_at >= 0
	} else {
		if len(raw) > JOB_STEPS_MAX do bad(&d, fmt.tprintf(JOB_STEP_ERR_TOO_MANY, JOB_STEPS_MAX, len(raw)))
		prompt_seen := false
		for s, i in raw {
			text := step_text(s)
			switch s.kind {
			case .Script:
				if text == "" do bad(&d, fmt.tprintf("step %d (## %s) has no fenced command", i + 1, s.check ? "Check" : "Script"))
			case .Prompt:
				if text == "" do bad(&d, fmt.tprintf("step %d (## Prompt) is empty", i + 1))
				prompt_seen = true
			case .Follow_Up:
				if text == "" do bad(&d, fmt.tprintf("step %d (## Follow-up) is empty", i + 1))
				if !prompt_seen do bad(&d, fmt.tprintf(JOB_STEP_ERR_FOLLOW_UP, i + 1))
			case .Handoff:
				if counts[.Handoff] > 1 do bad(&d, JOB_STEP_ERR_TWO_HANDOFFS)
				else if i != len(raw) - 1 do bad(&d, JOB_STEP_ERR_HANDOFF_LAST)
			}
			append(&steps, Job_Step{s.kind, strings.clone(s.name), strings.clone(text)})
		}
	}
	d.steps = steps[:]
	// a {name} names an earlier step's output: this step's or a later one's is not there yet
	for _, i in d.steps do if e := job_step_forward_ref(d.steps, i); e != "" do bad(&d, e)
	// the first of each kind (the sheet's fields, the warnings below)
	for s in d.steps {
		switch s.kind {
		case .Script:    if d.script == "" do d.script = s.text
		case .Prompt:    if d.prompt == "" do d.prompt = s.text
		case .Follow_Up:
		case .Handoff:   if d.handoff == "" do d.handoff = s.text
		}
	}
	if d.script == "" && (st_set(vals, "script_timeout") || st_set(vals, "script_env") || st_set(vals, "run_agent")) do append(&warns, "script_timeout, script_env and run_agent do nothing without a ## Script command")
	if hint do append(&warns, "steps now run in the order written: move ## Script above ## Prompt, or name a step to run them as written")

	// the handoff (jobs_handoff.odin): one session per item, the items from the step before it
	has_handoff := counts[.Handoff] > 0
	pi_lists := false // the step before the handoff, which lists its items, is a pi's
	if n := len(d.steps); n >= 2 && d.steps[n - 1].kind == .Handoff do pi_lists = d.steps[n - 2].kind != .Script
	if ms, _ := str(vals, "max_sessions"); ms != "" {
		n, nok := strconv.parse_int(ms)
		if !nok || n < 1 || n > HANDOFF_SESSIONS_MAX do bad(&d, fmt.tprintf("max_sessions: a number from 1 to %d", HANDOFF_SESSIONS_MAX))
		d.max_sessions = clamp(n, 0, HANDOFF_SESSIONS_MAX)
	}
	if m, _ := str(vals, "handoff_model"); m != "" {
		if !agent_model_valid(m) || m[0] == '-' do bad(&d, `handoff_model: "provider/id" (optionally ":thinking")`)
		d.handoff_model = strings.clone(m)
	}
	switch {
	case has_handoff && d.handoff == "":
		bad(&d, "## Handoff is empty: write the prompt each session gets")
	case d.handoff != "" && len(d.steps) < 2:
		bad(&d, "## Handoff needs a ## Script or a ## Prompt that lists its items")
	case d.handoff != "" && pi_lists && d.access == .Read:
		bad(&d, "## Handoff with a ## Prompt needs access: full (a read-only run cannot write handoff.json)")
	}
	if d.handoff == "" && (st_set(vals, "max_sessions") || st_set(vals, "handoff_model")) do append(&warns, "max_sessions and handoff_model do nothing without a ## Handoff")
	if d.prompt == "" && d.script == "" do bad(&d, "## Prompt is empty")
	d.warnings = warns[:]
	return
}

@(private = "file")
st_set :: proc(vals: map[string]Fm_Value, k: string) -> bool {
	v, has := vals[k]
	return has && (v.is_list ? len(v.list) > 0 : v.s != "")
}

// An environment variable name: [A-Za-z_][A-Za-z0-9_]*.
env_name_valid :: proc(s: string) -> bool {
	if s == "" do return false
	for c, i in s {
		ok := (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || c == '_' || (i > 0 && c >= '0' && c <= '9')
		if !ok do return false
	}
	return true
}

// ---- writing the note (Deckhand's parts only) ----

RECENT_MARKER :: "<!-- written by Deckhand; edits here are overwritten -->"
RECENT_MAX :: 10

// text with its `## Recent runs` section replaced by `lines` (newest
// first); the section is added at the end when missing. Everything else
// stays as it is (temp allocator).
job_note_set_recent :: proc(text: string, lines: []string) -> string {
	eol := note_eol(text)
	b := strings.builder_make(context.temp_allocator)
	sec := strings.builder_make(context.temp_allocator)
	strings.write_string(&sec, "## Recent runs")
	strings.write_string(&sec, eol)
	strings.write_string(&sec, RECENT_MARKER)
	strings.write_string(&sec, eol)
	for l in lines {
		strings.write_string(&sec, l)
		strings.write_string(&sec, eol)
	}
	_, _, front_end, _ := note_split(text)
	all := strings.split_after(text[front_end:], "\n", context.temp_allocator)
	start, end := -1, len(all)
	for l, i in all {
		n := h2(strings.trim_right(l, "\n"))
		if n == "" do continue
		if start >= 0 && known_section(n) {
			end = i
			break
		}
		if start < 0 && strings.equal_fold(n, "recent runs") do start = i
	}
	strings.write_string(&b, text[:front_end])
	if start < 0 {
		body := text[front_end:]
		strings.write_string(&b, body)
		if body != "" && !strings.has_suffix(body, "\n") do strings.write_string(&b, eol)
		if body != "" && !strings.has_suffix(body, strings.concatenate({eol, eol}, context.temp_allocator)) do strings.write_string(&b, eol)
		strings.write_string(&b, strings.to_string(sec))
		return strings.to_string(b)
	}
	for l in all[:start] do strings.write_string(&b, l)
	strings.write_string(&b, strings.to_string(sec))
	if end < len(all) do strings.write_string(&b, eol)
	for l in all[end:] do strings.write_string(&b, l)
	return strings.to_string(b)
}

// text with `enabled:` set in the frontmatter (added when missing); the
// rest stays (temp allocator). "" when the note has no frontmatter.
job_note_set_enabled :: proc(text: string, on: bool) -> string {
	_, _, front_end, ok := note_split(text)
	if !ok do return ""
	head := text[:front_end]
	val := on ? "enabled: true" : "enabled: false"
	lines := strings.split_after(head, "\n", context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	done := false
	for l, i in lines {
		bare := strings.trim_right(l, "\r\n")
		if !done && i > 0 && strings.has_prefix(bare, "enabled:") {
			strings.write_string(&b, val)
			strings.write_string(&b, l[len(bare):])
			done = true
			continue
		}
		if !done && i > 0 && bare == "---" { 	// the closing line: add it before
			strings.write_string(&b, val)
			strings.write_string(&b, note_eol(text))
			done = true
		}
		strings.write_string(&b, l)
	}
	strings.write_string(&b, text[front_end:])
	return strings.to_string(b)
}

// The note's line ending: CRLF when its first line ends so.
note_eol :: proc(text: string) -> string {
	nl := strings.index_byte(text, '\n')
	return nl > 0 && text[nl - 1] == '\r' ? "\r\n" : "\n"
}

// A new job note (enabled: true): what the job sheet and job_create write.
// for_project: the owner (jobs_owner.odin) or "" (no line).
job_template :: proc(id, name, schedule, prompt, folder, date: string, for_project := "") -> string {
	owner := for_project != "" ? fmt.tprintf("for_project: %s\n", yaml_quote(for_project)) : ""
	optional := for_project != "" ? `# optional: hours: "07-22", model: provider/id, max_cost: 0.50, timeout: 20m, max_turns: 40` : `# optional: hours: "07-22", model: provider/id, for_project: name, max_cost: 0.50, timeout: 20m, max_turns: 40`
	return fmt.tprintf(`---
type: job
project: atlas
date: %s
status: active
summary: %s
tags: [job]
updated_by: deckhand
id: %s
enabled: true
schedule: %s
folder: %s
%saccess: read
notify: always
%s
---
# %s

## Prompt
%s

## Recent runs
%s
`, date, yaml_quote(name), id, yaml_quote(schedule), yaml_quote(folder), owner, optional, name, prompt, RECENT_MARKER)
}

// s as a double-quoted YAML string when it needs quoting.
yaml_quote :: proc(s: string) -> string {
	// "- x", "? x": a list item or a key to YAML; quoted
	plain := s != "" && strings.index_any(s, "#:\"'[]{}|>&*!%@`,\\") < 0 && s == strings.trim_space(s) && s[0] != '-' && s[0] != '?'
	if plain do return s
	b := strings.builder_make(context.temp_allocator)
	strings.write_byte(&b, '"')
	for r in s {
		switch r {
		case '"':  strings.write_string(&b, `\"`)
		case '\\': strings.write_string(&b, `\\`)
		case '\n': strings.write_string(&b, `\n`)
		case '\t': strings.write_string(&b, `\t`)
		case:      strings.write_rune(&b, r)
		}
	}
	strings.write_byte(&b, '"')
	return strings.to_string(b)
}

// ---- the report (§7) ----

Job_Report :: struct {
	headline:    string,
	summary:     string, // the Summary section (or the whole last message)
	needs_you:   []string,
	has_summary: bool, // false: the last message was used ("no summary")
}

// The report from a run's final answer (temp allocator).
job_report :: proc(final: string) -> (r: Job_Report) {
	body := strings.trim_space(final)
	section :: proc(body, name: string) -> (string, bool) {
		lines := strings.split_lines(body, context.temp_allocator)
		start := -1
		for l, i in lines {
			t := strings.trim_space(l)
			if !strings.has_prefix(t, "#") do continue
			n := strings.trim_space(strings.trim_left(t, "#"))
			if start >= 0 do return strings.join(lines[start:i], "\n", context.temp_allocator), true
			if strings.equal_fold(n, name) do start = i + 1
		}
		if start < 0 do return "", false
		return strings.join(lines[start:], "\n", context.temp_allocator), true
	}
	first_line :: proc(s: string) -> string {
		for l in strings.split_lines(s, context.temp_allocator) {
			t := strings.trim_space(l)
			t = strings.trim_left(t, "#*-> ")
			t = strings.trim_space(t)
			if t != "" do return t
		}
		return ""
	}
	sum, found := section(body, "summary")
	r.has_summary = found && strings.trim_space(sum) != ""
	r.summary = r.has_summary ? strings.trim_space(sum) : body
	r.headline = first_line(r.summary)
	if r.headline == "" do r.headline = "(no answer)"
	if ny, ok := section(body, "needs you"); ok {
		items := make([dynamic]string, context.temp_allocator)
		for l in strings.split_lines(ny, context.temp_allocator) {
			t := strings.trim_space(l)
			t = strings.trim_space(strings.trim_left(t, "-*•"))
			if t == "" do continue
			low := strings.to_lower(strings.trim_right(t, ".!"), context.temp_allocator)
			if low == "none" || low == "nothing" || low == "n/a" || low == "-" do continue
			append(&items, t)
		}
		r.needs_you = items[:]
	}
	return
}

// The reply is the heartbeat's "nothing to report" (§3.4): HEARTBEAT_OK
// at its start or end, ignoring case, whitespace and punctuation around it.
// (Used from step 5; kept with the report code.)
heartbeat_ok :: proc(text: string) -> bool {
	t := strings.to_upper(strings.trim(text, " \t\r\n.!*_`\"'"), context.temp_allocator)
	return strings.has_prefix(t, "HEARTBEAT_OK") || strings.has_suffix(t, "HEARTBEAT_OK")
}

// ---- redaction (integrations/pi/lib/guardrails.ts: TOKEN_PATTERNS + ASSIGNMENT) ----

@(private = "file")
Redaction :: struct {
	// Every alternative in pattern must contain at least one of these ASCII
	// literals (lowercase for case-insensitive rules). Empty means always run.
	literals: []string,
	pattern: string,
	flags:   regex.Flags,
	keep:    int, // capture groups kept in front (1: $1, 3: $1…$3 around the secret)
	with:    string,
}

@(private = "file")
REDACTIONS := [?]Redaction {
	{{"-----BEGIN "}, `-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----`, {}, 0, "[REDACTED PRIVATE KEY]"},
	{{"authorization"}, "(Authorization\\s*:\\s*(?:Bearer|Basic|Token)\\s+[\"']?)([^\\s\"'`,;]+)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"AKIA"}, `\bAKIA[0-9A-Z]{16}\b`, {}, 0, "[REDACTED]"},
	{{"gh", "github_pat_"}, `\bgh[pousr]_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{40,}\b`, {}, 0, "[REDACTED]"},
	{{"sk-"}, `\bsk-(?:ant-|proj-)?[A-Za-z0-9_\-]{20,}`, {}, 0, "[REDACTED]"},
	{{"k_live_", "k_test_"}, `\b(?:sk_live|sk_test|rk_live)_[A-Za-z0-9]+`, {}, 0, "[REDACTED]"},
	{{"glpat-"}, `\bglpat-[A-Za-z0-9_\-]{20,}`, {}, 0, "[REDACTED]"},
	{{"hf_"}, `\bhf_[A-Za-z0-9]{20,}`, {}, 0, "[REDACTED]"},
	{{"npm_"}, `\bnpm_[A-Za-z0-9]{20,}`, {}, 0, "[REDACTED]"},
	{{"xox"}, `\bxox[abprs]-[A-Za-z0-9\-]{10,}`, {}, 0, "[REDACTED]"},
	{{"AIza"}, `\bAIza[0-9A-Za-z_\-]{35}\b`, {}, 0, "[REDACTED]"},
	{{"eyJ"}, `\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}`, {}, 0, "[REDACTED JWT]"},
	{{"bearer"}, `(\bBearer\s+["']?)([A-Za-z0-9._\-+/=]{16,})`, {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"://"}, `(\b[a-z][a-z0-9+.\-]*://[^:@/\s"']+:)([^@\s"']+)(@)`, {.Case_Insensitive}, 3, "[REDACTED]"},
	{{"--"}, "(--(?:password|passwd|token|api[-_]?key|secret|auth[-_]?token|access[-_]?token|refresh[-_]?token)(?:\\s*=\\s*|[ \\t]+)[\"']?)([^\\s\"'`,;]+)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"mysql", "mariadb", "sshpass"}, "(\\b(?:mysql|mariadb|sshpass)\\b[^\\n;|&]*\\s-p[ \\t]*)('[^']*'|\"[^\"]*\"|[^\\s\\-\"'`,;][^\\s\"'`,;]*)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"redis-cli"}, "(\\bredis-cli\\b[^\\n;|&]*\\s-a[ \\t]+)('[^']*'|\"[^\"]*\"|[^\\s\\-\"'`,;][^\\s\"'`,;]*)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"curl"}, "(\\bcurl\\b[^\\n;|&]*\\s(?:-u|--user)(?:\\s*=\\s*|[ \\t]+))('[^']*'|\"[^\"]*\"|[^\\s\"'`,;]+)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"="}, "(\\b(?:PGPASSWORD|MYSQL_PWD|REDISCLI_AUTH|DB_PASS(?:WORD)?|STRIPE_KEY|OPENAI_API_KEY|ANTHROPIC_API_KEY|AWS_SECRET_ACCESS_KEY|PRIVATE_KEY|CLIENT_SECRET)\\s*=\\s*)('[^']*'|\"[^\"]*\"|[^\\s\"'`,;]+)", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"passw"}, "(\\b(?:password|passwd)\\s*=\\s*)('[^']+'|\"[^\"]+\")", {.Case_Insensitive}, 1, "[REDACTED]"},
	{{"passw", "secret", "token", "key", "auth"}, `((?:password|passwd|secret|token|api[_\-]?key|access[_\-]?key|auth)["']?\s*[:=]\s*["']?)([A-Za-z0-9_\-+/=.]{12,})`, {.Case_Insensitive}, 1, "[REDACTED]"},
}

@(private = "file")
redactions_once: sync.Once
@(private = "file")
redactions_compiled: [len(REDACTIONS)]regex.Regular_Expression
@(private = "file")
redactions_valid: [len(REDACTIONS)]bool

// Compiled once per process into heap memory. Odin's regex.Regular_Expression is immutable
// after creation; match_with_preallocated_capture allocates all mutable VM state in temp_allocator,
// so concurrent matching from multiple threads is data-race-free.
@(private = "file")
redactions_init :: proc() {
	context.temp_allocator = runtime.default_temp_allocator(&runtime.global_default_temp_allocator_data)
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
	heap := runtime.heap_allocator()
	for red, i in REDACTIONS {
		re, err := regex.create(red.pattern, red.flags, heap, context.temp_allocator)
		if err == nil {
			redactions_compiled[i] = re
			redactions_valid[i] = true
		}
	}
}

@(private = "package")
redactions_all_valid :: proc() -> bool {
	sync.once_do(&redactions_once, redactions_init)
	for ok in redactions_valid {
		if !ok do return false
	}
	return true
}

// A preallocated capture doesn't include the regex VM's thread lists. Rewind
// that scratch after each match, even when the caller's arena is a long-lived
// snapshot. Capture positions are values and the strings borrow only the input.
@(private = "package")
redaction_match :: proc(re: regex.Regular_Expression, text: string, capture: ^regex.Capture) -> (int, bool) {
	context.temp_allocator = runtime.default_temp_allocator(&runtime.global_default_temp_allocator_data)
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD()
	return regex.match_with_preallocated_capture(re, text, capture)
}

// s with secret-shaped strings replaced, as the bundled guardrails do for
// tool output (the key=value rule included: a summary is prose, not code).
// Temp allocator.
redact_secrets :: proc(s: string) -> string {
	return redact_secrets_impl(s, true)
}

@(private = "package")
redact_secrets_impl :: proc(s: string, prefilter: bool) -> string {
	sync.once_do(&redactions_once, redactions_init)
	out := s
	lower: string
	cap: regex.Capture
	for red, i in REDACTIONS {
		if !redactions_valid[i] do continue
		if prefilter && len(red.literals) > 0 {
			text := out
			if .Case_Insensitive in red.flags {
				if lower == "" do lower = strings.to_lower(out, context.temp_allocator)
				text = lower
			}
			possible := false
			for literal in red.literals do if strings.contains(text, literal) {
				possible = true
				break
			}
			if !possible do continue
		}
		if cap.pos == nil do cap = regex.preallocate_capture(context.temp_allocator)
		re := redactions_compiled[i]
		b := strings.builder_make(context.temp_allocator)
		at := 0
		changed := false
		for at <= len(out) {
			c, ok := redaction_match(re, out[at:], &cap)
			if !ok || c == 0 do break
			m := cap.pos[0]
			if m[1] <= m[0] { 	// an empty match: step over one byte
				if at >= len(out) do break
				strings.write_byte(&b, out[at])
				at += 1
				continue
			}
			strings.write_string(&b, out[at:at + m[0]])
			switch red.keep {
			case 1:
				g := cap.pos[1]
				strings.write_string(&b, out[at + g[0]:at + g[1]])
				strings.write_string(&b, red.with)
			case 3:
				g1, g3 := cap.pos[1], cap.pos[3]
				strings.write_string(&b, out[at + g1[0]:at + g1[1]])
				strings.write_string(&b, red.with)
				strings.write_string(&b, out[at + g3[0]:at + g3[1]])
			case:
				strings.write_string(&b, red.with)
			}
			at += m[1]
			changed = true
		}
		if !changed do continue
		if at < len(out) do strings.write_string(&b, out[at:])
		out = strings.to_string(b)
		lower = "" // later rules see the substituted text
	}
	return out
}

// The frontmatter's plain values by key (lists left out; temp allocator);
// ok = false when the note has no frontmatter or it does not parse.
note_front_values :: proc(text: string) -> (vals: map[string]string, err: string, ok: bool) {
	front, _, _, has := note_split(text)
	vals = make(map[string]string, context.temp_allocator)
	if !has do return vals, "no frontmatter (the note must start with ---)", false
	fm, _, ferr := fm_parse(front)
	if ferr != "" do return vals, ferr, false
	for k, v in fm do if !v.is_list do vals[k] = v.s
	return vals, "", true
}

// The frontmatter's list values for key (or single scalar as 1-element slice; temp allocator).
note_front_list_values :: proc(text, key: string) -> (items: []string, ok: bool) {
	front, _, _, has := note_split(text)
	if !has do return nil, false
	fm, _, ferr := fm_parse(front)
	if ferr != "" do return nil, false
	v, found := fm[key]
	if !found do return nil, false
	if v.is_list do return v.list, true
	if v.s == "" do return nil, true
	out := make([]string, 1, context.temp_allocator)
	out[0] = v.s
	return out, true
}

// The headings a prompt, script or handoff text cannot hold (note_known_heading), after "a ".
NOTE_HEADINGS :: "## Prompt, ## Follow-up, ## Script, ## Check, ## Handoff or ## Recent runs heading (a named one too, such as ## Script: found)"

// Whether a line is a level-2 heading Deckhand reads: a step's (## Prompt, ## Follow-up, ## Script,
// ## Check, ## Handoff, each optionally named: step_heading) or ## Recent runs. Exactly what
// job_parse splits a note at.
note_known_heading :: proc(line: string) -> bool {
	n := h2(line)
	return n != "" && known_section(n)
}
