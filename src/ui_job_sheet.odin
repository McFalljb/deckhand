package main

// The job sheet (focus widget "job_sheet"): New job and Edit job as a form
// that writes the job's note (jobs_form.odin). The note stays the source of
// truth: Create writes a new note as job_create does (enabled: true), Save
// rewrites only the frontmatter keys the form shows, the title and the steps
// that changed (core/jobs_form.odin).
//
//   main:  Name; Project (dropdown: your projects, Atlas, Chats, None: sets
//          folder: and for_project:); Schedule (presets or custom, the next
//          run or why it does not parse, live); Model (dropdown + custom) &
//          Thinking chips; Steps (the job's steps in the order they run, each a
//          card: its number and kind, an optional name, Up, Down, Remove, its text
//          (a Script's command; a Prompt's, Follow-up's or Handoff's text) and what
//          it can say (job_form_step_hint); then + Script, + Prompt, + Follow-up,
//          + Handoff, and the parser's warnings); Access; Notify;
//          Advanced (folded: enabled, folder, hours, max_cost, timeout, max_turns, touches,
//          worktree; the scripts': script_timeout, script_env (names only); the
//          handoff's: max_sessions, handoff_model (a model dropdown as Model's)).
//   right: optional live Markdown preview toggled by "Preview note" (hidden
//          by default so the form and prompt have the full width).
//
// "Edit as note" turns the sheet into the note's text, editable (Edit job:
// the real note, `## Recent runs` too); Create/Save checks it with the job
// note parser and says what is wrong. "Back to form" reads the text into the
// form again (it stays in note mode while the text does not read). One mode
// at a time.
//
// Opened by the Jobs tab's New job (+), "New job…" under the selected
// project and on a project's menu (that project preselected), a Jobs group's
// "+", the palette's New job, and a job's Edit (its row and menu). Esc or
// Cancel closes it and changes nothing. The writes are Job_Save (the
// user's); scripts open it with job_sheet.

import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:slice"
import "core:strings"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"

Job_Sheet_Run_Meta :: struct {
	status:    string   `json:"status"`,
	started:   i64      `json:"started"`,
	ended:     i64      `json:"ended"`,
	exit:      int      `json:"exit"`,
	cost:      f64      `json:"cost"`,
	turns:     int      `json:"turns"`,
	tokens:    int      `json:"tokens"`,
	headline:  string   `json:"headline"`,
	needs_you: []string `json:"needs_you,omitempty"`,
}

Job_Sheet_Run_Wire :: struct {
	run:          string             `json:"run"`,
	summary_path: string             `json:"summary_path"`,
	meta:         Job_Sheet_Run_Meta `json:"meta"`,
}

Job_Sheet_Runs_Wire :: struct {
	job:  string               `json:"job"`,
	runs: []Job_Sheet_Run_Wire `json:"runs"`,
}

Sheet_Field :: enum u8 {
	Name,
	Every_N,
	At,
	Custom,
	Model,
	Folder,
	Hours,
	Max_Cost,
	Timeout,
	Max_Turns,
	Touches,
	Worktree,
	Script_Timeout,
	Script_Env,
	Max_Sessions,
	Handoff_Model,
	Note, // note mode: the whole note
	// the steps' (sheet_step_field): step i's text is Step_Text + i, its name Step_Name + i
	Step_Text,
	Step_Text_Last = Step_Text + core.JOB_STEPS_MAX - 1,
	Step_Name,
	Step_Name_Last = Step_Name + core.JOB_STEPS_MAX - 1,
}
SHEET_FIELD_LABELS := #sparse[Sheet_Field]string {
	.Name      = "Name",
	.Every_N   = "Every",
	.At        = "At",
	.Custom    = "Schedule",
	.Model     = "Model",
	.Folder    = "Folder",
	.Hours     = "Hours",
	.Max_Cost  = "Max cost",
	.Timeout   = "Timeout",
	.Max_Turns = "Max turns",
	.Touches   = "Touches",
	.Worktree  = "Worktree",
	.Script_Timeout = "Script timeout",
	.Script_Env = "Script env",
	.Max_Sessions = "Max sessions",
	.Handoff_Model = "Handoff model",
	.Note      = "Note",
	.Step_Text = "Step", .Step_Text_Last = "Step", .Step_Name = "Name", .Step_Name_Last = "Name",
}
SHEET_FIELD_HINTS := #sparse[Sheet_Field]string {
	.Name      = "Morning PR triage",
	.Every_N   = "2",
	.At        = "07:00",
	.Custom    = `cron "0 7 * * 1-5", "every 30m" or "at 2026-11-03 09:00"`,
	.Model     = "provider/id (default: pi's default)",
	.Folder    = "~/code/project (working directory)",
	.Hours     = `"07-22": only start in these hours`,
	.Max_Cost  = "0.50 (USD per run)",
	.Timeout   = "20m",
	.Max_Turns = "40",
	.Touches   = "src/, docs/ (comma-separated paths/areas)",
	.Worktree  = "false",
	.Script_Timeout = "5m",
	.Script_Env = "GH_TOKEN, WIZ_CLIENT_ID (names only)",
	.Max_Sessions = "5 (1 to 20 per run)",
	.Handoff_Model = "provider/id (default: pi's default)",
	.Note      = "",
	.Step_Text = "", .Step_Text_Last = "", .Step_Name = "", .Step_Name_Last = "", // sheet_hint
}

// A step's text hint, by its kind (sheet_hint).
SHEET_STEP_HINTS := [core.Job_Step_Kind]string {
	.Script    = "A shell command Deckhand runs in the job's folder (## Script)",
	.Prompt    = "What should pi do, and what should its summary say? (## Prompt: a fresh pi)",
	.Follow_Up = "What to ask next, in the same conversation as the Prompt above (## Follow-up)",
	.Handoff   = "The prompt each opened session gets, one per item (## Handoff)",
}

// Step i's text field (name: its name field).
sheet_step_field :: proc(i: int, name := false) -> Sheet_Field {
	return Sheet_Field(int(name ? Sheet_Field.Step_Name : Sheet_Field.Step_Text) + i)
}

// The step field f is (i = -1: not a step's).
@(private = "file")
sheet_step_of :: proc(f: Sheet_Field) -> (i: int, name: bool) {
	switch {
	case f >= .Step_Name: return int(f) - int(Sheet_Field.Step_Name), true
	case f >= .Step_Text: return int(f) - int(Sheet_Field.Step_Text), false
	}
	return -1, false
}

// A field's hint (a step's by its kind).
@(private = "file")
sheet_hint :: proc(f: Sheet_Field) -> string {
	i, name := sheet_step_of(f)
	if i < 0 do return SHEET_FIELD_HINTS[f]
	if name do return "Name (optional)"
	return SHEET_STEP_HINTS[job_sheet.step_kind[i]]
}

JOB_ACCESS_CHOICES := [?]string{"read", "full"}
JOB_NOTIFY_CHOICES := [?]string{"always", "attention", "never"}
SHEET_THINKING_VALUES := [?]string{"", "off", "minimal", "low", "medium", "high", "xhigh"}
SHEET_THINKING_LABELS := [?]string{"Default", "Off", "Minimal", "Low", "Medium", "High", "XHigh"}

Sheet_Hit_Kind :: enum u8 {
	Field,       // 0: index Sheet_Field
	Owner_Menu,  // 1: opens Picker_Job_Owner (preserves original index of Owner)
	Preset,      // 2: index Sched_Preset
	Access,      // 3
	Notify,      // 4
	Advanced,    // 5
	Mode,        // 6: Edit as note / Back to form (jsbtn 6)
	Preview,     // 7: toggles the live Markdown preview pane (jspreview 0)
	Cancel,      // 8: jsbtn 8
	Save,        // 9: jsbtn 9
	Reload,      // 10: jsbtn 10 (the note changed on disk: read it again)
	Model_Menu,  // 11: opens Picker_Job_Model
	Thinking,     // 12: index SHEET_THINKING_VALUES
	Open_Editor,    // 13: opens existing job note in Deckhand's editor
	Keep_Editing,   // 14: jsbtn 14 (dismiss inline discard/reload/open confirmation prompt)
	Confirm_Prompt, // 15: jsfoot_confirm (confirm inline discard/reload/open prompt)
	Enabled_Toggle, // 16: toggle enabled: true / false (existing jobs only)
	Tab_Form,       // 17: switch sheet view to Form
	Tab_History,    // 18: switch sheet view to Run History (existing jobs only)
	Runs_Refresh,   // 19: refresh Job_Runs
	Run_Open,       // 20: open run summary.md (index into runs)
	Handoff_Model_Menu, // 21: opens Picker_Job_Model for handoff_model
	Step_Add,      // 22: jsstep_add (index Job_Step_Kind): + Script, + Prompt, + Follow-up, + Handoff
	Step_Up,       // 23: jsstep_up (index: the step)
	Step_Down,     // 24: jsstep_down
	Step_Remove,   // 25: jsstep_rm
}
Hit_Job_Sheet :: struct {
	what:  Sheet_Hit_Kind,
	index: int,
}

Job_Sheet_UI :: struct {
	open:         bool, // its own state: a focus change elsewhere does not drop the user's edits
	start:        string, // heap: the note as the sheet showed it when opened (changed since: Cancel asks)
	discard:      bool, // Cancel / Esc opened inline "Discard unsaved changes?" prompt
	stale:        bool, // Save was refused: the note changed on disk since it was read (Reload shows)
	reload_armed: bool, // Reload opened inline "Discard unsaved changes and reload from disk?" prompt
	open_armed:   bool, // Open in Editor / Open summary opened inline "Discard unsaved changes and open …?" prompt
	open_target:  string, // heap: the file open_armed opens ("" = the job's note; else a run's summary.md)
	path:         string, // heap: the note edited ("" = new)
	job_id:       string, // heap: existing job's id (for Job_Runs history)
	orig:         string, // heap: its text when opened (Save refuses when the file changed since)
	base:         string, // heap: the note the form is written into ("" = a new one from the template)
	id, date:     string, // heap: a new note's
	fields:       #sparse[Sheet_Field]Text_Field,
	kept:         #sparse[Sheet_Field]Sheet_Kept, // a field's text as set when the field shows it otherwise (fset)
	warn_text, warn_base: string, // heap: the note (and base) warns was made for (sheet_steps)
	warns:        [dynamic]string, // heap: the parser's warnings about warn_text, then job_form_steps_notice's
	n_steps:      int, // the steps shown (their fields: sheet_step_field)
	step_kind:    [core.JOB_STEPS_MAX]core.Job_Step_Kind,
	step_from:    [core.JOB_STEPS_MAX]int, // Job_Form_Step.from: the note's step it was read from (0 = new)
	focus:        Sheet_Field,
	owner:        string, // heap: the for_project value
	folder:       string, // heap: folder: as written
	preset:       Sched_Preset,
	access:       int,
	notify:       int,
	disabled:     bool,   // existing jobs only (new jobs always preserve enabled: true)
	custom_model: bool, // inline custom provider/id text input shown under Model dropdown
	custom_handoff_model: bool, // the same under Handoff model
	picking_handoff: bool, // the model picker open is Handoff model's (else Model's)
	advanced:     bool,
	note_mode:    bool,
	show_note:    bool, // false by default: toggled by "Preview note"
	history_tab:  bool, // Run History tab (existing jobs only)
	runs_op:      Client_Async,
	runs_arena:   virtual.Arena,
	runs_init:    bool,
	runs_loaded:  bool,
	runs_err:     string, // heap
	runs:         []Job_Sheet_Run_Wire,
	err:          string, // heap
	choices:      [dynamic]Sheet_Owner, // owner options for Menu_Job_Owner
	caret_shown:  string, // the focused field's text as laid out this frame (temp allocator; "" = none)
	caret_at:     int, // the caret's byte offset in caret_shown
	save_op:      Client_Async, // in-flight separate-core Job_Save (double-submit guard & error recovery)
}
Sheet_Owner :: struct {
	label, value, folder: string, // heap
}
// A text the field could not show as it is (tf_insert: a tab becomes a space, control characters
// go; heap): while the field shows what it made of it (shown), the form reads orig, so a step or
// setting the user did not touch is written back as the note has it.
Sheet_Kept :: struct {
	orig, shown: string,
	set:         bool,
}
job_sheet: Job_Sheet_UI

job_sheet_open :: proc() -> bool {return job_sheet.open}

@(private = "file")
set_s :: proc(dst: ^string, v: string) {
	delete(dst^)
	dst^ = strings.clone(v)
}

@(private = "file")
fset :: proc(f: Sheet_Field, s: string) {
	s := strings.clone(s, context.temp_allocator) // (it may be the kept text freed below)
	tf := &job_sheet.fields[f]
	tf.multiline = f == .Note || (f >= .Step_Text && f <= .Step_Text_Last)
	tf_set(tf, s)
	tf.anchor = tf.cursor
	k := &job_sheet.kept[f]
	delete(k.orig)
	delete(k.shown)
	k^ = {}
	if tf_text(tf) != s do k^ = {orig = strings.clone(s), shown = strings.clone(tf_text(tf)), set = true}
}

// A field's text: as set (fset) while it shows what it was set to, else as typed.
@(private = "file")
ftext :: proc(f: Sheet_Field) -> string {
	t := tf_text(&job_sheet.fields[f])
	if k := &job_sheet.kept[f]; k.set && t == k.shown do return k.orig
	return t
}

// The owner choices: projects (shown ones, the selected first, then by
// recent activity), then Atlas, Chats, None.
@(private = "file")
sheet_owners_build :: proc() {
	u := &job_sheet
	for c in u.choices {
		delete(c.label)
		delete(c.value)
		delete(c.folder)
	}
	clear(&u.choices)
	ps := make([dynamic]^core.Project, context.temp_allocator)
	for &p in state.projects do if p.group == .Projects && core.project_hide_reason(p) == .None do append(&ps, &p)
	slice.sort_by(ps[:], proc(a, b: ^core.Project) -> bool {
		if (a.id == state.selected_project) != (b.id == state.selected_project) do return a.id == state.selected_project
		return core.project_active(a^) > core.project_active(b^)
	})
	add :: proc(label, value, folder: string) {append(&job_sheet.choices, Sheet_Owner{strings.clone(label), strings.clone(value), strings.clone(folder)})}
	found := false
	for p in ps {
		t := core.path_tilde(p.cwd)
		if t == u.owner do found = true
		add(core.project_display(p^), t, t)
	}
	// the note's own project, also when it is not among them (hidden, named)
	if !found && u.owner != "" && !slice.contains([]string{"atlas", "chats", "none"}, strings.to_lower(u.owner, context.temp_allocator)) {
		label := u.owner
		if pp, _ := core.owner_project_named(u.owner, core.owner_projects()); pp != nil do label = pp.shown
		inject_at(&u.choices, 0, Sheet_Owner{strings.clone(label), strings.clone(u.owner), strings.clone(u.folder)})
	}
	if a := core.folder_of(.Atlas); a != "" do add(core.agent_name(), "atlas", core.path_tilde(a))
	add("Chats", "chats", core.path_tilde(core.folder_of(.Chats)))
	add("None", "none", "~")
}

// The form as the fields say now; err: a field that is not right.
job_sheet_form :: proc() -> (f: Job_Form, err: string) {
	u := &job_sheet
	f.name = strings.trim_space(ftext(.Name))
	f.for_project = u.owner
	fld := strings.trim_space(ftext(.Folder))
	f.folder = fld != "" ? fld : u.folder
	f.access = JOB_ACCESS_CHOICES[clamp(u.access, 0, len(JOB_ACCESS_CHOICES) - 1)]
	f.notify = JOB_NOTIFY_CHOICES[clamp(u.notify, 0, len(JOB_NOTIFY_CHOICES) - 1)]
	f.model, f.hours, f.max_cost = strings.trim_space(ftext(.Model)), strings.trim_space(ftext(.Hours)), strings.trim_space(ftext(.Max_Cost))
	f.timeout, f.max_turns = strings.trim_space(ftext(.Timeout)), strings.trim_space(ftext(.Max_Turns))
	// Preserve enabled = true invariant on brand-new jobs; allow toggle only when editing an existing job.
	f.disabled = u.path != "" ? u.disabled : false
	f.touches = strings.trim_space(ftext(.Touches))
	f.worktree = strings.trim_space(ftext(.Worktree))
	f.script_timeout, f.script_env = strings.trim_space(ftext(.Script_Timeout)), strings.trim_space(ftext(.Script_Env))
	f.max_sessions, f.handoff_model = strings.trim_space(ftext(.Max_Sessions)), strings.trim_space(ftext(.Handoff_Model))
	f.stepped, f.n_steps = true, u.n_steps
	for i in 0 ..< u.n_steps do f.steps[i] = {kind = u.step_kind[i], name = strings.trim_space(ftext(sheet_step_field(i, name = true))), text = ftext(sheet_step_field(i)), from = u.step_from[i]}
	f.schedule, err = sched_preset_text(u.preset, ftext(.Every_N), ftext(.At), ftext(.Custom))
	return
}

// The note the sheet would write now, and what is wrong with it ("" = it
// parses). lenient: the form's own checks are skipped (Edit as note).
job_sheet_note :: proc(lenient := false) -> (text, err: string) {
	u := &job_sheet
	text, err = sheet_note_text(lenient)
	if err != "" do return
	d := core.job_parse(text, u.path != "" ? u.path : "/new.md", context.temp_allocator)
	return text, d.err
}

// job_sheet_note's text, unparsed: what the form writes (or the note mode's text) and the form's
// own refusal.
@(private = "file")
sheet_note_text :: proc(lenient := false) -> (text, err: string) {
	u := &job_sheet
	if u.note_mode do return ftext(.Note), ""
	f, ferr := job_sheet_form()
	if ferr != "" && !lenient do return "", ferr
	if f.schedule == "" do f.schedule = "manual"
	if u.base != "" do return job_note_apply_form(u.base, f, check = !lenient)
	return job_form_new_note(f, u.id, u.date, check = !lenient)
}

// Fills the fields from a form (its steps as a list: the note it was read from is u.base).
@(private = "file")
sheet_fill :: proc(form: Job_Form) {
	u := &job_sheet
	f := core.job_form_steps(form, u.base)
	sheet_steps_set(f)
	fset(.Name, f.name)
	set_s(&u.owner, f.for_project)
	fld := f.folder != "" ? f.folder : "~"
	set_s(&u.folder, fld)
	fset(.Folder, fld)
	p, n, at := sched_preset_detect(f.schedule)
	u.preset = p
	fset(.Every_N, n != "" ? n : "2")
	fset(.At, at != "" ? at : "07:00")
	fset(.Custom, p == .Custom ? f.schedule : "")
	u.access = f.access == "full" ? 1 : 0
	u.notify = 0
	for c, i in JOB_NOTIFY_CHOICES do if c == f.notify do u.notify = i
	fset(.Model, f.model)
	u.custom_model = false
	u.disabled = f.disabled
	fset(.Hours, f.hours)
	fset(.Max_Cost, f.max_cost)
	fset(.Timeout, f.timeout)
	fset(.Max_Turns, f.max_turns)
	fset(.Touches, f.touches)
	fset(.Worktree, f.worktree)
	fset(.Script_Timeout, f.script_timeout)
	fset(.Script_Env, f.script_env)
	fset(.Max_Sessions, f.max_sessions)
	fset(.Handoff_Model, f.handoff_model)
	u.custom_handoff_model = false
	u.advanced = f.hours != "" || f.max_cost != "" || f.timeout != "" || f.max_turns != "" || f.disabled || f.touches != "" || f.worktree != "" || f.script_timeout != "" || f.script_env != "" || f.max_sessions != "" || f.handoff_model != ""
	sheet_owners_build()
}

// The step list's fields from f's list. f's texts may be views into these same fields (from
// job_sheet_form, as Up, Down and Remove pass them): copied first, so a field set does not
// change a text still to be set.
@(private = "file")
sheet_steps_set :: proc(f: Job_Form) {
	u := &job_sheet
	u.n_steps = f.n_steps
	steps := f.steps
	for &st in steps[:f.n_steps] do st.text, st.name = strings.clone(st.text, context.temp_allocator), strings.clone(st.name, context.temp_allocator)
	for i in 0 ..< core.JOB_STEPS_MAX {
		st: core.Job_Form_Step
		if i < f.n_steps do st = steps[i]
		u.step_kind[i], u.step_from[i] = st.kind, st.from
		fset(sheet_step_field(i), st.text)
		fset(sheet_step_field(i, name = true), st.name)
	}
}

// + Script, + Prompt, + Follow-up, + Handoff (job_form_step_add: before a Handoff that ends the
// list); Up, Down, Remove. The keyboard goes to the new step's text, or stays with the step it
// was in.
job_sheet_step_add :: proc(kind: core.Job_Step_Kind) {
	f, _ := job_sheet_form()
	at, err := core.job_form_step_add(&f, kind)
	if err != "" {
		set_s(&job_sheet.err, err)
		return
	}
	set_s(&job_sheet.err, "")
	sheet_steps_set(f)
	job_sheet.focus = sheet_step_field(at)
}

job_sheet_step_remove :: proc(i: int) {
	u := &job_sheet
	f, _ := job_sheet_form()
	if i < 0 || i >= f.n_steps do return
	fi, name := sheet_step_of(u.focus)
	core.job_form_step_remove(&f, i)
	sheet_steps_set(f)
	switch {
	case fi == i:  u.focus = .Name
	case fi > i:   u.focus = sheet_step_field(fi - 1, name)
	}
}

job_sheet_step_move :: proc(i, by: int) {
	u := &job_sheet
	f, _ := job_sheet_form()
	if !core.job_form_step_move(&f, i, by) do return
	fi, name := sheet_step_of(u.focus)
	sheet_steps_set(f)
	switch fi {
	case i:      u.focus = sheet_step_field(i + by, name)
	case i + by: u.focus = sheet_step_field(i, name)
	}
}

// ---- Run History async loader (Job_Runs) ----

@(private = "file")
job_sheet_runs_reset :: proc() {
	u := &job_sheet
	client_async_drop(&u.runs_op)
	if u.runs_init {
		virtual.arena_destroy(&u.runs_arena)
		u.runs_init = false
	}
	u.runs = nil
	u.runs_loaded = false
	set_s(&u.runs_err, "")
}

@(private = "file")
job_sheet_runs_apply :: proc(r: core.Result) {
	u := &job_sheet
	if !r.ok {
		set_s(&u.runs_err, r.error != "" ? r.error : "Could not load run history")
		app.redraw = true
		return
	}
	if r.pending || r.data == "" {
		set_s(&u.runs_err, "Background core reply did not finish")
		app.redraw = true
		return
	}
	next_arena: virtual.Arena
	_ = virtual.arena_init_growing(&next_arena)
	na := virtual.arena_allocator(&next_arena)
	wire: Job_Sheet_Runs_Wire
	ok, _ := core.atlas_wire_decode(r.data, &wire, na)
	if !ok {
		virtual.arena_destroy(&next_arena)
		set_s(&u.runs_err, "Could not parse run history")
		app.redraw = true
		return
	}
	if u.runs_init do virtual.arena_destroy(&u.runs_arena)
	u.runs_arena = next_arena
	u.runs_init = true
	u.runs = wire.runs
	u.runs_loaded = true
	set_s(&u.runs_err, "")
	app.redraw = true
}

job_sheet_runs_refresh :: proc() {
	u := &job_sheet
	if u.job_id == "" do return
	set_s(&u.runs_err, "")
	jid := strings.clone(u.job_id, context.temp_allocator)
	r, ready, err := client_async_start(&u.runs_op, core.Job_Runs{job = jid, limit = 30})
	if err != "" {
		set_s(&u.runs_err, err)
		app.redraw = true
		return
	}
	if ready {
		job_sheet_runs_apply(r)
	}
	app.redraw = true
}

// Closes any dropdown picker opened from the job sheet.
job_sheet_close_menus :: proc() {
	if picker_is(.Job_Model) || picker_is(.Job_Owner) do picker_close(cancelled = true)
}

// handoff: Handoff model's (handoff_model, the handed-off sessions'), else Model's.
job_sheet_open_model_picker :: proc(anchor: [4]f32, handoff := false) {
	core.pi_models_refresh()
	job_sheet.picking_handoff = handoff
	base, _ := job_sheet_model_parts()
	custom := handoff ? job_sheet.custom_handoff_model : job_sheet.custom_model
	def_model := core.pi_default_model(context.temp_allocator)
	def_label := def_model != "" ? fmt.tprintf("pi's default (%s)", def_model) : "pi's default"

	top := [1]Picker_Option{{
		id      = "",
		label   = def_label,
		checked = base == "" && !custom,
	}}
	bottom := [1]Picker_Option{{
		id      = "__custom_inline__",
		label   = "Custom model…",
		group   = "Other",
		checked = custom,
	}}
	opts := picker_build_pi_model_options(
		top        = top[:],
		cur_model  = custom ? "" : base,
		bottom     = bottom[:],
		cur_in_top = base == "",
	)
	on_pick :: proc(val: string, is_custom: bool, _: [2]f32, _: rawptr) {
		if !is_custom && val == "__custom_inline__" {
			cur_base, _ := job_sheet_model_parts()
			job_sheet_pick_model(cur_base, true)
		} else {
			job_sheet_pick_model(val, false)
		}
	}
	picker_open_with({
		mode         = .Single,
		kind         = .Job_Model,
		cb           = {on_pick = on_pick},
		anchor       = anchor,
		searchable   = true,
		allow_custom = true,
		placeholder  = "Search models (provider/id)…",
		empty_text   = "No matching models",
		min_w        = 300,
		max_w        = 460,
	}, opts)
}

job_sheet_open_owner_picker :: proc(anchor: [4]f32) {
	opts := make([dynamic]Picker_Option, 0, len(job_sheet.choices), context.temp_allocator)
	for c in job_sheet.choices {
		append(&opts, Picker_Option{
			id           = c.value,
			label        = c.label,
			detail       = c.folder,
			search_extra = c.folder,
			checked      = c.value == job_sheet.owner,
		})
	}
	on_pick :: proc(val: string, _: bool, _: [2]f32, _: rawptr) {
		for c, ci in job_sheet.choices {
			if c.value == val {
				job_sheet_pick_owner(ci)
				return
			}
		}
	}
	picker_open_with({
		mode          = .Single,
		kind          = .Job_Owner,
		cb            = {on_pick = on_pick},
		anchor        = anchor,
		searchable    = true,
		placeholder   = "Search projects…",
		empty_text    = "No matching projects",
		min_w         = 280,
		max_w         = 440,
		row_id_prefix = "menurow", // preserves scene clickid menurow 0 (tests/scripts/jobs.txt)
	}, opts[:])
}

// Non-blocking focus take/release on separate core (avoids 250ms self-deadlock while core awaits
// window_requests replies); synchronous in-process so existing unit tests see state.focus_widget at once.
@(private = "file")
job_sheet_focus :: proc(cmd: core.Command) {
	if client.attached && client.sock != nil {
		client_internal(cmd)
		return
	}
	client_call(cmd, .Internal)
}

// The job_sheet command (commands.odin): open (new or edit) or close.
job_sheet_apply :: proc(c: core.Job_Sheet, caller: core.Caller) -> (core.Result, bool) {
	u := &job_sheet
	if !c.open {
		if !job_sheet_open() do return {ok = true}, false
		job_sheet_close_menus()
		client_async_drop(&u.save_op)
		job_sheet_runs_reset()
		u.open = false
		u.history_tab = false
		job_sheet_focus(core.Focus_Release{widget = "job_sheet"})
		return {ok = true}, true
	}
	if core.harness_run_holds_sheet() do return core.fail("an install is running on the setup sheet: wait for it, or ⌃C in its terminal"), false
	// open already: the user's fields stay (save or cancel it first)
	if job_sheet_open() do return core.fail("the job sheet is open (save or cancel it first)"), false
	if core.folder_of(.Jobs) == "" do return core.fail("no main folder (Set up Deckhand…, in the Jobs tab)"), false
	core.pi_models_refresh()
	client_async_drop(&u.save_op)
	job_sheet_runs_reset()
	set_s(&u.err, "")
	set_s(&u.path, "")
	set_s(&u.job_id, "")
	set_s(&u.orig, "")
	set_s(&u.base, "")
	u.note_mode, u.show_note, u.history_tab, u.focus = false, false, false, .Name
	u.custom_model, u.custom_handoff_model, u.picking_handoff = false, false, false
	u.disabled = false
	id, date := core.job_new_id_date()
	set_s(&u.id, id)
	set_s(&u.date, date)
	if c.job != "" {
		path := ""
		for r in state.jobs do if r.id == c.job do path = r.path
		if path == "" do return core.fail("no such job"), false
		set_s(&u.job_id, c.job)
		if err := sheet_load(path); err != "" do return core.fail(err), false
	} else {
		owner, folder, oerr := core.job_owner_for_create(c.for_project)
		if oerr != "" do owner, folder = "none", "~"
		if c.for_project == "" do owner, folder = "none", "~"
		f := Job_Form{for_project = owner, folder = folder, schedule = "manual", access = "read", notify = "always"}
		core.job_form_step_add(&f, .Prompt) // a new job starts with a prompt
		sheet_fill(f)
		fset(.Note, "")
	}
	set_s(&u.start, sheet_now_text())
	u.discard, u.stale, u.reload_armed, u.open_armed = false, false, false, false
	u.open = true
	job_sheet_focus(core.Focus_Take{widget = "job_sheet"})
	app.redraw = true
	return {ok = true}, true
}

// Reads the job's note into the sheet: the form, or its text when it does
// not read as one. "" or why not.
@(private = "file")
sheet_load :: proc(path_: string) -> string {
	u := &job_sheet
	path := strings.clone(path_, context.temp_allocator) // path_ may be u.path, which set_s frees
	data, rerr := os.read_entire_file(path, context.temp_allocator)
	if rerr != nil do return fmt.tprintf("could not read %s", core.fs_display(path))
	set_s(&u.err, "")
	set_s(&u.path, path)
	set_s(&u.orig, string(data))
	set_s(&u.base, string(data))
	u.note_mode, u.focus = false, .Name
	f, ferr := job_form_from_note(string(data))
	if ferr != "" { 	// the note does not read as a form: its text
		sheet_fill({access = "read", notify = "always", stepped = true})
		u.note_mode = true
		fset(.Note, string(data))
		u.focus = .Note
		set_s(&u.err, fmt.tprintf("The note does not read as a form (%s): edit it as a note", ferr))
	} else {
		sheet_fill(f)
		fset(.Note, "")
	}
	return ""
}

// Reload (after a refused Save): the note as it is on disk now; with changes
// in the sheet, asks first (again: loads).
@(private = "file")
sheet_reload :: proc() {
	u := &job_sheet
	if u.path == "" do return
	if !u.reload_armed && sheet_now_text() != u.start {
		u.reload_armed = true
		u.discard = false
		u.open_armed = false
		return
	}
	if err := sheet_load(u.path); err != "" {
		set_s(&u.err, err)
		u.reload_armed = false
		return
	}
	set_s(&u.start, sheet_now_text())
	u.stale, u.reload_armed, u.discard, u.open_armed = false, false, false, false
}

// Job_Save's answer for the sheet (jobs.odin): closed (true: Job_Save shows the Jobs tab), the
// job's row open; or why not (the note changed on disk: Reload shows; the fields stay).
job_sheet_saved :: proc(path, err: string) -> bool {
	if !job_sheet_open() do return false
	client_async_drop(&job_sheet.save_op)
	if err == core.JOB_NOTE_STALE {
		job_sheet.stale = true
		set_s(&job_sheet.err, "")
		return false
	}
	if err != "" {
		set_s(&job_sheet.err, err)
		return false
	}
	job_sheet_close_menus()
	job_sheet_runs_reset()
	job_sheet.open = false
	job_sheet.history_tab = false
	job_sheet_focus(core.Focus_Release{widget = "job_sheet"})
	if data, rerr := os.read_entire_file(path, context.temp_allocator); rerr == nil {
		if vals, _, ok := core.note_front_values(string(data)); ok do jobs_ui_set(vals["id"], false)
	}
	return true
}

// Create / Save.
@(private = "file")
sheet_save :: proc() {
	u := &job_sheet
	if u.save_op.active do return // double-submit guard while in flight on separate core
	text, err := job_sheet_note()
	if err != "" {
		set_s(&u.err, err)
		return
	}
	// an edit names the note it started from; jobs.odin refuses it (on the
	// main thread) when the file changed since: job_sheet_saved
	based_on := u.path != "" ? core.job_note_hash(u.orig) : ""
	set_s(&u.err, "")
	if client.attached && client.sock != nil {
		_, _, aerr := client_async_start(&u.save_op, core.Job_Save{path = u.path, text = text, based_on = based_on})
		if aerr != "" {
			set_s(&u.err, aerr)
			toast_show(aerr, true)
		}
		app.redraw = true
		return
	}
	u.stale = false
	u.reload_armed = false
	u.discard = false
	u.open_armed = false
	ui_do_checked(core.Job_Save{path = u.path, text = text, based_on = based_on}, "Save job")
}

// Polls in-flight separate-core Job_Save and Job_Runs (called each frame via ui_async_tick).
job_sheet_tick :: proc(timeout := CLIENT_ASYNC_DEFAULT_TIMEOUT) -> bool {
	changed := false
	status, r := client_async_poll(&job_sheet.save_op, timeout)
	if status != .Idle && status != .Pending {
		changed = true
		#partial switch status {
		case .Done:
			if !r.ok && job_sheet_open() && !job_sheet.stale && job_sheet.err == "" {
				set_s(&job_sheet.err, r.error != "" ? r.error : "Could not save job")
			}
		case .Lost:
			if job_sheet_open() do set_s(&job_sheet.err, LOST_NOTE)
			toast_show(LOST_NOTE, true)
		case .Timed_Out:
			msg := "Timed out waiting for Deckhand's background core"
			if job_sheet_open() do set_s(&job_sheet.err, msg)
			toast_show(msg, true)
		}
	}
	rstat, rr := client_async_poll(&job_sheet.runs_op, timeout)
	if rstat != .Idle && rstat != .Pending {
		changed = true
		#partial switch rstat {
		case .Done:
			job_sheet_runs_apply(rr)
		case .Lost:
			set_s(&job_sheet.runs_err, LOST_NOTE)
		case .Timed_Out:
			set_s(&job_sheet.runs_err, "Timed out waiting for Deckhand's background core")
		}
	}
	return changed
}

job_sheet_async_clear :: proc(abandon := false) {
	client_async_drop(&job_sheet.save_op, abandon = abandon)
	client_async_drop(&job_sheet.runs_op, abandon = abandon)
}

// The note as the sheet shows it now (the form's, leniently; or the text).
@(private = "file")
sheet_now_text :: proc() -> string {
	if job_sheet.note_mode do return ftext(.Note)
	text, _ := job_sheet_note(lenient = true)
	return text
}

// Quit (commands.odin) while the sheet has changes: the sheet asks
// "Discard unsaved changes?" and the quit stops; asked already: it goes on.
job_sheet_holds_quit :: proc() -> bool {
	u := &job_sheet
	if !u.open || u.discard || sheet_now_text() == u.start do return false
	u.discard = true
	app.redraw = true
	return true
}

// Cancel / Esc when dirty opens an explicit inline confirmation prompt (Keep editing [Esc] vs
// Discard [Enter] or clicking Discard). Pressing Esc while the prompt is open keeps editing —
// never discards work on a repeated Esc.
@(private = "file")
sheet_cancel :: proc(from_button := false) {
	u := &job_sheet
	if !u.discard && sheet_now_text() != u.start {
		u.discard = true
		u.reload_armed = false
		u.open_armed = false
		return
	}
	if u.discard && !from_button {
		// Second Esc keeps editing rather than destroying edits!
		u.discard = false
		return
	}
	u.discard = false
	ui_do(core.Job_Sheet{open = false})
}

@(private = "file")
sheet_confirm_active :: proc() -> bool {
	return job_sheet.discard || job_sheet.reload_armed || job_sheet.open_armed
}

@(private = "file")
sheet_confirm_accept :: proc() {
	u := &job_sheet
	if u.discard {
		u.discard = false
		ui_do(core.Job_Sheet{open = false})
	} else if u.reload_armed {
		sheet_reload()
	} else if u.open_armed {
		sheet_open_editor(strings.clone(u.open_target, context.temp_allocator))
	}
}

// Edit as note / Back to form.
@(private = "file")
sheet_mode :: proc() {
	u := &job_sheet
	if !u.note_mode {
		text, _ := job_sheet_note(lenient = true)
		if text == "" do text = u.base
		fset(.Note, text)
		u.note_mode, u.focus = true, .Note
		set_s(&u.err, "")
		return
	}
	text := ftext(.Note)
	f, err := job_form_from_note(text)
	if err == "" do err = job_form_check(f)
	if err != "" {
		set_s(&u.err, fmt.tprintf("Stays a note: %s", err))
		return
	}
	set_s(&u.base, text)
	sheet_fill(f)
	u.note_mode, u.focus = false, .Name
	set_s(&u.err, "")
}

// Open in Editor (existing job): closes the sheet and opens the job's note in Deckhand's editor;
// target (a run's summary.md, Run History's Open summary) instead of the note when given. With
// unsaved changes, asks first (again: discards and opens).
@(private = "file")
sheet_open_editor :: proc(target := "") {
	u := &job_sheet
	path := strings.clone(target != "" ? target : u.path, context.temp_allocator)
	if path == "" do return
	// asks with unsaved changes; an armed prompt opens only what it asked about (another target asks again)
	if sheet_now_text() != u.start && (!u.open_armed || target != u.open_target) {
		u.open_armed = true
		u.discard = false
		u.reload_armed = false
		set_s(&u.open_target, target)
		return
	}
	u.open_armed = false
	set_s(&u.open_target, "")
	job_sheet_close_menus()
	ui_do(core.Job_Sheet{open = false})
	ui_do(core.Open_File{path = path})
}

job_sheet_pick_owner :: proc(i: int) {
	u := &job_sheet
	if i < 0 || i >= len(u.choices) do return
	c := u.choices[i]
	if c.value == u.owner do return
	set_s(&u.owner, c.value)
	set_s(&u.folder, c.folder)
	fset(.Folder, c.folder)
}

// The model the picker sets (job_sheet.picking_handoff: Handoff model, else Model), split.
job_sheet_model_parts :: proc() -> (base, thinking: string) {
	return core.agent_model_split(strings.trim_space(ftext(job_sheet.picking_handoff ? .Handoff_Model : .Model)))
}

job_sheet_pick_model :: proc(model_base: string, custom: bool) {
	u := &job_sheet
	fld: Sheet_Field = u.picking_handoff ? .Handoff_Model : .Model
	if u.picking_handoff do u.custom_handoff_model = custom
	else do u.custom_model = custom
	if custom {
		u.focus = fld
		tf := &u.fields[fld]
		tf.cursor = len(tf.buf)
		tf.anchor = tf.cursor
		return
	}
	if model_base == "" {
		fset(fld, "")
		if u.focus == fld do u.focus = .Name
		return
	}
	_, th := job_sheet_model_parts()
	fset(fld, core.agent_model_join(model_base, th))
	if u.focus == fld do u.focus = .Name
}

job_sheet_pick_thinking :: proc(thinking: string) {
	job_sheet.picking_handoff = false // the chips are Model's
	base, _ := job_sheet_model_parts()
	if base == "" do return // cannot set :thinking without a model
	fset(.Model, core.agent_model_join(base, thinking))
}

@(private = "file")
sheet_owner_display :: proc() -> (label, folder: string) {
	u := &job_sheet
	for c in u.choices {
		if c.value == u.owner do return c.label, c.folder
	}
	return u.owner != "" ? u.owner : "None", u.folder != "" ? u.folder : "~"
}

@(private = "file")
sheet_model_display :: proc(handoff := false) -> string {
	u := &job_sheet
	base, _ := core.agent_model_split(strings.trim_space(ftext(handoff ? .Handoff_Model : .Model)))
	if handoff ? u.custom_handoff_model : u.custom_model {
		return base != "" ? fmt.tprintf("Custom (%s)", base) : "Custom model…"
	}
	if base == "" {
		if dm := core.pi_default_model(); dm != "" do return fmt.tprintf("pi's default (%s)", dm)
		return "pi's default"
	}
	return base
}

// Clips a path from the left with "…" so the trailing folder name stays visible within max_w.
clip_path_left :: proc(path: string, max_w: f32, font: u16 = FONT_UI_SMALL) -> string {
	if path == "" || max_w <= 0 || text_w(path, font) <= max_w do return path
	ell := "…"
	if text_w(ell, font) >= max_w do return ell
	// prefer cutting at a "/" boundary ("…/tail")
	best := ""
	for i := 0; i < len(path); i += 1 {
		if path[i] == '/' && i + 1 < len(path) {
			cand := strings.concatenate({ell, path[i:]}, context.temp_allocator)
			if text_w(cand, font) <= max_w {
				best = cand
				break
			}
		}
	}
	if best != "" do return best
	// fallback: trim leading UTF-8 runes until it fits
	for i := 1; i < len(path); i += 1 {
		if (path[i] & 0xC0) == 0x80 do continue
		cand := strings.concatenate({ell, path[i:]}, context.temp_allocator)
		if text_w(cand, font) <= max_w do return cand
	}
	return ell
}

// A single-row dropdown button matching sheet_field's styling.
@(private = "file")
sheet_dropdown :: proc(id_name: string, what: Sheet_Hit_Kind, label: string, sub: string, open: bool) {
	th := theme()
	id := clay.ID(id_name)
	hov := ui_hover == Hit(Hit_Job_Sheet{what = what})
	box_w := px(360)
	if d := clay.GetElementData(id); d.found && d.boundingBox.width > 0 do box_w = d.boundingBox.width
	avail := max(box_w - px(2 * SP_2 + ICON_SIZE_SM + SP_2), px(60))
	sub_shown := ""
	sub_w: f32 = 0
	if sub != "" {
		sub_max := min(avail * 0.45, max(avail - px(110), 0))
		if sub_max > px(36) {
			sub_shown = clip_path_left(sub, sub_max, FONT_UI_SMALL)
			sub_w = text_w(sub_shown, FONT_UI_SMALL) + px(SP_2)
		}
	}
	label_shown := clip(label, max(avail - sub_w, px(40)), FONT_UI_SMALL)
	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(open ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(open ? FOCUS_RING_W : core.BORDER_W))},
	}) {
		clay.TextDynamic(label_shown, txt_single(th.text, FONT_UI_SMALL))
		spacer()
		if sub_shown != "" do clay.TextDynamic(sub_shown, txt_single(th.text_muted, FONT_UI_SMALL))
		icon(.Chevron_Down, mix(th.text_muted, th.text_secondary, hov || open ? 1 : 0), ICON_SIZE_SM)
	}
}

// ---- layout ----

@(private = "file")
sheet_label :: proc(text: string, w: f32) {
	th := theme()
	if clay.UI()({layout = {sizing = {clay.SizingFixed(w), clay.SizingFit({min = px(BUTTON_H)})}, childAlignment = {y = .Center}}}) {
		clay.TextDynamic(text, txt_single(th.text_secondary, FONT_UI_SMALL))
	}
}

// A field: its text with a caret while it has the keyboard, else its hint.
// Single-line fields clip horizontally with caret-following scroll; multiline fields wrap long tokens.
@(private = "file")
sheet_field :: proc(f: Sheet_Field, min_h: f32 = 0, mono := false, field_w: f32 = 0) {
	th := theme()
	u := &job_sheet
	id := clay.ID("jsfield", u32(f))
	focused := u.focus == f
	hov := ui_hover == Hit(Hit_Job_Sheet{what = .Field, index = int(f)})
	tf := &u.fields[f]
	font: u16 = mono ? FONT_MONO : FONT_UI
	inner_w := field_w > px(32) ? field_w - px(2 * SP_2) : px(260)

	if !tf.multiline && min_h == 0 {
		// Single-line clipped field with caret-following horizontal scroll.
		s := tf_text(tf)
		shown := s
		if focused {
			shown = strings.concatenate({s[:tf.cursor], ime.marked, "▏", s[tf.cursor:]}, context.temp_allocator)
			u.caret_shown, u.caret_at = shown, tf.cursor + clamp(ime.caret, 0, len(ime.marked))
		}
		ui_text_input_sync_scroll(tf, inner_w, focused, font)
		if clay.UI(id)({
			layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(BUTTON_H))}, padding = {pu(SP_2), pu(SP_2), 0, 0}, childAlignment = {y = .Center}},
			backgroundColor = cc(th.bg_field),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
			border = {color = cc(focused ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(focused ? FOCUS_RING_W : core.BORDER_W))},
		}) {
			js_clip := clay.ID("js_in_clip", u32(f))
			ui_hscroll_clip_reg(js_clip)
			if clay.UI(js_clip)({
				layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childAlignment = {y = .Center}},
				clip   = {horizontal = true, childOffset = {-tf.scroll_x, 0}},
			}) {
				if s == "" && !focused {
					clay.TextDynamic(clip(sheet_hint(f), inner_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				} else if clay.UI(focused ? clay.ID("jstext") : clay.ID("jstext_idle", u32(f)))({layout = {sizing = {clay.SizingFit(), clay.SizingFit()}}}) {
					clay.TextDynamic(shown, txt_single(th.text, font))
				}
			}
		}
		return
	}

	if clay.UI(id)({
		layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = max(px(BUTTON_H), min_h)})}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childAlignment = {y = min_h > 0 ? .Top : .Center}},
		backgroundColor = cc(th.bg_field),
		cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
		border = {color = cc(focused ? th.accent : mix(th.border, th.text_muted, hov ? 0.5 : 0)), width = clay.BorderOutside(pu(focused ? FOCUS_RING_W : core.BORDER_W))},
	}) {
		s := tf_text(tf)
		if s == "" && !focused {
			clay.TextDynamic(wrap_long_tokens(sheet_hint(f), inner_w, FONT_UI_SMALL), txt_wrap(th.text_muted, FONT_UI_SMALL, .Words))
		} else {
			shown := s
			if focused {
				combined := strings.concatenate({s[:tf.cursor], ime.marked, "▏", s[tf.cursor:]}, context.temp_allocator)
				raw_caret := tf.cursor + clamp(ime.caret, 0, len(ime.marked))
				shown, u.caret_at = wrap_long_tokens_with_offset(combined, raw_caret, inner_w, font)
				u.caret_shown = shown
			} else {
				shown = wrap_long_tokens(s, inner_w, font)
			}
			if clay.UI(focused ? clay.ID("jstext") : clay.ID("jstext_idle", u32(f)))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
				clay.TextDynamic(shown, txt_wrap(th.text, font, .Words))
			}
		}
	}
}

// A wrapping group of choice chips (presets, thinking, access, notify) using ui_flow_rows.
@(private = "file")
sheet_chips :: proc(what: Sheet_Hit_Kind, labels: []string, selected: int, max_w: f32, first := 0) {
	th := theme()
	limit := max(max_w, px(80))
	widths := make([]f32, len(labels), context.temp_allocator)
	for l, j in labels {
		widths[j] = min(text_w(l, FONT_UI_SMALL) + px(2 * CHIP_PAD), limit)
	}
	ranges := ui_flow_rows(widths, limit, px(SP_1))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
		for r in ranges {
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1)}}) {
				for j in r[0] ..< r[1] {
					l := labels[j]
					i := first + j
					id := clay.ID(SHEET_CHIP_IDS[what], u32(i))
					on := i == selected
					bg, em := overlay(id, on, ui_hover == Hit(Hit_Job_Sheet{what = what, index = i}))
					if clay.UI(id)({
						layout = {sizing = {clay.SizingFixed(widths[j]), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {x = .Center, y = .Center}},
						backgroundColor = bg,
						cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
						border = {color = cc(on ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
						clip = {horizontal = true},
					}) {
						clay.TextDynamic(clip(l, max(widths[j] - px(2 * CHIP_PAD), px(16)), FONT_UI_SMALL), txt_single(on ? th.text : mix(th.text_muted, th.text_secondary, em), FONT_UI_SMALL))
					}
				}
			}
		}
	}
}

SHEET_CHIP_IDS := [Sheet_Hit_Kind]string {
	.Preset      = "jspreset",
	.Access      = "jsaccess",
	.Notify      = "jsnotify",
	.Thinking    = "jsthinking",
	.Preview     = "jspreview",
	.Step_Add    = "jsstep_add",
	.Step_Up = "", .Step_Down = "", .Step_Remove = "",
	.Field = "", .Owner_Menu = "", .Model_Menu = "", .Advanced = "", .Mode = "", .Open_Editor = "", .Cancel = "", .Save = "", .Reload = "", .Keep_Editing = "", .Confirm_Prompt = "",
	.Enabled_Toggle = "", .Tab_Form = "", .Tab_History = "", .Runs_Refresh = "", .Run_Open = "", .Handoff_Model_Menu = "",
}

@(private = "file")
sheet_form :: proc(lw, form_w: f32) {
	th := theme()
	u := &job_sheet
	ctrl_w := max(form_w - lw - px(SP_2), px(120))
	row :: proc(label: string, lw: f32) -> clay.ElementDeclaration {
		return {layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Top}}}
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Name", lw)
		sheet_field(.Name, field_w = ctrl_w)
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Project", lw)
		olabel, ofolder := sheet_owner_display()
		sheet_dropdown("jsowner_btn", .Owner_Menu, olabel, ofolder, picker_is(.Job_Owner))
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Schedule", lw)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
			labels: [len(Sched_Preset)]string
			for p in Sched_Preset do labels[p] = SCHED_PRESET_LABELS[p]
			sheet_chips(.Preset, labels[:], int(u.preset), ctrl_w)
			#partial switch u.preset {
			case .Every_Hours: if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					sheet_field(.Every_N, field_w = max(ctrl_w - px(52), px(64)))
					clay.TextDynamic("hours", txt_single(th.text_secondary, FONT_UI_SMALL))
				}
			case .Daily, .Weekdays: if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.TextDynamic("at", txt_single(th.text_secondary, FONT_UI_SMALL))
					sheet_field(.At, field_w = max(ctrl_w - px(28), px(64)))
				}
			case .Custom: sheet_field(.Custom, field_w = ctrl_w)
			}
			f, ferr := job_sheet_form()
			line, ok := ferr != "" ? ferr : "", ferr == ""
			if ok do line, ok = sched_next_text(f.schedule)
			clay.TextDynamic(wrap_long_tokens(line, ctrl_w, FONT_UI_SMALL), txt_wrap(ok ? th.text_muted : th.error, FONT_UI_SMALL, .Words))
		}
	}
	// Top-level Model dropdown + optional Custom input
	base_model, cur_thinking := core.agent_model_split(strings.trim_space(ftext(.Model)))
	if clay.UI()(row("", lw)) {
		sheet_label("Model", lw)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
			sheet_dropdown("jsmodel_btn", .Model_Menu, sheet_model_display(), "", picker_is(.Job_Model) && !u.picking_handoff)
			if u.custom_model do sheet_field(.Model, field_w = ctrl_w)
		}
	}
	// Top-level Thinking chips (wrapped via ui_flow_rows so they never spill into Preview)
	if clay.UI()(row("", lw)) {
		sheet_label("Thinking", lw)
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
			if base_model == "" {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit({min = px(BUTTON_H)})}, childAlignment = {y = .Center}}}) {
					clay.TextDynamic(clip("Choose a model to set thinking", ctrl_w, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
			} else {
				th_idx := make([dynamic]int, 0, len(SHEET_THINKING_VALUES), context.temp_allocator)
				th_w := make([dynamic]f32, 0, len(SHEET_THINKING_VALUES), context.temp_allocator)
				for lvl, i in SHEET_THINKING_VALUES {
					if lvl == "minimal" && cur_thinking != "minimal" do continue
					append(&th_idx, i)
					append(&th_w, min(text_w(SHEET_THINKING_LABELS[i], FONT_UI_SMALL) + px(2 * CHIP_PAD), ctrl_w))
				}
				ranges := ui_flow_rows(th_w[:], ctrl_w, px(SP_1))
				for r in ranges {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_1)}}) {
						for pos in r[0] ..< r[1] {
							i := th_idx[pos]
							lvl := SHEET_THINKING_VALUES[i]
							id := clay.ID("jsthinking", u32(i))
							on := cur_thinking == lvl
							bg, em := overlay(id, on, ui_hover == Hit(Hit_Job_Sheet{what = .Thinking, index = i}))
							if clay.UI(id)({
								layout = {sizing = {clay.SizingFixed(th_w[pos]), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {x = .Center, y = .Center}},
								backgroundColor = bg,
								cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
								border = {color = cc(on ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
								clip = {horizontal = true},
							}) {
								clay.TextDynamic(clip(SHEET_THINKING_LABELS[i], max(th_w[pos] - px(2 * CHIP_PAD), px(16)), FONT_UI_SMALL), txt_single(on ? th.text : mix(th.text_muted, th.text_secondary, em), FONT_UI_SMALL))
							}
						}
					}
				}
			}
		}
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Steps", lw)
		sheet_steps(ctrl_w)
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Access", lw)
		sheet_chips(.Access, {"Read (look only)", "Full (pi's tools)"}, u.access, ctrl_w)
	}
	if clay.UI()(row("", lw)) {
		sheet_label("Notify", lw)
		sheet_chips(.Notify, JOB_NOTIFY_CHOICES[:], u.notify, ctrl_w)
	}
	id := clay.ID("jsadvanced")
	_, em := overlay(id, false, ui_hover == Hit(Hit_Job_Sheet{what = .Advanced}))
	if clay.UI(id)({layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(SHEET_ROW_H))}, childGap = pu(SP_1), childAlignment = {y = .Center}}}) {
		icon(u.advanced ? .Chevron_Down : .Chevron_Right, mix(th.text_muted, th.text, em), ICON_SIZE_SM)
		clay.TextDynamic("Advanced: folder, limits, scripts' and handoff's settings…", txt_single(mix(th.text_secondary, th.text, em), FONT_UI_SMALL))
	}
	if u.advanced {
		if u.path != "" {
			if clay.UI()(row("", lw)) {
				sheet_label("Enabled", lw)
				eid := clay.ID("jsenabled")
				on := !u.disabled
				ebg, eem := overlay(eid, on, ui_hover == Hit(Hit_Job_Sheet{what = .Enabled_Toggle}))
				if clay.UI(eid)({
					layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {x = .Center, y = .Center}},
					backgroundColor = ebg,
					cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
					border = {color = cc(on ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
				}) {
					clay.TextDynamic(on ? "Enabled" : "Disabled", txt_single(on ? th.text : mix(th.text_muted, th.text_secondary, eem), FONT_UI_SMALL))
				}
			}
		}
		for f in ([]Sheet_Field{.Folder, .Hours, .Max_Cost, .Timeout, .Max_Turns, .Touches, .Worktree}) {
			if clay.UI()(row("", lw)) {
				sheet_label(SHEET_FIELD_LABELS[f], lw)
				sheet_field(f, field_w = ctrl_w)
			}
		}
		hint :: proc(text: string, w: f32) {
			clay.TextDynamic(wrap_long_tokens(text, w, FONT_UI_SMALL), txt_wrap(theme().text_muted, FONT_UI_SMALL, .Words))
		}
		if clay.UI()(row("", lw)) {
			sheet_label(SHEET_FIELD_LABELS[.Script_Timeout], lw)
			sheet_field(.Script_Timeout, field_w = ctrl_w)
		}
		if clay.UI()(row("", lw)) {
			sheet_label(SHEET_FIELD_LABELS[.Script_Env], lw)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
				sheet_field(.Script_Env, mono = true, field_w = ctrl_w)
				hint("Variable names only: the script gets their values from Deckhand's environment; they are never saved or shown", ctrl_w)
			}
		}
		if clay.UI()(row("", lw)) {
			sheet_label(SHEET_FIELD_LABELS[.Max_Sessions], lw)
			sheet_field(.Max_Sessions, field_w = ctrl_w)
		}
		if clay.UI()(row("", lw)) {
			sheet_label(SHEET_FIELD_LABELS[.Handoff_Model], lw)
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_1)}}) {
				sheet_dropdown("jshandoff_model_btn", .Handoff_Model_Menu, sheet_model_display(handoff = true), "", picker_is(.Job_Model) && u.picking_handoff)
				if u.custom_handoff_model do sheet_field(.Handoff_Model, field_w = ctrl_w)
			}
		}
	}
}

// The steps: a card each (its number and kind, its name, Up, Down, Remove; its text; what it can
// say), then the add chips and the parser's warnings (a legacy note's "move ## Script above").
@(private = "file")
sheet_steps :: proc(w: f32) {
	th := theme()
	u := &job_sheet
	f, _ := job_sheet_form()
	small_btn :: proc(id: clay.ElementId, label: string, hov: bool) {
		th := theme()
		bg, em := overlay(id, false, hov)
		if clay.UI(id)({
			layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {y = .Center}},
			backgroundColor = bg,
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			clay.TextDynamic(label, txt_single(mix(th.text_secondary, th.text, em), FONT_UI_SMALL))
		}
	}
	inner := max(w - px(2 * SP_2), px(120))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, layoutDirection = .TopToBottom, childGap = pu(SP_2)}}) {
		for i in 0 ..< u.n_steps {
			kind := u.step_kind[i]
			if clay.UI(clay.ID("jsstep", u32(i)))(ui_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
				if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					clay.TextDynamic(fmt.tprintf("%d. %s", i + 1, core.JOB_STEP_HEADINGS[kind]), txt_single(th.text, FONT_UI_SMALL | WEIGHT_BOLD))
					if clay.UI()({layout = {sizing = {clay.SizingFixed(min(px(180), inner * 0.4)), clay.SizingFit()}}}) {
						sheet_field(sheet_step_field(i, name = true), field_w = min(px(180), inner * 0.4))
					}
					spacer()
					if i > 0 do small_btn(clay.ID("jsstep_up", u32(i)), "Up", ui_hover == Hit(Hit_Job_Sheet{what = .Step_Up, index = i}))
					if i + 1 < u.n_steps do small_btn(clay.ID("jsstep_down", u32(i)), "Down", ui_hover == Hit(Hit_Job_Sheet{what = .Step_Down, index = i}))
					small_btn(clay.ID("jsstep_rm", u32(i)), "Remove", ui_hover == Hit(Hit_Job_Sheet{what = .Step_Remove, index = i}))
				}
				rows: f32 = kind == .Script ? 3 : kind == .Handoff ? 4 : 6
				sheet_field(sheet_step_field(i), px(rows * SHEET_ROW_H), mono = kind == .Script, field_w = inner)
				if h := core.job_form_step_hint(f, i); h != "" {
					clay.TextDynamic(wrap_long_tokens(h, inner, FONT_UI_SMALL), txt_wrap(th.text_muted, FONT_UI_SMALL, .Words))
				}
			}
		}
		labels: [len(core.Job_Step_Kind)]string
		for k in core.Job_Step_Kind do labels[k] = fmt.tprintf("+ %s", core.JOB_STEP_HEADINGS[k])
		sheet_chips(.Step_Add, labels[:], -1, w)
		// the parser's warnings about the note as written (a legacy note's Script below its Prompt),
		// and the notice when the list makes a plain note one of steps; parsed when the note changes
		text, _ := sheet_note_text(lenient = true)
		if text != u.warn_text || u.base != u.warn_base {
			set_s(&u.warn_text, text)
			set_s(&u.warn_base, u.base)
			for x in u.warns do delete(x)
			clear(&u.warns)
			d := core.job_parse(text, u.path != "" ? u.path : "/new.md", context.temp_allocator)
			for wn in d.warnings do append(&u.warns, strings.clone(wn))
			if n := core.job_form_steps_notice(u.base, f); n != "" do append(&u.warns, strings.clone(n))
		}
		for wn in u.warns do clay.TextDynamic(wrap_long_tokens(fmt.tprintf("⚠ %s", wn), w, FONT_UI_SMALL), txt_wrap(th.waiting, FONT_UI_SMALL, .Words))
	}
}

@(private = "file")
sheet_run_history :: proc(avail_w, body_h_est: f32) {
	th := theme()
	u := &job_sheet
	inner_w := max(avail_w - px(FILES_SCROLL_THUMB + 4), px(160))
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)}}) {
		if clay.UI(clay.ID("jobsheet_runs"))({
			layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_2), padding = {0, pu(SP_1), 0, pu(SP_1)}},
			clip = {vertical = true, childOffset = clay.GetScrollOffset()},
		}) {
			// Toolbar row
			if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				cnt_s := u.runs_loaded ? fmt.tprintf("Recent runs (%d)", len(u.runs)) : "Recent runs"
				clay.TextDynamic(cnt_s, txt_single(th.text, WEIGHT_BOLD))
				if u.runs_op.active do clay.Text("Loading…", txt_single(th.text_muted, FONT_UI_SMALL))
				spacer()
				ref_id := clay.ID("jsbtn", u32(Sheet_Hit_Kind.Runs_Refresh))
				button(ref_id, u.runs_op.active ? "Loading…" : "Refresh", false, !u.runs_op.active && ui_hover == Hit(Hit_Job_Sheet{what = .Runs_Refresh}))
			}
			if u.runs_err != "" {
				ui_err_line(fmt.tprintf("Could not load run history: %s", u.runs_err), inner_w, max_lines = 2)
			}
			if len(u.runs) == 0 {
				if u.runs_op.active {
					clay.Text("Loading run history…", txt_single(th.text_muted, FONT_UI_SMALL))
				} else if u.runs_err == "" {
					clay.Text("No runs recorded yet.", txt_single(th.text_muted, FONT_UI_SMALL))
				}
			} else {
				for run, i in u.runs {
					m := run.meta
					st := m.status != "" ? m.status : "unknown"
					scol := st == "ok" || st == "quiet" || st == "unchanged" ? th.done : (st == "needs_you" ? th.waiting : th.error)
					stamp := run.run
					if m.started > 0 {
						c, _ := core.unix_to_local(m.started)
						stamp = fmt.tprintf("%04d-%02d-%02d %02d:%02d", c.year, c.month, c.day, c.hour, c.minute)
					}
					dur_s := (m.started > 0 && m.ended >= m.started) ? up_duration_text((m.ended - m.started) * 1000) : ""
					meta_b := strings.builder_make(context.temp_allocator)
					if dur_s != "" do strings.write_string(&meta_b, dur_s)
					if m.cost > 0 {
						if strings.builder_len(meta_b) > 0 do strings.write_string(&meta_b, " · ")
						fmt.sbprintf(&meta_b, "$%.2f", m.cost)
					}
					if m.tokens > 0 {
						if strings.builder_len(meta_b) > 0 do strings.write_string(&meta_b, " · ")
						fmt.sbprintf(&meta_b, "%s tok", atlas_fmt_tokens(m.tokens))
					}
					if m.turns > 0 {
						if strings.builder_len(meta_b) > 0 do strings.write_string(&meta_b, " · ")
						fmt.sbprintf(&meta_b, "%d turns", m.turns)
					}
					meta_s := strings.to_string(meta_b)
					card_inner := max(inner_w - px(2 * SP_2), px(80))
					if clay.UI(clay.ID("jsrun", u32(i)))(ui_card_cfg(SP_2, SP_1, bg = th.bg_panel)) {
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
							clay.TextDynamic(stamp, txt_single(th.text, FONT_UI_SMALL | WEIGHT_BOLD))
							ui_badge(st, scol)
							if meta_s != "" {
								clay.TextDynamic(clip(meta_s, max(px(40), card_inner * 0.45), FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
							}
							spacer()
							if run.summary_path != "" {
								oid := clay.ID("jsrun_open", u32(i))
								ohov := ui_hover == Hit(Hit_Job_Sheet{what = .Run_Open, index = i})
								obg, oem := overlay(oid, false, ohov)
								if clay.UI(oid)({
									layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {y = .Center}},
									backgroundColor = obg,
									cornerRadius = clay.CornerRadiusAll(px(RADIUS_SM)),
									border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
								}) {
									clay.TextDynamic("Open summary", txt_single(mix(th.text_secondary, th.text, oem), FONT_UI_SMALL))
								}
							}
						}
						if m.headline != "" {
							clay.TextDynamic(wrap_long_tokens(m.headline, card_inner, FONT_UI_SMALL), txt_wrap(th.text_secondary, FONT_UI_SMALL, .Words))
						}
						for ny in m.needs_you {
							if ny != "" {
								clay.TextDynamic(wrap_long_tokens(fmt.tprintf("Needs you: %s", ny), card_inner, FONT_UI_SMALL), txt_wrap(th.waiting, FONT_UI_SMALL, .Words))
							}
						}
					}
				}
			}
		}
		scroll_thumb_clay(clay.ID("jobsheet_runs"), body_h_est)
	}
}

job_sheet_layout :: proc(w, h: f32) {
	job_sheet.caret_shown = "" // set again by the focused field
	if !job_sheet_open() do return
	th := theme()
	u := &job_sheet
	box_w := min(px(1000), max(w - px(2 * SP_4), px(320)))
	box_h := max(h - px(SHEET_TOP / 2 + SP_4), px(240))
	narrow := box_w < px(760)
	lw := px(72)
	body_inner_w := max(box_w - px(2 * SP_3), px(200))
	if clay.UI(clay.ID("jobsheet_scrim"))({
		layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(h)}, padding = {0, 0, pu(SHEET_TOP / 2), pu(SP_4)}, childAlignment = {x = .Center}},
		backgroundColor = cc(th.scrim),
		floating = {attachTo = .Root, zIndex = Z_MODAL},
	}) {
		if clay.UI(clay.ID("jobsheet_box"))({
			layout = {sizing = {clay.SizingFixed(box_w), clay.SizingFixed(box_h)}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_3)), childGap = pu(SP_2)},
			backgroundColor = cc(th.bg_elevated),
			cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD + SP_1)),
			border = {color = cc(th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
		}) {
			title := u.path != "" ? "Edit job" : "New job"
			if clay.UI(clay.ID("jobsheet_head"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(HEADER_H))}, padding = {pu(SP_1), pu(SP_1), 0, 0}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
				right_w: f32 = 0
				if u.path != "" && u.job_id != "" {
					right_w += text_w("Form", FONT_UI_SMALL) + px(2 * CHIP_PAD + SP_1)
					right_w += text_w("Run History", FONT_UI_SMALL) + px(2 * CHIP_PAD + SP_2)
				}
				if !u.note_mode && !u.history_tab do right_w += text_w("Preview note", FONT_UI_SMALL) + px(2 * CHIP_PAD + SP_2)
				if u.path != "" do right_w += text_w("Open in Editor") + px(2 * SP_3 + SP_2)
				title_w := text_w(title, WEIGHT_BOLD) + px(SP_2)
				path_room := max(body_inner_w - px(2 * SP_1) - title_w - right_w - px(SP_2), f32(0))
				clay.TextDynamic(title, txt_single(th.text, WEIGHT_BOLD))
				if u.path != "" && path_room > px(32) {
					clay.TextDynamic(clip_path_left(core.fs_display(u.path), path_room, FONT_UI_SMALL), txt_single(th.text_muted, FONT_UI_SMALL))
				}
				spacer()
				if u.path != "" && u.job_id != "" {
					fid := clay.ID("jstab_form")
					fbg, fem := overlay(fid, !u.history_tab, ui_hover == Hit(Hit_Job_Sheet{what = .Tab_Form}))
					if clay.UI(fid)({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = fbg,
						cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
						border = {color = cc(!u.history_tab ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						clay.TextDynamic("Form", txt_single(!u.history_tab ? th.text : mix(th.text_muted, th.text_secondary, fem), FONT_UI_SMALL))
					}
					hid := clay.ID("jstab_history")
					hbg, hem := overlay(hid, u.history_tab, ui_hover == Hit(Hit_Job_Sheet{what = .Tab_History}))
					if clay.UI(hid)({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = hbg,
						cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
						border = {color = cc(u.history_tab ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						clay.TextDynamic("Run History", txt_single(u.history_tab ? th.text : mix(th.text_muted, th.text_secondary, hem), FONT_UI_SMALL))
					}
				}
				if !u.note_mode && !u.history_tab {
					pid := clay.ID("jspreview", 0)
					bg, em := overlay(pid, u.show_note, ui_hover == Hit(Hit_Job_Sheet{what = .Preview}))
					if clay.UI(pid)({
						layout = {sizing = {clay.SizingFit(), clay.SizingFixed(px(CHIP_H))}, padding = {pu(CHIP_PAD), pu(CHIP_PAD), 0, 0}, childAlignment = {y = .Center}},
						backgroundColor = bg,
						cornerRadius = clay.CornerRadiusAll(px(CHIP_H / 2)),
						border = {color = cc(u.show_note ? th.accent : th.border), width = clay.BorderOutside(pu(core.BORDER_W))},
					}) {
						clay.TextDynamic("Preview note", txt_single(u.show_note ? th.text : mix(th.text_muted, th.text_secondary, em), FONT_UI_SMALL))
					}
				}
				if u.path != "" {
					button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Open_Editor)), "Open in Editor", false, ui_hover == Hit(Hit_Job_Sheet{what = .Open_Editor}))
				}
			}
			body_h_est := max(box_h - px(HEADER_H + BUTTON_H + 5 * SP_3), px(120))
			if clay.UI(clay.ID("jobsheet_body"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(SP_3)}}) {
				if u.history_tab {
					sheet_run_history(body_inner_w, body_h_est)
				} else if u.note_mode {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)}}) {
						if clay.UI(clay.ID("jobsheet_left"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}, clip = {vertical = true, childOffset = clay.GetScrollOffset()}}) {
							sheet_field(.Note, box_h - px(HEADER_H + BUTTON_H + 6 * SP_3), mono = true, field_w = body_inner_w - px(FILES_SCROLL_THUMB + 2))
						}
						scroll_thumb_clay(clay.ID("jobsheet_left"), body_h_est)
					}
				} else {
					if !narrow || !u.show_note {
						side_by_side := u.show_note && !narrow
						form_col_w := side_by_side ? body_inner_w * 0.55 - px(SP_3 / 2) : body_inner_w
						left_w := side_by_side ? clay.SizingFixed(form_col_w) : clay.SizingGrow()
						if clay.UI()({layout = {sizing = {left_w, clay.SizingGrow()}, childGap = pu(2)}}) {
							if clay.UI(clay.ID("jobsheet_left"))({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom, childGap = pu(SP_2)}, clip = {vertical = true, childOffset = clay.GetScrollOffset()}}) {
								sheet_form(lw, max(form_col_w - px(FILES_SCROLL_THUMB + 2), px(160)))
							}
							scroll_thumb_clay(clay.ID("jobsheet_left"), body_h_est)
						}
					}
					if u.show_note {
						prev_col_w := !narrow ? max(body_inner_w * 0.45 - px(SP_3 / 2), px(160)) : body_inner_w
						prev_inner_w := max(prev_col_w - px(2 * SP_2 + FILES_SCROLL_THUMB + 2), px(100))
						if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, childGap = pu(2)}}) {
							if clay.UI(clay.ID("jobsheet_preview"))({
								layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom, padding = clay.PaddingAll(pu(SP_2))},
								backgroundColor = cc(th.bg_field),
								cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
								clip = {vertical = true, childOffset = clay.GetScrollOffset()},
							}) {
								text, _ := job_sheet_note(lenient = true)
								clay.TextDynamic(wrap_long_tokens(text, prev_inner_w, FONT_MONO), txt_wrap(th.text_secondary, FONT_MONO, .Words))
							}
							scroll_thumb_clay(clay.ID("jobsheet_preview"), body_h_est)
						}
					}
				}
			}
			// the footer: explicit inline confirmation prompt when dirty-dismissing, else validation + buttons
			_, verr := job_sheet_note()
			if sheet_confirm_active() {
				prompt_msg := u.discard ? "Discard unsaved changes?" : u.open_armed ? (u.open_target != "" ? "Discard unsaved changes and open this run's summary?" : "Discard unsaved changes and open in Editor?") : "Discard unsaved changes and reload from disk?"
				if clay.UI(clay.ID("jobsheet_foot"))({
					layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_2), pu(SP_2), pu(SP_1), pu(SP_1)}, childGap = pu(SP_2), childAlignment = {y = .Center}},
					backgroundColor = cc(with_alpha(th.waiting, 0.12)),
					cornerRadius = clay.CornerRadiusAll(px(RADIUS_MD)),
					border = {color = cc(with_alpha(th.waiting, 0.45)), width = clay.BorderOutside(pu(core.BORDER_W))},
				}) {
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}}}) {
						cfg := txt(th.text, FONT_UI_SMALL | WEIGHT_BOLD)
						cfg.wrapMode = .Words
						clay.TextDynamic(prompt_msg, cfg)
					}
					button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Keep_Editing)), "Keep editing", false, ui_hover == Hit(Hit_Job_Sheet{what = .Keep_Editing}), "Esc")
					if u.discard {
						button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Cancel)), "Discard", true, ui_hover == Hit(Hit_Job_Sheet{what = .Cancel}), "Enter")
					} else if u.reload_armed {
						button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Reload)), "Reload", true, ui_hover == Hit(Hit_Job_Sheet{what = .Reload}), "Enter")
					} else if u.open_armed {
						button(clay.ID("jsfoot_confirm"), u.open_target != "" ? "Open summary" : "Open in Editor", true, ui_hover == Hit(Hit_Job_Sheet{what = .Confirm_Prompt}), "Enter")
					}
				}
			} else {
				msg := u.stale ? "This job's note changed on disk since you opened it. Reload reads it again (your changes here go)" : u.err != "" ? u.err : verr
				if clay.UI(clay.ID("jobsheet_foot"))({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, childGap = pu(SP_2), childAlignment = {y = .Center}}}) {
					// Run History: nothing to save or edit as a note here (Form again for those)
					if !u.history_tab do button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Mode)), u.note_mode ? "Back to form" : "Edit as note", false, ui_hover == Hit(Hit_Job_Sheet{what = .Mode}))
					if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFit()}, padding = {pu(SP_1), pu(SP_1), 0, 0}}}) {
						cfg := txt(msg != "" ? th.error : th.text_muted, FONT_UI_SMALL)
						cfg.wrapMode = .Words
						clay.TextDynamic(msg != "" ? msg : (u.path != "" ? "Save rewrites the note's settings, title and the steps you changed; the rest stays" : "Create writes the job's note in the jobs folder"), cfg)
					}
					if u.stale do button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Reload)), "Reload", false, ui_hover == Hit(Hit_Job_Sheet{what = .Reload}))
					button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Cancel)), "Cancel", false, ui_hover == Hit(Hit_Job_Sheet{what = .Cancel}))
					if !u.history_tab do button(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Save)), u.path != "" ? "Save" : "Create", true, ui_hover == Hit(Hit_Job_Sheet{what = .Save}))
				}
			}
		}
	}
}

// ---- input ----

job_sheet_hit :: proc() -> Hit {
	if clay.PointerOver(clay.ID("jsfoot_confirm")) do return Hit_Job_Sheet{what = .Confirm_Prompt}
	for k in ([]Sheet_Hit_Kind{.Mode, .Open_Editor, .Cancel, .Save, .Reload, .Keep_Editing, .Runs_Refresh}) do if clay.PointerOver(clay.ID("jsbtn", u32(k))) do return Hit_Job_Sheet{what = k}
	if clay.PointerOver(clay.ID("jstab_form")) do return Hit_Job_Sheet{what = .Tab_Form}
	if clay.PointerOver(clay.ID("jstab_history")) do return Hit_Job_Sheet{what = .Tab_History}
	if job_sheet.history_tab {
		for _, i in job_sheet.runs do if clay.PointerOver(clay.ID("jsrun_open", u32(i))) do return Hit_Job_Sheet{what = .Run_Open, index = i}
		return nil
	}
	if clay.PointerOver(clay.ID("jspreview", 0)) do return Hit_Job_Sheet{what = .Preview}
	if clay.PointerOver(clay.ID("jsowner_btn")) do return Hit_Job_Sheet{what = .Owner_Menu}
	if clay.PointerOver(clay.ID("jsmodel_btn")) do return Hit_Job_Sheet{what = .Model_Menu}
	if clay.PointerOver(clay.ID("jshandoff_model_btn")) do return Hit_Job_Sheet{what = .Handoff_Model_Menu}
	if clay.PointerOver(clay.ID("jsadvanced")) do return Hit_Job_Sheet{what = .Advanced}
	if clay.PointerOver(clay.ID("jsenabled")) do return Hit_Job_Sheet{what = .Enabled_Toggle}
	for f in Sheet_Field do if clay.PointerOver(clay.ID("jsfield", u32(f))) do return Hit_Job_Sheet{what = .Field, index = int(f)}
	for i in 0 ..< job_sheet.n_steps {
		for name in ([]bool{false, true}) do if f := sheet_step_field(i, name); clay.PointerOver(clay.ID("jsfield", u32(f))) do return Hit_Job_Sheet{what = .Field, index = int(f)}
		if clay.PointerOver(clay.ID("jsstep_up", u32(i))) do return Hit_Job_Sheet{what = .Step_Up, index = i}
		if clay.PointerOver(clay.ID("jsstep_down", u32(i))) do return Hit_Job_Sheet{what = .Step_Down, index = i}
		if clay.PointerOver(clay.ID("jsstep_rm", u32(i))) do return Hit_Job_Sheet{what = .Step_Remove, index = i}
	}
	for k in core.Job_Step_Kind do if clay.PointerOver(clay.ID("jsstep_add", u32(k))) do return Hit_Job_Sheet{what = .Step_Add, index = int(k)}
	for i in 0 ..< len(SHEET_THINKING_VALUES) do if clay.PointerOver(clay.ID("jsthinking", u32(i))) do return Hit_Job_Sheet{what = .Thinking, index = i}
	for i in 0 ..< len(Sched_Preset) do if clay.PointerOver(clay.ID("jspreset", u32(i))) do return Hit_Job_Sheet{what = .Preset, index = i}
	for i in 0 ..< len(JOB_ACCESS_CHOICES) do if clay.PointerOver(clay.ID("jsaccess", u32(i))) do return Hit_Job_Sheet{what = .Access, index = i}
	for i in 0 ..< len(JOB_NOTIFY_CHOICES) do if clay.PointerOver(clay.ID("jsnotify", u32(i))) do return Hit_Job_Sheet{what = .Notify, index = i}
	return nil
}


job_sheet_tip :: proc(h: Hit_Job_Sheet) -> (string, string) {
	switch h.what {
	case .Field:       return "", ""
	case .Owner_Menu:  return "The project the job belongs to: it runs in that folder", ""
	case .Model_Menu:  return "The pi model this job runs with (empty: pi's default)", ""
	case .Handoff_Model_Menu: return "The pi model of the sessions a handoff opens (empty: pi's default)", ""
	case .Thinking:    return "Reasoning effort for this job's model", ""
	case .Preset:      return "When it runs", ""
	case .Access:      return h.index == 0 ? "Read: pi's read-only tools" : "Full: pi's normal tools (its guardrails block what would ask you)", ""
	case .Notify:      return "When a run raises a macOS notification", ""
	case .Advanced:    return "Folder, hours, limits, the scripts' and the handoff's settings", ""
	case .Mode:        return job_sheet.note_mode ? "Read the note into the form again" : "Edit the note's text itself", ""
	case .Preview:     return "Show or hide the live Markdown preview", ""
	case .Open_Editor: return "Open this job's Markdown note in Deckhand's editor", ""
	case .Cancel:       return job_sheet.discard ? "Discard unsaved changes and close" : "Close without changing anything", job_sheet.discard ? "Enter" : "Esc"
	case .Keep_Editing:   return "Return to editing without discarding changes", "Esc"
	case .Confirm_Prompt:
		if job_sheet.discard do return "Discard unsaved changes and close", "Enter"
		if job_sheet.reload_armed do return "Discard unsaved changes and reload from disk", "Enter"
		return "Discard unsaved changes and open in Editor", "Enter"
	case .Reload:         return "Read the note as it is on disk now", ""
	case .Save:           return job_sheet.path != "" ? "Save the note" : "Write the job's note", "⌘↩"
	case .Enabled_Toggle: return job_sheet.disabled ? "Enable this job on its schedule" : "Disable this job without deleting it", ""
	case .Tab_Form:       return "Edit this job's settings and prompt", ""
	case .Tab_History:    return "Inspect recent runs for this job", ""
	case .Runs_Refresh:   return "Refresh run history", ""
	case .Run_Open:       return "Open this run's summary.md in the editor", ""
	case .Step_Add:
		switch core.Job_Step_Kind(clamp(h.index, 0, len(core.Job_Step_Kind) - 1)) {
		case .Script:    return "Add a step that runs a shell command", ""
		case .Prompt:    return "Add a step that starts a fresh pi with a prompt", ""
		case .Follow_Up: return "Add a step that asks the last Prompt's pi something next, in the same conversation", ""
		case .Handoff:   return "End with a Handoff: one pi session per item the step above lists", ""
		}
	case .Step_Up:        return "Move this step up (steps run top to bottom)", ""
	case .Step_Down:      return "Move this step down", ""
	case .Step_Remove:    return "Remove this step", ""
	}
	return "", ""
}

@(private = "file")
sheet_dropdown_pos :: proc(id_name: string) -> [2]f32 {
	if d := clay.GetElementData(clay.ID(id_name)); d.found {
		return {d.boundingBox.x, d.boundingBox.y + d.boundingBox.height + px(SP_1)}
	}
	return app.pointer
}

sheet_click :: proc(h: Hit_Job_Sheet) {
	u := &job_sheet
	if h.what != .Cancel && h.what != .Reload && h.what != .Open_Editor && h.what != .Keep_Editing && h.what != .Confirm_Prompt {
		u.discard, u.reload_armed, u.open_armed = false, false, false
	}
	switch h.what {
	case .Field:
		u.focus = Sheet_Field(h.index)
		tf := &u.fields[u.focus]
		tf.cursor = len(tf.buf)
		tf.anchor = tf.cursor
	case .Owner_Menu:
		job_sheet_open_owner_picker(anchor_of(clay.ID("jsowner_btn"), app.pointer))
	case .Model_Menu:
		job_sheet_open_model_picker(anchor_of(clay.ID("jsmodel_btn"), app.pointer))
	case .Handoff_Model_Menu:
		job_sheet_open_model_picker(anchor_of(clay.ID("jshandoff_model_btn"), app.pointer), handoff = true)
	case .Thinking:
		if h.index >= 0 && h.index < len(SHEET_THINKING_VALUES) {
			job_sheet_pick_thinking(SHEET_THINKING_VALUES[h.index])
		}
	case .Preset:
		u.preset = Sched_Preset(clamp(h.index, 0, len(Sched_Preset) - 1))
		// the preset's own field takes the keyboard; a hidden one gives it back
		to := u.focus
		switch u.preset {
		case .Every_Hours:     to = .Every_N
		case .Daily, .Weekdays: to = .At
		case .Custom:          to = .Custom
		case .Manual, .Hourly: if u.focus == .Every_N || u.focus == .At || u.focus == .Custom do to = .Name
		}
		if to != u.focus {
			u.focus = to
			nf := &u.fields[to]
			nf.cursor = len(nf.buf)
			nf.anchor = nf.cursor
		}
	case .Access:      u.access = h.index
	case .Notify:      u.notify = h.index
	case .Advanced:
		u.advanced = !u.advanced
		// folded: the keyboard leaves a field it hid (as a preset that hides its field)
		if !u.advanced {
			hid := true
			for x in sheet_tab_order() do if x == u.focus do hid = false
			if hid {
				u.focus = .Name
				nf := &u.fields[.Name]
				nf.cursor = len(nf.buf)
				nf.anchor = nf.cursor
			}
		}
	case .Mode:        if !u.history_tab do sheet_mode()
	case .Preview:     u.show_note = !u.show_note
	case .Open_Editor:  sheet_open_editor()
	case .Cancel:       sheet_cancel(from_button = true)
	case .Keep_Editing:   u.discard, u.reload_armed, u.open_armed = false, false, false
	case .Confirm_Prompt: sheet_confirm_accept()
	case .Reload:         sheet_reload()
	case .Save:           if !u.history_tab do sheet_save()
	case .Enabled_Toggle: if u.path != "" do u.disabled = !u.disabled
	case .Tab_Form:       u.history_tab = false
	case .Tab_History:
		if u.path != "" && u.job_id != "" {
			u.history_tab = true
			if !u.runs_loaded && !u.runs_op.active do job_sheet_runs_refresh()
		}
	case .Runs_Refresh:
		if !u.runs_op.active do job_sheet_runs_refresh()
	case .Run_Open: // as Open in Editor: the sheet closes, asking first when the form has changes
		if h.index >= 0 && h.index < len(u.runs) && u.runs[h.index].summary_path != "" do sheet_open_editor(u.runs[h.index].summary_path)
	case .Step_Add:    if h.index >= 0 && h.index < len(core.Job_Step_Kind) do job_sheet_step_add(core.Job_Step_Kind(h.index))
	case .Step_Up:     job_sheet_step_move(h.index, -1)
	case .Step_Down:   job_sheet_step_move(h.index, 1)
	case .Step_Remove: job_sheet_step_remove(h.index)
	}
}

// The fields Tab steps through, in order (the shown ones).
@(private = "file")
sheet_tab_order :: proc() -> []Sheet_Field {
	u := &job_sheet
	out := make([dynamic]Sheet_Field, context.temp_allocator)
	if u.note_mode {
		append(&out, Sheet_Field.Note)
		return out[:]
	}
	append(&out, Sheet_Field.Name)
	#partial switch u.preset {
	case .Every_Hours:      append(&out, Sheet_Field.Every_N)
	case .Daily, .Weekdays: append(&out, Sheet_Field.At)
	case .Custom:           append(&out, Sheet_Field.Custom)
	}
	if u.custom_model do append(&out, Sheet_Field.Model)
	for i in 0 ..< u.n_steps do append(&out, sheet_step_field(i, name = true), sheet_step_field(i))
	if u.advanced {
		append(&out, Sheet_Field.Folder, Sheet_Field.Hours, Sheet_Field.Max_Cost, Sheet_Field.Timeout, Sheet_Field.Max_Turns, Sheet_Field.Touches, Sheet_Field.Worktree)
		append(&out, Sheet_Field.Script_Timeout, Sheet_Field.Script_Env, Sheet_Field.Max_Sessions)
		if u.custom_handoff_model do append(&out, Sheet_Field.Handoff_Model)
	}
	return out[:]
}

// Input while the sheet shows: it takes everything but ⌘Q.
job_sheet_event :: proc(e: ^sapp.Event) -> bool {
	if picker_open() {
		return picker_event(e)
	}
	if menu.open {
		if e.type == .KEY_DOWN do app.key_taken = true
		return menu_event(e)
	}
	u := &job_sheet
	f := &u.fields[u.focus]
	cmd := e.modifiers & sapp.MODIFIER_SUPER != 0
	alt := e.modifiers & sapp.MODIFIER_ALT != 0
	shift := e.modifiers & sapp.MODIFIER_SHIFT != 0
	// the Run History tab shows no field: typing, paste, Tab, Enter and ⌘↩ go nowhere (Esc closes,
	// ⌘Q quits), with a prompt up too (only its Enter answers it); for a focused field the last
	// layout did not draw (ui.odin hidden_field_drops) the same, but Tab and ⌘↩ still work on the form
	text_input := e.type == .CHAR || e.type == .CLIPBOARD_PASTED || (e.type == .KEY_DOWN && e.key_code != .ESCAPE && !(cmd && e.key_code == .Q))
	enter := e.type == .KEY_DOWN && (e.key_code == .ENTER || e.key_code == .KP_ENTER)
	prompt_key := sheet_confirm_active() && enter && !cmd && !alt
	form_key := !u.history_tab && e.type == .KEY_DOWN && (e.key_code == .TAB || (cmd && enter))
	if text_input && !prompt_key && !form_key && (u.history_tab || hidden_field_drops()) {
		if e.type == .KEY_DOWN {
			app.key_taken = true
			app.redraw = true
		}
		return true
	}
	#partial switch e.type {
	case .KEY_DOWN:
		app.redraw = true
		if sheet_confirm_active() {
			if cmd && e.key_code == .Q do return false
			if !cmd && !alt && (e.key_code == .ESCAPE || e.key_code == .ENTER || e.key_code == .KP_ENTER) {
				app.key_taken = true
				if e.key_code == .ESCAPE {
					// Esc always dismisses the discard prompt and keeps editing (never destroys work!)
					u.discard, u.reload_armed, u.open_armed = false, false, false
				} else {
					sheet_confirm_accept()
				}
				return true
			}
		}
		if e.key_code != .ESCAPE && e.key_code != .LEFT_SHIFT && e.key_code != .RIGHT_SHIFT && e.key_code != .LEFT_SUPER && e.key_code != .RIGHT_SUPER {u.discard, u.reload_armed, u.open_armed = false, false, false} // anything else: the question is gone
		if cmd {
			app.key_taken = true // its CHAR goes nowhere
			#partial switch e.key_code {
			case .Q:                return false
			case .ENTER, .KP_ENTER: sheet_save()
			case .A:                tf_select_all(f)
			case .C:                if s := tf_selected_text(f); s != "" && win_os.set_clipboard != nil do win_os.set_clipboard(s)
			case .LEFT:             tf_home(f, shift)
			case .RIGHT:            tf_end(f, shift)
			case .BACKSPACE:        tf_delete_to_start(f)
			}
			return true
		}
		// a key it acts on: its CHAR (if any) goes nowhere; a printable
		// key's CHAR types into the field
		#partial switch e.key_code {
		case .ESCAPE, .TAB, .ENTER, .KP_ENTER, .BACKSPACE, .DELETE: app.key_taken = true
		}
		#partial switch e.key_code {
		case .ESCAPE: sheet_cancel()
		case .TAB:
			order := sheet_tab_order()
			at := 0
			for x, i in order do if x == u.focus do at = i
			u.focus = order[(at + (shift ? len(order) - 1 : 1)) % len(order)]
			nf := &u.fields[u.focus]
			nf.cursor = len(nf.buf)
			nf.anchor = nf.cursor
			scroll_keep_visible(clay.ID("jobsheet_left"), clay.ID("jsfield", u32(u.focus))) // an Advanced field below the fold
		case .ENTER, .KP_ENTER:
			if f.multiline do tf_insert(f, "\n")
			else do sheet_save()
		case .BACKSPACE: if alt do tf_delete_word_left(f); else do tf_backspace(f)
		case .DELETE:    tf_delete(f)
		case .LEFT:      if alt do tf_word_left(f, shift); else do tf_move(f, -1, shift)
		case .RIGHT:     if alt do tf_word_right(f, shift); else do tf_move(f, 1, shift)
		case .HOME:      tf_home(f, shift)
		case .END:       tf_end(f, shift)
		case .UP:        if f.multiline do tf_line_move(f, -1); else do tf_home(f, shift)
		case .DOWN:      if f.multiline do tf_line_move(f, 1); else do tf_end(f, shift)
		}
		return true
	case .CHAR:
		if !cmd && e.char_code >= 0x20 && e.char_code != 0x7f {
			if r, ok := utf16_unit(&app_surrogate, e.char_code); ok do tf_insert(f, utf8_string(r))
		}
		app.redraw = true
		return true
	case .CLIPBOARD_PASTED:
		tf_insert(f, clipboard_text())
		app.redraw = true
		return true
	case .MOUSE_MOVE:
		set_hover(chrome_hit({e.mouse_x, e.mouse_y}), false)
		return true
	case .MOUSE_DOWN:
		h, ok := chrome_hit({e.mouse_x, e.mouse_y}).(Hit_Job_Sheet)
		if !ok || (h.what != .Cancel && h.what != .Confirm_Prompt) do u.discard = false
		if !ok || (h.what != .Reload && h.what != .Confirm_Prompt) do u.reload_armed = false
		if !ok || (h.what != .Open_Editor && h.what != .Confirm_Prompt) do u.open_armed = false
		if ok && e.mouse_button == .LEFT do sheet_click(h)
		app.redraw = true
		return true
	case .MOUSE_SCROLL:
		chrome_scroll_event(e) // applied at the next layout (chrome_scroll.odin)
		app.redraw = true
		return true
	case .KEY_UP, .MOUSE_UP:
		return true
	}
	return false
}


// The focused field's caret, for the input method's candidate window.
job_sheet_caret_rect :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> ([4]f32, bool) {
	u := &job_sheet
	if !u.open || u.caret_shown == "" do return {}, false
	return multiline_caret_rect(cmds, u.caret_shown, u.caret_at)
}
