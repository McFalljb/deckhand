package main

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:time"
import "core"

@(private = "file")
inv_test_reset :: proc() {
	h := runtime.heap_allocator()
	sync.lock(&investigate_ui.mu)
	investigate_ui.list_req = 0
	investigate_ui.run_req = 0
	investigate_ui.list_loading = false
	investigate_ui.calling = false
	investigate_ui.done_ready = false
	investigate_ui.done_ok = false
	delete(investigate_ui.list_err, h); investigate_ui.list_err = ""
	delete(investigate_ui.done_data, h); investigate_ui.done_data = ""
	delete(investigate_ui.done_err, h); investigate_ui.done_err = ""
	for row in investigate_ui.list_rows {
		delete(row.id, h)
		delete(row.title, h)
		delete(row.detail, h)
	}
	clear(&investigate_ui.list_rows)
	for e in investigate_ui.early do core.result_free(e.result)
	clear(&investigate_ui.early)
	sync.unlock(&investigate_ui.mu)
}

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
		inv_test_reset()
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

	// 4. Finished_Event error, Markdown_Open failure surfacing, and real-session Markdown_Open success.
	sync.lock(&investigate_ui.mu)
	investigate_ui.run_req = 7702
	sync.unlock(&investigate_ui.mu)
	investigate_on_event(core.Finished_Event{request_id = 7702, result = core.Result{ok = false, error = "investigation timed out after 300s"}, private = true})
	testing.expect(t, investigate_tick(), "tick handles failed run")
	testing.expect(t, toast.err && strings.contains(toast.text, "timed out"), "error toast shown on failure")

	// 4a. Markdown_Open failure (missing file / no open session) surfaces in error toast with verdict & tokens.
	missing_path := "/tmp/dh-inv-ui-test-does-not-exist-finding.md"
	_ = os.remove(missing_path)
	fail_open_data := fmt.tprintf(`{{"finding":{{"verdict":"real_problem"}},"finding_md_path":%q,"tokens":1550}}`, missing_path)
	sync.lock(&investigate_ui.mu)
	investigate_ui.run_req = 7703
	sync.unlock(&investigate_ui.mu)
	investigate_on_event(core.Finished_Event{request_id = 7703, result = core.Result{ok = true, data = fail_open_data}, private = true})
	testing.expect(t, investigate_tick(), "tick handles completed run with failed Markdown_Open")
	testing.expect(t, toast.err && strings.contains(toast.text, "real_problem") && strings.contains(toast.text, "1550 tokens") && strings.contains(toast.text, "could not open finding.md"), fmt.tprintf("expected Markdown_Open error toast, got %q (err=%v)", toast.text, toast.err))

	// 4b. With a real open session and existing finding.md, Markdown_Open opens the tab and shows non-error toast.
	{
		prev_state := state^
		prev_platform := core.platform
		tmp := os.get_env("TMPDIR", context.temp_allocator)
		if tmp == "" do tmp = "/tmp"
		made := fmt.tprintf("%s/dh-inv-ui-test-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
		_ = os.make_directory_all(made)
		dir := core.fs_real(made, context.allocator)
		defer {
			ids := make([dynamic]u64, context.temp_allocator)
			for id, _ in editors do append(&ids, id)
			for id in ids {
				md_drop(id)
				editor_drop(id)
			}
			core.inbox_drain()
			state^ = prev_state
			core.platform = prev_platform
			_ = os.remove_all(made)
			delete(dir)
		}
		core.inbox_drain()
		state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT}}
		core.platform = {quit = proc() {}}
		append(&state.projects, core.Project{id = core.new_id(), cwd = dir, label = "proj"})
		s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("inv-s-1"), project_id = state.projects[0].id, cwd = dir}
		append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = "pi", status = .Exited})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
		state.current_session = s.id

		fmd_path := fmt.tprintf("%s/finding.md", dir)
		_ = os.write_entire_file(fmd_path, transmute([]u8)string("# Atlas Problem Investigation\n"))
		ok_data := fmt.tprintf(`{{"finding":{{"verdict":"real_problem"}},"finding_md_path":%q,"tokens":1550}}`, fmd_path)
		sync.lock(&investigate_ui.mu)
		investigate_ui.run_req = 7704
		sync.unlock(&investigate_ui.mu)
		investigate_on_event(core.Finished_Event{request_id = 7704, result = core.Result{ok = true, data = ok_data}, private = true})
		testing.expect(t, investigate_tick(), "tick handles completed run with open session")
		testing.expect(t, !toast.err && toast.text == "Investigation (real_problem · 1550 tokens)", fmt.tprintf("unexpected toast: %q (err=%v)", toast.text, toast.err))

		opened_md := false
		for tab in state.open_sessions[0].tabs {
			if mt, is_md := tab.kind.(core.Markdown_Tab); is_md && mt.path == fmd_path {
				opened_md = true
				break
			}
		}
		testing.expect(t, opened_md, "finding.md Markdown tab must be opened in the session")
	}
}

@(test)
palette_investigate_does_not_drop_inflight_run_during_send :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	prev_learns := state.settings.atlas_learns
	defer {
		state.settings.atlas_learns = prev_learns
		toast_clear()
		palette_reset()
		inv_test_reset()
	}

	// Active run_req finishes while calling == true (e.g. concurrent list or busy-rejected start).
	inv_test_reset()
	sync.lock(&investigate_ui.mu)
	investigate_ui.run_req = 7801
	investigate_ui.calling = true
	sync.unlock(&investigate_ui.mu)

	investigate_on_event(core.Finished_Event{request_id = 7801, result = core.Result{ok = false, error = "investigation timed out after 300s"}, private = true})

	// Follow-up send returns !r.ok (learning off): must NOT drop the already-finished run_req.
	state.settings.atlas_learns = false
	investigate_start("prob_err_999999999999")

	sync.lock(&investigate_ui.mu)
	rem_req := investigate_ui.run_req
	ready := investigate_ui.done_ready
	sync.unlock(&investigate_ui.mu)
	testing.expect_value(t, rem_req, u64(0))
	testing.expect(t, ready, "in-flight run_req completion must not be dropped during calling/send")
	testing.expect(t, investigate_tick(), "tick must process the completed run")
	testing.expect(t, toast.err && strings.contains(toast.text, "timed out"), fmt.tprintf("expected timed out toast, got %q", toast.text))

	// Brand-new pending request whose Finished_Event arrives while calling == true before slot^ = req_id:
	// buffered in early and applied when drained.
	inv_test_reset()
	sync.lock(&investigate_ui.mu)
	investigate_ui.calling = true
	sync.unlock(&investigate_ui.mu)

	investigate_on_event(core.Finished_Event{request_id = 7802, result = core.Result{ok = false, error = "early completion error"}, private = true})

	sync.lock(&investigate_ui.mu)
	testing.expect_value(t, len(investigate_ui.early), 1)
	investigate_ui.calling = false
	investigate_ui.run_req = 7802
	investigate_drain_early_locked()
	rem_req2 := investigate_ui.run_req
	ready2 := investigate_ui.done_ready
	early_len := len(investigate_ui.early)
	sync.unlock(&investigate_ui.mu)
	testing.expect_value(t, rem_req2, u64(0))
	testing.expect_value(t, early_len, 0)
	testing.expect(t, ready2, "early buffered event for brand-new pending request must be applied when drained")
	testing.expect(t, investigate_tick(), "tick must process early-drained run")
	testing.expect(t, toast.err && strings.contains(toast.text, "early completion error"), fmt.tprintf("expected early error toast, got %q", toast.text))
}

@(test)
palette_problem_results_sorted_by_score_and_order :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer inv_test_reset()

	inv_test_reset()
	sync.lock(&investigate_ui.mu)
	investigate_ui.list_req = 7901
	sync.unlock(&investigate_ui.mu)

	// Row 0 matches "build" only weakly inside detail; Row 1 & Row 2 are strong exact-prefix title matches (same score -> tie-break by order).
	payload := `{"problems":[` +
		`{"id":"prob_weak_000000000001","detector":"xbuild_detail","title":"Unrelated crash","trend":"up","count":2,"sessions":1},` +
		`{"id":"prob_strong_00000002","detector":"recurring_failure","title":"Build error alpha","trend":"up","count":5,"sessions":2},` +
		`{"id":"prob_strong_00000003","detector":"recurring_failure","title":"Build error beta","trend":"flat","count":3,"sessions":2}` +
		`]}`
	investigate_on_event(core.Finished_Event{request_id = 7901, result = core.Result{ok = true, data = payload}, private = true})

	// Empty query preserves original order.
	all := problem_palette_results("")
	testing.expect_value(t, len(all), 3)
	testing.expect_value(t, all[0].session, "prob_weak_000000000001")
	testing.expect_value(t, all[1].session, "prob_strong_00000002")
	testing.expect_value(t, all[2].session, "prob_strong_00000003")

	// Non-empty query sorts by (score desc, order asc): strong title matches first in original order, weak detail match last.
	ranked := problem_palette_results("build")
	testing.expect_value(t, len(ranked), 3)
	testing.expect_value(t, ranked[0].session, "prob_strong_00000002")
	testing.expect_value(t, ranked[1].session, "prob_strong_00000003")
	testing.expect_value(t, ranked[2].session, "prob_weak_000000000001")
}
