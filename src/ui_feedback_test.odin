package main

// User feedback, safe confirmations, async progress/detachment, notification reply drafts,
// Setup validation, Job Sheet discard, and the Antigravity Settings card:
//   1. Read-only structural invariants (fb_check_invariants) checked after transitions & teardown
//   2. Confirm bar focus & keyboard arbitration matrix (all callers x overlays x keys/mouse)
//   3. Security toasts, account removal confirmation matrix, ui_do_checked, and ui_run pending timeout
//   4. Job_Run_Now disabled/limit matrix, duplicate job ID row lookup, and Job Sheet discard/hit-test
//   5. Detached Settings edits, atlas_memory_rebuild, Usage Refresh progress, and Atlas timeout matrix
//   6. Notification reply refusal/draft/overlay matrix, Setup retry/validation, and Antigravity card

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// ---- Composable LIFO fixture, structural invariants & wire helpers ----

@(private = "file")
fb_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	checked_ops_clear(abandon = false)
	settings_page_async_clear(abandon = false)
	usage_page_async_clear(abandon = false)
	_ = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	core.platform = {quit = proc() {}, notify = proc(title, body: string) {}}
	app.window_active = true
	app.key_taken = false
	app.key_in_widget = false
	ui_hover = nil
	toast_clear()
	confirm_bar_reset()
	notification_replies_reset()
	if action_item_open() do action_item_close(save_draft = false)
	action_item_clear_drafts()
	if picker_open() do picker_close(cancelled = true)
	if menu.open do menu_close()
	job_sheet.open = false
	job_sheet.discard, job_sheet.reload_armed, job_sheet.open_armed, job_sheet.stale = false, false, false, false
	settings_page_off()
	usage_page_off()
	deck.on = false
}

@(private = "file")
fb_setup :: proc(t: ^testing.T) -> runtime.Allocator {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	context.allocator = heap
	fb_reset()
	testing.cleanup(t, proc(_: rawptr) {fb_reset()}, nil)
	fb_check_invariants(t, "setup")
	for h in ([2]core.Harness{.Claude, .Codex}) {
		for a in core.claude_accounts(h) do testing.expectf(t, !strings.contains(a.dir, "/fb-acct") && !strings.contains(a.dir, "/fb-setup-agy"), "leaked temp %v account dir: %q", h, a.dir)
	}
	for a in core.agy_accounts() do testing.expectf(t, !strings.contains(a.dir, "/fb-acct") && !strings.contains(a.dir, "/fb-setup-agy"), "leaked temp Agy account dir: %q", a.dir)
	return heap
}

@(private = "file")
fb_check_invariants :: proc(t: ^testing.T, where_: string, loc := #caller_location) {
	n := len(state.pending_confirmations)
	if n == 0 {
		testing.expectf(t, !confirm_bar_is_focused(), "%s: focused with no pending confirmations", where_, loc = loc)
		testing.expectf(t, !action_ok("confirm_pending") && !action_ok("cancel_pending"), "%s: confirm palette actions enabled while empty", where_, loc = loc)
		testing.expectf(t, confirm_queue_text() == "", "%s: non-empty queue text while empty", where_, loc = loc)
	} else if n == 1 {
		testing.expectf(t, confirm_queue_text() == "", "%s: queue text shown for single confirmation", where_, loc = loc)
	} else {
		testing.expectf(t, confirm_queue_text() == fmt.tprintf("1 of %d", n), "%s: queue text mismatch", where_, loc = loc)
	}
	if !job_sheet_open() {
		testing.expectf(t, !job_sheet.discard, "%s: job_sheet.discard set while closed", where_, loc = loc)
	}
}

@(private = "file")
fb_key :: proc(code: sapp.Keycode, mods: u32 = 0, repeat := false) -> sapp.Event {
	return sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods, key_repeat = repeat}
}

@(private = "file")
fb_read_cmd_id :: proc(sock: ^cw.Sock_Transport, needle: string) -> string {
	for _ in 0 ..< 16 {
		f, err := cw.sock_recv(sock, context.temp_allocator)
		if err != .None {
			if !cw.sock_wait(sock, 20) do break
			f, err = cw.sock_recv(sock, context.temp_allocator)
			if err != .None do break
		}
		msg := string(f.payload)
		if strings.contains(msg, needle) {
			if id := core.json_path(msg, "id"); id != "" do return strings.clone(id, context.temp_allocator)
			break
		}
	}
	return ""
}

@(private = "file")
fb_reply :: proc(sock: ^cw.Sock_Transport, payload: string) {
	_ = cw.sock_send(sock, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(sock)
	client_io(20)
}

@(private = "file")
fb_has_text :: proc(cmds: ^clay.ClayArray(clay.RenderCommand), needle: string) -> bool {
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(cmds, i)
		if rc.commandType == .Text && string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]) == needle do return true
	}
	return false
}

// 1. Confirm bar focus & keyboard arbitration matrix across callers, overlays, queue handoff & defocus.
@(test)
feedback_confirm_bar_focus_state_machine :: proc(t: ^testing.T) {
	context.allocator = fb_setup(t)
	if !testing.expect(t, audit_ui(), "fonts") do return
	ev_ent, ev_esc := fb_key(.ENTER), fb_key(.ESCAPE)

	s_term := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone("/tmp")}
	append(&s_term.tabs, core.Tab{id = 100, kind = core.Shell_Tab{}, title = strings.clone("shell"), status = .Running})
	append(&state.open_sessions, s_term)
	state.current_session = 10

	// (a) Caller x armed focus arbitration matrix with paired sometimes witnesses.
	Caller_Case :: struct {
		name:       string,
		caller:     core.Caller,
		arm:        bool,
		want_focus: bool,
	}
	Focus_Witness :: enum { Unfocused_NonLocal, Unfocused_Web, Unfocused_Unarmed_UI, Focused_Armed_UI }
	fw: bit_set[Focus_Witness]
	for cc in ([?]Caller_Case{
		{"panel", {kind = .Panel, tab_id = 100}, false, false},
		{"control", {kind = .Control}, false, false},
		{"web", {kind = .UI, web = true}, true, false},
		{"unarmed_ui", {kind = .UI}, false, false},
		{"armed_ui", {kind = .UI}, true, true},
	}) {
		clear(&state.pending_confirmations)
		confirm_bar_reset()
		if cc.arm do confirm_bar_note_local_dispatch()
		append(&state.pending_confirmations, core.Pending_Confirmation{
			token = strings.clone("tok-m"), summary = strings.clone(cc.name),
			command = core.Close_Tab{tab_id = 100}, caller = cc.caller,
		})
		cmds := ui_layout(1280, 800)
		testing.expectf(t, confirm_bar_is_focused() == cc.want_focus, "%s: focused=%v want %v", cc.name, confirm_bar_is_focused(), cc.want_focus)
		testing.expectf(t, fb_has_text(&cmds, "Enter") == cc.want_focus && fb_has_text(&cmds, "Esc") == cc.want_focus, "%s: key hints match focus", cc.name)
		if !cc.want_focus {
			testing.expectf(t, !confirm_bar_key(&ev_ent) && !confirm_bar_key(&ev_esc), "%s: keys fall through", cc.name)
			testing.expect(t, action_ok("confirm_pending") && action_ok("cancel_pending"), "palette actions work while unfocused")
			if cc.caller.kind != .UI do fw += {.Unfocused_NonLocal}
			else if cc.caller.web do fw += {.Unfocused_Web}
			else do fw += {.Unfocused_Unarmed_UI}
		} else {
			fw += {.Focused_Armed_UI}
		}
		fb_check_invariants(t, cc.name)
	}
	for w in Focus_Witness do testing.expectf(t, w in fw, "focus witness %v reached", w)
	clear(&state.pending_confirmations); confirm_bar_reset()

	// (b) Queue handoff: armed UI head + queued agent prompt -> Enter confirms #1, never passes focus to #2.
	confirm_bar_note_local_dispatch()
	r1 := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude}, {kind = .UI})
	testing.expect_value(t, r1.error, "needs_confirmation")
	append(&state.pending_confirmations, core.Pending_Confirmation{
		token = strings.clone("tok-agent-q"), summary = strings.clone("Queued agent"),
		command = core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, caller = {kind = .Panel, tab_id = 100},
	})
	fb_check_invariants(t, "queue-2")
	_ = ui_layout(1280, 800)
	testing.expect(t, confirm_bar_is_focused() && clay.GetElementData(clay.ID("confirm_count")).found, "armed head + 1 of 2 pill")
	ev_rep, ev_shift := fb_key(.ENTER, repeat = true), fb_key(.LEFT_SHIFT)
	testing.expect(t, !confirm_bar_key(&ev_rep) && confirm_bar_is_focused(), "repeat ignored & keeps focus")
	testing.expect(t, !confirm_bar_key(&ev_shift) && confirm_bar_is_focused(), "modifier ignored & keeps focus")
	testing.expect(t, confirm_bar_key(&ev_ent), "Enter confirms UI head")
	core.inbox_drain()
	testing.expect(t, state.settings.claude_skip_permissions && len(state.pending_confirmations) == 1, "head confirmed")
	_ = ui_layout(1280, 800); bar_layout_done()
	testing.expect(t, !confirm_bar_is_focused() && !confirm_bar_key(&ev_ent) && !confirm_bar_key(&ev_esc), "focus never passes to queued agent prompt")
	bar_clicked = {}; action_run("cancel_pending"); core.inbox_drain()
	clear(&state.pending_confirmations); confirm_bar_sync_focus()

	// (c) Armed UI prompt: immediate Esc cancels; typing 'a', click outside, focus_widget & picker defocus/block.
	confirm_bar_note_local_dispatch()
	_ = core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, {kind = .UI})
	confirm_bar_sync_focus()
	testing.expect(t, confirm_bar_is_focused() && confirm_bar_key(&ev_esc), "Esc cancels armed UI prompt")
	core.inbox_drain()
	testing.expect(t, !state.settings.codex_full_access && len(state.pending_confirmations) == 0, "Esc cancelled")

	confirm_bar_note_local_dispatch()
	_ = core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, {kind = .UI})
	_ = ui_layout(1280, 800)
	ev_a := fb_key(.A)
	testing.expect(t, !confirm_bar_key(&ev_a) && !confirm_bar_is_focused() && !confirm_bar_key(&ev_ent) && !confirm_bar_key(&ev_esc), "typing defocuses")
	confirm_bar_focus_head(); testing.expect(t, confirm_bar_is_focused())
	ev_out := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = 640, mouse_y = 500}
	confirm_bar_mouse_down(&ev_out)
	testing.expect(t, !confirm_bar_is_focused() && !confirm_bar_key(&ev_ent), "click outside defocuses")
	confirm_bar_focus_head(); state.focus_widget = "rename_project"
	testing.expect(t, !confirm_bar_key(&ev_esc), "text field blocks confirm_bar_key")
	state.focus_widget = ""
	confirm_bar_focus_head()
	picker_open_with({mode = .Single, kind = .Job_Owner, anchor = {100, 100, 100, 24}}, []Picker_Option{{id = "a", label = "A"}})
	testing.expect(t, overlay_active() && !confirm_bar_key(&ev_esc), "picker blocks confirm_bar_key")
	picker_close(cancelled = true)
	testing.expect(t, !confirm_bar_is_focused(), "closing picker never re-arms")
	cancel_pending(state.pending_confirmations[0].token); core.inbox_drain()
	fb_check_invariants(t, "confirm-end")
}

// 2. Non-optimistic security toasts, ui_do_checked (refusal & done_on_pending), ui_run pending
//    timeout propagation, and Claude/Codex/Antigravity account removal confirmation matrix.
@(test)
feedback_security_toasts_account_confirm_and_checked_ops :: proc(t: ^testing.T) {
	context.allocator = fb_setup(t)
	ui := core.Caller{kind = .UI}

	// (a) Security toggles: never toast optimistically on needs_confirmation or cancel; toast done on confirm & off.
	Sec_Case :: struct {
		action:   string,
		on_msg:   string,
		off_msg:  string,
		get_flag: proc() -> bool,
	}
	for sc in ([?]Sec_Case{
		{"claude_skip_permissions", "Skip permissions on", "Skip permissions off", proc() -> bool {return state.settings.claude_skip_permissions}},
		{"codex_full_access", "Codex full access on", "Codex full access off", proc() -> bool {return state.settings.codex_full_access}},
	}) {
		toast_clear()
		action_run(sc.action); core.inbox_drain()
		testing.expectf(t, !sc.get_flag() && len(state.pending_confirmations) == 1 && toast.text == "", "%s: no optimistic toast", sc.action)
		cancel_pending(state.pending_confirmations[0].token); core.inbox_drain()
		testing.expectf(t, !sc.get_flag() && len(state.pending_confirmations) == 0 && toast.text == "", "%s: cancel leaves off & quiet", sc.action)
		action_run(sc.action); core.inbox_drain()
		confirm_pending(state.pending_confirmations[0].token); core.inbox_drain()
		testing.expectf(t, sc.get_flag() && !toast.err && toast.text == sc.on_msg, "%s: confirmed toast %q", sc.action, toast.text)
		toast_clear(); action_run(sc.action); core.inbox_drain()
		testing.expectf(t, !sc.get_flag() && !toast.err && toast.text == sc.off_msg, "%s: off without confirm %q", sc.action, toast.text)
	}

	// In-process ui_do_checked failure toasts error, never done.
	toast_clear()
	ui_do_checked(core.Job_Run_Now{job = "nonexistent-job"}, "Run now", done = "Started job")
	core.inbox_drain()
	testing.expect(t, toast.err && strings.contains(toast.text, "Run now:") && !strings.contains(toast.text, "Started job"), toast.text)

	// (b) Separate-core ui_do_checked done_on_pending + ui_run/setup_run timeout propagation.
	{
		fc: Tk_Fake_Client
		tk_fake_client(t, &fc)
		defer { checked_ops_clear(abandon = false); tk_fake_client_done(&fc) }

		toast_clear()
		ui_do_checked(core.Pi_Prompt{tab_id = 1, text = "review"}, "Ask pi to review", done = "Sent to pi for review", done_on_pending = true)
		rid1 := fb_read_cmd_id(&fc.core, `"pi_prompt"`)
		fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"pending":true}}}}`, rid1))
		testing.expect(t, checked_ops_tick() && !toast.err && toast.text == "Sent to pi for review", toast.text)

		toast_clear()
		ui_do_checked(core.Pi_Prompt{tab_id = 1, text = "review"}, "Ask pi to review", done = "Sent to pi for review", done_on_pending = true)
		rid2 := fb_read_cmd_id(&fc.core, `"pi_prompt"`)
		fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"pi is not running"}}}}`, rid2))
		testing.expect(t, checked_ops_tick() && toast.err && strings.contains(toast.text, "pi is not running"), toast.text)

		r_pend := ui_run(core.Rename_Claude_Account{account = "a", label = "b", harness = .Claude})
		testing.expect(t, r_pend.pending, "ui_run preserves pending=true on timeout")
		ok_s, err_s := setup_run(core.Rename_Claude_Account{account = "a", label = "b", harness = .Claude}, "fallback")
		testing.expect(t, !ok_s && strings.contains(err_s, "Timed out"), err_s)
	}

	// (c) Account removal confirm-gating across Claude, Codex, and Antigravity.
	base := core.tk_dir(t, "fb-acct")
	home := fmt.tprintf("%s/home", base)
	cl_work, cx_work, ag_work := fmt.tprintf("%s/.claude-work", home), fmt.tprintf("%s/.codex-work", home), fmt.tprintf("%s/.gemini-work", home)
	os.make_directory_all(cl_work); os.make_directory_all(cx_work); os.make_directory_all(fmt.tprintf("%s/antigravity-acp", ag_work))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", cl_work), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/auth.json", cx_work), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-acp/installation_id", ag_work), transmute([]u8)string("id"))
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		core.claude_accounts_refresh()
		core.agy_accounts_refresh()
	}, nil)
	core.tk_env(t, "HOME", home); core.tk_env_unset(t, "CLAUDE_CONFIG_DIR"); core.tk_env_unset(t, "CODEX_HOME")
	core.tk_home(t, fmt.tprintf("%s/data", base)); os.make_directory_all(core.home_root)
	core.claude_accounts_refresh(); core.agy_accounts_refresh()

	// Default accounts refused immediately without parking confirmation.
	for cmd in ([2]core.Command{core.Remove_Claude_Account{account = "Claude", harness = .Claude, ask = true}, core.Remove_Antigravity_Account{account = "default", ask = true}}) {
		r := core.run_command(cmd, ui)
		testing.expectf(t, !r.ok && r.error != "needs_confirmation" && len(state.pending_confirmations) == 0, "default account refused directly: %s", r.error)
	}
	// Non-default Claude: ask -> cancel keeps -> ask -> confirm removes.
	r_cl := core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Claude, ask = true}, ui)
	testing.expect(t, r_cl.error == "needs_confirmation" && strings.contains(r_cl.confirm_summary, "Work"), r_cl.confirm_summary)
	cancel_pending(r_cl.confirm_token); core.inbox_drain()
	has_cl := false; for a in core.claude_accounts(.Claude) do if a.dir == cl_work do has_cl = true
	testing.expect(t, has_cl, "Claude Work kept after cancel")
	r_cl2 := core.run_command(core.Remove_Claude_Account{account = cl_work, harness = .Claude, ask = true}, ui)
	confirm_pending(r_cl2.confirm_token); core.inbox_drain()
	has_cl = false; for a in core.claude_accounts(.Claude) do if a.dir == cl_work do has_cl = true
	testing.expect(t, !has_cl, "Claude Work removed on confirm")

	// Non-default Codex & Antigravity: ask -> confirm removes.
	testing.expect(t, core.run_command(core.Add_Claude_Account{dir = cx_work, label = "Work", harness = .Codex}, ui).ok)
	r_cx := core.run_command(core.Remove_Claude_Account{account = cx_work, harness = .Codex, ask = true}, ui)
	testing.expect_value(t, r_cx.error, "needs_confirmation")
	confirm_pending(r_cx.confirm_token); core.inbox_drain()
	has_cx := false; for a in core.claude_accounts(.Codex) do if a.dir == cx_work do has_cx = true
	testing.expect(t, !has_cx, "Codex Work removed")

	r_ag := core.run_command(core.Remove_Antigravity_Account{account = "Work", ask = true}, ui)
	testing.expect_value(t, r_ag.error, "needs_confirmation")
	confirm_pending(r_ag.confirm_token); core.inbox_drain()
	has_ag := false; for a in core.agy_accounts() do if a.dir == ag_work do has_ag = true
	testing.expect(t, !has_ag, "Antigravity Work removed")
}

// 3. Job_Run_Now disabled/spending-limit matrix, duplicate job ID row-index lookup, and Job Sheet
//    dirty Esc/Discard state machine + open_armed zero Clay duplicate-ID hit-testing.
@(test)
feedback_jobs_run_now_sheet_discard_and_duplicate_id :: proc(t: ^testing.T) {
	context.allocator = fb_setup(t)
	if !testing.expect(t, audit_ui(), "fonts") do return
	ui := core.Caller{kind = .UI}
	base := core.tk_dir(t, "fb-jobs")

	// (a) Job_Run_Now state matrix: enabled, paused, running, spend limit (+ raise + Jobs_Sync), slot full, refusal toast.
	row := core.Job_Row{id = "j1", name = "Morning check", enabled = true}
	ok, why := job_run_now_state(row)
	testing.expect(t, ok && why == "", "enabled by default")
	state.settings.jobs_paused = true
	ok, why = job_run_now_state(row); testing.expect(t, !ok && strings.contains(why, "paused"), why)
	state.settings.jobs_paused = false
	row.running = true
	ok, why = job_run_now_state(row); testing.expect(t, !ok && strings.contains(why, "running"), why)
	row.running = false

	run_dir := fmt.tprintf("%s/jobs/j1/runs/r1", base)
	os.make_directory_all(run_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/meta.json", run_dir), transmute([]u8)fmt.tprintf(`{{"ended":%d,"cost":2.5}}`, core.jobs_now()))
	core.tk_home(t, base); core.jobs_reset()
	defer core.jobs_reset()
	testing.expect(t, core.run_command(core.Set_Job_Limits{day = 1.0}, ui).ok && state.jobs_limit_reached, "spend limit reached")
	ok, why = job_run_now_state(row); testing.expect(t, !ok && strings.contains(why, "spending limit"), why)
	testing.expect(t, core.run_command(core.Set_Job_Limits{day = 5.0}, ui).ok && !state.jobs_limit_reached, "limit raised")
	ok, why = job_run_now_state(row); testing.expect(t, ok && why == "", why)
	core.jobs_reset(); state.settings.job_limits.day = 1.0; state.jobs_limit_reached = false
	_ = core.run_command(core.Jobs_Sync{})
	testing.expect(t, state.jobs_limit_reached, "Jobs_Sync recomputed limit")
	state.settings.job_limits.day = 0; state.jobs_limit_reached = false

	state.settings.job_limits.concurrency = 1
	append(&state.jobs, core.Job_Row{id = "j-other", name = "Other", running = true})
	ok, why = job_run_now_state(row); testing.expect(t, !ok && strings.contains(why, "slot"), why)
	clear(&state.jobs); state.settings.job_limits.concurrency = 0
	toast_clear(); ui_do_checked(core.Job_Run_Now{job = "missing-job"}, "Run now"); core.inbox_drain()
	testing.expect(t, toast.err && strings.contains(toast.text, "Run now:") && strings.contains(toast.text, "no such job"), toast.text)

	// (b) Duplicate job ID row-index lookup in Jobs sidebar (.Row & expanded .Button Run_Now tooltips).
	append(&state.jobs, core.Job_Row{id = "dup", name = "Good dup", enabled = true}, core.Job_Row{id = "dup", name = "Broken dup", enabled = true, err = "duplicate job id"})
	state.settings.folders[.Jobs] = "/tmp"; state.layout.left_open = true; state.layout.left_tab = .Jobs
	_ = ui_layout(1280, 800)
	sb_row_tip, _ := jobs_tip(Hit_Jobs{what = .Row, index = 1})
	testing.expect(t, strings.contains(sb_row_tip, "Broken dup"), sb_row_tip)
	state.jobs[0].running = true; state.jobs[1].err = ""
	jobs_click(Hit_Jobs{what = .Row, index = 0}); _ = ui_layout(1280, 800)
	if btn_idx := jobs_run_now_button_for_row(1); testing.expect(t, btn_idx >= 0, "Run_Now button for row 1") {
		tip, _ := jobs_tip(Hit_Jobs{what = .Button, index = btn_idx})
		testing.expect_value(t, tip, "Run it now")
	}
	jobs_click(Hit_Jobs{what = .Row, index = 0}); state.settings.folders[.Jobs] = ""; clear(&state.jobs)

	// (c) Job Sheet dirty Esc -> Discard -> second Esc keeps edits -> Esc+Enter discards; open_armed hit-test.
	os.make_directory_all(fmt.tprintf("%s/jobs", base))
	state.settings.home_dir = strings.clone(base)
	testing.expect(t, core.run_command(core.Job_Sheet{open = true}, ui).ok && job_sheet_open(), "job sheet opened")
	tf_set(&job_sheet.fields[.Name], "Important unsaved job")
	tf_set(&job_sheet.fields[sheet_step_field(0)], "Keep this prompt safe")
	ev_esc, ev_ent := fb_key(.ESCAPE), fb_key(.ENTER)
	testing.expect(t, job_sheet_event(&ev_esc) && job_sheet_open() && job_sheet.discard, "first Esc opens discard")
	esc2_ok := job_sheet_event(&ev_esc)
	core.inbox_drain()
	testing.expect(t, esc2_ok && job_sheet_open() && !job_sheet.discard && tf_text(&job_sheet.fields[.Name]) == "Important unsaved job" && tf_text(&job_sheet.fields[sheet_step_field(0)]) == "Keep this prompt safe", "second Esc keeps edits")
	// open_armed = true with existing job path -> zero Clay duplicate-ID errors & distinct hit-testing.
	delete(job_sheet.path); job_sheet.path = strings.clone(fmt.tprintf("%s/jobs/existing.md", base))
	job_sheet.open_armed = true
	errs0 := ui_error_count; _ = ui_layout(1280, 800)
	testing.expect_value(t, ui_error_count, errs0)
	hb, fb := clay.GetElementData(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Open_Editor))), clay.GetElementData(clay.ID("jsfoot_confirm"))
	testing.expect(t, hb.found && fb.found && hb.boundingBox.y != fb.boundingBox.y, "distinct header/footer buttons")
	testing.expect_value(t, chrome_hit({hb.boundingBox.x + hb.boundingBox.width / 2, hb.boundingBox.y + hb.boundingBox.height / 2}), Hit(Hit_Job_Sheet{what = .Open_Editor}))
	testing.expect_value(t, chrome_hit({fb.boundingBox.x + fb.boundingBox.width / 2, fb.boundingBox.y + fb.boundingBox.height / 2}), Hit(Hit_Job_Sheet{what = .Confirm_Prompt}))
	job_sheet.open_armed = false

	job_sheet.focus = sheet_step_field(0)
	testing.expect(t, job_sheet_event(&ev_esc) && job_sheet.discard, "Esc reopens discard from multiline Prompt")
	testing.expect(t, job_sheet_event(&ev_ent))
	core.inbox_drain()
	testing.expect(t, !job_sheet_open(), "Enter confirms discard & closes sheet")
	fb_check_invariants(t, "jobs-sheet-end")
}

// 4. Separate-core async feedback: detached Settings edits (4 outcomes), atlas_memory_rebuild
//    indexing guard & non-optimistic toasts, Usage Refresh progress, and Atlas timeout matrix.
@(test)
feedback_async_detached_edits_memory_rebuild_usage_and_atlas_timeouts :: proc(t: ^testing.T) {
	context.allocator = fb_setup(t)
	if !testing.expect(t, audit_ui(), "fonts") do return
	heap := runtime.heap_allocator()
	saved_atlas := atlas_page
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer {
		atlas_page_cleanup(); atlas_page = saved_atlas
		settings_page_async_clear(abandon = false)
		usage_page_async_clear(abandon = false)
		checked_ops_clear(abandon = false)
		tk_fake_client_done(&fc)
	}

	// (a) Settings sp_edit_end detaches instead of abandoning; Esc blocked while saving; 4 detached outcomes.
	spage.on = true; state.focus_widget = "settings_page"
	sp_edit_begin(.Add_Machine, core.MACHINE_ADD_ROW, "user@example.com"); sp_edit_commit()
	req_err := strings.clone(spage.edit.op.req_id, context.temp_allocator)
	ev_esc := fb_key(.ESCAPE)
	testing.expect(t, settings_page_key(&ev_esc) && spage.edit.op.active && spage.edit.kind == .Add_Machine, "Esc blocked while saving")
	sp_edit_end()
	testing.expect(t, spage.edit.kind == .None && !(req_err in client.abandoned) && len(spage.detached_edits) == 1, "detached without abandoning")
	toast_clear(); fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"host unreachable"}}}}`, req_err))
	testing.expect(t, settings_page_tick() && len(spage.detached_edits) == 0 && toast.err && toast.text == "host unreachable", toast.text)

	// Detached needs_confirmation -> quiet; .New_File after session switch & Deck switch -> "Created <file>".
	Det_Case :: struct { file: string, reply: string, cur_sess: u64, on_deck: bool, want_toast: string }
	for dc in ([?]Det_Case{
		{"notes.md", `{"ok":false,"error":"needs_confirmation"}`, 0, false, ""},
		{"report.md", `{"ok":true}`, 42, false, "Created report.md"},
		{"note.md", `{"ok":true}`, 0, true, "Created note.md"},
	}) {
		spage.on = true; deck.on = false; state.focus_widget = "settings_page"; state.current_session = 0
		sp_edit_begin(.New_File, "/tmp", dc.file); sp_edit_commit()
		rid := strings.clone(spage.edit.op.req_id, context.temp_allocator)
		state.current_session = dc.cur_sess
		sp_edit_end()
		if dc.on_deck { spage.on = false; deck.on = true }
		toast_clear(); fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":%s}}`, rid, dc.reply))
		testing.expectf(t, settings_page_tick() && !toast.err && toast.text == dc.want_toast, "%s: toast=%q want %q", dc.file, toast.text, dc.want_toast)
	}
	deck.on = false; spage.on = false; state.current_session = 0

	// (b) atlas_memory_rebuild indexing guard + non-optimistic refusal/ok toasts.
	atlas_page = {}
	state.memory_indexing = true; toast_clear(); atlas_memory_rebuild(); core.inbox_drain()
	testing.expect_value(t, toast.text, "")
	state.memory_indexing = false

	for tc in ([2]struct{ reply: string, want_err: bool, want_sub: string }{
		{`{"ok":false,"error":"index locked"}`, true, "index locked"},
		{`{"ok":true}`, false, "Rebuilding memory index in background…"},
	}) {
		toast_clear(); atlas_memory_rebuild()
		testing.expect_value(t, toast.text, "") // never optimistic before reply
		rid := fb_read_cmd_id(&fc.core, `"memory_rebuild"`)
		testing.expect(t, rid != "", "sent memory_rebuild")
		fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":%s}}`, rid, tc.reply))
		_ = atlas_page_tick()
		testing.expectf(t, toast.err == tc.want_err && strings.contains(toast.text, tc.want_sub), "rebuild toast=%q", toast.text)
	}

	// (c) Usage page Refresh progress state: "Refreshing…" -> stays after ok -> clears on snapshot update.
	state.usage = []core.Usage_Account{{key = "codex:/tmp/cx", source = .Codex, home = "/tmp/cx", label = "Codex", status = .Ok, read_at = 1000}}
	usage_page_open(); testing.expect(t, usage_page_shown() && !upage.refreshing)
	usage_page_click(UP_HIT_REFRESH); testing.expect(t, upage.refreshing)
	ucmds := ui_layout(1280, 800)
	testing.expect(t, fb_has_text(&ucmds, "Refreshing…"), "button shows Refreshing…")
	urid := fb_read_cmd_id(&fc.core, `"refresh_usage"`)
	fb_reply(&fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, urid))
	_ = usage_page_tick(); testing.expect(t, upage.refreshing, "stays refreshing until snapshot updates")
	state.usage[0].read_at = 2000
	testing.expect(t, usage_page_tick() && !upage.refreshing, "cleared on snapshot update")
	usage_page_off()

	// (d) Atlas preview vs confirm/skill-adopt/restore timeout matrix.
	s_home := core.Open_Session{id = 90, home = true, cwd = strings.clone("/tmp")}
	append(&state.open_sessions, s_home); state.current_session = 90
	past := time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))

	atlas_inst_adopt_preview("/tmp/AGENTS.md", "global")
	atlas_page.ops[0].async.sent_at = past; toast_clear()
	testing.expect(t, atlas_page_tick() && toast.err && toast.text == "Timed out loading preview", toast.text)

	atlas_drawer_set(Atlas_Drawer_Inst_Adopt{}); atlas_inst_adopt_confirm()
	atlas_page.ops[0].async.sent_at = past; toast_clear()
	testing.expect(t, atlas_page_tick() && atlas_page.drawer == nil && !toast.err && toast.text == "Still running in the background — refreshing", toast.text)

	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{}); atlas_skill_adopt_confirm()
	atlas_page.ops[0].async.sent_at = past; toast_clear()
	testing.expect(t, atlas_page_tick() && atlas_page.drawer == nil && !toast.err && toast.text == "Still running in the background — refreshing", toast.text)

	atlas_drawer_set(Atlas_Drawer_Adopt_Restore{})
	atlas_page.adopt_restore_async = {active = true, req_id = strings.clone("req-rest-1", heap), sock = rawptr(client.sock), sent_at = past}
	toast_clear()
	testing.expect(t, atlas_page_tick() && atlas_page.drawer == nil && !toast.err && toast.text == "Still running in the background — refreshing", toast.text)
}

// 5. Notification reply refusal/draft/overlay matrix, Setup duplicate-label & retry/remove-before-rename,
//    and macOS Settings › Harnesses & Accounts Antigravity card & search.
@(test)
feedback_notification_reply_drafts_setup_validation_and_agy_card :: proc(t: ^testing.T) {
	context.allocator = fb_setup(t)
	if !testing.expect(t, audit_ui(), "fonts") do return

	// (a) Notification reply matrix: closed session, closed tab, exited tab, missing item, already
	//     answered, stale rev w/ empty & non-empty open overlay, core refusal, and finish cleanup.
	s := core.Open_Session{id = 80, project_id = 1, pi_session_id = strings.clone("s80"), cwd = strings.clone("/tmp")}
	tab := core.Tab{id = 800, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Exited}
	append(&tab.action_items, core.Action_Item{id = strings.clone("ai-1"), title = strings.clone("Approve deploy?"), mode = .Open, allow_free_text = true, status = .Open, rev = 2})
	append(&s.tabs, tab); append(&state.open_sessions, s); state.current_session = 80

	Notif_Case :: struct {
		name:       string,
		tab_status: core.Tab_Status,
		item_stat:  core.Action_Item_Status,
		resp:       Notification_Response,
		want_toast: string,
		want_draft: string,
	}
	for nc in ([?]Notif_Case{
		{"closed_session_click", .Exited, .Open, {session_id = 99999, tab_id = 99999, kind = "waiting", action = .Default}, "That session is closed", ""},
		{"closed_session_reply", .Exited, .Open, {session_id = 99999, tab_id = 99999, action_item_id = "ai-1", action_item_rev = 1, action = .Reply, user_text = "Hi"}, "Reply not sent: that session is closed", ""},
		{"exited_tab_open_item", .Exited, .Open, {session_id = 80, tab_id = 800, action_item_id = "ai-1", action_item_rev = 2, action = .Reply, user_text = "Ship off"}, "Reply not sent: that tab exited", "Ship off"},
		{"missing_on_exited", .Exited, .Open, {session_id = 80, tab_id = 800, action_item_id = "missing", action_item_rev = 1, action = .Reply, user_text = "Drop"}, "Reply not sent: this question is no longer open", ""},
		{"closed_tab", .Running, .Open, {session_id = 80, tab_id = 9999, action_item_id = "missing", action_item_rev = 1, action = .Reply, user_text = "Hi"}, "Reply not sent: that tab is closed", ""},
		{"missing_on_running", .Running, .Open, {session_id = 80, tab_id = 800, action_item_id = "gone", action_item_rev = 1, action = .Reply, user_text = "Hi"}, "Reply not sent: this question is no longer open", ""},
		{"already_answered", .Running, .Answered_Pending, {session_id = 80, tab_id = 800, action_item_id = "ai-1", action_item_rev = 2, action = .Reply, user_text = "Late"}, "Reply not sent: this question was already answered", "Late"},
	}) {
		action_item_clear_drafts()
		state.open_sessions[0].tabs[0].status = nc.tab_status
		state.open_sessions[0].tabs[0].action_items[0].status = nc.item_stat
		toast_clear()
		testing.expectf(t, !notification_response_handle(nc.resp), "%s: returned false", nc.name)
		testing.expectf(t, toast.err && toast.text == nc.want_toast, "%s: toast=%q want %q", nc.name, toast.text, nc.want_toast)
		if nc.resp.action_item_id != "" {
			testing.expectf(t, action_item_draft_text(nc.resp.tab_id, nc.resp.action_item_id) == nc.want_draft, "%s: draft=%q want %q", nc.name, action_item_draft_text(nc.resp.tab_id, nc.resp.action_item_id), nc.want_draft)
		}
	}

	// Open overlay draft sync: empty overlay adopts banner text (anchor==cursor); non-empty overlay preserves its text.
	action_item_clear_drafts()
	state.open_sessions[0].tabs[0].status = .Running
	state.open_sessions[0].tabs[0].action_items[0].status = .Open
	action_item_open_for(800, "ai-1")
	testing.expect(t, !notification_response_handle({session_id = 80, tab_id = 800, action_item_id = "ai-1", action_item_rev = 1, action = .Reply, user_text = "Draft from notification"}))
	testing.expect(t, tf_text(&action_item_ui.field) == "Draft from notification" && action_item_ui.field.anchor == action_item_ui.field.cursor, "empty overlay synced without select-all")
	tf_insert(&action_item_ui.field, "!"); action_item_close(save_draft = true)
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "Draft from notification!")

	action_item_open_for(800, "ai-1"); tf_set(&action_item_ui.field, "Keep my overlay answer"); action_item_ui.field.anchor = action_item_ui.field.cursor
	testing.expect(t, !notification_response_handle({session_id = 80, tab_id = 800, action_item_id = "ai-1", action_item_rev = 1, action = .Reply, user_text = "Older banner"}))
	testing.expect_value(t, tf_text(&action_item_ui.field), "Keep my overlay answer")
	action_item_close(save_draft = true)
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "Keep my overlay answer")

	// Core refusal preserves draft; finish ok clears draft & toasts "Reply sent".
	toast_clear()
	testing.expect(t, !notification_response_handle({session_id = 80, tab_id = 800, action_item_id = "ai-1", action_item_rev = 2, action = .Reply, user_text = "Saved after refusal"}))
	testing.expect(t, toast.err && strings.contains(toast.text, "Action item reply failed:") && action_item_draft_text(800, "ai-1") == "Saved after refusal", toast.text)
	notification_finish_reply(800, "ai-1", "Final answer", false, true, "")
	testing.expect(t, action_item_draft_text(800, "ai-1") == "" && !toast.err && toast.text == "Reply sent", toast.text)

	// (b) Setup duplicate-label prevention, retry after partial failure, and remove-before-rename + Antigravity card.
	base := core.tk_dir(t, "fb-setup-agy")
	home := fmt.tprintf("%s/home", base)
	work, personal, extra := fmt.tprintf("%s/.claude-work", home), fmt.tprintf("%s/.claude-personal", home), fmt.tprintf("%s/extra-claude", base)
	ag_work, valid_main, invalid_main := fmt.tprintf("%s/.gemini-work", home), fmt.tprintf("%s/main-folder", base), fmt.tprintf("%s/not-a-dir", base)
	for d in ([?]string{work, personal, extra, valid_main, fmt.tprintf("%s/antigravity-acp", ag_work)}) do os.make_directory_all(d)
	for d in ([3]string{work, personal, extra}) do _ = os.write_entire_file(fmt.tprintf("%s/.claude.json", d), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-acp/installation_id", ag_work), transmute([]u8)string("id"))
	_ = os.write_entire_file(invalid_main, transmute([]u8)string("file"))

	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		core.harness_installed_probe[.Agy] = nil
		core.harness_checklist_forget()
		core.claude_accounts_refresh()
		core.agy_accounts_refresh()
	}, nil)
	core.tk_env(t, "HOME", home); core.tk_env_unset(t, "CLAUDE_CONFIG_DIR")
	core.tk_home(t, fmt.tprintf("%s/data", base)); os.make_directory_all(core.home_root)
	core.harness_installed_probe[.Agy] = stand_in_installed
	core.harness_checklist_forget()
	core.agy_accounts_refresh()

	// Duplicate label blocked before apply.
	setup_begin(); testing.expect(t, setup_ui.acct_show && len(setup_ui.accounts) >= 3)
	setup_ui.step = 3
	setup_account_set_label(1, "Shared"); setup_account_set_label(2, "  shared  ")
	testing.expect(t, setup_ui.acct_msg_err && strings.contains(setup_ui.acct_msg, "unique name"), setup_ui.acct_msg)
	setup_accounts_done()
	testing.expect(t, strings.contains(setup_ui.err, "unique name"), setup_ui.err)
	for a in core.claude_accounts(.Claude) do testing.expectf(t, !strings.has_prefix(a.label, "(renaming"), "corrupted label: %q", a.label)

	// Retry Done after invalid main folder (no "already an account") + remove-before-rename same pass.
	setup_begin(); _ = core.run_command(core.Set_Focus{"setup"}, {kind = .UI}); setup_ui.step = 3
	ok_add, _ := setup_account_add(extra); testing.expect(t, ok_add, "added extra")
	setup_ui.step = setup_steps() - 1; setup_ui.main = .Other
	delete(setup_ui.other); setup_ui.other = strings.clone(invalid_main)
	ev_ent := fb_key(.ENTER); _ = setup_event(&ev_ent); core.inbox_drain()
	testing.expect(t, setup_ui.err != "" && !strings.contains(setup_ui.err, "already an account"), setup_ui.err)
	delete(setup_ui.other); setup_ui.other = strings.clone(valid_main)
	_ = setup_event(&ev_ent); core.inbox_drain()
	testing.expect(t, setup_ui.err == "" && !setup_open(), "retry Done succeeded")

	setup_begin(); setup_ui.step = 3
	wi, pi := -1, -1
	for a, i in setup_ui.accounts { if a.dir == work do wi = i; if a.dir == personal do pi = i }
	if testing.expect(t, wi >= 0 && pi >= 0, "Work & Personal found") {
		setup_account_toggle(wi); setup_account_set_label(pi, "Work")
		err_a, applied := setup_accounts_apply()
		testing.expect(t, err_a == "" && applied, "remove-before-rename applied")
		found_ren := false
		for a in core.claude_accounts(.Claude) {
			if a.dir == personal && a.label == "Work" do found_ren = true
			testing.expect(t, a.dir != work, "Work removed")
		}
		testing.expect(t, found_ren, "Personal renamed to Work")
	}
	setup_ui = {}

	// (c) macOS Settings › Harnesses & Accounts Antigravity card & search indexing.
	settings_page_open(.Agents); core.inbox_drain()
	cmds := ui_layout(1280, 3600)
	in_agy, saw_card, saw_status, saw_work := false, false, false, false
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		txt := string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length])
		if txt == "ANTIGRAVITY" { saw_card, in_agy = true, true; continue }
		if in_agy && (txt == "CODEX" || txt == "COPILOT") do in_agy = false
		if !in_agy do continue
		if txt == "Antigravity tabs" do saw_status = true
		if txt == "Work" || strings.has_prefix(txt, "Work ") || strings.contains(txt, ".gemini-work") do saw_work = true
	}
	testing.expectf(t, saw_card && saw_status && saw_work, "ANTIGRAVITY card=%v status=%v work=%v", saw_card, saw_status, saw_work)
	has_work_it, has_add_it := false, false
	for it in spage.items {
		if strings.has_prefix(it.path, core.AGY_ACCOUNT_ROW) && strings.contains(strings.to_lower(it.path, context.temp_allocator), "work") do has_work_it = true
		if strings.has_prefix(it.path, core.AGY_ACCOUNT_ADD_ROW) do has_add_it = true
	}
	testing.expect(t, has_work_it && has_add_it, "Antigravity items in spage.items")
	has_st, has_ac := false, false
	for h in core.settings_search("Antigravity", core.settings_file_rows(), deep = true) {
		if h.setting != nil && h.setting.id == "agy_status" do has_st = true
		if h.setting != nil && h.setting.id == "agy_accounts" do has_ac = true
	}
	testing.expect(t, has_st && has_ac, "agy_status & agy_accounts searchable")
}
