package main

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core"

@(test)
palette_problem_title_strips_fences_ansi_control_and_bidi :: proc(t: ^testing.T) {
	raw := fmt.tprintf("%s\n\x1b[31mError\x1b[0m \u202eSPOOF\u2066\r\n\t\x07%s\n%s", core.MEMORY_FENCE_START, strings.repeat("a", 160, context.temp_allocator), core.MEMORY_FENCE_END)
	clean := palette_clean_problem_title(raw)
	testing.expect(t, !strings.contains(clean, core.MEMORY_FENCE_START) && !strings.contains(clean, core.MEMORY_FENCE_END), "strips memory fences")
	testing.expect(t, !strings.contains(clean, "\x1b") && !strings.contains(clean, "[31m"), "strips ANSI CSI escapes")
	testing.expect(t, !strings.contains(clean, "\u202e") && !strings.contains(clean, "\u2066"), "strips Unicode bidi overrides")
	testing.expect(t, !strings.contains(clean, "\n") && !strings.contains(clean, "\r") && !strings.contains(clean, "\x07"), "strips control chars")
	testing.expect(t, len(clean) <= 120, "caps title length to 120 bytes")
	testing.expect(t, strings.has_prefix(clean, "Error SPOOF"), fmt.tprintf("keeps readable text: %q", clean))
}

@(test)
palette_investigate_async_list_refusals_and_completion :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_learns := state.settings.atlas_learns
	prev_paused := state.settings.learning_paused
	prev_model := strings.clone(state.settings.investigator_model)
	defer {
		state.settings.atlas_learns = prev_learns
		state.settings.learning_paused = prev_paused
		delete(state.settings.investigator_model)
		state.settings.investigator_model = prev_model
		toast_clear()
		palette_reset()
		sync.lock(&investigate_ui.mu)
		investigate_ui.list_req = 0; investigate_ui.run_req = 0; investigate_ui.list_loading = false
		investigate_ui.done_ready = false; clear(&investigate_ui.list_rows)
		sync.unlock(&investigate_ui.mu)
	}

	// 1. Settings registry & action wiring + web refusal.
	s := core.setting_by_id("investigator_model")
	testing.expect(t, s != nil && s.section == .Atlas && s.command == "set_investigator_model", "investigator_model registered in Settings > Atlas")
	testing.expect(t, !core.web_may_run("set_investigator_model", .User_Here), "investigator_model refused on web")
	has_inv_action := false
	inv_detail := ""
	for a in ACTIONS do if a.id == "investigate_problem" {
		has_inv_action = true
		if a.detail != nil do inv_detail = a.detail()
		break
	}
	testing.expect(t, has_inv_action, "Investigate a problem… action registered")
	testing.expect(t, strings.contains(inv_detail, "transcript") && strings.contains(inv_detail, "tool-output") && strings.contains(inv_detail, "investigator model"), fmt.tprintf("palette hint must disclose sent excerpts: %q", inv_detail))

	// 2. Loading state transitions to cleaned rows on Finished_Event.
	palette_reset()
	palette.problems = true
	sync.lock(&investigate_ui.mu)
	clear(&investigate_ui.list_rows); investigate_ui.list_loading = true; investigate_ui.list_req = 7701
	sync.unlock(&investigate_ui.mu)
	et, _ := problem_palette_empty_state()
	testing.expect_value(t, et, "Loading problems…")

	payload := fmt.tprintf(`{{"problems":[{{"id":"prob_err_112233445566","detector":"recurring_failure","title":"%s\n\u001b[31mBuild\u001b[0m \u202efail\n%s","trend":"up","count":9,"sessions":4}}]}}`, core.MEMORY_FENCE_START, core.MEMORY_FENCE_END)
	investigate_on_event(core.Finished_Event{request_id = 7701, result = core.Result{ok = true, data = payload}, private = true})
	rows := problem_palette_results("")
	testing.expect_value(t, len(rows), 1)
	testing.expect_value(t, rows[0].title, "Build fail")
	testing.expect_value(t, rows[0].session, "prob_err_112233445566")
	testing.expect(t, strings.contains(rows[0].detail, "recurring_failure") && strings.contains(rows[0].detail, "9× / 4 sess"), "row detail shows detector and counts")

	// 3. Refusal toasts: learning off, paused, unset investigator_model.
	state.settings.atlas_learns = false
	investigate_start("prob_err_112233445566")
	testing.expect(t, toast.err && strings.contains(toast.text, "Atlas learning is off"), fmt.tprintf("expected learning-off toast, got %q", toast.text))

	state.settings.atlas_learns = true
	state.settings.learning_paused = true
	investigate_start("prob_err_112233445566")
	testing.expect(t, toast.err && strings.contains(toast.text, "paused"), fmt.tprintf("expected paused toast, got %q", toast.text))

	state.settings.learning_paused = false
	delete(state.settings.investigator_model); state.settings.investigator_model = strings.clone("")
	investigate_start("prob_err_112233445566")
	testing.expect(t, toast.err && strings.contains(toast.text, "investigator_model"), fmt.tprintf("expected unset-model toast, got %q", toast.text))

	// 4. Finished_Event error + success (opens finding.md via Markdown_Open and shows verdict/tokens toast).
	sync.lock(&investigate_ui.mu)
	investigate_ui.run_req = 7702
	sync.unlock(&investigate_ui.mu)
	investigate_on_event(core.Finished_Event{request_id = 7702, result = core.Result{ok = false, error = "investigation timed out after 300s"}, private = true})
	testing.expect(t, investigate_tick(), "tick handles failed run")
	testing.expect(t, toast.err && strings.contains(toast.text, "timed out"), "error toast shown on failure")

	tmp_dir, _ := os.temp_dir(context.temp_allocator)
	fmd_path := fmt.tprintf("%s/dh-inv-ui-test-finding.md", strings.trim_right(tmp_dir, "/"))
	_ = os.write_entire_file(fmd_path, transmute([]u8)string("# Atlas Problem Investigation\n"))
	defer _ = os.remove(fmd_path)
	ok_data := fmt.tprintf(`{{"finding":{{"verdict":"real_problem"}},"finding_md_path":%q,"tokens":1550}}`, fmd_path)
	sync.lock(&investigate_ui.mu)
	investigate_ui.run_req = 7703
	sync.unlock(&investigate_ui.mu)
	investigate_on_event(core.Finished_Event{request_id = 7703, result = core.Result{ok = true, data = ok_data}, private = true})
	testing.expect(t, investigate_tick(), "tick handles completed run")
	testing.expect(t, !toast.err && toast.text == "Investigation (real_problem · 1550 tokens)", fmt.tprintf("unexpected toast: %q (err=%v)", toast.text, toast.err))
}
