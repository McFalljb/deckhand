package main

// Unit tests for PR 3: Unified User Feedback, Safe Confirmations & Antigravity Settings Visibility.
//
// Covers:
//   1. ui_do_checked / run_action: never toasts `done` optimistically on needs_confirmation or !ok
//      (specifically claude_skip_permissions & codex_full_access); toasts `done` on ok && !pending.
//   2. Job_Run_Now: disabled state & tooltip reason when paused / slot-full / over-limit / running,
//      and error toast on refusal.
//   3. Confirm bar keyboard handling: Enter confirms, Esc cancels when no modal/overlay/text field
//      is active; Esc does NOT cancel while picker/modal/text field has focus; "1 of N" queue badge.
//   4. Remove_Claude_Account (Claude & Codex) and Remove_Antigravity_Account with ask=true:
//      require confirmation via confirm bar, refuse default account immediately without prompting,
//      cancel leaves account untouched, confirm token removes it.
//   5. Setup sheet duplicate-label validation prevents "(renaming N)" corruption and surfaces
//      errors in setup_ui.err.
//   6. Job sheet dirty Esc opens inline Discard prompt; second Esc keeps editing (preserves edits);
//      Enter on Discard prompt discards and closes.
//   7. sp_edit_end while op.active detaches instead of silently dropping the reply (and Cancel/Esc
//      refuses to cancel while saving); settings_page_tick surfaces the final outcome.
//   8. atlas_memory_rebuild does not optimistically toast on refusal and ignores clicks while
//      indexing; adopt .Timed_Out refreshes and shows background message.
//   9. notification_handle_reply toasts and preserves draft on dead/stale tab/item; closed-session
//      notification click toasts "That session is closed".
//  10. macOS Settings › Coding agents renders the "Antigravity" card (agy_status + agy_accounts)
//      and Antigravity is searchable in Settings search.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
fb_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	core.inbox_drain()
	checked_ops_clear(abandon = false)
	settings_page_async_clear(abandon = false)
	usage_page_async_clear(abandon = false)
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true, right_open = true}}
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
fb_key :: proc(code: sapp.Keycode, mods: u32 = 0, repeat := false) -> sapp.Event {
	return sapp.Event{type = .KEY_DOWN, key_code = code, modifiers = mods, key_repeat = repeat}
}

@(private = "file")
fb_read_cmd_id :: proc(sock: ^cw.Sock_Transport, needle: string) -> string {
	for _ in 0 ..< 16 {
		cw.sock_wait(sock, 50)
		f, err := cw.sock_recv(sock, context.temp_allocator)
		if err != .None do break
		msg := string(f.payload)
		if strings.contains(msg, needle) {
			if id := core.json_path(msg, "id"); id != "" {
				return strings.clone(id, context.temp_allocator)
			}
			break
		}
	}
	return ""
}

// 1. No optimistic security toasts on needs_confirmation or !ok; shows `done` on confirmed ok.
@(test)
feedback_no_optimistic_security_toasts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	// Turning ON claude_skip_permissions requires confirmation: MUST NOT toast "Skip permissions on" yet.
	action_run("claude_skip_permissions")
	core.inbox_drain()
	testing.expect(t, !state.settings.claude_skip_permissions, "not enabled before confirm")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, toast.text, "")

	// Cancelling MUST NOT leave any optimistic toast.
	if len(state.pending_confirmations) == 1 {
		cancel_pending(state.pending_confirmations[0].token)
		core.inbox_drain()
	}
	testing.expect(t, !state.settings.claude_skip_permissions, "stays off after cancel")
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect_value(t, toast.text, "")

	// Turning ON again and confirming shows "Skip permissions on" ONLY after confirm succeeds.
	action_run("claude_skip_permissions")
	core.inbox_drain()
	testing.expect_value(t, toast.text, "")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 {
		confirm_pending(state.pending_confirmations[0].token)
		core.inbox_drain()
	}
	testing.expect(t, state.settings.claude_skip_permissions, "enabled after confirm")
	testing.expect_value(t, toast.text, "Skip permissions on")
	testing.expect(t, !toast.err)

	// Turning OFF needs no confirmation and toasts "Skip permissions off" on ok.
	toast_clear()
	action_run("claude_skip_permissions")
	core.inbox_drain()
	testing.expect(t, !state.settings.claude_skip_permissions, "off without confirm")
	testing.expect_value(t, toast.text, "Skip permissions off")
	testing.expect(t, !toast.err)

	// Same check for codex_full_access.
	toast_clear()
	action_run("codex_full_access")
	core.inbox_drain()
	testing.expect(t, !state.settings.codex_full_access, "codex not enabled before confirm")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, toast.text, "")
	if len(state.pending_confirmations) == 1 {
		confirm_pending(state.pending_confirmations[0].token)
		core.inbox_drain()
	}
	testing.expect(t, state.settings.codex_full_access, "codex enabled after confirm")
	testing.expect_value(t, toast.text, "Codex full access on")
	testing.expect(t, !toast.err)

	// Failure path: ui_do_checked with done != "" toasts error, NEVER `done`.
	toast_clear()
	ui_do_checked(core.Job_Run_Now{job = "nonexistent-job"}, "Run now", done = "Started job")
	core.inbox_drain()
	testing.expect(t, toast.err, "refusal is an error toast")
	testing.expect(t, strings.contains(toast.text, "Run now:"), toast.text)
	testing.expect(t, !strings.contains(toast.text, "Started job"), toast.text)
}

// 2. Job_Run_Now disabled state & tooltip reasons + refusal error toast.
@(test)
feedback_job_run_now_disabled_and_refusal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	row := core.Job_Row{id = "j1", name = "Morning check", enabled = true}

	// Normal: enabled.
	ok, why := job_run_now_state(row)
	testing.expect(t, ok && why == "", "enabled by default")

	// Paused globally.
	state.settings.jobs_paused = true
	ok, why = job_run_now_state(row)
	testing.expect(t, !ok && strings.contains(why, "paused"), why)
	state.settings.jobs_paused = false

	// Already running.
	row.running = true
	ok, why = job_run_now_state(row)
	testing.expect(t, !ok && strings.contains(why, "running"), why)
	row.running = false

	// Spending limit reached: real core calculation via spend ledger + Set_Job_Limits + Jobs_Sync.
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-fb-joblim-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	run_dir := fmt.tprintf("%s/jobs/j1/runs/r1", base)
	os.make_directory_all(run_dir)
	meta_json := fmt.tprintf(`{{"ended":%d,"cost":2.5}}`, core.jobs_now())
	_ = os.write_entire_file(fmt.tprintf("%s/meta.json", run_dir), transmute([]u8)meta_json)
	saved_root := core.home_root
	core.home_root = base
	core.jobs_reset()
	defer {
		core.home_root = saved_root
		core.jobs_reset()
	}
	r_lim := core.run_command(core.Set_Job_Limits{day = 1.0}, {kind = .UI})
	testing.expect(t, r_lim.ok, r_lim.error)
	testing.expect(t, state.jobs_limit_reached, "core computed jobs_limit_reached=true from spend ledger")
	ok, why = job_run_now_state(row)
	testing.expect(t, !ok && strings.contains(why, "spending limit"), why)
	// Raising limit above spent clears jobs_limit_reached via core.
	r_lim2 := core.run_command(core.Set_Job_Limits{day = 5.0}, {kind = .UI})
	testing.expect(t, r_lim2.ok, r_lim2.error)
	testing.expect(t, !state.jobs_limit_reached, "core cleared jobs_limit_reached when limit raised")
	ok, why = job_run_now_state(row)
	testing.expect(t, ok && why == "", why)
	// Jobs_Sync also recomputes jobs_limit_reached from scratch.
	core.jobs_reset()
	state.settings.job_limits.day = 1.0
	state.jobs_limit_reached = false
	_ = core.run_command(core.Jobs_Sync{})
	testing.expect(t, state.jobs_limit_reached, "Jobs_Sync recomputed jobs_limit_reached=true")
	state.settings.job_limits.day = 0
	state.jobs_limit_reached = false

	// Concurrency slot full.
	state.settings.job_limits.concurrency = 1
	append(&state.jobs, core.Job_Row{id = "j-other", name = "Other", running = true})
	ok, why = job_run_now_state(row)
	testing.expect(t, !ok && strings.contains(why, "slot"), why)
	clear(&state.jobs)
	state.settings.job_limits.concurrency = 0

	// Refusal toast via ui_do_checked (done == "" uses menu_result).
	toast_clear()
	ui_do_checked(core.Job_Run_Now{job = "missing-job"}, "Run now")
	core.inbox_drain()
	testing.expect(t, toast.err && strings.contains(toast.text, "Run now:") && strings.contains(toast.text, "no such job"), toast.text)
}

// 3. Confirm bar token-bound focus: local UI auto-focus, no hijacking of agent/control prompts or
//    active terminals/editors, click/typing defocus, queue badge, and palette actions.
@(test)
feedback_confirm_bar_keyboard_and_queue :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	has_hint_text :: proc(cmds: ^clay.ClayArray(clay.RenderCommand), needle: string) -> bool {
		for i in 0 ..< cmds.length {
			rc := clay.RenderCommandArray_Get(cmds, i)
			if rc.commandType != .Text do continue
			s := string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length])
			if s == needle do return true
		}
		return false
	}

	// Palette actions disabled when no confirmations are pending.
	testing.expect(t, !action_ok("confirm_pending"), "confirm_pending disabled when empty")
	testing.expect(t, !action_ok("cancel_pending"), "cancel_pending disabled when empty")

	// (a) Agent/Control-raised confirmation while a terminal tab is active:
	//     MUST NOT auto-focus, MUST NOT steal Enter/Esc, MUST hide Esc/Enter key hints.
	s_term := core.Open_Session{id = 10, project_id = 1, pi_session_id = strings.clone("s10"), cwd = strings.clone("/tmp")}
	append(&s_term.tabs, core.Tab{id = 100, kind = core.Shell_Tab{}, title = strings.clone("shell"), status = .Running})
	append(&state.open_sessions, s_term)
	state.current_session = 10

	r_ag := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude}, {kind = .Panel, tab_id = 100})
	if r_ag.error != "needs_confirmation" {
		// Fall back to direct pending entry with .Panel (agent) caller (some settings refuse .Panel outright).
		append(&state.pending_confirmations, core.Pending_Confirmation{
			token   = strings.clone("tok-agent-1"),
			summary = strings.clone("Run agent command?"),
			command = core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude},
			caller  = {kind = .Panel, tab_id = 100},
		})
	}
	r_ctl := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, {kind = .Control})
	if r_ctl.error != "needs_confirmation" {
		append(&state.pending_confirmations, core.Pending_Confirmation{
			token   = strings.clone("tok-ctl-1"),
			summary = strings.clone("Run control command?"),
			command = core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex},
			caller  = {kind = .Control},
		})
	}
	testing.expect_value(t, len(state.pending_confirmations), 2)
	cmds_unfocused := ui_layout(1280, 800)
	testing.expect(t, !confirm_bar_is_focused(), "agent/control confirmation never auto-focuses")
	testing.expect(t, !has_hint_text(&cmds_unfocused, "Enter"), "Enter hint hidden when unfocused")
	testing.expect(t, !has_hint_text(&cmds_unfocused, "Esc"), "Esc hint hidden when unfocused")
	ev_ent := fb_key(.ENTER)
	ev_esc := fb_key(.ESCAPE)
	testing.expect(t, !confirm_bar_key(&ev_ent), "Enter falls through to terminal on agent prompt")
	testing.expect(t, !confirm_bar_key(&ev_esc), "Esc falls through to terminal on agent prompt")
	testing.expect_value(t, len(state.pending_confirmations), 2)

	// Palette actions work even when unfocused.
	testing.expect(t, action_ok("confirm_pending"), "confirm_pending enabled when pending")
	testing.expect(t, action_ok("cancel_pending"), "cancel_pending enabled when pending")
	clear(&state.pending_confirmations)
	confirm_bar_sync_focus()

	// (b) Paired browser ({kind=.UI, web=true}) and unarmed/late {kind=.UI} prompts (remote machine,
	//     background worktree cleanup) MUST NEVER auto-focus!
	confirm_bar_note_local_dispatch()
	append(&state.pending_confirmations, core.Pending_Confirmation{
		token   = strings.clone("tok-web-1"),
		summary = strings.clone("Close tab from phone?"),
		command = core.Close_Tab{tab_id = 100},
		caller  = {kind = .UI, web = true},
	})
	_ = ui_layout(1280, 800)
	testing.expect(t, !confirm_bar_is_focused(), "paired browser prompt never auto-focuses")
	clear(&state.pending_confirmations)
	confirm_bar_reset()

	// Unarmed (no recent local dispatch, e.g. another machine or late worktree cleanup after typing):
	append(&state.pending_confirmations, core.Pending_Confirmation{
		token   = strings.clone("tok-remote-1"),
		summary = strings.clone("On buildbox: Close tab?"),
		command = core.Close_Tab{tab_id = 100},
		caller  = {kind = .UI},
	})
	_ = ui_layout(1280, 800)
	testing.expect(t, !confirm_bar_is_focused(), "unarmed remote/late UI prompt never auto-focuses")
	clear(&state.pending_confirmations)
	confirm_bar_reset()

	// (c) Local UI-raised confirmation + agent confirmation queued behind it:
	//     UI head auto-focuses (shows Enter/Esc hints & 1 of 2 badge), Enter confirms #1,
	//     and focus MUST NOT pass to #2 (agent-raised)!
	confirm_bar_note_local_dispatch()
	r1 := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Claude}, {kind = .UI})
	testing.expect_value(t, r1.error, "needs_confirmation")
	append(&state.pending_confirmations, core.Pending_Confirmation{
		token   = strings.clone("tok-agent-queued"),
		summary = strings.clone("Queued agent action"),
		command = core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex},
		caller  = {kind = .Panel, tab_id = 100},
	})
	testing.expect_value(t, len(state.pending_confirmations), 2)
	testing.expect_value(t, confirm_queue_text(), "1 of 2")
	cmds_focused := ui_layout(1280, 800)
	testing.expect(t, confirm_bar_is_focused(), "local UI confirmation auto-focuses")
	testing.expect(t, clay.GetElementData(clay.ID("confirm_count")).found, "confirm_count pill drawn")
	testing.expect(t, has_hint_text(&cmds_focused, "Enter"), "Enter hint shown when focused")
	testing.expect(t, has_hint_text(&cmds_focused, "Esc"), "Esc hint shown when focused")

	// Key repeat is ignored so holding Enter doesn't sweep the queue.
	ev_rep := fb_key(.ENTER, repeat = true)
	testing.expect(t, !confirm_bar_key(&ev_rep), "repeat ignored")
	testing.expect(t, confirm_bar_is_focused(), "repeat did not defocus")

	// Pure modifier key does not defocus.
	ev_shift := fb_key(.LEFT_SHIFT)
	testing.expect(t, !confirm_bar_key(&ev_shift), "modifier not consumed")
	testing.expect(t, confirm_bar_is_focused(), "modifier kept focus")

	// Immediate Enter confirms #1; #2 (agent-raised) becomes head and MUST NOT get focus!
	testing.expect(t, confirm_bar_key(&ev_ent), "Enter confirms UI head")
	core.inbox_drain()
	testing.expect(t, state.settings.claude_skip_permissions, "Claude skip_permissions confirmed via Enter")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect_value(t, confirm_queue_text(), "")
	_ = ui_layout(1280, 800)
	bar_layout_done()
	testing.expect(t, !confirm_bar_is_focused(), "focus did not pass to queued agent confirmation")
	testing.expect(t, !confirm_bar_key(&ev_ent), "Enter does not confirm queued agent prompt")
	testing.expect(t, !confirm_bar_key(&ev_esc), "Esc does not cancel queued agent prompt")
	// Cancel #2 via palette action (guarded by bar_click_ok once shown).
	bar_clicked = {}
	action_run("cancel_pending")
	core.inbox_drain()
	clear(&state.pending_confirmations)
	confirm_bar_sync_focus()

	// (d) Local UI confirmation: immediate Esc cancels.
	confirm_bar_note_local_dispatch()
	r_cx := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, {kind = .UI})
	testing.expect_value(t, r_cx.error, "needs_confirmation")
	confirm_bar_sync_focus()
	testing.expect(t, confirm_bar_is_focused(), "UI codex prompt focused")
	testing.expect(t, confirm_bar_key(&ev_esc), "Esc cancels UI prompt")
	core.inbox_drain()
	testing.expect(t, !state.settings.codex_full_access, "Codex stays off after Esc")
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// (e) Focused editor tab + UI confirmation: typing "a" OR clicking outside confirm bar clears
	//     focus so subsequent Enter/Esc go straight to the editor, NOT the confirm bar!
	confirm_bar_note_local_dispatch()
	r_ed := core.run_command(core.Set_Claude_Default_Flags{skip_permissions = true, harness = .Codex}, {kind = .UI})
	testing.expect_value(t, r_ed.error, "needs_confirmation")
	_ = ui_layout(1280, 800)
	testing.expect(t, confirm_bar_is_focused(), "focused initially")
	ev_a := fb_key(.A)
	testing.expect(t, !confirm_bar_key(&ev_a), "typing 'a' passes through to editor")
	testing.expect(t, !confirm_bar_is_focused(), "typing 'a' cleared confirm bar focus")
	testing.expect(t, !confirm_bar_key(&ev_ent), "Enter after typing goes to editor, not confirm bar")
	testing.expect(t, !confirm_bar_key(&ev_esc), "Esc after typing goes to editor, not confirm bar")
	testing.expect_value(t, len(state.pending_confirmations), 1)

	// Clicking confirm bar background re-focuses it; clicking outside (e.g. editor area) defocuses it.
	confirm_bar_focus_head()
	testing.expect(t, confirm_bar_is_focused(), "explicit focus restores focus")
	ev_click_outside := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = 640, mouse_y = 500}
	confirm_bar_mouse_down(&ev_click_outside)
	testing.expect(t, !confirm_bar_is_focused(), "click outside confirm bar clears focus")
	testing.expect(t, !confirm_bar_key(&ev_ent), "Enter after click outside goes to editor")

	// While a text field or picker has focus, Esc/Enter never hit confirm bar.
	confirm_bar_focus_head()
	state.focus_widget = "rename_project"
	testing.expect(t, !confirm_bar_key(&ev_esc), "text field blocks confirm_bar_key Esc")
	state.focus_widget = ""
	confirm_bar_focus_head()
	picker_open_with({mode = .Single, kind = .Job_Owner, anchor = {100, 100, 100, 24}}, []Picker_Option{{id = "a", label = "A"}})
	testing.expect(t, overlay_active(), "picker makes overlay_active true")
	testing.expect(t, !confirm_bar_key(&ev_esc), "picker blocks confirm_bar_key Esc")
	picker_close(cancelled = true)
	testing.expect(t, !confirm_bar_is_focused(), "closing picker does not re-arm old confirmation")
	cancel_pending(state.pending_confirmations[0].token)
	core.inbox_drain()
}

// 4. Remove_Claude_Account (Claude & Codex) and Remove_Antigravity_Account confirm-gating.
@(test)
feedback_account_remove_confirmation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-fb-acct-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	cl_work := fmt.tprintf("%s/.claude-work", home)
	cx_work := fmt.tprintf("%s/.codex-work", home)
	ag_work := fmt.tprintf("%s/.gemini-work", home)
	os.make_directory_all(cl_work)
	os.make_directory_all(cx_work)
	os.make_directory_all(ag_work)
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", cl_work), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/auth.json", cx_work), transmute([]u8)string("{}"))
	os.make_directory_all(fmt.tprintf("%s/antigravity-acp", ag_work))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-acp/installation_id", ag_work), transmute([]u8)string("id"))

	saved_home := os.get_env("HOME", context.allocator)
	saved_root := core.home_root
	os.set_env("HOME", home)
	os.unset_env("CLAUDE_CONFIG_DIR")
	os.unset_env("CODEX_HOME")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	defer {
		os.set_env("HOME", saved_home)
		core.home_root = saved_root
		core.claude_accounts_refresh()
		core.agy_accounts_refresh()
	}

	core.claude_accounts_refresh()
	core.agy_accounts_refresh()
	ui := core.Caller{kind = .UI}

	// Default Claude account is refused immediately WITHOUT parking a confirmation.
	r_def := core.run_command(core.Remove_Claude_Account{account = "Claude", harness = .Claude, ask = true}, ui)
	testing.expect(t, !r_def.ok && r_def.error != "needs_confirmation", r_def.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// Claude account with ask=true parks confirmation; cancelling keeps it; confirming removes it.
	r_cl := core.run_command(core.Remove_Claude_Account{account = "Work", harness = .Claude, ask = true}, ui)
	testing.expect_value(t, r_cl.error, "needs_confirmation")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	testing.expect(t, strings.contains(r_cl.confirm_summary, "Work"), r_cl.confirm_summary)
	cancel_pending(r_cl.confirm_token)
	core.inbox_drain()
	testing.expect_value(t, len(state.pending_confirmations), 0)
	// Still listed after cancel.
	found_cl := false
	for a in core.claude_accounts(.Claude) do if a.dir == cl_work do found_cl = true
	testing.expect(t, found_cl, "Claude Work stays after cancel")

	// Confirm via confirm_pending removes it.
	r_cl2 := core.run_command(core.Remove_Claude_Account{account = cl_work, harness = .Claude, ask = true}, ui)
	testing.expect_value(t, r_cl2.error, "needs_confirmation")
	confirm_pending(r_cl2.confirm_token)
	core.inbox_drain()
	found_cl = false
	for a in core.claude_accounts(.Claude) do if a.dir == cl_work do found_cl = true
	testing.expect(t, !found_cl, "Claude Work removed after confirm")

	// Codex account: add it, then ask=true parks confirmation and removes on confirm.
	r_cx_add := core.run_command(core.Add_Claude_Account{dir = cx_work, label = "Work", harness = .Codex}, ui)
	testing.expect(t, r_cx_add.ok, r_cx_add.error)
	r_cx := core.run_command(core.Remove_Claude_Account{account = cx_work, harness = .Codex, ask = true}, ui)
	testing.expect_value(t, r_cx.error, "needs_confirmation")
	confirm_pending(r_cx.confirm_token)
	core.inbox_drain()
	found_cx := false
	for a in core.claude_accounts(.Codex) do if a.dir == cx_work do found_cx = true
	testing.expect(t, !found_cx, "Codex Work removed after confirm")

	// Default Antigravity account refused immediately without prompting.
	r_ag_def := core.run_command(core.Remove_Antigravity_Account{account = "default", ask = true}, ui)
	testing.expect(t, !r_ag_def.ok && r_ag_def.error != "needs_confirmation", r_ag_def.error)
	testing.expect_value(t, len(state.pending_confirmations), 0)

	// Antigravity account with ask=true parks confirmation and removes on confirm.
	r_ag := core.run_command(core.Remove_Antigravity_Account{account = "Work", ask = true}, ui)
	testing.expect_value(t, r_ag.error, "needs_confirmation")
	testing.expect_value(t, len(state.pending_confirmations), 1)
	confirm_pending(r_ag.confirm_token)
	core.inbox_drain()
	found_ag := false
	for a in core.agy_accounts() do if a.dir == ag_work do found_ag = true
	testing.expect(t, !found_ag, "Antigravity Work removed after confirm")
}

// 5. Setup sheet duplicate label validation prevents "(renaming N)" corruption and surfaces error.
@(test)
feedback_setup_duplicate_label_prevented :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-fb-setup-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	work := fmt.tprintf("%s/.claude-work", home)
	personal := fmt.tprintf("%s/.claude-personal", home)
	os.make_directory_all(work)
	os.make_directory_all(personal)
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", work), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", personal), transmute([]u8)string("{}"))

	saved_home := os.get_env("HOME", context.allocator)
	saved_root := core.home_root
	os.set_env("HOME", home)
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	defer {
		os.set_env("HOME", saved_home)
		core.home_root = saved_root
		core.claude_accounts_refresh()
	}

	setup_begin()
	testing.expect(t, setup_ui.acct_show, "accounts step shown for multiple accounts")
	testing.expect(t, len(setup_ui.accounts) >= 3, "default + work + personal")

	// Set two kept accounts to duplicate labels (case-insensitive).
	setup_ui.step = 3 // .Accounts
	setup_account_set_label(1, "Shared")
	setup_account_set_label(2, "  shared  ")
	testing.expect(t, setup_ui.acct_msg_err && strings.contains(setup_ui.acct_msg, "unique name"), setup_ui.acct_msg)

	// Calling setup_accounts_done() MUST refuse and set setup_ui.err without leaving "(renaming N)".
	setup_accounts_done()
	testing.expect(t, strings.contains(setup_ui.err, "unique name"), setup_ui.err)
	for a in core.claude_accounts(.Claude) {
		testing.expectf(t, !strings.has_prefix(a.label, "(renaming"), "corrupted label: %q", a.label)
	}
}

// 6. Job sheet dirty Esc opens inline Discard prompt; second Esc keeps editing; Enter discards.
@(test)
feedback_job_sheet_safe_discard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	main_dir := fmt.tprintf("%s/deckhand-fb-js-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(fmt.tprintf("%s/jobs", main_dir))
	state.settings.home_dir = strings.clone(main_dir)

	r := core.run_command(core.Job_Sheet{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, job_sheet_open(), "job sheet opened")

	// Make a dirty edit.
	tf_set(&job_sheet.fields[.Name], "Important unsaved job")
	tf_set(&job_sheet.fields[.Prompt], "Keep this prompt safe")

	// First Esc opens inline discard prompt, keeping sheet open.
	ev_esc := fb_key(.ESCAPE)
	testing.expect(t, job_sheet_event(&ev_esc))
	testing.expect(t, job_sheet_open(), "still open after first Esc")
	testing.expect(t, job_sheet.discard, "discard prompt open")

	// Second Esc MUST keep editing (dismisses discard prompt, preserves edits!).
	testing.expect(t, job_sheet_event(&ev_esc))
	testing.expect(t, job_sheet_open(), "still open after second Esc")
	testing.expect(t, !job_sheet.discard, "discard prompt dismissed")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Name]), "Important unsaved job")
	testing.expect_value(t, tf_text(&job_sheet.fields[.Prompt]), "Keep this prompt safe")

	// Re-open discard prompt with Esc, then confirm discard with Enter (even while multiline Prompt focused).
	job_sheet.focus = .Prompt
	testing.expect(t, job_sheet_event(&ev_esc))
	testing.expect(t, job_sheet.discard, "discard prompt reopened")
	ev_ent := fb_key(.ENTER)
	testing.expect(t, job_sheet_event(&ev_ent))
	core.inbox_drain()
	testing.expect(t, !job_sheet_open(), "Enter on Discard prompt closes sheet")
}

// 7. sp_edit_end while op.active detaches instead of silently abandoning the reply.
@(test)
feedback_settings_edit_end_detaches_in_flight :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		settings_page_async_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	spage.on = true
	state.focus_widget = "settings_page"
	sp_edit_begin(.Add_Machine, core.MACHINE_ADD_ROW, "user@example.com")
	sp_edit_commit()
	testing.expect(t, spage.edit.op.active, "save is in flight")
	req_id := strings.clone(spage.edit.op.req_id, context.temp_allocator)

	// Pressing Esc while saving MUST NOT cancel or drop the field.
	ev_esc := fb_key(.ESCAPE)
	testing.expect(t, settings_page_key(&ev_esc))
	testing.expect(t, spage.edit.op.active, "Esc did not drop in-flight edit")
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.Add_Machine)

	// Navigating away calls sp_edit_end(): MUST detach (NOT abandon) into detached_edits.
	sp_edit_end()
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
	testing.expect(t, !(req_id in client.abandoned), "request was NOT abandoned")
	testing.expect_value(t, len(spage.detached_edits), 1)

	// When core replies with an error, settings_page_tick() surfaces it via error toast!
	toast_clear()
	reply := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"host unreachable"}}}}`, req_id)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, settings_page_tick(), "detached edit reply consumed")
	testing.expect_value(t, len(spage.detached_edits), 0)
	testing.expect(t, toast.err && toast.text == "host unreachable", toast.text)
}

// 8. atlas_memory_rebuild: no optimistic toast on refusal, ignores clicks while indexing.
@(test)
feedback_atlas_memory_rebuild_and_indexing_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	// While indexing is active, clicking Rebuild does nothing (no toast, no command).
	state.memory_indexing = true
	toast_clear()
	atlas_memory_rebuild()
	core.inbox_drain()
	testing.expect_value(t, toast.text, "")
	state.memory_indexing = false

	// Separate-core async test: NO optimistic toast before reply; refusal toasts error; ok toasts background msg.
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		checked_ops_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	// Refusal case: no toast while pending, then error toast on refusal.
	toast_clear()
	atlas_memory_rebuild()
	testing.expect_value(t, toast.text, "") // NEVER optimistic before core replies!
	ref_id := fb_read_cmd_id(&sock_core, `"memory_rebuild"`)
	testing.expect(t, ref_id != "", "sent memory_rebuild")
	reply_err := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"index locked"}}}}`, ref_id)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply_err)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, checked_ops_tick(), "refusal reply consumed")
	testing.expect(t, toast.err && strings.contains(toast.text, "index locked"), toast.text)
	testing.expect(t, !strings.contains(toast.text, "Rebuilding memory index in background"), toast.text)

	// Success case: no toast while pending, then background toast on ok.
	toast_clear()
	atlas_memory_rebuild()
	testing.expect_value(t, toast.text, "")
	ok_id := fb_read_cmd_id(&sock_core, `"memory_rebuild"`)
	testing.expect(t, ok_id != "", "sent second memory_rebuild")
	reply_ok := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, ok_id)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply_ok)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, checked_ops_tick(), "ok reply consumed")
	testing.expect(t, !toast.err && toast.text == "Rebuilding memory index in background…", toast.text)
}

// 9. notification_handle_reply toasts + preserves draft on dead/stale tab/item; closed session click toasts.
@(test)
feedback_notification_reply_draft_and_closed_session :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	// Clicking notification for a closed session toasts "That session is closed".
	toast_clear()
	testing.expect(t, !notification_response_handle(Notification_Response{session_id = 99999, tab_id = 99999, kind = "waiting", action = .Default}))
	testing.expect(t, toast.err && toast.text == "That session is closed", toast.text)

	// Set up a session with an exited tab still holding an action item.
	s := core.Open_Session{id = 70, project_id = 1, pi_session_id = strings.clone("s70"), cwd = strings.clone("/tmp")}
	tab := core.Tab{id = 700, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Exited}
	append(&tab.action_items, core.Action_Item{
		id              = strings.clone("item-exited"),
		title           = strings.clone("Deploy?"),
		mode            = .Open,
		allow_free_text = true,
		status          = .Open,
		rev             = 1,
	})
	append(&s.tabs, tab)
	append(&state.open_sessions, s)

	// Reply to an exited tab: toasts error AND preserves typed text as draft on the item.
	toast_clear()
	ok := notification_response_handle(Notification_Response{
		session_id      = 70,
		tab_id          = 700,
		action_item_id  = "item-exited",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Ship with feature flag off",
	})
	testing.expect(t, !ok, "exited tab reply returns false")
	testing.expect(t, toast.err && toast.text == "Reply not sent: that tab exited", toast.text)
	testing.expect_value(t, action_item_draft_text(700, "item-exited"), "Ship with feature flag off")

	// Missing item on an exited tab reports "no longer open" and saves no draft.
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 70,
		tab_id          = 700,
		action_item_id  = "missing-on-exited",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Should not be saved",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && toast.text == "Reply not sent: this question is no longer open", toast.text)
	testing.expect_value(t, action_item_draft_text(700, "missing-on-exited"), "")

	// Mark tab running & item already answered: toasts error AND preserves draft.
	state.open_sessions[0].tabs[0].status = .Running
	state.open_sessions[0].tabs[0].action_items[0].status = .Answered_Pending
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 70,
		tab_id          = 700,
		action_item_id  = "item-exited",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Updated answer text",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && strings.contains(toast.text, "Reply not sent:"), toast.text)
	testing.expect_value(t, action_item_draft_text(700, "item-exited"), "Updated answer text")
}

// 10. macOS Settings › Coding agents renders the "Antigravity" card (agy_status + agy_accounts)
//     and Antigravity is searchable in Settings search.
@(test)
feedback_settings_antigravity_card_visible :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-fb-agy-sp-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	ag_work := fmt.tprintf("%s/.gemini-work", home)
	os.make_directory_all(fmt.tprintf("%s/antigravity-acp", ag_work))
	_ = os.write_entire_file(fmt.tprintf("%s/antigravity-acp/installation_id", ag_work), transmute([]u8)string("id"))

	saved_home := os.get_env("HOME", context.allocator)
	saved_root := core.home_root
	os.set_env("HOME", home)
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	core.harness_installed_probe[.Agy] = stand_in_installed
	core.harness_checklist_forget()
	defer {
		os.set_env("HOME", saved_home)
		core.home_root = saved_root
		core.harness_installed_probe[.Agy] = nil
		core.harness_checklist_forget()
		core.agy_accounts_refresh()
	}
	core.agy_accounts_refresh()

	settings_page_open(.Agents)
	core.inbox_drain()
	cmds := ui_layout(1280, 2400)

	// Verify the "ANTIGRAVITY" card header, agy_status row, and agy_accounts row ("Work" + dir)
	// render strictly within the Antigravity card (stopping before CODEX/COPILOT).
	in_agy_card := false
	saw_card := false
	saw_status := false
	saw_agy_work := false
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		txt := string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length])
		if txt == "ANTIGRAVITY" {
			saw_card = true
			in_agy_card = true
			continue
		}
		if in_agy_card && (txt == "CODEX" || txt == "COPILOT") {
			in_agy_card = false
		}
		if !in_agy_card do continue
		// agy_status renders the "Antigravity tabs" harness status row inside the Antigravity card
		// (distinct from "Add Antigravity account…").
		if txt == "Antigravity tabs" {
			saw_status = true
		}
		if txt == "Work" || strings.has_prefix(txt, "Work ") || strings.contains(txt, ".gemini-work") {
			saw_agy_work = true
		}
	}
	testing.expect(t, saw_card, "Antigravity card header rendered in Settings › Coding agents")
	testing.expect(t, saw_status, "Antigravity status (agy_status) rendered inside Antigravity card")
	testing.expect(t, saw_agy_work, "Antigravity account row rendered inside Antigravity card")

	// Verify both the discovered Antigravity account ("Work") and Add button are in spage.items.
	has_agy_work_item := false
	has_agy_add_item := false
	for it in spage.items {
		if strings.has_prefix(it.path, core.AGY_ACCOUNT_ROW) && strings.contains(strings.to_lower(it.path, context.temp_allocator), "work") {
			has_agy_work_item = true
		}
		if strings.has_prefix(it.path, core.AGY_ACCOUNT_ADD_ROW) {
			has_agy_add_item = true
		}
	}
	testing.expect(t, has_agy_work_item, "Antigravity Work account row present in spage.items")
	testing.expect(t, has_agy_add_item, "Antigravity add-account control present in spage.items")

	// Verify "Antigravity" is searchable in Settings search.
	rows := core.settings_file_rows()
	hits := core.settings_search("Antigravity", rows, deep = true)
	has_status, has_accounts := false, false
	for h in hits {
		if h.setting != nil && h.setting.id == "agy_status" do has_status = true
		if h.setting != nil && h.setting.id == "agy_accounts" do has_accounts = true
	}
	testing.expect(t, has_status, "agy_status found by Settings search")
	testing.expect(t, has_accounts, "agy_accounts found by Settings search")
}

// 11. Usage page Refresh shows "Refreshing…" while in flight and clears when snapshot updates or on error.
@(test)
feedback_usage_refresh_progress_state :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	state.usage = []core.Usage_Account{
		{key = "codex:/tmp/cx", source = .Codex, home = "/tmp/cx", label = "Codex", status = .Ok, read_at = 1000},
	}
	usage_page_open()
	testing.expect(t, usage_page_shown(), "usage page shown")
	testing.expect(t, !upage.refreshing, "idle before click")

	// Simulate separate-core in-flight refresh so we can verify "Refreshing…" button text + disabled guard.
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		usage_page_async_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	usage_page_click(UP_HIT_REFRESH)
	testing.expect(t, upage.refreshing, "refreshing set on click")
	cmds := ui_layout(1280, 800)
	saw_refreshing := false
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		if string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]) == "Refreshing…" do saw_refreshing = true
	}
	testing.expect(t, saw_refreshing, "button shows Refreshing… while in progress")

	// Complete refresh_usage ok reply -> still refreshing until snapshot updates.
	rid := fb_read_cmd_id(&sock_core, `"refresh_usage"`)
	testing.expect(t, rid != "", "sent refresh_usage")
	reply_ok := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, rid)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply_ok)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	_ = usage_page_tick()
	testing.expect(t, upage.refreshing, "stays refreshing until snapshot updates")

	// Snapshot updates -> refreshing clears automatically!
	state.usage[0].read_at = 2000
	testing.expect(t, usage_page_tick(), "snapshot update clears refreshing")
	testing.expect(t, !upage.refreshing, "refreshing cleared after snapshot update")
}


// 12. Setup retry after partial failure (no "already an account") + remove-before-rename same pass.
@(test)
feedback_setup_retry_and_remove_before_rename :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	base := fmt.tprintf("%s/deckhand-fb-setup-retry-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	home := fmt.tprintf("%s/home", base)
	work := fmt.tprintf("%s/.claude-work", home)
	personal := fmt.tprintf("%s/.claude-personal", home)
	extra := fmt.tprintf("%s/extra-claude", base)
	valid_main := fmt.tprintf("%s/main-folder", base)
	invalid_main := fmt.tprintf("%s/not-a-dir", base)
	os.make_directory_all(work)
	os.make_directory_all(personal)
	os.make_directory_all(extra)
	os.make_directory_all(valid_main)
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", work), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", personal), transmute([]u8)string("{}"))
	_ = os.write_entire_file(fmt.tprintf("%s/.claude.json", extra), transmute([]u8)string("{}"))
	// A regular file (not a directory) causes Set_Home_Dir to fail.
	_ = os.write_entire_file(invalid_main, transmute([]u8)string("file"))

	saved_home := os.get_env("HOME", context.allocator)
	saved_root := core.home_root
	os.set_env("HOME", home)
	os.unset_env("CLAUDE_CONFIG_DIR")
	core.home_root = fmt.aprintf("%s/data", base)
	os.make_directory_all(core.home_root)
	defer {
		os.set_env("HOME", saved_home)
		core.home_root = saved_root
		core.claude_accounts_refresh()
	}

	// (a) Add account + invalid home dir -> Done fails -> pick valid home dir -> retry Done succeeds!
	setup_begin()
	_ = core.run_command(core.Set_Focus{"setup"}, {kind = .UI})
	testing.expect(t, setup_ui.acct_show, "accounts step shown")
	setup_ui.step = 3 // .Accounts
	ok_add, _ := setup_account_add(extra)
	testing.expect(t, ok_add, "added extra account")
	// Advance to final step with an invalid main folder (regular file).
	setup_ui.step = setup_steps() - 1
	setup_ui.main = .Other
	delete(setup_ui.other)
	setup_ui.other = strings.clone(invalid_main)

	ev_ent := fb_key(.ENTER)
	_ = setup_event(&ev_ent)
	core.inbox_drain()
	testing.expect(t, setup_ui.err != "", "Done failed on invalid main folder")
	testing.expect(t, !strings.contains(setup_ui.err, "already an account"), setup_ui.err)

	// Now pick a valid main folder and retry Done: must NOT fail with "already an account"!
	delete(setup_ui.other)
	setup_ui.other = strings.clone(valid_main)
	_ = setup_event(&ev_ent)
	core.inbox_drain()
	testing.expect_value(t, setup_ui.err, "")
	testing.expect(t, !setup_open(), "setup closed after retry Done succeeded")

	// (b) Remove account X named "Work" and rename account Y ("Personal") to "Work" in same pass.
	setup_begin()
	testing.expect(t, setup_ui.acct_show, "accounts step shown for remove+rename")
	setup_ui.step = 3 // .Accounts
	work_idx, pers_idx := -1, -1
	for a, i in setup_ui.accounts {
		if a.dir == work do work_idx = i
		if a.dir == personal do pers_idx = i
	}
	testing.expect(t, work_idx >= 0 && pers_idx >= 0, "found Work and Personal accounts")
	if work_idx >= 0 && pers_idx >= 0 {
		setup_account_toggle(work_idx) // untick Work -> remove
		setup_account_set_label(pers_idx, "Work") // rename Personal -> Work
		err_apply, applied := setup_accounts_apply()
		testing.expect_value(t, err_apply, "")
		testing.expect(t, applied, "remove-before-rename applied cleanly")
		found_renamed := false
		for a in core.claude_accounts(.Claude) {
			if a.dir == personal && a.label == "Work" do found_renamed = true
			testing.expect(t, a.dir != work, "removed Work account no longer listed")
		}
		testing.expect(t, found_renamed, "Personal was renamed to Work in the same pass")
	}
}

// 13. Settings detached edits: skip error toast on needs_confirmation; guard .New_File on session switch.
@(test)
feedback_settings_detached_needs_confirm_and_session_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		settings_page_async_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	// (a) Detached Create_File returning "needs_confirmation" MUST NOT toast an error.
	spage.on = true
	state.focus_widget = "settings_page"
	state.current_session = 0
	sp_edit_begin(.New_File, "/tmp", "notes.md")
	sp_edit_commit()
	req1 := strings.clone(spage.edit.op.req_id, context.temp_allocator)
	sp_edit_end()
	testing.expect_value(t, len(spage.detached_edits), 1)
	toast_clear()
	reply1 := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"needs_confirmation"}}}}`, req1)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply1)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, settings_page_tick(), "detached needs_confirmation consumed")
	testing.expect_value(t, toast.text, "")

	// (b) Detached .New_File finishing after user switched to session 42: toasts "Created report.md",
	//     does NOT hijack session 42!
	sp_edit_begin(.New_File, "/tmp", "report.md")
	sp_edit_commit()
	req2 := strings.clone(spage.edit.op.req_id, context.temp_allocator)
	state.current_session = 42 // user switched away to another session before detaching/completing
	sp_edit_end()
	toast_clear()
	reply2 := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, req2)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)reply2)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, settings_page_tick(), "detached New_File reply consumed")
	testing.expect(t, !toast.err && toast.text == "Created report.md", toast.text)
}

// 14. ui_do_checked with done_on_pending = true toasts "Sent to pi for review" on {ok=true, pending=true}
//     and toasts error on {ok=false, error="..."}.
@(test)
feedback_checked_done_on_pending :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		checked_ops_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	// Accepted pending reply -> toasts "Sent to pi for review".
	toast_clear()
	ui_do_checked(core.Pi_Prompt{tab_id = 1, text = "review"}, "Ask pi to review", done = "Sent to pi for review", done_on_pending = true)
	rid1 := fb_read_cmd_id(&sock_core, `"pi_prompt"`)
	testing.expect(t, rid1 != "", "sent pi_prompt")
	rep1 := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"pending":true}}}}`, rid1)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)rep1)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, checked_ops_tick(), "pending ok consumed")
	testing.expect(t, !toast.err && toast.text == "Sent to pi for review", toast.text)

	// Refusal -> toasts error, NEVER "Sent to pi for review".
	toast_clear()
	ui_do_checked(core.Pi_Prompt{tab_id = 1, text = "review"}, "Ask pi to review", done = "Sent to pi for review", done_on_pending = true)
	rid2 := fb_read_cmd_id(&sock_core, `"pi_prompt"`)
	testing.expect(t, rid2 != "", "sent second pi_prompt")
	rep2 := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"pi is not running"}}}}`, rid2)
	_ = cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)rep2)
	_, _ = cw.sock_flush(&sock_core)
	client_io(50)
	testing.expect(t, checked_ops_tick(), "refusal consumed")
	testing.expect(t, toast.err && strings.contains(toast.text, "pi is not running"), toast.text)
}

// 15. Job Sheet with open_armed = true on an existing dirty job: zero Clay duplicate-ID errors and
//     distinct hit-testing between header Open_Editor and footer Confirm_Prompt.
@(test)
feedback_job_sheet_open_armed_no_duplicate_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	main_dir := fmt.tprintf("%s/deckhand-fb-js-dup-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(fmt.tprintf("%s/jobs", main_dir))
	state.settings.home_dir = strings.clone(main_dir)

	r := core.run_command(core.Job_Sheet{open = true}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	// Simulate an existing job with dirty edits and open_armed = true so BOTH header Open in Editor
	// and footer Confirm_Prompt ("Open in Editor") render in the same frame.
	delete(job_sheet.path)
	job_sheet.path = strings.clone(fmt.tprintf("%s/jobs/existing.md", main_dir))
	job_sheet.open_armed = true

	before_errs := ui_error_count
	_ = ui_layout(1280, 800)
	testing.expect_value(t, ui_error_count, before_errs)

	head_btn := clay.GetElementData(clay.ID("jsbtn", u32(Sheet_Hit_Kind.Open_Editor)))
	foot_btn := clay.GetElementData(clay.ID("jsfoot_confirm"))
	testing.expect(t, head_btn.found, "header Open in Editor button laid out")
	testing.expect(t, foot_btn.found, "footer Confirm_Prompt button laid out")
	testing.expect(t, head_btn.boundingBox.y != foot_btn.boundingBox.y, "header and footer buttons have distinct rects")

	// Distinct hit-testing on each button's center.
	h_head := chrome_hit({head_btn.boundingBox.x + head_btn.boundingBox.width / 2, head_btn.boundingBox.y + head_btn.boundingBox.height / 2})
	h_foot := chrome_hit({foot_btn.boundingBox.x + foot_btn.boundingBox.width / 2, foot_btn.boundingBox.y + foot_btn.boundingBox.height / 2})
	testing.expect_value(t, h_head, Hit(Hit_Job_Sheet{what = .Open_Editor}))
	testing.expect_value(t, h_foot, Hit(Hit_Job_Sheet{what = .Confirm_Prompt}))
}

// 16. Notifications & Action Item drafts: open-overlay sync, delete on success, save on !r.ok,
//     closed-tab vs closed-session vs already-answered/missing item messages.
@(test)
feedback_notification_reply_draft_sync_cleanup_and_closed_tab :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	// Setup open session 80 with running tab 800 holding an open action item.
	s := core.Open_Session{id = 80, project_id = 1, pi_session_id = strings.clone("s80"), cwd = strings.clone("/tmp")}
	tab := core.Tab{id = 800, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running}
	append(&tab.action_items, core.Action_Item{
		id              = strings.clone("ai-1"),
		title           = strings.clone("Approve deploy?"),
		mode            = .Open,
		allow_free_text = true,
		status          = .Open,
		rev             = 2,
	})
	append(&s.tabs, tab)
	append(&state.open_sessions, s)
	state.current_session = 80

	// (a) Open overlay with empty field -> stale-rev notification reply fails -> draft saved AND
	//     synced into action_item_ui.field -> closing overlay preserves the saved draft!
	action_item_open_for(800, "ai-1")
	testing.expect(t, action_item_open(), "overlay opened")
	testing.expect_value(t, tf_text(&action_item_ui.field), "")
	toast_clear()
	ok := notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 800,
		action_item_id  = "ai-1",
		action_item_rev = 1, // stale rev (current is 2)
		action          = .Reply,
		user_text       = "Draft from notification",
	})
	testing.expect(t, !ok, "stale rev rejected")
	testing.expect_value(t, tf_text(&action_item_ui.field), "Draft from notification")
	testing.expect_value(t, action_item_ui.field.anchor, action_item_ui.field.cursor) // no select-all: typing appends
	tf_insert(&action_item_ui.field, "!")
	testing.expect_value(t, tf_text(&action_item_ui.field), "Draft from notification!")
	action_item_close(save_draft = true)
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "Draft from notification!")

	// (a2) Open overlay with NON-EMPTY unsent text -> failed banner reply does NOT overwrite overlay text!
	action_item_open_for(800, "ai-1")
	tf_set(&action_item_ui.field, "Keep my overlay answer")
	action_item_ui.field.anchor = action_item_ui.field.cursor
	ok = notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 800,
		action_item_id  = "ai-1",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Older banner text",
	})
	testing.expect(t, !ok, "stale rev rejected")
	testing.expect_value(t, tf_text(&action_item_ui.field), "Keep my overlay answer")
	action_item_close(save_draft = true)
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "Keep my overlay answer")

	// (b) Core refuses a notification reply (!r.ok) while item still exists -> saves typed text as draft!
	//     In-process Action_Item_Answer fails when no bridge is running for tab 800, preserving the reply text.
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 800,
		action_item_id  = "ai-1",
		action_item_rev = 2,
		action          = .Reply,
		user_text       = "Saved after core refusal",
	})
	testing.expect(t, !ok, "refused by core without live bridge")
	testing.expect(t, toast.err && strings.contains(toast.text, "Action item reply failed:"), toast.text)
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "Saved after core refusal")

	// (c) Successful reply deletes any stale draft.
	notification_finish_reply(800, "ai-1", "Final answer", false, true, "")
	testing.expect_value(t, action_item_draft_text(800, "ai-1"), "")
	testing.expect(t, !toast.err && toast.text == "Reply sent", toast.text)

	// (d) Closed tab in still-open session -> "that tab is closed" (no "Answer in Deckhand").
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 9999, // closed tab inside still-open session 80
		action_item_id  = "missing-item",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Hello",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && toast.text == "Reply not sent: that tab is closed", toast.text)

	// Missing item on open tab -> omits "Answer in Deckhand".
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 800,
		action_item_id  = "gone-item",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Hello",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && toast.text == "Reply not sent: this question is no longer open", toast.text)

	// Already answered item -> omits "Answer in Deckhand".
	state.open_sessions[0].tabs[0].action_items[0].status = .Answered_Pending
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 80,
		tab_id          = 800,
		action_item_id  = "ai-1",
		action_item_rev = 2,
		action          = .Reply,
		user_text       = "Too late",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && toast.text == "Reply not sent: this question was already answered", toast.text)

	// Closed session -> "that session is closed" (no "Answer in Deckhand").
	toast_clear()
	ok = notification_response_handle(Notification_Response{
		session_id      = 99999,
		tab_id          = 99999,
		action_item_id  = "ai-1",
		action_item_rev = 1,
		action          = .Reply,
		user_text       = "Hello",
	})
	testing.expect(t, !ok)
	testing.expect(t, toast.err && toast.text == "Reply not sent: that session is closed", toast.text)
}

// 17. Atlas preview vs confirm timeout, Atlas › Jobs empty state, and duplicate job ID row lookup.
@(test)
feedback_atlas_timeout_jobs_empty_and_duplicate_id :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	fb_reset()
	defer fb_reset()

	// (a) Atlas › Jobs with 0 jobs and ov_load.loading=true MUST show "No scheduled jobs yet" (never "Loading scheduled jobs…").
	atlas_page.ov_load.loading = true
	atlas_page.ov_load.err = ""
	atlas_page.tab = .Jobs
	// Render Atlas Jobs tab directly via a temporary layout pass.
	clay.SetLayoutDimensions({1280, 800})
	clay.BeginLayout()
	if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(1280), clay.SizingFixed(800)}, layoutDirection = .TopToBottom}}) {
		atlas_tab_jobs(900)
	}
	cmds := clay.EndLayout(0)
	saw_empty, saw_loading := false, false
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		txt := string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length])
		if strings.contains(txt, "No scheduled jobs yet") do saw_empty = true
		if strings.contains(txt, "Loading scheduled jobs") do saw_loading = true
	}
	atlas_page.ov_load.loading = false
	testing.expect(t, saw_empty, "Atlas Jobs shows No scheduled jobs yet when state.jobs is empty")
	testing.expect(t, !saw_loading, "Atlas Jobs never flashes Loading scheduled jobs… on ov_load")

	// (b) Duplicate job ID row lookup: row 0 is healthy, row 1 has the same ID with err != "".
	//     Row 1's tooltip and click MUST use row 1's state (disabled with its error), NOT row 0!
	//     Verify BOTH Atlas Jobs tab AND Jobs sidebar (ui_jobs.odin).
	append(&state.jobs, core.Job_Row{id = "dup", name = "Good dup", enabled = true})
	append(&state.jobs, core.Job_Row{id = "dup", name = "Broken dup", enabled = true, err = "duplicate job id"})
	atlas_jobs_sync_ids()
	tip1, _ := atlas_page_tip(Hit_Atlas{what = .Job_Run, idx = 1})
	testing.expect(t, strings.contains(tip1, "duplicate job id"), tip1)
	toast_clear()
	atlas_page_click(Hit_Atlas{what = .Job_Run, idx = 1})
	core.inbox_drain()
	testing.expect_value(t, toast.text, "") // disabled click sent nothing (did not trigger row 0!)

	// Jobs sidebar: verify row-index lookup (job_row_at) distinguishes duplicate IDs on BOTH .Row
	// tooltip and expanded .Button Run_Now tooltip (where row 0 is running and row 1 is idle).
	state.settings.folders[.Jobs] = "/tmp"
	state.layout.left_open = true
	state.layout.left_tab = .Jobs
	_ = ui_layout(1280, 800)
	sb_row_tip, _ := jobs_tip(Hit_Jobs{what = .Row, index = 1})
	testing.expect(t, strings.contains(sb_row_tip, "Broken dup"), sb_row_tip)
	// Row 0 is running, row 1 is idle with the same id "dup": row 1's Run_Now button must report
	// row 1 ("Run it now"), NOT row 0 ("already running")!
	state.jobs[0].running = true
	state.jobs[1].err = ""
	jobs_click(Hit_Jobs{what = .Row, index = 0}) // expands "dup"
	_ = ui_layout(1280, 800)
	sb_btn_idx := jobs_run_now_button_for_row(1)
	testing.expect(t, sb_btn_idx >= 0, "sidebar drew Run_Now button for duplicate row 1")
	if sb_btn_idx >= 0 {
		sb_tip, _ := jobs_tip(Hit_Jobs{what = .Button, index = sb_btn_idx})
		testing.expect_value(t, sb_tip, "Run it now")
	}
	jobs_click(Hit_Jobs{what = .Row, index = 0}) // collapse back
	state.settings.folders[.Jobs] = ""
	clear(&state.jobs)

	// (c) Atlas preview timeout vs confirm timeout (separate-core fake socket with elapsed sent_at).
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	saved_atlas := atlas_page
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		atlas_inst_adopt_op_clear(abandon = false)
		atlas_inst_adopt_clear()
		atlas_skill_adopt_op_clear(abandon = false)
		atlas_skill_adopt_clear()
		atlas_adopt_restore_op_clear(abandon = false)
		atlas_adopt_confirm_clear()
		// Clean up any loads started by atlas_refresh_all() so nothing leaks to later tests.
		loads := [18]^Atlas_Async_Load{
			&atlas_page.ov_load, &atlas_page.prop_load, &atlas_page.pol_load,
			&atlas_page.rej_load, &atlas_page.mods_load, &atlas_page.mem_browse_load,
			&atlas_page.mem_search_load, &atlas_page.mem_open_load, &atlas_page.skills_load,
			&atlas_page.inst_load, &atlas_page.adopt_load, &atlas_page.rules_load,
			&atlas_page.led_load, &atlas_page.inst_adopt_load, &atlas_page.skill_adopt_load,
			&atlas_page.skills_trust_all_load, &atlas_page.adopt_restore_load, &atlas_page.skill_scope_load,
		}
		for l in loads {
			delete(l.req_id, heap)
			delete(l.err, heap)
			l^ = {}
		}
		atlas_page.tab = saved_atlas.tab
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	// Make Atlas session active so atlas_page_tick() returns true on poll activity.
	s_home := core.Open_Session{id = 90, home = true, cwd = strings.clone("/tmp")}
	append(&state.open_sessions, s_home)
	state.current_session = 90

	// Read-only preview timeout -> error toast "Timed out loading preview" (NOT background msg!).
	atlas_page.inst_adopt_op = .Preview
	atlas_page.inst_adopt_load.loading = true
	atlas_page.inst_adopt_load.req_id = strings.clone("req-prev-1", heap)
	atlas_page.inst_adopt_load.sock = rawptr(client.sock)
	atlas_page.inst_adopt_load.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	toast_clear()
	testing.expect(t, atlas_page_tick(), "preview timeout polled")
	testing.expect(t, toast.err && toast.text == "Timed out loading preview", toast.text)

	// Confirm mutation timeout -> clears armed confirm banner AND shows background refreshing toast.
	atlas_page.inst_adopt.active = true
	atlas_page.inst_adopt_op = .Confirm
	atlas_page.inst_adopt_load.loading = true
	atlas_page.inst_adopt_load.req_id = strings.clone("req-conf-1", heap)
	atlas_page.inst_adopt_load.sock = rawptr(client.sock)
	atlas_page.inst_adopt_load.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	toast_clear()
	testing.expect(t, atlas_page_tick(), "confirm timeout polled")
	testing.expect(t, !atlas_page.inst_adopt.active, "armed confirm banner cleared on timeout")
	testing.expect(t, !toast.err && toast.text == "Still running in the background — refreshing", toast.text)

	// Skill adopt Single_Confirm timeout -> clears skill_adopt banner AND shows background refreshing toast.
	atlas_page.skill_adopt.active = true
	atlas_page.skill_adopt_op = .Single_Confirm
	atlas_page.skill_adopt_load.loading = true
	atlas_page.skill_adopt_load.req_id = strings.clone("req-sk-conf-1", heap)
	atlas_page.skill_adopt_load.sock = rawptr(client.sock)
	atlas_page.skill_adopt_load.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	toast_clear()
	testing.expect(t, atlas_page_tick(), "skill adopt confirm timeout polled")
	testing.expect(t, !atlas_page.skill_adopt.active, "armed skill_adopt banner cleared on timeout")
	testing.expect(t, !toast.err && toast.text == "Still running in the background — refreshing", toast.text)

	// Restore mutation timeout -> clears armed adopt_confirm banner AND shows background refreshing toast.
	atlas_page.adopt_confirm.active = true
	atlas_page.adopt_restore_load.loading = true
	atlas_page.adopt_restore_load.req_id = strings.clone("req-rest-1", heap)
	atlas_page.adopt_restore_load.sock = rawptr(client.sock)
	atlas_page.adopt_restore_load.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	toast_clear()
	testing.expect(t, atlas_page_tick(), "restore timeout polled")
	testing.expect(t, !atlas_page.adopt_confirm.active, "armed restore confirm banner cleared on timeout")
	testing.expect(t, !toast.err && toast.text == "Still running in the background — refreshing", toast.text)
}

// 18. ui_run preserves r.pending (setup_run reports timeout) and detached .New_File respects
//     settings_page_shown() when user navigated to Deck (current_session == 0).
@(test)
feedback_round2_ui_run_pending_and_detached_new_file :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fb_reset()
	defer fb_reset()

	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()
	saved_client := client
	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	client.sock = &sock_win
	defer {
		settings_page_async_clear(abandon = false)
		cw.sock_destroy(&sock_win)
		cw.sock_destroy(&sock_core)
		for k, r in client.results {
			delete(k, heap)
			core.result_free(r)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
		delete(client.focus_wait, heap)
		client = saved_client
	}

	// (a) Separate core does not reply within CLIENT_WAIT -> ui_run preserves pending=true,
	//     so setup_run reports a timeout error instead of fake success!
	r_pend := ui_run(core.Rename_Claude_Account{account = "a", label = "b", harness = .Claude})
	testing.expect(t, r_pend.pending, "ui_run preserves pending=true on separate-core timeout")
	ok_s, err_s := setup_run(core.Rename_Claude_Account{account = "a", label = "b", harness = .Claude}, "fallback")
	testing.expect(t, !ok_s && strings.contains(err_s, "Timed out"), err_s)

	// (b) Detached .New_File completes after user moved from Settings to Deck (current_session==0,
	//     settings_page_shown()==false): toasts "Created note.md" instead of calling sp_open_file!
	spage.on = false
	deck.on = true
	state.current_session = 0
	req_id := strings.clone("req-newfile-1", heap)
	append(&spage.detached_edits, Sp_Detached_Edit{
		op = Client_Async{
			active  = true,
			req_id  = req_id,
			sock    = rawptr(client.sock),
			sent_at = time.tick_now(),
		},
		kind         = .New_File,
		pending_path = strings.clone("/tmp/note.md", heap),
	})
	client.results[strings.clone("req-newfile-1", heap)] = core.Result{ok = true}
	toast_clear()
	testing.expect(t, settings_page_tick(), "detached New_File polled")
	testing.expect(t, !toast.err && toast.text == "Created note.md", toast.text)
}
