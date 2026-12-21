package main

// Jobs by owner (jobs_owner.odin), the job sheet's note (jobs_form.odin) and
// session info (session_info.odin): owner rules, New job's template per
// owner, form ↔ note round trips, schedule presets, Save keeping Recent runs
// and unknown keys, the session info block from a fixture header.

import "core:fmt"
import "core:encoding/json"
import jg "jsonguard"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"

// The Lua form edits the actual note, not the one-line jobs list preview. The
// guarded Save must carry its original hash and leave unknown lines intact.
@(test)
jobs_sheet_local_form :: proc(t: ^testing.T) {
	dir := fmt.tprintf("%s/sheet-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec)
	os.make_directory_all(dir)
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/review.md", dir)
	text := strings.concatenate({core.job_template("abc123", "Review", "manual", "One.\nTwo.", "~", "2026-11-01", "none"), "\n## Recent runs\n- kept\n"}, context.temp_allocator)
	_ = os.write_entire_file(path, transmute([]u8)text)
	old := state.jobs
	defer state.jobs = old
	state.jobs = make([dynamic]core.Job_Row, context.temp_allocator)
	append(&state.jobs, core.Job_Row{id = "abc123", path = path})
	b: UI_Host_Bridge
	b.cfg.run = proc(cmd: core.Command) -> core.Result {
		c, ok := cmd.(core.Job_Save)
		if !ok || c.path == "" || c.based_on == "" do return core.fail("wrong command")
		return {ok = true, data = c.text}
	}
	obj :: proc(s: string) -> json.Object {
		v, _ := jg.parse_string(s, .JSON, true, context.temp_allocator)
		return v.(json.Object)
	}
	request := obj(`{"form":{"name":"New","schedule":"manual","folder":"~","access":"read","notify":"always","steps":[{"kind":1,"text":"Test"}]}}`)
	preview := job_sheet_result(&b, "job_form_preview", request)
	testing.expectf(t, preview.ok && strings.contains(preview.data, "## Prompt"), "new form: %s %s", preview.error, preview.data)
	valid := job_sheet_result(&b, "job_form_validate", request)
	testing.expectf(t, valid.ok && strings.contains(valid.data, `"hints":[`) && strings.contains(valid.data, `"valid":true`), "%s", valid.data)
	back := job_sheet_result(&b, "job_form_parse", obj(preview.data))
	testing.expect(t, back.ok && strings.contains(back.data, `"name":"New"`))
	loaded := job_sheet_result(&b, "job_form_load", obj(`{"job":"abc123"}`))
	if !testing.expectf(t, loaded.ok, "%s", loaded.error) do return
	args := obj(loaded.data)
	form := args["form"].(json.Object)
	steps := form["steps"].(json.Array)
	testing.expectf(t, (steps[0].(json.Object)["kind"].(json.Integer) or_else -1) == 1, "%s", loaded.data)
	resize(&steps, 1)
	form["steps"] = steps
	form["max_turns"] = json.String("27")
	r := job_sheet_result(&b, "job_form_save", args)
	testing.expectf(t, r.ok && strings.contains(r.data, "max_turns: 27") && strings.contains(r.data, "One.\nTwo.") && strings.contains(r.data, "- kept"), "%s %s", r.error, r.data)
	_ = os.write_entire_file(path, transmute([]u8)strings.concatenate({text, "- newer\n"}, context.temp_allocator))
	testing.expect_value(t, job_sheet_result(&b, "job_form_save", args).error, core.JOB_NOTE_STALE)
	malformed := "not a job note"
	_ = os.write_entire_file(path, malformed)
	raw_res := job_sheet_result(&b, "job_form_load", args)
	testing.expectf(t, raw_res.ok && strings.contains(raw_res.data, `"raw_only":true`) && strings.contains(raw_res.data, "not a job note"), "malformed note opens inline in raw mode: %s %s", raw_res.error, raw_res.data)
	unchanged, _ := os.read_entire_file(path, context.temp_allocator)
	testing.expect_value(t, string(unchanged), malformed)
	b.pending = make([dynamic]UI_Bridge_Event)
	defer delete(b.pending)
	defer delete(b.result_json)
	old_tab := state.layout.left_tab
	defer state.layout.left_tab = old_tab
	for platform in ([]string{"macos", "web"}) {
		b.cfg.platform = platform
		state.layout.left_tab = platform == "macos" ? .Sessions : .Jobs
		for action in ([]string{"job_form_save", "job_form_load", "job_form_preview", "job_schedule", "job_form_parse", "job_form_validate", "setup_done"}) {
			testing.expectf(t, ui_bridge_native(&b, action, args) != "", "%s refused on %s", action, platform)
		}
	}
	b.cfg.platform, state.layout.left_tab = "macos", .Sessions
	request["place"] = json.String("for:1:2")
	testing.expect(t, ui_bridge_native(&b, "job_form_preview", request) != "", "an argument alone is not a trusted placement")
	testing.expect(t, strings.contains(b.result_json, `"ok":false`), "show the refusal in the form")
	args["place"] = json.String("for:1:2")
	for action in ([]string{"job_form_load", "job_form_save", "job_form_preview"}) do testing.expect(t, ui_bridge_native(&b, action, args) != "", "project menu cannot edit existing jobs")
}
