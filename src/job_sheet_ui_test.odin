package main

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
js_clip: string

@(test)
job_sheet_model_thinking_and_toggles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fmt.aprintf("%s/dh-jsui-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(notes)
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", fake_pi), transmute([]u8)string(`{"defaultProvider":"google","defaultModel":"gemini-2.5-pro","enabledModels":["openai/gpt-5"]}`))

	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		if picker_open() do picker_close()
		if menu.open do menu_close()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}

	// Verify stable Sheet_Hit_Kind indices expected by tests/scripts/jobs.txt
	testing.expect_value(t, int(Sheet_Hit_Kind.Mode), 6)
	testing.expect_value(t, int(Sheet_Hit_Kind.Cancel), 8)
	testing.expect_value(t, int(Sheet_Hit_Kind.Save), 9)
	testing.expect_value(t, int(Sheet_Hit_Kind.Reload), 10)

	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)
	state.settings.agent_model = strings.clone("anthropic/claude-sonnet-4")

	r := core.run_command(core.Job_Sheet{open = true}, ui)
	testing.expect(t, r.ok, r.error)
	testing.expect(t, job_sheet_open(), "sheet open")
	testing.expect(t, !job_sheet.show_note, "preview hidden by default")
	testing.expect(t, !job_sheet.advanced, "advanced folded by default")

	// the focused field's ⌘ keys: the shared ones (tf_edit_key), but no cut: ⌘X keeps the text and
	// the clipboard
	win_os.set_clipboard = proc(s: string) {js_clip = strings.clone(s)}
	defer win_os.set_clipboard = nil
	for c in ([]struct {key: sapp.Keycode, text, clip: string} {{.X, "Nightly", ""}, {.C, "Nightly", "Nightly"}, {.BACKSPACE, "", ""}}) {
		js_clip = ""
		ff := &job_sheet.fields[job_sheet.focus]
		tf_set(ff, "Nightly") // all selected
		e := sapp.Event{type = .KEY_DOWN, key_code = c.key, modifiers = sapp.MODIFIER_SUPER}
		_ = job_sheet_event(&e)
		testing.expectf(t, tf_text(ff) == c.text && js_clip == c.clip, "⌘%v: %q, clipboard %q", c.key, tf_text(ff), js_clip)
	}
	tf_set(&job_sheet.fields[job_sheet.focus], "")

	// Thinking is a no-op when model is pi's default (never builds ":high")
	job_sheet_pick_thinking("high")
	f, _ := job_sheet_form()
	testing.expect_value(t, f.model, "")

	// Picking a model + thinking composes provider/id:thinking
	job_sheet_pick_model("openai/gpt-5", false)
	job_sheet_pick_thinking("high")
	f, _ = job_sheet_form()
	testing.expect_value(t, f.model, "openai/gpt-5:high")

	// Switching models preserves thinking
	job_sheet_pick_model("anthropic/claude-sonnet-4", false)
	f, _ = job_sheet_form()
	testing.expect_value(t, f.model, "anthropic/claude-sonnet-4:high")

	// Clearing thinking keeps base model
	job_sheet_pick_thinking("")
	f, _ = job_sheet_form()
	testing.expect_value(t, f.model, "anthropic/claude-sonnet-4")

	// Back to pi's default clears model
	job_sheet_pick_model("", false)
	f, _ = job_sheet_form()
	testing.expect_value(t, f.model, "")

	// Custom model toggle focuses .Model
	job_sheet_pick_model("", true)
	testing.expect(t, job_sheet.custom_model, "custom model active")
	testing.expect_value(t, job_sheet.focus, Sheet_Field.Model)

	// Preview toggle flips show_note
	sheet_click({what = .Preview})
	testing.expect(t, job_sheet.show_note, "preview toggled on")
	sheet_click({what = .Preview})
	testing.expect(t, !job_sheet.show_note, "preview toggled off")

	// Job Model picker shows pi's default (from settings.json), NOT Same as Atlas, plus provider-grouped models
	job_sheet_open_model_picker({0, 0, 200, 28})
	testing.expect(t, picker_open() && picker_is(.Job_Model), "job model picker open")
	testing.expect(t, len(picker.options) >= 3, "model picker has default, models, custom")
	testing.expect_value(t, picker.options[0].label, "pi's default (google/gemini-2.5-pro)")
	testing.expect_value(t, picker.options[len(picker.options) - 1].label, "Custom model…")

	// Outside-picker MOUSE_SCROLL is swallowed cleanly while picker is open
	scroll_ev := sapp.Event{type = .MOUSE_SCROLL, mouse_x = -500, mouse_y = -500, scroll_y = -3}
	testing.expect(t, job_sheet_event(&scroll_ev), "scroll swallowed while picker open")
	testing.expect(t, picker_open(), "picker stays open on scroll")

	// Escape while picker is open closes ONLY the picker, NOT the job sheet
	esc_ev := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, job_sheet_event(&esc_ev), "escape handled by picker")
	testing.expect(t, !picker_open(), "picker closed on Escape")
	testing.expect(t, job_sheet_open(), "job sheet remains open after picker Escape")

	job_sheet_open_owner_picker({0, 0, 200, 28})
	testing.expect(t, picker_open() && picker_is(.Job_Owner), "job owner picker open")
	testing.expect(t, len(picker.options) >= 2, "owner picker has Chats and None")
	picker_close()

	// Review Model picker shows "Not set (reviews paused)" when empty and includes live pi models
	atlas_open_review_model_picker({0, 0, 200, 28})
	testing.expect(t, picker_open() && picker_is(.Review_Model), "review model picker open")
	testing.expect(t, len(picker.options) >= 3, "review model picker populated")
	testing.expect_value(t, picker.options[0].label, "Not set (reviews paused)")
	picker_close()

	// Close sheet cleanly
	testing.expect(t, core.run_command(core.Job_Sheet{open = false}, ui).ok)
}

@(test)
job_sheet_open_in_editor_discard_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fmt.aprintf("%s/dh-jsed-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(notes)
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)

	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		if picker_open() do picker_close()
		if menu.open do menu_close()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}

	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)

	f := Job_Form{
		name        = "Edit test",
		for_project = "none",
		folder      = "~",
		schedule    = "manual",
		prompt      = "Check status.",
		access      = "read",
		notify      = "always",
		model       = "anthropic/claude-sonnet-4:minimal",
	}
	note, nerr := job_form_new_note(f, "ed1234", "2026-11-30")
	testing.expect_value(t, nerr, "")
	sr := core.run_command(core.Job_Save{text = note}, ui)
	testing.expect(t, sr.ok, sr.error)
	core.jobs_rows_build()

	r := core.run_command(core.Job_Sheet{open = true, job = "ed1234"}, ui)
	testing.expect(t, r.ok, r.error)
	// Model alone does NOT expand Advanced anymore
	testing.expect(t, !job_sheet.advanced, "model does not auto-expand advanced")
	base, th := job_sheet_model_parts()
	testing.expect_value(t, base, "anthropic/claude-sonnet-4")
	testing.expect_value(t, th, "minimal")

	// Dirty edit: first Open_Editor arms guard and keeps sheet open
	tf_set(&job_sheet.fields[.Name], "Changed name")
	sheet_click({what = .Open_Editor})
	testing.expect(t, job_sheet_open(), "still open while discard armed")
	testing.expect(t, job_sheet.open_armed, "open_armed set")

	// Second Open_Editor closes sheet (and dispatches Open_File)
	sheet_click({what = .Open_Editor})
	core.inbox_drain()
	testing.expect(t, !job_sheet_open(), "sheet closed on second Open_Editor click")

	// a research job opens with its Access chip and saves as research (never quietly as read)
	f.name, f.access = "Research test", "research"
	rnote, rerr := job_form_new_note(f, "rs1234", "2026-11-30")
	testing.expect_value(t, rerr, "")
	testing.expect(t, core.run_command(core.Job_Save{text = rnote}, ui).ok)
	core.jobs_rows_build()
	testing.expect(t, core.run_command(core.Job_Sheet{open = true, job = "rs1234"}, ui).ok)
	testing.expect_value(t, JOB_ACCESS_CHOICES[job_sheet.access], "research")
	text, terr := job_sheet_note()
	testing.expect_value(t, terr, "")
	testing.expect(t, strings.contains(text, "\naccess: research\n"), text)
}

// PR 6 review: the keyboard never edits or saves a form the sheet does not show. On the Run History
// tab, typing, paste, Tab, Enter and ⌘↩ change nothing and save nothing (Save and Edit as note are
// gone), with a confirmation prompt up too (only Esc and the prompt's Enter act); on the form,
// folding Advanced moves the keyboard off a field it hides, and a field the last layout did not draw
// takes no text and no Enter (ui.odin hidden_field_drops) while Tab and ⌘↩ still work.
@(test)
job_sheet_keyboard_never_reaches_hidden_fields :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	dir := fmt.aprintf("%s/dh-jshid-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(notes)
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		core.inbox_drain()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)
	note, nerr := job_form_new_note(Job_Form{name = "Hidden keys", for_project = "none", folder = "~", schedule = "manual", prompt = "Check status.", access = "read", notify = "always"}, "hk1234", "2026-12-01")
	testing.expect_value(t, nerr, "")
	testing.expect(t, core.run_command(core.Job_Save{text = note}, ui).ok)
	core.jobs_rows_build()
	r := core.run_command(core.Job_Sheet{open = true, job = "hk1234"}, ui)
	if !testing.expect(t, r.ok && job_sheet_open(), r.error) do return
	path := strings.clone(job_sheet.path, context.temp_allocator)
	on_disk := proc(p: string) -> string {b, _ := os.read_entire_file(p, context.temp_allocator); return string(b)}
	before := on_disk(path)

	send :: proc(ev: sapp.Event) {e := ev; _ = job_sheet_event(&e)}
	keys :: proc() {
		send({type = .KEY_DOWN, key_code = .BACKSPACE})
		send({type = .CHAR, char_code = 'x'})
		send({type = .CLIPBOARD_PASTED})
		send({type = .KEY_DOWN, key_code = .TAB})
		send({type = .KEY_DOWN, key_code = .ENTER})
		send({type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER})
	}
	win_os.get_clipboard = proc() -> string {return "PASTED"}
	defer win_os.get_clipboard = nil

	// Run History
	sheet_click({what = .Tab_History})
	core.inbox_drain()
	testing.expect(t, job_sheet.history_tab, "on Run History")
	_ = ui_layout(1280, 800)
	testing.expect(t, !clay.GetElementData(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Save))).found, "no Save on Run History")
	testing.expect(t, !clay.GetElementData(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Mode))).found, "no Edit as note on Run History")
	focus0 := job_sheet.focus
	keys()
	core.inbox_drain()
	testing.expect(t, job_sheet_open(), "Enter / ⌘↩ did not save and close")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "Hidden keys")
	testing.expect_value(t, job_sheet.focus, focus0)
	testing.expect_value(t, on_disk(path), before)
	sheet_click({what = .Mode})
	testing.expect(t, !job_sheet.note_mode, "Edit as note does nothing on Run History")

	// Run History with a prompt up (unsaved changes): its keys never reach the hidden form
	tf_set(&job_sheet.fields[.Name], "Hidden keys (edited)")
	prompt_keys :: proc() {
		send({type = .KEY_DOWN, key_code = .BACKSPACE})
		send({type = .KEY_DOWN, key_code = .DELETE})
		send({type = .KEY_DOWN, key_code = .BACKSPACE, modifiers = sapp.MODIFIER_SUPER})
		send({type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER})
		send({type = .CHAR, char_code = 'x'})
		send({type = .CLIPBOARD_PASTED})
		send({type = .KEY_DOWN, key_code = .TAB})
	}
	for prompt in ([2]string{"discard", "open in editor"}) {
		if prompt == "discard" do send({type = .KEY_DOWN, key_code = .ESCAPE})
		else do sheet_click({what = .Open_Editor})
		testing.expectf(t, job_sheet.discard || job_sheet.open_armed, "%s: the prompt is up", prompt)
		prompt_keys()
		core.inbox_drain()
		testing.expectf(t, job_sheet_open() && job_sheet.history_tab, "%s: still open on Run History", prompt)
		testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "Hidden keys (edited)")
		testing.expect_value(t, on_disk(path), before)
		send({type = .KEY_DOWN, key_code = .ESCAPE}) // Keep editing
		testing.expectf(t, !job_sheet.discard && !job_sheet.open_armed && job_sheet_open(), "%s: Esc keeps editing", prompt)
	}

	// the form: folding Advanced moves the keyboard off the field it hides
	sheet_click({what = .Tab_Form})
	job_sheet.advanced = true
	job_sheet.focus = .Max_Cost
	_ = ui_layout(1280, 800)
	sheet_click({what = .Advanced})
	testing.expect(t, !job_sheet.advanced, "folded")
	testing.expect_value(t, job_sheet.focus, Sheet_Field.Name)
	// a focused field not drawn (however it got there): no text, no Enter; Tab and ⌘↩ still work
	job_sheet.focus = .Max_Cost
	_ = ui_layout(1280, 800)
	cost0 := tf_text(&job_sheet.fields[.Max_Cost])
	send({type = .KEY_DOWN, key_code = .BACKSPACE})
	send({type = .CHAR, char_code = 'x'})
	send({type = .CLIPBOARD_PASTED})
	send({type = .KEY_DOWN, key_code = .ENTER})
	core.inbox_drain()
	testing.expect(t, job_sheet_open(), "a hidden field's Enter did not save")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Max_Cost]), cost0)
	testing.expect_value(t, on_disk(path), before)
	send({type = .KEY_DOWN, key_code = .TAB})
	testing.expect(t, job_sheet.focus != .Max_Cost, "Tab moves to a shown field")
	// a drawn field still types
	job_sheet.focus = .Name
	_ = ui_layout(1280, 800)
	send({type = .CHAR, char_code = '!'})
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "Hidden keys (edited)!")
	job_sheet.focus = .Max_Cost
	_ = ui_layout(1280, 800)
	send({type = .KEY_DOWN, key_code = .ENTER, modifiers = sapp.MODIFIER_SUPER})
	core.inbox_drain()
	testing.expect(t, strings.contains(on_disk(path), "Hidden keys (edited)!"), "⌘↩ saves from a hidden field")
}

// PR 6 review: Run History's Open summary is Open in Editor's twin: with a clean form the sheet
// closes; with unsaved changes it asks first (Keep editing keeps them; the prompt's Open summary
// discards them and closes). And Tab into an Advanced field below the fold scrolls the form to it.
@(test)
job_sheet_open_summary_asks_when_dirty_and_tab_scrolls_advanced :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	dir := fmt.aprintf("%s/dh-jssum-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(notes)
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		job_sheet.runs = nil
		core.inbox_drain()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)
	note, nerr := job_form_new_note(Job_Form{name = "Summaries", for_project = "none", folder = "~", schedule = "manual", prompt = "Check status.", access = "read", notify = "always"}, "sm1234", "2026-12-01")
	testing.expect_value(t, nerr, "")
	testing.expect(t, core.run_command(core.Job_Save{text = note}, ui).ok)
	core.jobs_rows_build()
	summary := fmt.tprintf("%s/summary.md", dir)
	_ = os.write_entire_file(summary, transmute([]u8)string("# Run\n"))
	runs := make([]Job_Sheet_Run_Wire, 1, context.temp_allocator)
	runs[0] = {run = "r1", summary_path = summary}
	open_history :: proc(t: ^testing.T, runs: []Job_Sheet_Run_Wire) -> bool {
		r := core.run_command(core.Job_Sheet{open = true, job = "sm1234"}, {kind = .UI})
		if !testing.expect(t, r.ok && job_sheet_open(), r.error) do return false
		job_sheet.runs_loaded = true
		sheet_click({what = .Tab_History})
		job_sheet.runs = runs
		return true
	}

	// clean: the sheet closes
	if !open_history(t, runs[:]) do return
	sheet_click({what = .Run_Open, index = 0})
	core.inbox_drain()
	testing.expect(t, !job_sheet_open(), "a clean form: Open summary closes the sheet")

	// dirty: asked first
	if !open_history(t, runs[:]) do return
	tf_set(&job_sheet.fields[.Name], "Summaries (edited)")
	sheet_click({what = .Run_Open, index = 0})
	core.inbox_drain()
	testing.expect(t, job_sheet_open() && job_sheet.open_armed, "unsaved changes: it asks")
	_ = ui_layout(1280, 800)
	testing.expect(t, clay.GetElementData(clay.ID("jsfoot_confirm")).found, "the prompt's Open summary shows")
	// armed for the summary, the header's Open in Editor asks again (for the note), not opens
	sheet_click({what = .Open_Editor})
	testing.expect(t, job_sheet_open() && job_sheet.open_armed && job_sheet.open_target == "", "another target asks again")
	sheet_click({what = .Keep_Editing})
	testing.expect(t, job_sheet_open() && !job_sheet.open_armed, "Keep editing")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "Summaries (edited)")
	sheet_click({what = .Run_Open, index = 0})
	sheet_click({what = .Confirm_Prompt})
	core.inbox_drain()
	testing.expect(t, !job_sheet_open(), "the prompt's Open summary discards and closes")
	testing.expect_value(t, job_sheet.open_target, "")

	// Tab into Advanced below the fold scrolls jobsheet_left to the field
	r := core.run_command(core.Job_Sheet{open = true, job = "sm1234"}, ui)
	if !testing.expect(t, r.ok && job_sheet_open(), r.error) do return
	job_sheet.advanced = true
	job_sheet.focus = sheet_step_field(0)
	for _ in 0 ..< 2 do _ = ui_layout(1280, 600)
	left := clay.GetElementData(clay.ID("jobsheet_left")).boundingBox
	below := clay.GetElementData(clay.ID("jsfield", u32(Sheet_Field.Max_Sessions))).boundingBox
	testing.expectf(t, below.y > left.y + left.height, "the Max sessions field starts below the fold (%.0f > %.0f)", below.y, left.y + left.height)
	for job_sheet.focus != .Max_Sessions {
		e := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
		_ = job_sheet_event(&e)
		for _ in 0 ..< 2 do _ = ui_layout(1280, 600)
		if job_sheet.focus == .Name do break // wrapped: Max sessions is not in the order
	}
	testing.expect_value(t, job_sheet.focus, Sheet_Field.Max_Sessions)
	left = clay.GetElementData(clay.ID("jobsheet_left")).boundingBox
	fb := clay.GetElementData(clay.ID("jsfield", u32(Sheet_Field.Max_Sessions))).boundingBox
	testing.expectf(t, fb.y >= left.y - 0.5 && fb.y + fb.height <= left.y + left.height + 0.5, "Tab scrolled to Max sessions (%.0f..%.0f in %.0f..%.0f)", fb.y, fb.y + fb.height, left.y, left.y + left.height)
}

// PR E: the sheet's Script and Handoff fields (script_timeout, script_env, ## Handoff,
// max_sessions, handoff_model): read from the note (Advanced opens for them), written back, the
// parser's refusal in the footer's message, Handoff model's own picker (Model's stays as it was),
// and Tab reaches them.
@(test)
job_sheet_script_and_handoff_fields :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	dir := fmt.aprintf("%s/dh-jsho-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(notes)
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", fake_pi), transmute([]u8)string(`{"defaultProvider":"google","defaultModel":"gemini-2.5-pro","enabledModels":["openai/gpt-5"]}`))

	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		if picker_open() do picker_close()
		if menu.open do menu_close()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)

	f := Job_Form{name = "Sweep", for_project = "none", folder = "~", schedule = "manual", access = "read", notify = "always", model = "anthropic/claude-sonnet-4", check = "collect", script_env = "WIZ_CLIENT_ID", handoff = "Fix {key}.", max_sessions = "2"}
	note, nerr := job_form_new_note(f, "ho1234", "2026-12-10")
	testing.expect_value(t, nerr, "")
	sr := core.run_command(core.Job_Save{text = note}, ui)
	testing.expect(t, sr.ok, sr.error)
	core.jobs_rows_build()

	r := core.run_command(core.Job_Sheet{open = true, job = "ho1234"}, ui)
	if !testing.expect(t, r.ok && job_sheet_open(), r.error) do return
	testing.expect(t, job_sheet.advanced, "a handoff opens Advanced")
	// its steps, in the order they run: the Script, then the Handoff
	testing.expect_value(t, job_sheet.n_steps, 2)
	testing.expect(t, job_sheet.step_kind[0] == .Script && job_sheet.step_kind[1] == .Handoff, "Script, Handoff")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(0)]), "collect")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(1)]), "Fix {key}.")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Script_Env]), "WIZ_CLIENT_ID")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Max_Sessions]), "2")
	testing.expect(t, job_sheet.fields[sheet_step_field(1)].multiline, "the handoff is a multi-line editor")
	for _ in 0 ..< 2 do _ = ui_layout(1280, 800)
	for fld in ([]Sheet_Field{.Script_Timeout, .Script_Env, sheet_step_field(1), .Max_Sessions}) do testing.expectf(t, clay.GetElementData(clay.ID("jsfield", u32(fld))).found, "%v drawn", fld)
	testing.expect(t, clay.GetElementData(clay.ID("jshandoff_model_btn")).found, "Handoff model's dropdown drawn")

	// edited: written into the note; the parser's refusal is the footer's message
	tf_set(&job_sheet.fields[sheet_step_field(1)], "Fix {key} in {folder}.\nOpen one PR.")
	tf_set(&job_sheet.fields[.Script_Timeout], "2m")
	text, err := job_sheet_note()
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(text, "## Handoff\nFix {key} in {folder}.\nOpen one PR.\n") && strings.contains(text, "script_timeout: 2m\n"), text)
	tf_set(&job_sheet.fields[.Max_Sessions], "21")
	_, err = job_sheet_note()
	testing.expect(t, strings.contains(err, "max_sessions"), err)
	tf_set(&job_sheet.fields[.Max_Sessions], "4")
	job_sheet_step_add(.Prompt) // before the Handoff, which stays last
	testing.expect(t, job_sheet.n_steps == 3 && job_sheet.step_kind[1] == .Prompt && job_sheet.step_kind[2] == .Handoff, "+ Prompt goes above the Handoff")
	testing.expect_value(t, job_sheet.focus, sheet_step_field(1))
	tf_set(&job_sheet.fields[sheet_step_field(1)], "List the repos.") // a prompt and a handoff need access: full
	_, err = job_sheet_note()
	testing.expect(t, strings.contains(err, "access: full"), err)
	job_sheet.access = 1
	_, err = job_sheet_note()
	testing.expect_value(t, err, "")

	// Handoff model: its own picker; Model stays as it was
	job_sheet_open_model_picker({0, 0, 200, 28}, handoff = true)
	testing.expect(t, picker_open() && picker_is(.Job_Model) && job_sheet.picking_handoff, "handoff model picker open")
	picker_close()
	job_sheet_pick_model("openai/gpt-5", false)
	g, _ := job_sheet_form()
	testing.expect_value(t, g.handoff_model, "openai/gpt-5")
	testing.expect_value(t, g.model, "anthropic/claude-sonnet-4")
	job_sheet_pick_model("", true)
	testing.expect(t, job_sheet.custom_handoff_model && !job_sheet.custom_model, "custom handoff model only")
	testing.expect_value(t, job_sheet.focus, Sheet_Field.Handoff_Model)
	job_sheet_open_model_picker({0, 0, 200, 28})
	picker_close()
	job_sheet_pick_model("openai/gpt-5", false)
	g, _ = job_sheet_form()
	testing.expect_value(t, g.model, "openai/gpt-5")
	testing.expect_value(t, g.handoff_model, "openai/gpt-5")

	// Tab goes from a step's name to its text, then to the next step's name
	job_sheet.focus = sheet_step_field(1, name = true)
	e := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
	_ = job_sheet_event(&e)
	testing.expect_value(t, job_sheet.focus, sheet_step_field(1))
	_ = job_sheet_event(&e)
	testing.expect_value(t, job_sheet.focus, sheet_step_field(2, name = true))
}

// J3: the sheet's step list. A legacy note (its Script below its Prompt, a ## Check, a line of
// its own) opens as its steps in the order they run and Saves as it is; + adds a step above the
// Handoff that ends the list (the keyboard in it); Up, Down, Remove and a name change the list;
// each card shows what its step can say, and the parser's words refuse what it could not run.
@(test)
job_sheet_steps_editor :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	dir := fmt.aprintf("%s/dh-jsst-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(fmt.tprintf("%s/jobs", notes))
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		core.inbox_drain()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)
	note := "---\nid: st9\nenabled: true\nschedule: manual\nfolder: ~\naccess: full\nnotify: always\n# mine\nsummary: Steps\n---\n# Steps\n\n## Prompt\nFix {script_output}.\n\n## Check\n```sh\ncollect\n```\n\n## Recent runs\n" + core.RECENT_MARKER + "\n"
	path := fmt.tprintf("%s/jobs/steps.md", notes)
	_ = os.write_entire_file(path, transmute([]u8)note)
	core.jobs_scan(true)
	core.jobs_rows_build()
	r := core.run_command(core.Job_Sheet{open = true, job = "st9"}, ui)
	if !testing.expect(t, r.ok && job_sheet_open() && !job_sheet.note_mode, r.error) do return

	// in the order they run; saved as written
	testing.expect_value(t, job_sheet.n_steps, 2)
	testing.expect(t, job_sheet.step_kind[0] == .Script && job_sheet.step_kind[1] == .Prompt, "Script, then Prompt")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(0)]), "collect")
	text, err := job_sheet_note()
	testing.expect_value(t, err, "")
	testing.expect_value(t, text, note)
	cmds: clay.ClayArray(clay.RenderCommand)
	for _ in 0 ..< 2 do cmds = ui_layout(1280, 900)
	drawn := strings.builder_make(context.temp_allocator)
	for k in 0 ..< cmds.length {
		c := &cmds.internalArray[k]
		if c.commandType != .Text do continue
		tx := c.renderData.text
		fmt.sbprintf(&drawn, "%s\n", string(tx.stringContents.chars[:tx.stringContents.length]))
	}
	ui_text_drawn :: proc(all, s: string) -> bool {return strings.contains(all, s)}
	for i in 0 ..< 2 do testing.expectf(t, clay.GetElementData(clay.ID("jsstep", u32(i))).found && clay.GetElementData(clay.ID("jsfield", u32(sheet_step_field(i, name = true)))).found, "step %d's card and name drawn", i)
	testing.expect(t, !clay.GetElementData(clay.ID("jsstep_up", 0)).found && clay.GetElementData(clay.ID("jsstep_down", 0)).found, "the first: Down, no Up")
	testing.expect(t, clay.GetElementData(clay.ID("jsstep_add", u32(core.Job_Step_Kind.Handoff))).found, "+ Handoff")
	testing.expect(t, ui_text_drawn(strings.to_string(drawn), "It can say {script_output}: the path of the script's output"), "the Prompt's hint")
	testing.expect(t, ui_text_drawn(strings.to_string(drawn), "⚠ steps now run in the order written: move ## Script above ## Prompt"), "the parser's hint")

	// + Handoff, then + Prompt: above the Handoff, with the keyboard
	sheet_click({what = .Step_Add, index = int(core.Job_Step_Kind.Handoff)})
	testing.expect_value(t, job_sheet.focus, sheet_step_field(2))
	tf_set(&job_sheet.fields[sheet_step_field(2)], "Fix {key} with {found}.")
	sheet_click({what = .Step_Add, index = int(core.Job_Step_Kind.Prompt)})
	testing.expect(t, job_sheet.n_steps == 4 && job_sheet.step_kind[2] == .Prompt && job_sheet.step_kind[3] == .Handoff, "the Prompt above the Handoff")
	testing.expect_value(t, job_sheet.focus, sheet_step_field(2))
	_, err = job_sheet_note()
	testing.expect_value(t, err, "Step 3 (Prompt): empty: write it, or remove the step")
	tf_set(&job_sheet.fields[sheet_step_field(2)], "List them for the handoff.")
	_, err = job_sheet_note()
	testing.expect_value(t, err, "")
	// a {name} of the step itself (or one below): the parser's words; of a step above: fine
	tf_set(&job_sheet.fields[sheet_step_field(3, name = true)], "found")
	_, err = job_sheet_note()
	testing.expect_value(t, err, "step 4: {found} names step 4, which has not run yet (a step reads only the outputs of the steps above it)")
	tf_set(&job_sheet.fields[sheet_step_field(3, name = true)], "")
	tf_set(&job_sheet.fields[sheet_step_field(0, name = true)], "found")
	text, err = job_sheet_note()
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(text, "## Check: found\n```sh\ncollect\n```\n\n## Prompt\nFix {script_output}.\n\n## Prompt\nList them for the handoff.\n\n## Handoff\nFix {key} with {found}.\n\n## Recent runs\n"), text)
	testing.expect(t, strings.contains(text, "# mine\n"), "its own line stays")
	// Down on the Prompt above the Handoff: the parser's words; each text moves with its step
	// (the fields swap their texts whole, a longer one over a shorter one too)
	sheet_click({what = .Step_Down, index = 2})
	testing.expect_value(t, job_sheet.focus, sheet_step_field(3))
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(2)]), "Fix {key} with {found}.")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(3)]), "List them for the handoff.")
	_, err = job_sheet_note()
	testing.expect_value(t, err, "## Handoff must be the last step")
	sheet_click({what = .Step_Up, index = 3})
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(2)]), "List them for the handoff.")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(3)]), "Fix {key} with {found}.")
	testing.expect_value(t, tf_text(&job_sheet.fields[sheet_step_field(0)]), "collect")
	// Remove: the step goes, the keyboard leaves it
	sheet_click({what = .Step_Remove, index = 2})
	testing.expect(t, job_sheet.n_steps == 3 && job_sheet.step_kind[2] == .Handoff, "removed")
	testing.expect_value(t, job_sheet.focus, Sheet_Field.Name)
	// at most 12
	for _ in job_sheet.n_steps ..< core.JOB_STEPS_MAX do sheet_click({what = .Step_Add, index = int(core.Job_Step_Kind.Script)})
	sheet_click({what = .Step_Add, index = int(core.Job_Step_Kind.Script)})
	testing.expect_value(t, job_sheet.n_steps, core.JOB_STEPS_MAX)
	testing.expect_value(t, job_sheet.err, fmt.tprintf("at most %d steps", core.JOB_STEPS_MAX))
}

// Review fixes: a step whose text a field cannot show as it is (a tab-indented heredoc: the field
// shows spaces) is written back as the note has it while the user does not touch it, also after
// another step's text or a name changed, and after Up and Down; a plain note the list makes one
// of steps says so under the steps.
@(test)
job_sheet_steps_keep_tabs_and_notice :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	dir := fmt.aprintf("%s/dh-jstab-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	notes := fmt.aprintf("%s/notes", dir)
	fake_home := fmt.aprintf("%s/home", dir)
	fake_pi := fmt.aprintf("%s/pi-agent", dir)
	os.make_directory_all(fmt.tprintf("%s/jobs", notes))
	os.make_directory_all(fake_home)
	os.make_directory_all(fake_pi)
	saved := state.settings
	old_root := core.home_root
	old_home := strings.clone(os.get_env("HOME", context.temp_allocator))
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("HOME", fake_home)
	os.set_env("PI_CODING_AGENT_DIR", fake_pi)
	core.home_root = dir
	defer {
		if job_sheet_open() do core.run_command(core.Job_Sheet{open = false}, {kind = .UI})
		core.inbox_drain()
		core.jobs_reset()
		core.jobs_rows_free_all()
		state.projects = {}
		state.settings = saved
		core.home_root = old_root
		os.set_env("HOME", old_home)
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		os.remove_all(dir)
	}
	ui := core.Caller{kind = .UI}
	state.settings.home_dir = ""
	testing.expect(t, core.run_command(core.Set_Home_Dir{path = notes}, ui).ok)
	SCRIPT :: "## Script\nWhat it collects.\n```bash\ncat <<-EOF > list.txt\n\tone\n\ttwo\n\tEOF\n```\nThen it is read.\n"
	note := "---\nid: tb9\nenabled: true\nschedule: manual\nfolder: ~\naccess: full\nnotify: always\nsummary: Tabs\n---\n# Tabs\n\n" + SCRIPT + "\n## Prompt\nFix what {script_output} lists.\n\n## Recent runs\n" + core.RECENT_MARKER + "\n"
	path := fmt.tprintf("%s/jobs/tabs.md", notes)
	_ = os.write_entire_file(path, transmute([]u8)note)
	core.jobs_scan(true)
	core.jobs_rows_build()
	r := core.run_command(core.Job_Sheet{open = true, job = "tb9"}, ui)
	if !testing.expect(t, r.ok && job_sheet_open() && !job_sheet.note_mode, r.error) do return
	testing.expect_value(t, job_sheet.step_kind[0], core.Job_Step_Kind.Script)
	// the field shows spaces; the note keeps its tabs
	testing.expect(t, !strings.contains(tf_text(&job_sheet.fields[sheet_step_field(0)]), "\t"), "the field shows no tab")
	text, err := job_sheet_note()
	testing.expect_value(t, err, "")
	testing.expect_value(t, text, note)
	// the Prompt's text changed: the Script as it was (its prose, ```bash and tabs)
	tf_set(&job_sheet.fields[sheet_step_field(1)], "Fix all of {script_output}.")
	text, err = job_sheet_note()
	testing.expect_value(t, err, "")
	want, _ := strings.replace(note, "Fix what {script_output} lists.", "Fix all of {script_output}.", 1, context.temp_allocator)
	testing.expect_value(t, text, want)
	// a name: the heading only; the plain note becomes one of steps: the notice under the steps
	tf_set(&job_sheet.fields[sheet_step_field(1, name = true)], "fix")
	text, err = job_sheet_note()
	testing.expect_value(t, err, "")
	want, _ = strings.replace(want, "## Prompt\n", "## Prompt: fix\n", 1, context.temp_allocator)
	testing.expect_value(t, text, want)
	for _ in 0 ..< 2 do _ = ui_layout(1280, 900)
	testing.expect(t, slice.contains(job_sheet.warns[:], core.JOB_FORM_NOTICE_STEPS), "the notice")
	// + Follow-up (named: a note of steps), then Down and Up on the Prompt: the Script kept
	sheet_click({what = .Step_Add, index = int(core.Job_Step_Kind.Follow_Up)})
	tf_set(&job_sheet.fields[sheet_step_field(2)], "And the rest.")
	sheet_click({what = .Step_Down, index = 1})
	sheet_click({what = .Step_Up, index = 2})
	text, err = job_sheet_note()
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(text, "# Tabs\n\n" + SCRIPT + "\n## Prompt: fix\nFix all of {script_output}.\n\n## Follow-up\nAnd the rest.\n\n## Recent runs\n"), text)
	// typed into: the field's text (its spaces) is the command
	tf_insert(&job_sheet.fields[sheet_step_field(0)], "x")
	text, _ = job_sheet_note()
	testing.expect(t, !strings.contains(text, "\tone"), text)
}
