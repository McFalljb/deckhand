package main

// Tests for feat/atlas-async-polish:
// - Non-blocking separate-core dispatch for remaining Atlas actions (no false-success pending toasts,
//   in-flight double-submit guards, error/link-loss recovery, stale Policy_Check superseding)
// - Trackpad scroll accumulators for Command Palette and Changes list
// - Atlas palette section actions, keyboard tab cycling (⌃Tab / ⌃⇧Tab, ⌘[ / ⌘], ⇧⌘[ / ⇧⌘]),
//   ⌘1–9 routing while Atlas is open, separate Atlas file-tab strip, and hidden-tab leak fixes
//   (⌘V / CLIPBOARD_PASTED, ⌘W, browser_polish_event ⌘F)
// - Peek "Answer…" button for local tabs with open action items

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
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
ap_ui :: proc() -> bool {
	@(static) ready: bool
	if ready do return true
	if font.size == 0 {
		app.dpi = 1
		font.size = ATLAS_MIN
		font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4, runtime.heap_allocator())
		if !fonts_apply(theme_font_config(theme()), 1) do return false
		ui_init()
	}
	ready = true
	return true
}

@(private = "file")
ap_load_clear :: proc(l: ^Atlas_Async_Load) {
	heap := runtime.heap_allocator()
	delete(l.req_id, heap)
	delete(l.err, heap)
	l^ = {}
}

@(private = "file")
ap_has_cmd :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> bool {
	for _ in 0 ..< 32 {
		cw.sock_wait(sock_core, 50)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		if strings.contains(string(f.payload), want_type) do return true
	}
	return false
}

@(private = "file")
ap_read_cmd_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
	for _ in 0 ..< 16 {
		cw.sock_wait(sock_core, 50)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if strings.contains(text, want_type) {
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 {
					return strings.clone(rest[:end], context.temp_allocator)
				}
			}
			break
		}
	}
	return ""
}

@(private = "file")
ap_read_cmd_ids_now :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> [dynamic]string {
	ids := make([dynamic]string, 0, 4, context.temp_allocator)
	for _ in 0 ..< 64 {
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if strings.contains(text, want_type) {
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 {
					append(&ids, strings.clone(rest[:end], context.temp_allocator))
				}
			}
		}
	}
	return ids
}

@(private = "file")
ap_send_reply :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(sock_core)
}

@(private = "file")
ap_atlas_cleanup :: proc() {
	heap := runtime.heap_allocator()
	atlas_ops_clear()
	atlas_skill_picker_clear()
	atlas_skill_remove_confirm_clear()
	atlas_file_close_all()
	if atlas_page.ov_arena_init do virtual.arena_destroy(&atlas_page.ov_arena)
	if atlas_page.prop_arena_init do virtual.arena_destroy(&atlas_page.prop_arena)
	if atlas_page.pol_arena_init do virtual.arena_destroy(&atlas_page.pol_arena)
	if atlas_page.rej_arena_init do virtual.arena_destroy(&atlas_page.rej_arena)
	if atlas_page.mods_arena_init do virtual.arena_destroy(&atlas_page.mods_arena)
	if atlas_page.mem_browse_arena_init do virtual.arena_destroy(&atlas_page.mem_browse_arena)
	if atlas_page.mem_browse_stage.arena_init do virtual.arena_destroy(&atlas_page.mem_browse_stage.arena)
	if atlas_page.mem_arena_init do virtual.arena_destroy(&atlas_page.mem_arena)
	if atlas_page.mem_open_arena_init do virtual.arena_destroy(&atlas_page.mem_open_arena)
	if atlas_page.skills_arena_init do virtual.arena_destroy(&atlas_page.skills_arena)
	if atlas_page.inst_arena_init do virtual.arena_destroy(&atlas_page.inst_arena)
	if atlas_page.adopt_arena_init do virtual.arena_destroy(&atlas_page.adopt_arena)
	if atlas_page.rules_arena_init do virtual.arena_destroy(&atlas_page.rules_arena)
	if atlas_page.led_arena_init do virtual.arena_destroy(&atlas_page.led_arena)
	loads := [18]^Atlas_Async_Load{
		&atlas_page.ov_load,
		&atlas_page.prop_load,
		&atlas_page.pol_load,
		&atlas_page.rej_load,
		&atlas_page.mods_load,
		&atlas_page.mem_browse_load,
		&atlas_page.mem_search_load,
		&atlas_page.mem_open_load,
		&atlas_page.skills_load,
		&atlas_page.inst_load,
		&atlas_page.adopt_load,
		&atlas_page.rules_load,
		&atlas_page.led_load,
		&atlas_page.inst_adopt_load,
		&atlas_page.skill_adopt_load,
		&atlas_page.skills_trust_all_load,
		&atlas_page.adopt_restore_load,
		&atlas_page.skill_scope_load,
	}
	for l in loads {
		delete(l.req_id, heap)
		delete(l.err, heap)
	}
	delete(atlas_page.inbox_selected_id)
	delete(atlas_page.inbox_expanded_id)
	delete(atlas_page.mem_selected_id)
	delete(atlas_page.mem_forget_confirm_id)
	delete(atlas_page.mem_curate_err)
	delete(atlas_page.mem_field.buf)
	delete(atlas_page.sr_field.buf)
	delete(atlas_page.file_tabs)
}

// Separate-core socketpair tests proving the 7 false-success actions (ledger undo/check, drift
// lint, curator, review, policy suggest, synthesis) dispatch without blocking, NEVER toast
// success while in flight, and toast/refresh accurately when the late reply arrives.
@(test)
atlas_actions_async_no_false_success_toast :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
	}

	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results {
			core.result_free(r)
			delete(k, heap)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
	}

	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

	atlas_page = {tab = .History_Safety, prev_tab = .History_Safety, active_file = -1, inbox_expanded = -1}
	defer ap_atlas_cleanup()
	_ = virtual.arena_init_growing(&atlas_page.rules_arena)
	atlas_page.rules_arena_init = true

	// 1. atlas_ledger_undo: non-blocking, no false "Reverted" toast while pending, double-click guarded, error reply shows error.
	t0 := time.tick_now()
	_ = atlas_ledger_undo(42)
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "atlas_ledger_undo must not block")
	testing.expect_value(t, toast.text, "")
	_ = atlas_ledger_undo(42) // duplicate while in flight ignored
	undo_ids := ap_read_cmd_ids_now(&sock_core, `"ledger_undo"`)
	testing.expect_value(t, len(undo_ids), 1)
	if len(undo_ids) == 1 {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"already reverted"}}}}`, undo_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, toast.text, "already reverted")
		testing.expect(t, toast.err, "undo failure is error toast")
	}
	toast_clear()
	_ = atlas_ledger_undo(43)
	testing.expect_value(t, toast.text, "")
	if uid := ap_read_cmd_id(&sock_core, `"ledger_undo"`); uid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, uid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, toast.text, "Reverted change #43")
		testing.expect(t, !toast.err, "undo success is normal toast")
	}

	// 2. atlas_ledger_check: non-blocking, no toast while pending, parses counts on late reply.
	toast_clear()
	t1 := time.tick_now()
	atlas_ledger_check()
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "atlas_ledger_check must not block")
	testing.expect_value(t, toast.text, "")
	testing.expect(t, !atlas_page.led_checked, "led_checked stays false until reply arrives")
	if cid := ap_read_cmd_id(&sock_core, `"ledger_check"`); cid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"checked":5,"clean":4}}}}}}`, cid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, atlas_page.led_checked, "led_checked set on reply")
		testing.expect_value(t, atlas_page.led_oob_count, 1)
		testing.expect_value(t, toast.text, "1 out-of-band edit(s) found")
		testing.expect(t, toast.err, "oob edit toast is error")
	}

	// 3. atlas_drift_lint_run: non-blocking, no toast while pending, sets drift_summary on reply.
	toast_clear()
	atlas_drift_lint_run()
	testing.expect_value(t, toast.text, "")
	testing.expect_value(t, atlas_page.drift_summary, "")
	if did := ap_read_cmd_id(&sock_core, `"rule_drift_lint"`); did != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"files_scanned":3,"warning_count":0}}}}}}`, did))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, atlas_page.drift_summary, "Drift lint clean (3 files scanned)")
		testing.expect_value(t, toast.text, "Drift lint clean (3 files scanned)")
	}

	// 4. atlas_curator_run: non-blocking, no toast while pending, parses stale_candidates on reply.
	toast_clear()
	atlas_curator_run()
	testing.expect_value(t, toast.text, "")
	if cur_id := ap_read_cmd_id(&sock_core, `"curator_report"`); cur_id != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"skills_summary":{{"stale_candidates":2}}}}}}}}`, cur_id))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, toast.text, "Curator report ready (2 stale skill candidate(s))")
	}

	// 5. atlas_review_run: non-blocking, no toast while pending, parses skipped reason on reply.
	toast_clear()
	atlas_review_run()
	testing.expect_value(t, toast.text, "")
	if rid := ap_read_cmd_id(&sock_core, `"review_run"`); rid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"skipped":true,"skip_reason":"no new sessions"}}}}}}`, rid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, toast.text, "Review skipped: no new sessions")
	}

	// 6. atlas_policy_suggest_run: non-blocking, no toast while pending, parses staged count on reply.
	toast_clear()
	atlas_policy_suggest_run()
	testing.expect_value(t, toast.text, "")
	if psid := ap_read_cmd_id(&sock_core, `"policy_suggest"`); psid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"staged":3}}}}}}`, psid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, toast.text, "Found 3 recurring loop pattern(s) — added to Inbox")
	}

	// 7. Synthesis_Run: non-blocking, no toast while pending, updates synthesis_active on launched reply.
	toast_clear()
	atlas_page_click({what = .Synthesis_Run})
	testing.expect_value(t, toast.text, "")
	testing.expect(t, !atlas_page.overview.synthesis_active, "synthesis_active false before reply")
	if sid := ap_read_cmd_id(&sock_core, `"synthesis_run"`); sid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"launched":true,"eligible_count":2}}}}}}`, sid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, atlas_page.overview.synthesis_active, "synthesis_active true after reply")
		testing.expect_value(t, toast.text, "Checking recurring session patterns in the background")
	}

	client.sock = nil
}

// Separate-core socketpair tests for Inbox A/X/D triage, Policy_Check superseding, and link-loss recovery.
@(test)
atlas_inbox_triage_and_policy_check_async :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
	}

	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results {
			core.result_free(r)
			delete(k, heap)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
	}

	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

	atlas_page = {tab = .Inbox, prev_tab = .Inbox, active_file = -1, inbox_expanded = -1}
	defer ap_atlas_cleanup()
	_ = virtual.arena_init_growing(&atlas_page.prop_arena)
	atlas_page.prop_arena_init = true
	pa := virtual.arena_allocator(&atlas_page.prop_arena)
	atlas_page.proposals = make([dynamic]Atlas_Proposal_Row, 0, 4, pa)
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-1", kind = "memory", summary = "Use rg over grep"})
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-2", kind = "policy", policy_kind = "error_streak_redirect", policy_threshold = 4, scope_projects = "/tmp/repo", summary = "Loop guard"})
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-3", kind = "memory", summary = "Run tests"})

	// 1. Inbox approve (A): non-blocking, marks mutating, NO toast while pending, double-submit guarded.
	atlas_inbox_set_selected(0)
	t0 := time.tick_now()
	testing.expect(t, atlas_inbox_triage("approve"), "approve dispatched")
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "inbox triage must not block")
	testing.expect(t, atlas_page.proposals[0].mutating, "proposal marked mutating while in flight")
	testing.expect_value(t, len(atlas_page.proposals), 3)
	testing.expect_value(t, toast.text, "")

	// Duplicate approve while in flight must NOT dispatch a second Proposal_Approve.
	_ = atlas_inbox_triage("approve")
	testing.expect_value(t, toast.text, "Already updating this item…")
	app_ids := ap_read_cmd_ids_now(&sock_core, `"proposal_approve"`)
	testing.expect_value(t, len(app_ids), 1)

	// Error reply clears mutating and leaves card intact.
	toast_clear()
	if len(app_ids) == 1 {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"stale proposal"}}}}`, app_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.proposals[0].mutating, "mutating cleared on error")
		testing.expect_value(t, len(atlas_page.proposals), 3)
		testing.expect_value(t, toast.text, "stale proposal")
		testing.expect(t, toast.err, "error toast shown")
	}

	// Dismiss (D) succeeds on late reply -> removes card and toasts.
	toast_clear()
	testing.expect(t, atlas_inbox_triage("dismiss"), "dismiss dispatched")
	testing.expect_value(t, toast.text, "")
	if did := ap_read_cmd_id(&sock_core, `"proposal_dismiss"`); did != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, did))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, len(atlas_page.proposals), 2)
		testing.expect_value(t, atlas_page.proposals[0].id, "p-2")
		testing.expect(t, strings.contains(toast.text, "History & Safety"), "dismiss toast shown after reply")
	}

	// 2. Policy_Check superseding: rapid toggle abandons first request, applies second reply cleanly.
	atlas_proposal_set_broad_projects(0, true)
	pc1 := ap_read_cmd_id(&sock_core, `"policy_check"`)
	testing.expect(t, pc1 != "", "first policy_check sent")
	atlas_proposal_set_broad_projects(0, false)
	pc2 := ap_read_cmd_id(&sock_core, `"policy_check"`)
	testing.expect(t, pc2 != "" && pc2 != pc1, "second policy_check sent")
	testing.expect(t, pc1 in client.abandoned, "superseded policy_check abandoned")
	ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"summary_text":"stale broad"}}}}}}`, pc1))
	ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"summary_text":"2 of 25 sessions"}}}}}}`, pc2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.proposals[0].live_check_summary, "2 of 25 sessions")

	// 3. Link loss clears mutating on in-flight dismiss_once (X) and surfaces LOST_NOTE.
	toast_clear()
	atlas_inbox_set_selected(1) // p-3
	testing.expect(t, atlas_inbox_triage("dismiss_once"), "dismiss_once dispatched")
	testing.expect(t, atlas_page.proposals[1].mutating, "p-3 mutating")
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.proposals[1].mutating, "p-3 mutating cleared on link loss")
	testing.expect_value(t, toast.text, LOST_NOTE)
	testing.expect(t, toast.err, "link loss toast is error")

	client.sock = nil
}

// Trackpad scroll accumulators: 0.1 deltas accumulate to whole rows in Command Palette and do NOT
// jump 1 row per tiny delta in the Changes list.
@(test)
trackpad_scroll_accumulators_palette_and_changes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !ap_ui() do return
	saved_state := state^
	saved_palette := palette
	saved_views := core.changes_views
	saved_repos := core.changes_repos
	defer {
		state^ = saved_state
		palette = saved_palette
		core.changes_views = saved_views
		core.changes_repos = saved_repos
	}

	// 1. Command Palette scroll accumulator
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	palette_reset()
	state.focus_widget = "palette"
	testing.expect(t, len(palette_results()) > PALETTE_ROWS + 2, "palette has scrollable rows")

	e := sapp.Event{type = .MOUSE_SCROLL, scroll_y = -0.1}
	for _ in 0 ..< 9 {
		testing.expect(t, widget_event(&e), "palette consumes fractional scroll")
		testing.expect_value(t, palette.first, 0)
	}
	testing.expect(t, widget_event(&e), "10th 0.1 delta crosses 1 row")
	testing.expect_value(t, palette.first, 1)

	// Resetting / closing palette clears accumulated remainder.
	palette.scroll_acc = -0.6
	state.focus_widget = ""
	palette_sync()
	testing.expect_value(t, palette.scroll_acc, f32(0))

	// 2. Changes list scroll accumulator
	core.changes_views = make(map[u64]^core.Changes_View, runtime.heap_allocator())
	core.changes_repos = make([dynamic]^core.Changes_Repo, runtime.heap_allocator())
	defer {
		for _, v in core.changes_views do free(v)
		delete(core.changes_views)
		for r in core.changes_repos {
			delete(r.files)
			free(r)
		}
		delete(core.changes_repos)
	}

	repo := new(core.Changes_Repo)
	repo.root = "/tmp/ch-scroll-repo"
	repo.loaded = true
	for i in 0 ..< 30 {
		append(&repo.files, core.Change_File{path = fmt.tprintf("file_%02d.odin", i), scope = .Uncommitted, status = 'M'})
	}
	append(&core.changes_repos, repo)

	ch_tab := core.Tab{id = 910, title = "Changes", kind = core.Changes_Tab{root = repo.root}, status = .Running}
	sess := core.Open_Session{id = 900, project_id = 1, cwd = repo.root, active_tab = ch_tab.id}
	append(&sess.tabs, ch_tab)
	core.session_panes_init(&sess)
	append(&state.open_sessions, sess)
	state.current_session = sess.id
	state.focus_widget = ""

	v := new(core.Changes_View)
	v.tab_id = ch_tab.id
	v.root = repo.root
	core.changes_views[ch_tab.id] = v

	_ = ui_layout(1200, 800)
	list_el := clay.GetElementData(clay.ID("ch_list"))
	testing.expect(t, list_el.found && list_el.boundingBox.width > 0, "ch_list laid out")
	mx := list_el.boundingBox.x + list_el.boundingBox.width / 2
	my := list_el.boundingBox.y + list_el.boundingBox.height / 2

	fp := core.session_focused_pane(&state.open_sessions[0])
	ce := sapp.Event{type = .MOUSE_SCROLL, mouse_x = mx, mouse_y = my, scroll_y = -0.1}
	for _ in 0 ..< 9 {
		testing.expect(t, changes_event(fp, &ce), "changes list consumes fractional scroll")
		testing.expect_value(t, v.list_top, 0) // must NOT overshoot 1 row per 0.1 tick
	}
	testing.expect(t, changes_event(fp, &ce), "10th 0.1 delta moves 1 row")
	testing.expect_value(t, v.list_top, 1)
}

// Atlas keyboard navigation (palette section jumps, ⌃Tab/⌃⇧Tab, ⌘[/⌘], ⇧⌘[/⇧⌘], ⌘1–9),
// separate file-tab strip layout, and the 3 hidden-tab leak fixes (⌘V, ⌘W, browser ⌘F).
@(test)
atlas_keyboard_nav_file_strip_and_leak_fixes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !ap_ui() do return
	saved_state := state^
	saved_atlas := atlas_page
	saved_os := win_os
	saved_browsers := browsers
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		ap_atlas_cleanup()
		atlas_page = saved_atlas
		state^ = saved_state
		win_os = saved_os
		browsers = saved_browsers
	}

	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	atlas_page = {tab = .Chat, prev_tab = .Chat, active_file = -1, inbox_expanded = -1}
	win_os = {set_clipboard = proc(s: string) {}, get_clipboard = proc() -> string {return "SECRET_PASTE"}}

	// Hidden project session with 3 tabs: pi (main), shell, browser.
	ps := core.Open_Session{id = 50, project_id = 1, cwd = "/tmp", active_tab = 502}
	append(&ps.tabs, core.Tab{id = 501, title = "pi", kind = core.Pi_Tab{}, has_term = true, status = .Running})
	append(&ps.tabs, core.Tab{id = 502, title = "shell", kind = core.Shell_Tab{}, has_term = true, status = .Running})
	append(&ps.tabs, core.Tab{id = 503, title = "web", kind = core.Browser_Tab{url = "https://example.com"}, status = .Running})
	core.session_panes_init(&ps)
	append(&state.open_sessions, ps)
	state.current_session = 50

	hs := core.Open_Session{id = 51, home = true, cwd = "/tmp", active_tab = 511}
	append(&hs.tabs, core.Tab{id = 511, title = "Atlas", kind = core.Pi_Tab{}, has_term = true, status = .Running})
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 51
	state.home_open = true

	// 1. Direct section palette actions open exact Atlas tabs.
	section_cases := [7]struct {
		id:  string,
		tab: Atlas_Tab,
	}{
		{"atlas_tab_inbox", .Inbox},
		{"atlas_tab_memory", .Memory},
		{"atlas_tab_skills_rules", .Skills_Rules},
		{"atlas_tab_mods", .Mods},
		{"atlas_tab_jobs", .Jobs},
		{"atlas_tab_history_safety", .History_Safety},
		{"atlas_tab_chat", .Chat},
	}
	for sc in section_cases {
		action_run(sc.id)
		testing.expect_value(t, atlas_page.tab, sc.tab)
		testing.expect(t, atlas_page_shown(), "Atlas open after section action")
	}

	// 2. ⌃Tab / ⌃⇧Tab, ⌘[ / ⌘], ⇧⌘[ / ⇧⌘], and ⌘1–9 route to Atlas (never hidden project tab).
	atlas_select_tab(.Chat)
	state.focus_widget = ""
	ev := sapp.Event{type = .KEY_DOWN, key_code = .TAB, modifiers = sapp.MODIFIER_CTRL}
	event(&ev)
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Inbox)

	ev = sapp.Event{type = .KEY_DOWN, key_code = .TAB, modifiers = sapp.MODIFIER_CTRL | sapp.MODIFIER_SHIFT}
	event(&ev)
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Chat)

	ev = sapp.Event{type = .KEY_DOWN, key_code = .RIGHT_BRACKET, modifiers = sapp.MODIFIER_SUPER}
	event(&ev)
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Inbox)

	ev = sapp.Event{type = .KEY_DOWN, key_code = .LEFT_BRACKET, modifiers = sapp.MODIFIER_SUPER}
	event(&ev)
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Chat)

	action_run("next_tab")
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Inbox)
	action_run("prev_tab")
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Chat)

	// ⌘4 -> Instructions & Skills; hidden project active_tab MUST remain 502!
	ev = sapp.Event{type = .KEY_DOWN, key_code = ._4, modifiers = sapp.MODIFIER_SUPER}
	event(&ev)
	core.inbox_drain()
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Skills_Rules)
	testing.expect_value(t, state.open_sessions[0].active_tab, u64(502))

	// ⌘8 / ⌘9 while Atlas is open must NOT switch hidden project tab either.
	ev = sapp.Event{type = .KEY_DOWN, key_code = ._9, modifiers = sapp.MODIFIER_SUPER}
	event(&ev)
	core.inbox_drain()
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Skills_Rules)
	testing.expect_value(t, state.open_sessions[0].active_tab, u64(502))

	// 3. Hidden-tab leak 1: CLIPBOARD_PASTED on Memory tab (no focused field) must NOT leak to hidden shell.
	atlas_select_tab(.Memory)
	state.focus_widget = ""
	paste_ev := sapp.Event{type = .CLIPBOARD_PASTED}
	testing.expect(t, atlas_page_event(&paste_ev), "CLIPBOARD_PASTED consumed on non-Chat Atlas tab")

	// 4. Hidden-tab leak 2: ⌘W on non-file Atlas tab must NOT close hidden shell tab 502.
	ev_w := sapp.Event{type = .KEY_DOWN, key_code = .W, modifiers = sapp.MODIFIER_SUPER}
	event(&ev_w)
	core.inbox_drain()
	testing.expect_value(t, len(state.open_sessions[0].tabs), 3)
	testing.expect(t, atlas_page_shown(), "⌘W on Memory tab keeps Atlas open")

	// 5. Separate file-tab strip + ⌘W closing active Atlas file tab (clean & dirty) + browser ⌘F isolation.
	_ = ui_layout(1280, 820)
	testing.expect(t, !clay.GetElementData(clay.ID("atlas_file_tabs")).found, "no secondary strip when 0 file tabs")

	tmp_path := fmt.tprintf("/tmp/atlas_polish_test_%d.md", os.get_pid())
	_ = os.write_entire_file(tmp_path, transmute([]u8)string("# Hello Atlas\nline two\n"))
	defer os.remove(tmp_path)

	testing.expect(t, atlas_file_open(tmp_path, "TEST.md"), "opened Atlas file tab")
	_ = ui_layout(1280, 820)
	tabs_el := clay.GetElementData(clay.ID("atlas_tabs"))
	ftabs_el := clay.GetElementData(clay.ID("atlas_file_tabs"))
	ftab0_el := clay.GetElementData(clay.ID("atlas_ftab", 0))
	testing.expect(t, tabs_el.found && ftabs_el.found && ftab0_el.found, "secondary file-tab strip laid out")
	testing.expectf(t, ftabs_el.boundingBox.y >= tabs_el.boundingBox.y + tabs_el.boundingBox.height - 1,
		"file-tab strip must sit below section tabs (%.1f >= %.1f)", ftabs_el.boundingBox.y, tabs_el.boundingBox.y + tabs_el.boundingBox.height)

	// Hidden-tab leak 3: make hidden project's active tab a Browser_Tab with a Browser;
	// pressing ⌘F on the Atlas file tab must open the Atlas editor's find bar, NOT the hidden browser's!
	state.open_sessions[0].active_tab = 503
	state.open_sessions[0].panes[0].active = 503
	bv := new(Browser)
	bv.tab_id = 503
	bv.cef = 1
	browsers = make(map[u64]^Browser, runtime.heap_allocator())
	browsers[503] = bv
	defer {
		delete(browsers)
		free(bv)
	}
	page_find_tab = 0
	ev_f := sapp.Event{type = .KEY_DOWN, key_code = .F, modifiers = sapp.MODIFIER_SUPER}
	event(&ev_f)
	core.inbox_drain()
	testing.expect(t, page_find_tab != 503, "hidden browser must NOT steal ⌘F while Atlas is open")
	testing.expect_value(t, state.focus_widget, "editor_find")
	ui_do(core.Set_Focus{""})
	core.inbox_drain()

	// Dirty file tab + ⌘W -> sets confirm_close, keeps both file tab and hidden project tabs open!
	ft := atlas_active_file()
	testing.expect(t, ft != nil && ft.ed != nil, "active file tab editor")
	ed_insert(ft.ed, "edited")
	testing.expect(t, editor_dirty(ft.ed), "editor dirty")
	event(&ev_w)
	core.inbox_drain()
	testing.expect(t, len(atlas_page.file_tabs) == 1 && atlas_page.file_tabs[0].confirm_close, "⌘W on dirty file tab asks confirm_close")
	testing.expect_value(t, len(state.open_sessions[0].tabs), 3)

	// Clean file tab + ⌘W -> closes Atlas file tab, leaves hidden project tabs untouched!
	atlas_page.file_tabs[0].confirm_close = false
	_ = editor_save(ft.ed)
	testing.expect(t, !editor_dirty(ft.ed), "editor clean")
	event(&ev_w)
	core.inbox_drain()
	testing.expect_value(t, len(atlas_page.file_tabs), 0)
	testing.expect_value(t, atlas_page.active_file, -1)
	testing.expect_value(t, len(state.open_sessions[0].tabs), 3)

	// 6. Closing a background file tab from the secondary strip while viewing another section
	//    must keep the currently viewed section active (Memory -> open file -> ⌘6 Jobs -> × -> stays on Jobs).
	atlas_select_tab(.Memory)
	testing.expect(t, atlas_file_open(tmp_path, "TEST.md"), "opened Atlas file tab from Memory")
	testing.expect_value(t, atlas_page.active_file, 0)
	ev_6 := sapp.Event{type = .KEY_DOWN, key_code = ._6, modifiers = sapp.MODIFIER_SUPER}
	event(&ev_6)
	core.inbox_drain()
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Jobs)
	testing.expect_value(t, atlas_page.active_file, -1)
	atlas_page_click({what = .File_Tab_Close, idx = 0})
	testing.expect_value(t, len(atlas_page.file_tabs), 0)
	testing.expect_value(t, atlas_page.active_file, -1)
	testing.expect_value(t, atlas_page.tab, Atlas_Tab.Jobs)

	// 7. Hidden-project pane & tab shortcuts (⌘D, ⇧⌘D, ⇧⌘W, ⌃⌘←, ⌘T, ⇧⌘T) must NEVER mutate
	//    the hidden project session's panes or tabs while Atlas is open.
	state.focus_widget = ""
	pane_ev_d := sapp.Event{type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SUPER}
	event(&pane_ev_d)
	pane_ev_sd := sapp.Event{type = .KEY_DOWN, key_code = .D, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	event(&pane_ev_sd)
	pane_ev_sw := sapp.Event{type = .KEY_DOWN, key_code = .W, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	event(&pane_ev_sw)
	pane_ev_l := sapp.Event{type = .KEY_DOWN, key_code = .LEFT, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL}
	event(&pane_ev_l)
	ev_t := sapp.Event{type = .KEY_DOWN, key_code = .T, modifiers = sapp.MODIFIER_SUPER}
	event(&ev_t)
	ev_st := sapp.Event{type = .KEY_DOWN, key_code = .T, modifiers = sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT}
	event(&ev_st)
	core.inbox_drain()
	testing.expect_value(t, len(state.open_sessions[0].panes), 1)
	testing.expect_value(t, len(state.open_sessions[0].tabs), 3)
	testing.expect(t, !action_ok("split_right"), "split_right disabled while Atlas is shown")
	testing.expect(t, !action_ok("new_shell_tab"), "new_shell_tab disabled while Atlas is shown")
}

// Peek "Answer…" button for local tabs with open action items: closes Peek and opens the
// existing action-item answer overlay without switching the current session; hidden on remote tabs.
@(test)
peek_answer_button_opens_action_item_overlay :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !ap_ui() do return
	saved_state := state^
	saved_ai := action_item_ui
	defer {
		if action_item_open() do action_item_close(save_draft = false)
		action_item_ui = saved_ai
		pk_reset()
		state^ = saved_state
	}
	pk_reset()
	action_item_ui = {}

	pk_session(100, "current", pk_tab(101))
	t_wait := pk_tab(201, "waiting")
	ai := core.Action_Item{
		id     = strings.clone("ai-peek-1"),
		title  = strings.clone("Approve deploy?"),
		body   = strings.clone("Ship to staging?"),
		mode   = .Single,
		status = .Open,
		rev    = 1,
	}
	append(&ai.options, core.Action_Item_Option{label = strings.clone("Yes")}, core.Action_Item_Option{label = strings.clone("No")})
	append(&t_wait.action_items, ai)
	pk_session(200, "deploy", t_wait)
	state.current_session = 100
	_ = pk_view(101, 80, 24)
	_ = pk_view(201, 80, 24)

	testing.expect(t, peek_open_session(200), "peeks at session with open action item")
	cmds := ui_layout(1200, 800)
	peek_after_layout()
	_ = cmds

	ans_el := clay.GetElementData(clay.ID("peek_answer"))
	testing.expect(t, ans_el.found && ans_el.boundingBox.width > 0 && ans_el.boundingBox.height > 0, "Answer… button rendered in Peek")

	// Hit test on Answer… button returns Hit_Peek(.Answer).
	ax := ans_el.boundingBox.x + ans_el.boundingBox.width / 2
	ay := ans_el.boundingBox.y + ans_el.boundingBox.height / 2
	clay.SetPointerState({ax, ay}, false)
	testing.expect_value(t, ui_hit(), Hit(Hit_Peek(.Answer)))

	// Clicking Answer… closes Peek and opens the action-item overlay for tab 201, keeping session 100 on screen!
	pk_mouse(.MOUSE_DOWN, ax, ay)
	pk_mouse(.MOUSE_UP, ax, ay)
	core.inbox_drain()
	testing.expect(t, !peek_is_open(), "Peek closed after clicking Answer…")
	testing.expect(t, action_item_open(), "Action-item overlay opened")
	testing.expect_value(t, action_item_ui.tab_id, u64(201))
	testing.expect_value(t, action_item_ui.item_id, "ai-peek-1")
	testing.expect_value(t, state.current_session, u64(100))

	// Close overlay and verify remote-machine session does NOT render Answer…
	action_item_close(save_draft = false)
	machines := []core.Machine_View{{no = 1, name = "linuxbox", status = .Online}}
	state.machines = machines
	state.open_sessions[1].machine = 1
	testing.expect(t, peek_open_session(200), "peeks at remote session")
	_ = ui_layout(1200, 800)
	peek_after_layout()
	testing.expect(t, !clay.GetElementData(clay.ID("peek_answer")).found, "remote tab must not offer Answer…")
}

// Regression tests for PR #385 review findings:
// - P1: Async inbox triage reply for row 0 must preserve user's moved selection & expanded row 2.
// - P2: .File_Open_Project and .Job_Open run non-blocking; errors toast without closing Atlas.
// - P2: .Timed_Out clears mutating, shows error toast, and triggers atlas_refresh_all().
@(test)
atlas_review_fixes_inbox_selection_open_ops_and_timeout :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_state := state^
	saved_redraw := app.redraw
	saved_toast := toast
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		state^ = saved_state
		app.redraw = saved_redraw
	}

	client = {}
	client.attached = true
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		for k, r in client.results {
			core.result_free(r)
			delete(k, heap)
		}
		delete(client.results)
		for k in client.abandoned do delete(k, heap)
		delete(client.abandoned)
		for _, v in client.tab_facts_sent do delete(v, heap)
		delete(client.tab_facts_sent)
		delete(client.facts_sent, heap)
	}

	sock_win: cw.Sock_Transport
	sock_core: cw.Sock_Transport
	cw.sock_open(&sock_win, fds[0])
	cw.sock_open(&sock_core, fds[1])
	defer cw.sock_destroy(&sock_win)
	defer cw.sock_destroy(&sock_core)
	client.sock = &sock_win

	state.home_open = true
	atlas_page = {tab = .Inbox, prev_tab = .Inbox, active_file = -1, inbox_expanded = -1}
	defer ap_atlas_cleanup()
	_ = virtual.arena_init_growing(&atlas_page.prop_arena)
	atlas_page.prop_arena_init = true
	pa := virtual.arena_allocator(&atlas_page.prop_arena)
	atlas_page.proposals = make([dynamic]Atlas_Proposal_Row, 0, 3, pa)
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-0", kind = "memory", summary = "First"})
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-1", kind = "memory", summary = "Second"})
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = "p-2", kind = "memory", summary = "Third"})

	// 1. P1: Approve row 0, then move selection to row 2 and expand row 2 while row 0 is in flight.
	atlas_inbox_set_selected(0)
	testing.expect(t, atlas_inbox_triage("approve"), "approve dispatched for row 0")
	atlas_inbox_set_selected(2)
	atlas_inbox_set_expanded(2)
	testing.expect_value(t, atlas_page.inbox_selected, 2)
	testing.expect_value(t, atlas_page.inbox_selected_id, "p-2")
	testing.expect_value(t, atlas_page.inbox_expanded, 2)
	testing.expect_value(t, atlas_page.inbox_expanded_id, "p-2")

	aid := ap_read_cmd_id(&sock_core, `"proposal_approve"`)
	testing.expect(t, aid != "", "proposal_approve sent to core")
	if aid != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, aid))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect_value(t, len(atlas_page.proposals), 2)
		testing.expect_value(t, atlas_page.proposals[1].id, "p-2")
		testing.expect_value(t, atlas_page.inbox_selected, 1)
		testing.expect_value(t, atlas_page.inbox_selected_id, "p-2")
		testing.expect_value(t, atlas_page.inbox_expanded, 1)
		testing.expect_value(t, atlas_page.inbox_expanded_id, "p-2")
	}

	// 2. P2: .Timed_Out clears mutating, toasts error, and triggers refresh to reconcile UI.
	// Clear prior refresh loads first so we can verify Timed_Out starts a fresh one.
	ap_load_clear(&atlas_page.ov_load)
	ap_load_clear(&atlas_page.prop_load)
	toast_clear()
	atlas_inbox_set_selected(0) // p-1
	testing.expect(t, atlas_inbox_triage("dismiss_once"), "dismiss_once dispatched")
	testing.expect(t, atlas_page.proposals[0].mutating, "p-1 mutating while in flight")
	testing.expect_value(t, len(atlas_page.ops), 1)
	// Backdate sent_at past ATLAS_ACTION_TIMEOUT to trigger .Timed_Out deterministically.
	atlas_page.ops[0].async.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.proposals[0].mutating, "mutating cleared on timeout")
	testing.expect(t, toast.err && strings.contains(toast.text, "Timed out"), "timeout error toast shown")
	testing.expect(t, atlas_page.ov_load.loading && atlas_page.prop_load.loading, "atlas_refresh_all triggered after timeout")

	// 3. P2: .File_Open_Project and .Job_Open are non-blocking async; error keeps Atlas open, ok closes Atlas.
	tmp_path := fmt.tprintf("/tmp/atlas_async_open_test_%d.md", os.get_pid())
	_ = os.write_entire_file(tmp_path, transmute([]u8)string("# Open test\n"))
	defer os.remove(tmp_path)
	testing.expect(t, atlas_file_open(tmp_path, "OPEN.md"), "opened Atlas file tab")

	toast_clear()
	t0 := time.tick_now()
	atlas_page_click({what = .File_Open_Project})
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "File_Open_Project must not block")
	testing.expect(t, state.home_open, "Atlas stays open while Open_File is in flight")
	of_id := ap_read_cmd_id(&sock_core, `"open_file"`)
	testing.expect(t, of_id != "", "open_file sent to core")
	if of_id != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"cannot open"}}}}`, of_id))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, state.home_open, "Atlas stays open on Open_File error")
		testing.expect_value(t, toast.text, "cannot open")
		testing.expect(t, toast.err, "Open_File error toast")
	}
	// Pending ok reply on routed Open_File still closes Atlas without false error toast.
	toast_clear()
	atlas_page_click({what = .File_Open_Project})
	of_id2 := ap_read_cmd_id(&sock_core, `"open_file"`)
	testing.expect(t, of_id2 != "", "second open_file sent to core")
	if of_id2 != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"pending":true}}}}`, of_id2))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !toast.err && toast.text == "", "pending ok Open_File does not show error toast")
		testing.expect(t, ap_has_cmd(&sock_core, `"set_home"`), "pending ok Open_File closes Atlas (set_home)")
	}

	_ = virtual.arena_init_growing(&atlas_page.jobs_arena)
	atlas_page.jobs_arena_init = true
	ja := virtual.arena_allocator(&atlas_page.jobs_arena)
	atlas_page.job_ids = make([dynamic]string, 0, 1, ja)
	append(&atlas_page.job_ids, strings.clone("daily-check", ja))
	toast_clear()
	t1 := time.tick_now()
	atlas_page_click({what = .Job_Open, idx = 0})
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "Job_Open must not block")
	testing.expect(t, state.home_open, "Atlas stays open while Job_Open is in flight")
	jo_id := ap_read_cmd_id(&sock_core, `"job_open"`)
	testing.expect(t, jo_id != "", "job_open sent to core")
	if jo_id != "" {
		ap_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, jo_id))
		client_io(50)
		_ = atlas_page_tick()
		// atlas_page_close sends Set_Home{open=false} over client.sock when attached.
		testing.expect(t, ap_has_cmd(&sock_core, `"set_home"`), "Job_Open success triggers atlas_page_close (set_home)")
	}
	if atlas_page.jobs_arena_init do virtual.arena_destroy(&atlas_page.jobs_arena)
	atlas_page.jobs_arena_init = false

	client.sock = nil
}
