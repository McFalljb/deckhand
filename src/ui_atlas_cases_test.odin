package main

// Atlas › Insights & Problems › Cases, Inbox linked-patch/jump/rule-decision interlocks (#550, #585),
// private Fix investigation & case.admit consent (#557, #579), Findings UI (#564), drawers, and layout.
//
// Structured around:
//   1. Pure read-only structural invariants (uac_check_invariants) run on setup, wire round-trips & teardown
//   2. Small-scope exhaustive state-machine explorer (depth 3, 2 x 216 = 432 sequences) + naive reference twin
//      for Case-linked skill patch consent/disarming (#585) + adversarial jump/Undo/reconnect protocol trace
//   3. Watch/fallback/private-Fix case.finished validation table + 19-trial case.admit consent matrix (#557, #579)
//   4. Drawer arbitration, Investigate lifecycle, Mute/Unmute, metamorphic keyboard focus & evidence contracts
//   5. Status/Watching/Problem/Findings/Rule-decision matrices (#550, #564) and multi-width Clay layout audit

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"

// ---- Composable LIFO fixture, invariant checker & wire helpers (uac_* file-private) ----

@(private = "file")
UAC_Env :: struct {
	t:            ^testing.T,
	fds:          [2]posix.FD,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	has_sock:     bool,
	has_home:     bool,
	saved_client: Client,
	saved_toast:  type_of(toast),
	saved_state:  core.State,
	saved_win_os: type_of(win_os),
}

@(private = "file")
uac_setup :: proc(t: ^testing.T, with_home := false, split_insights := false) -> ^UAC_Env {
	// Register temp_allocator cleanup FIRST so it runs LAST in LIFO teardown.
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return nil
	env := new(UAC_Env, heap)
	env.t, env.saved_client, env.saved_toast, env.saved_state, env.saved_win_os = t, client, toast, state^, win_os
	toast = {}
	client = {
		attached       = true,
		main           = sync.current_thread_id(),
		results        = make(map[string]core.Result, heap),
		abandoned      = make(map[string]bool, heap),
		pending        = make(map[string]u64, heap),
		tab_facts_sent = make(map[u64]string, heap),
	}
	if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &env.fds) == .OK, "socketpair") {
		uac_teardown(env)
		return nil
	}
	cw.sock_open(&env.sock_win, env.fds[0])
	cw.sock_open(&env.sock_core, env.fds[1])
	env.has_sock = true
	client.sock = &env.sock_win
	atlas_page_cleanup()
	atlas_cases_cleanup()
	scroll_reset(atlas_scroll_id(.Inbox))
	scroll_reset(atlas_scroll_id(.Insights))
	if with_home {
		uac_init_home(split_insights)
		env.has_home = true
	}
	testing.cleanup(t, proc(raw: rawptr) {uac_teardown((^UAC_Env)(raw))}, env)
	uac_check_invariants(t, "setup")
	return env
}

@(private = "file")
uac_init_home :: proc(split_insights := false) {
	state^ = {}
	hs := core.Open_Session{id = 81, home = true, active_tab = 812}
	append(&hs.tabs, core.Tab{id = 811, kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true})
	append(&hs.tabs, core.Tab{id = 812, kind = core.Atlas_View_Tab{view = .Insights}, pinned = true})
	core.session_panes_init(&hs)
	if split_insights {
		side := core.pane_split(&hs, hs.focused_pane, .Right)
		_ = core.pane_move_tab(&hs, 812, side)
	}
	append(&state.open_sessions, hs)
	state.home, state.current_session, state.home_open = 81, 81, true
	atlas_page.res[.Overview].loaded, atlas_page.res[.Cases].loaded = true, true
}

@(private = "file")
uac_free_home :: proc() {
	if len(state.open_sessions) > 0 {
		core.session_panes_free(core.home_session())
		delete(state.open_sessions[0].tabs)
		delete(state.open_sessions)
	}
}

@(private = "file")
uac_teardown :: proc(env: ^UAC_Env) {
	heap := runtime.heap_allocator()
	context.allocator = heap
	uac_check_invariants(env.t, "teardown", check_await_live = false)
	picker_close()
	atlas_page_cleanup()
	atlas_cases_cleanup()
	settings_page_off()
	toast_clear()
	scroll_reset(atlas_scroll_id(.Inbox))
	scroll_reset(atlas_scroll_id(.Insights))
	if env.has_sock {
		cw.sock_destroy(&env.sock_win)
		cw.sock_destroy(&env.sock_core)
		env.has_sock = false
	}
	for k, r in client.results {core.result_free(r); delete(k, heap)}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for k in client.pending do delete(k, heap)
	delete(client.pending)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	delete(client.focus_wait, heap)
	if env.has_home do uac_free_home()
	win_os, state^, client, toast = env.saved_win_os, env.saved_state, env.saved_client, env.saved_toast
	free(env, heap)
}

// Pure read-only structural invariant checker (Rule 1).
@(private = "file")
uac_check_invariants :: proc(t: ^testing.T, stage: string, check_await_live := true) {
	seen_mute := make(map[string]bool, len(atlas_page.ops), context.temp_allocator)
	for op in atlas_page.ops {
		if op.await_res != {} {
			testing.expectf(t, !op.async.active && op.pending_req == 0 && !op.finished_ok, "%s: await_res op %v active or finished_ok", stage, op.kind)
			if check_await_live {
				live := false
				for res in Atlas_Resource do if res in op.await_res && atlas_page.res[res].load.async.active do live = true
				testing.expectf(t, live, "%s: await_res op %v has no active resource load", stage, op.kind)
			}
		} else if op.pending_req != 0 {
			testing.expectf(t, !op.async.active, "%s: pending_req op %v still has async.active", stage, op.kind)
		} else {
			testing.expectf(t, op.async.active && op.async.req_id != "", "%s: op %v missing req_id", stage, op.kind)
		}
		#partial switch op.kind {
		case .Finding_Fix, .Finding_Revert, .Finding_Merge_Preview, .Finding_Merge_Confirm:
		case:
			testing.expectf(t, !op.finished_ok, "%s: non-awaits_pending op %v has finished_ok", stage, op.kind)
		}
		if (op.kind == .Case_Mute || op.kind == .Case_Unmute) && op.key != "" {
			k := fmt.tprintf("%d:%s", int(op.kind), op.key)
			testing.expectf(t, !seen_mute[k], "%s: duplicate %v for %q", stage, op.kind, op.key)
			seen_mute[k] = true
		}
	}
	if pv := &atlas_cases.findings.merge_preview; pv.active {
		if pv.continue_on_mac || pv.outcome != "preview_ready" {
			testing.expectf(t, pv.merge_token == "", "%s: ineligible preview holds merge_token", stage)
		}
	}
	w := &atlas_cases.watch
	if w.id == 0 {
		testing.expectf(t, w.newest == 0 && w.sent == 0 && w.sent_at == {} && w.reply == "" && w.link == nil, "%s: cleared watch residual", stage)
	} else {
		testing.expectf(t, w.sent <= w.newest && (w.reply == "" || w.sent_at != {}), "%s: watch counters", stage)
	}
	if atlas_cases.invalidated {
		testing.expectf(t, len(atlas_cases.list.cases) == 0 && !atlas_page.res[.Cases].loaded && !atlas_cases.want_evidence && !atlas_cases.asked_evidence, "%s: invalidated residual", stage)
	}
	seen_inv := make(map[string]bool, len(atlas_cases.invs), context.temp_allocator)
	for e in atlas_cases.invs {
		testing.expectf(t, e.case_id != "" && !seen_inv[e.case_id], "%s: inv dup/empty %q", stage, e.case_id)
		seen_inv[e.case_id] = true
		switch e.phase {
		case .Sending: testing.expectf(t, e.request_id == 0 && e.admitted_finding_id == "" && e.err == "", "%s: Sending stray", stage)
		case .Queued:  testing.expectf(t, !e.async.active && e.request_id != 0 && e.admitted_finding_id == "", "%s: Queued invalid", stage)
		case .Done:    if e.async.active do testing.expectf(t, e.fix_capture != 0 && e.admitted_finding_id == "", "%s: Done active", stage)
		case .Failed:  testing.expectf(t, !e.async.active && e.err != "", "%s: Failed invalid", stage)
		}
		if e.fix_capture == 0 do testing.expectf(t, e.fix_watch == 0 && e.fix_revision == 0 && e.admitted_finding_id == "", "%s: ordinary inv fix fields", stage)
		if e.admitted_finding_id != "" do testing.expectf(t, e.fix_capture != 0 && e.phase == .Done && !e.async.active && core.loop_id_ok(e.admitted_finding_id), "%s: bad admitted_finding_id", stage)
	}
	testing.expectf(t, (atlas_cases.inbox_case == "") == (atlas_cases.inbox_proposal == ""), "%s: half-set inbox jump", stage)
	if atlas_cases.inbox_case == "" do testing.expectf(t, !atlas_cases.inbox_focus.active, "%s: stray inbox_focus", stage)
	if atlas_page.inbox_selected < 0 {
		testing.expectf(t, atlas_page.inbox_selected_id == "" && atlas_page.inbox_selected_case == "", "%s: negative sel kept id/case", stage)
	} else if len(atlas_page.proposals) > 0 {
		testing.expectf(t, atlas_page.inbox_selected < len(atlas_page.proposals), "%s: sel oob", stage)
		if atlas_page.inbox_selected_id != "" do testing.expectf(t, atlas_page.proposals[atlas_page.inbox_selected].id == atlas_page.inbox_selected_id, "%s: sel id mismatch", stage)
	}
	if atlas_page.inbox_expanded < 0 {
		testing.expectf(t, atlas_page.inbox_expanded_id == "", "%s: negative exp kept id", stage)
	} else {
		testing.expectf(t, atlas_page.inbox_expanded < len(atlas_page.proposals), "%s: exp oob", stage)
		if atlas_page.inbox_expanded_id != "" do testing.expectf(t, atlas_page.proposals[atlas_page.inbox_expanded].id == atlas_page.inbox_expanded_id, "%s: exp id mismatch", stage)
	}
	if atlas_page.inbox_selected_case != "" do testing.expectf(t, atlas_page.inbox_selected >= 0 && atlas_page.inbox_selected_id != "", "%s: sel_case without sel", stage)
	if !atlas_fix_drawer_open() do testing.expectf(t, !atlas_cases.fix.has_preview && atlas_cases.fix.project_id == 0, "%s: leaked fix preview", stage)
	#partial switch d in atlas_page.drawer {
	case Atlas_Drawer_Case_Issue:  testing.expectf(t, d.case_id != "", "%s: empty Case_Issue", stage)
	case Atlas_Drawer_Fix_Session: testing.expectf(t, d.case_id != "", "%s: empty Fix_Session", stage)
	}
	if atlas_cases.findings.details != "" {
		ok := false; for f in atlas_cases.findings.list.findings do if f.id == atlas_cases.findings.details do ok = true
		testing.expectf(t, ok, "%s: findings.details dangling", stage)
	}
	if atlas_cases.findings.dismiss != "" {
		ok := false; for f in atlas_cases.findings.list.findings do if f.id == atlas_cases.findings.dismiss do ok = true
		testing.expectf(t, ok, "%s: findings.dismiss dangling", stage)
	}
}

@(private = "file")
uac_cmd :: proc(env: ^UAC_Env, want: string) -> (id, payload: string) {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for _ in 0 ..< 1000 {
		cw.sock_wait(&env.sock_core, 50)
		f, err := cw.sock_recv(&env.sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if !strings.contains(text, needle) do continue
		if i := strings.index(text, `"id":"`); i >= 0 {
			rest := text[i + 6:]
			if e := strings.index_byte(rest, '"'); e >= 0 do return strings.clone(rest[:e], context.temp_allocator), strings.clone(text, context.temp_allocator)
		}
	}
	return "", ""
}

@(private = "file")
uac_sent :: proc(env: ^UAC_Env) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for _ in 0 ..< 64 {
		f, err := cw.sock_recv(&env.sock_core, context.temp_allocator)
		if err != .None do break
		append(&out, strings.clone(string(f.payload), context.temp_allocator))
	}
	return out[:]
}

@(private = "file")
uac_none :: proc(env: ^UAC_Env, want: string) -> bool {
	needle := fmt.tprintf(`"type":"%s"`, want)
	for s in uac_sent(env) do if strings.contains(s, needle) do return false
	return true
}

@(private = "file")
uac_send :: proc(env: ^UAC_Env, payload: string, check := true) {
	_ = cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload)
	_, _ = cw.sock_flush(&env.sock_core)
	client_io(50)
	_ = atlas_page_tick()
	if check do uac_check_invariants(env.t, "wire")
}

@(private = "file")
uac_reply :: proc(env: ^UAC_Env, id, result: string, request_id: u64 = 0) {
	rid := request_id != 0 ? fmt.tprintf(`,"request_id":%d`, request_id) : ""
	uac_send(env, fmt.tprintf(`{{"type":"result","id":"%s"%s,"result":{{%s}}}}`, id, rid, result))
}

@(private = "file")
uac_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := cmds_in
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		strings.write_string(&b, string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(private = "file")
uac_render :: proc(w: f32 = 1100, hgt: f32 = 6000, view: core.Atlas_View = .Insights) -> string {
	ui_hit_reset()
	clay.SetLayoutDimensions({w, hgt})
	clay.BeginLayout()
	if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(hgt)}, layoutDirection = .TopToBottom}}) {
		atlas_view_pane_layout(view, w)
	}
	return uac_texts(clay.EndLayout(0))
}

@(private = "file")
uac_key :: proc(k: sapp.Keycode, shift := false) -> bool {
	e := sapp.Event{type = .KEY_DOWN, key_code = k, modifiers = shift ? sapp.MODIFIER_SHIFT : 0}
	return atlas_cases_key(&e)
}

@(private = "file")
uac_tab_to :: proc(hit: Hit_Atlas) -> bool {
	for _ in 0 ..< 64 {
		_ = uac_key(.TAB)
		if atlas_cases.kbd.has && atlas_cases.kbd.focus == hit do return true
	}
	return false
}

@(private = "file")
uac_found :: proc(name: string, i: int) -> bool {return clay.GetElementData(clay.ID(name, u32(i))).found}

@(private = "file")
uac_case :: proc(id, status: string, tier := 2, kind := "papercut") -> core.Atlas_Wire_Case {
	return {case_id = id, status = status, severity_tier = tier, source_kind = kind, title = fmt.tprintf("title of %s", id)}
}

@(private = "file")
uac_obs_data :: proc(tick: i64, hits: int, step := 3, fallback := false, cid := "case_err_000000000001") -> string {
	return fmt.tprintf(`{{"observed_at":%d,"observed_tick_ns":%d,"step_s":%d,"step_fallback":%v,"count":1,"total":1,"cases":[{{"case_id":%q,"source_kind":"tool_problem","title":"Recurring error","status":"observed","severity_tier":2,"observed_hits":%d,"observed_days":2}}]}}`, time.time_to_unix(time.now()), tick, step, fallback, cid, hits)
}

// ---- Test 1: Exhaustive depth-3 linked-patch consent explorer (#585) + Case->Inbox jump & recovery ----

@(test)
cases_inbox_jump_and_linked_patch_explorer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true, split_insights = true)
	if env == nil do return

	Patch_Witness :: enum {
		Same_Preserved,
		Moved_Disarmed,
		Pin_Disarmed,
		OldCore_Blocked,
		Timeout_Disarmed,
		Intervening_Rev_Disarmed,
		Adjacent_Same_Row_Disarmed,
		Adjacent_Shifted_Disarmed,
	}

	hs := core.home_session()
	side := hs.panes[1].id
	core.session_show_tab(hs, 811)
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox}

	prop_json :: proc(pin: string, prefix := "", kind := "skill_patch", cid := "case") -> string {
		return fmt.tprintf(`{{"proposals":[%s{{"id":"p","case_id":%q,"kind":%q,"skill_name":"widget","skill_op":"append_step","current_body_hash":"base","patch_review":%q,"scope_projects":"widget","scope_harnesses":"pi","scope_models":"model-a","patch_diff":["+ 2. Run test."],"case":{{"case_id":%q,"status":"change_ready","links_proposal":true}}}}]}}`, prefix, cid, kind, pin, cid)
	}
	key_a := sapp.Event{type = .KEY_DOWN, key_code = .A}

	// Part A: Bounded-exhaustive depth-3 state-machine explorer (2 kinds x 6^3 = 432 sequences) over
	// Case-linked skill patch ("skill_patch" and "skill" + skill_op) selection, list reloads
	// (same / moved / pin changed / old-core empty pin), approval across mouse/keyboard/palette,
	// timeout, intervening-revision completion, and same-revision adjacent dismissal (#585).
	Patch_Act :: enum {Select_P, List_Same, List_Moved, List_Pin_New, List_Old_Core, Approve_And_Settle}
	Twin :: struct {
		row_p:        int,    // current index of "p" in proposals
		pin:          string, // current patch_review of "p"
		selected_idx: int,    // -1 if disarmed
		armed_pin:    string,
	}
	N_ACT :: len(Patch_Act)
	for kind in ([2]string{"skill_patch", "skill"}) {
		hit: bit_set[Patch_Witness]
		settle_n := 0
		for seq in 0 ..< N_ACT * N_ACT * N_ACT {
			atlas_page_cleanup()
			atlas_page.tab = .Inbox
			atlas_page.visible_views = {.Inbox}
			atlas_proposals_apply({ok = true, data = prop_json("pin1", kind = kind)})
			tw := Twin{row_p = 0, pin = "pin1", selected_idx = -1}
			steps := [3]Patch_Act{Patch_Act(seq % N_ACT), Patch_Act((seq / N_ACT) % N_ACT), Patch_Act((seq / (N_ACT * N_ACT)) % N_ACT)}
			for act, d in steps {
				stage := fmt.tprintf("patch kind=%s seq=%d d=%d act=%v", kind, seq, d, act)
				switch act {
				case .Select_P:
					atlas_page_click(atlas_proposal_hit(.Proposal_Select, tw.row_p))
					tw.selected_idx = tw.row_p
					tw.armed_pin = tw.pin
				case .List_Same:
					pre := tw.selected_idx
					atlas_proposals_apply({ok = true, data = prop_json(tw.pin, tw.row_p == 1 ? `{"id":"m","kind":"memory"},` : "", kind = kind)})
					if pre >= 0 && tw.armed_pin == "" do tw.selected_idx = -1
					if tw.selected_idx >= 0 do hit += {.Same_Preserved}
				case .List_Moved:
					stale := atlas_proposal_hit(.Proposal_Approve, tw.row_p)
					next_row := tw.row_p == 0 ? 1 : 0
					atlas_proposals_apply({ok = true, data = prop_json(tw.pin, next_row == 1 ? `{"id":"m","kind":"memory"},` : "", kind = kind)})
					tw.row_p = next_row
					if tw.selected_idx >= 0 {
						tw.selected_idx, tw.armed_pin = -1, ""
						atlas_page_click(stale)
						_ = atlas_page_event(&key_a)
						action_run("atlas_inbox_approve")
						testing.expectf(t, uac_none(env, "proposal_approve"), "%s: moved card approved", stage)
						hit += {.Moved_Disarmed}
					}
				case .List_Pin_New:
					next_pin := tw.pin == "pin1" ? "pin2" : "pin1"
					atlas_proposals_apply({ok = true, data = prop_json(next_pin, tw.row_p == 1 ? `{"id":"m","kind":"memory"},` : "", kind = kind)})
					tw.pin = next_pin
					if tw.selected_idx >= 0 {
						tw.selected_idx, tw.armed_pin = -1, ""
						hit += {.Pin_Disarmed}
					}
				case .List_Old_Core:
					atlas_proposals_apply({ok = true, data = prop_json("", tw.row_p == 1 ? `{"id":"m","kind":"memory"},` : "", kind = kind)})
					tw.pin = ""
					if tw.selected_idx >= 0 do tw.selected_idx, tw.armed_pin = -1, ""
				case .Approve_And_Settle:
					_ = atlas_page_event(&key_a)
					if tw.selected_idx >= 0 && tw.pin != "" {
						id, cmd := uac_cmd(env, "proposal_approve")
						if !testing.expectf(t, id != "" && strings.contains(cmd, fmt.tprintf(`"patch_review":%q`, tw.pin)), "%s: %s", stage, cmd) do return
						use_timeout := (settle_n & 1) == 0
						settle_n += 1
						if use_timeout {
							// Timeout disarms linked patch.
							atlas_page.ops[0].async.sent_at = time.Tick{_nsec = time.tick_now()._nsec - i64(ATLAS_ACTION_TIMEOUT + time.Second)}
							_ = atlas_page_tick()
							hit += {.Timeout_Disarmed}
						} else {
							// Intervening proposal_list bumps inbox_revision with unchanged card, then triage completes: still disarms!
							rev_pre := atlas_page.inbox_revision
							atlas_proposals_apply({ok = true, data = prop_json(tw.pin, tw.row_p == 1 ? `{"id":"m","kind":"memory"},` : "", kind = kind)})
							testing.expect(t, atlas_page.inbox_revision != rev_pre && atlas_page.inbox_selected_id == "p")
							uac_reply(env, id, fmt.tprintf(`"ok":true,"data":{{"approved":true,"id":"p","kind":%q,"case_id":"case"}}`, kind))
							hit += {.Intervening_Rev_Disarmed}
						}
						tw.selected_idx, tw.armed_pin = -1, ""
						_ = uac_sent(env)
						for res in Atlas_Resource do atlas_load_clear(&atlas_page.res[res].load, abandon = false)
					} else {
						atlas_page_click(atlas_proposal_hit(.Proposal_Approve, tw.row_p))
						action_run("atlas_inbox_approve")
						testing.expectf(t, uac_none(env, "proposal_approve"), "%s: unauthorized approve", stage)
						if tw.pin == "" && tw.selected_idx >= 0 do hit += {.OldCore_Blocked}
					}
				}
				want_id := tw.selected_idx >= 0 ? "p" : ""
				testing.expectf(t, atlas_page.inbox_selected == tw.selected_idx && atlas_page.inbox_selected_id == want_id, "%s: real=%d/%q twin=%d/%q", stage, atlas_page.inbox_selected, atlas_page.inbox_selected_id, tw.selected_idx, want_id)
				uac_check_invariants(t, stage)
			}
		}
		// Same-revision adjacent ordinary card triage: dismissing "m" at row 0 never silently arms "p"
		// sliding into row 0 (neither via was_selected L855 nor via inbox_selected > cur_idx L858).
		for shift_sel in ([2]bool{false, true}) {
			atlas_page_cleanup()
			atlas_page.tab = .Inbox
			atlas_page.visible_views = {.Inbox}
			atlas_proposals_apply({ok = true, data = prop_json("pin1", `{"id":"m","kind":"memory"},`, kind = kind)})
			atlas_page_click(atlas_proposal_hit(.Proposal_Dismiss, 0))
			did, _ := uac_cmd(env, "proposal_dismiss")
			if !testing.expect(t, did != "", "dismiss adjacent m") do return
			if shift_sel do atlas_page_click(atlas_proposal_hit(.Proposal_Select, 1))
			testing.expectf(t, atlas_page.inbox_selected == (shift_sel ? 1 : 0) && atlas_page.inbox_selected_id == (shift_sel ? "p" : "m"), "pre-reply kind=%s shift=%v", kind, shift_sel)
			uac_reply(env, did, `"ok":true`)
			action_run("atlas_inbox_approve")
			testing.expectf(t, atlas_page.inbox_selected == -1 && atlas_page.inbox_selected_id == "" && uac_none(env, "proposal_approve"), "adjacent dismiss kind=%s shift=%v", kind, shift_sel)
			_ = uac_sent(env)
			for res in Atlas_Resource do atlas_load_clear(&atlas_page.res[res].load, abandon = false)
			hit += shift_sel ? {.Adjacent_Shifted_Disarmed} : {.Adjacent_Same_Row_Disarmed}
		}
		for w in Patch_Witness do testing.expectf(t, w in hit, "kind=%s: sometimes witness %v never reached", kind, w)
	}

	// Part B: Split-pane visible-but-unfocused partial-outcome warning reload + narrow 360pt recovery text & receipt UI.
	atlas_page_cleanup()
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox, .Insights}
	atlas_proposals_apply({ok = true, data = prop_json("pin1")})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	shown := uac_render(860, 1600, .Inbox)
	testing.expect(t, strings.contains(shown, "projects: widget") && strings.contains(shown, "harnesses: pi") && strings.contains(shown, "models: model-a"), "inherited axes")
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	aid, _ := uac_cmd(env, "proposal_approve")
	core.pane_focus(hs, side)
	atlas_page.tab = .Insights
	uac_reply(env, aid, `"ok":true,"data":{"approved":true,"id":"p","kind":"skill_patch","warning":"Skill saved (change #7), but Case not updated."}`)
	rel_id, _ := uac_cmd(env, "proposal_list")
	testing.expect(t, rel_id != "" && atlas_page.inbox_selected == -1, "split warning reloads & disarms")

	core.session_show_tab(hs, 811)
	atlas_page.tab = .Inbox
	atlas_page.visible_views = {.Inbox}
	for msg in ([]string{
		"Interrupted patch: cannot verify the saved change. Check the skill and Activity & Audit before choosing Not now.",
		"A matching skill edit is already waiting. Review the existing card or choose Not now before investigating again.",
	}) {
		atlas_proposals_apply({ok = true, data = fmt.tprintf(`{{"proposals":[{{"id":"p","case_id":"case","kind":"skill_patch","skill_name":"widget","patch_error":%q,"stale":true}}]}}`, msg)})
		flat, _ := strings.replace_all(uac_render(360, 1600, .Inbox), "\n", " ", context.temp_allocator)
		testing.expectf(t, strings.contains(flat, msg) && !uac_found("atlas_prop_ok", 0), "360pt untruncated & blocked: %q", msg)
	}
	atlas_proposals_apply({ok = true, data = `{"proposals":[{"id":"p","case_id":"case","kind":"skill_patch","patch_receipt":"42","patch_review":"receipt","current_body_hash":"saved"}]}`})
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	rec := uac_render(860, 1600, .Inbox)
	testing.expect(t, strings.contains(rec, "Saved change #42") && strings.contains(rec, "Finish receipt") && !strings.contains(rec, "Apply patch"))

	// Part C: Split-pane Case->Inbox jump interlock, failed/pending focus, Undo & fast reconnect, failed Cases refresh.
	atlas_page_cleanup()
	atlas_page.res[.Overview].loaded, atlas_page.res[.Cases].loaded = true, true
	atlas_page.visible_views = {.Inbox, .Insights}
	atlas_cases.list.cases = []core.Atlas_Wire_Case{{case_id = "c", status = "change_ready", linked_proposal_id = "b"}}
	_ = atlas_prop_reset_arena()
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = "a", kind = "memory"})
	core.session_show_tab(hs, 811)
	atlas_page_sync()
	old_hit := atlas_proposal_hit(.Proposal_Approve, 0)
	core.pane_focus(hs, side)
	atlas_page_click({what = .Case_Inbox})
	fid, _ := uac_cmd(env, "focus_tab")
	lid, _ := uac_cmd(env, "proposal_list")
	core.session_show_tab(hs, 811)
	uac_reply(env, fid, `"ok":true`)
	atlas_page_sync()
	// Decision keys, palette & clicks blocked before proposal_list & reveal.
	for k in ([]sapp.Keycode{.A, .X, .D}) {ev := sapp.Event{type = .KEY_DOWN, key_code = k}; testing.expect(t, atlas_page_event(&ev))}
	action_run("atlas_inbox_approve")
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	testing.expect(t, uac_none(env, "proposal_approve") && atlas_page.inbox_selected == -1)
	VALID_B :: `"ok":true,"data":{"proposals":[{"id":"a","kind":"memory"},{"id":"b","kind":"skill_patch","skill_name":"w","patch_diff":["+ x"],"current_body_hash":"live","patch_review":"exact","case_id":"c","case":{"case_id":"c","status":"change_ready","links_proposal":true}}]}`
	uac_reply(env, lid, VALID_B)
	atlas_page_sync()
	_ = uac_render(460, 480, .Inbox)
	action_run("atlas_inbox_approve") // pre-reveal blocked
	testing.expect(t, len(uac_sent(env)) == 0 && atlas_page.inbox_selected_id == "b")
	_ = atlas_inbox_reveal()
	atlas_page_click(old_hit)
	testing.expect(t, len(uac_sent(env)) == 0)
	_ = atlas_page_event(&key_a)
	dec, dcmd := uac_cmd(env, "proposal_approve")
	testing.expect(t, dec != "" && strings.contains(dcmd, `"id":"b"`) && strings.contains(dcmd, `"base_hash":"live"`) && strings.contains(dcmd, `"patch_review":"exact"`), dcmd)
	uac_reply(env, dec, `"ok":false,"error":"reject"`)
	// Failed/pending focus & link loss disarm; explicit select supersedes jump.
	for fr in ([]string{`"ok":false,"error":"denied"`, `"ok":true,"pending":true`}) {
		atlas_page_click({what = .Case_Inbox})
		fid, _ = uac_cmd(env, "focus_tab"); lid, _ = uac_cmd(env, "proposal_list")
		uac_reply(env, lid, VALID_B); uac_reply(env, fid, fr); atlas_page_sync()
		_ = atlas_page_event(&key_a)
		testing.expect(t, len(uac_sent(env)) == 0 && atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1)
	}
	atlas_page_click({what = .Case_Inbox})
	fid, _ = uac_cmd(env, "focus_tab"); lid, _ = uac_cmd(env, "proposal_list")
	atlas_page_click(atlas_proposal_hit(.Proposal_Select, 0))
	uac_reply(env, fid, `"ok":true`); uac_reply(env, lid, VALID_B); atlas_page_sync()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected_id == "a")

	// Undo pending while Case->Inbox jump is in flight blocks arming & decision, and never requests evidence.
	atlas_prop_ui_set("b", {broad_projects = true})
	atlas_page_click({what = .Case_Inbox, uval = atlas_cases.revision})
	fid, _ = uac_cmd(env, "focus_tab"); lid, _ = uac_cmd(env, "proposal_list")
	_ = atlas_ledger_undo(9)
	uid, _ := uac_cmd(env, "ledger_undo")
	uac_reply(env, fid, `"ok":true`); uac_reply(env, lid, VALID_B); atlas_page_sync()
	_ = uac_render(460, 480, .Inbox); _ = atlas_inbox_reveal()
	action_run("atlas_inbox_approve")
	testing.expect(t, uac_none(env, "proposal_approve") && atlas_page.inbox_selected == -1)
	uac_reply(env, uid, `"ok":false,"error":"partial"`)
	for msg in uac_sent(env) do testing.expect(t, !strings.contains(msg, `"evidence":true`), "Undo never asks evidence")
	atlas_cases_apply({ok = true, data = `{"count":1,"total":1,"cases":[{"case_id":"c","status":"change_ready","linked_proposal_id":"b"}]}`})
	atlas_page_click({what = .Case_Inbox, uval = atlas_cases.revision})
	fid, _ = uac_cmd(env, "focus_tab"); lid, _ = uac_cmd(env, "proposal_list")
	uac_reply(env, lid, VALID_B)
	old_link := Hit_Atlas{what = .Case_Inbox, uval = atlas_cases.revision}
	client.lost = true
	old_try := client_reconnect_try
	client_reconnect_try = proc() -> (string, bool) {client.lost = false; return "", false}
	client_core_tick()
	client_reconnect_try = old_try
	uac_reply(env, fid, `"ok":true`)
	atlas_page_sync()
	atlas_page_click(old_link)
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1 && len(uac_sent(env)) == 0, "fast reconnect drops old focus/link")
	// Background refresh disarming reached via real Case->Inbox jump:
	// (0) failed Cases refresh, (1) proposal owner change in atlas_proposals_apply, (2) Case lost change_ready link in atlas_cases_replace.
	BG_PROPS :: `"ok":true,"data":{"proposals":[{"id":"other","kind":"memory"},{"id":"b","kind":"fix_brief","case_id":"c","case":{"case_id":"c","status":"change_ready","links_proposal":true}}]}`
	for mode in enum {Cases_Fail, Owner_Change, Case_Lost_Link} {
		atlas_cases_apply({ok = true, data = `{"count":1,"total":1,"cases":[{"case_id":"c","status":"change_ready","linked_proposal_id":"b"}]}`})
		atlas_page_click({what = .Case_Inbox, uval = atlas_cases.revision})
		jf, _ := uac_cmd(env, "focus_tab"); jl, _ := uac_cmd(env, "proposal_list")
		uac_reply(env, jf, `"ok":true`); uac_reply(env, jl, BG_PROPS); atlas_page_sync()
		_ = uac_render(460, 480, .Inbox); _ = atlas_inbox_reveal()
		if !testing.expectf(t, atlas_page.inbox_selected == 1 && atlas_page.inbox_selected_case == "c", "real jump armed %v", mode) do return
		switch mode {
		case .Cases_Fail:
			atlas_res_refresh(.Cases); bg, _ := uac_cmd(env, "atlas_cases_list")
			uac_reply(env, bg, `"ok":false,"error":"Cases unavailable"`)
		case .Owner_Change:
			atlas_proposals_refresh(force = true); bg, _ := uac_cmd(env, "proposal_list")
			uac_reply(env, bg, `"ok":true,"data":{"proposals":[{"id":"other","kind":"memory"},{"id":"b","kind":"fix_brief","case_id":"other","case":{"case_id":"other","status":"change_ready","links_proposal":true}}]}`)
		case .Case_Lost_Link:
			atlas_res_refresh(.Cases); bg, _ := uac_cmd(env, "atlas_cases_list")
			uac_reply(env, bg, `"ok":true,"data":{"count":1,"total":1,"cases":[{"case_id":"c","status":"applied","linked_proposal_id":""}]}`)
		}
		atlas_page_sync()
		testing.expectf(t, atlas_page.inbox_selected == -1 && atlas_page.inbox_selected_case == "", "disarmed on %v", mode)
		if mode == .Cases_Fail {
			atlas_page_click(atlas_proposal_hit(.Proposal_Toggle_Details, 0))
			action_run("atlas_inbox_dismiss")
			_, dis := uac_cmd(env, "proposal_dismiss")
			testing.expect(t, strings.contains(dis, `"id":"other"`))
		}
		_ = uac_sent(env)
		for res in Atlas_Resource do atlas_load_clear(&atlas_page.res[res].load, abandon = false)
	}

	// Part D: Interrupted initial read + 7-row Join Validation Matrix + tiny 8px pane + paged scroll reveal + inline smoke.
	atlas_page_cleanup()
	uac_free_home(); uac_init_home(split_insights = false); hs = core.home_session()
	core.session_show_tab(hs, 811)
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Inbox}
	atlas_page.res[.Rules].loaded, atlas_page.res[.Mods].loaded = true, true
	atlas_proposals_refresh()
	old_p, _ := uac_cmd(env, "proposal_list")
	atlas_cases_reattached()
	uac_reply(env, old_p, `"ok":true,"data":{"proposals":[{"id":"old"}]}`)
	atlas_page_sync()
	txt := uac_render(600, 480, .Inbox)
	testing.expect(t, !strings.contains(txt, "Nothing needs you") && strings.contains(txt, "Refresh Inbox"))
	atlas_page_click({what = .Ledger_Refresh})
	fr_p, _ := uac_cmd(env, "proposal_list")
	uac_reply(env, fr_p, `"ok":true,"data":{"proposals":[{"id":"new"}]}`)
	testing.expect(t, len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "new" && atlas_page.inbox_selected < 0 && uac_none(env, "atlas_cases_list"))

	atlas_page_cleanup()
	atlas_page.res[.Overview].loaded, atlas_page.res[.Cases].loaded = true, true
	scroll_reset(atlas_scroll_id(.Inbox))
	atlas_cases.list.cases = []core.Atlas_Wire_Case{{case_id = "ready", status = "change_ready", linked_proposal_id = "p1"}}
	vhit := Hit_Atlas{what = .Case_Inbox, idx = 0}
	jump_v :: proc(env: ^UAC_Env, hit: Hit_Atlas) -> string {
		core.session_show_tab(core.home_session(), 812)
		atlas_page.visible_views = {.Insights}
		atlas_page_click(hit)
		f, _ := uac_cmd(env, "focus_tab"); l, _ := uac_cmd(env, "proposal_list")
		core.session_show_tab(core.home_session(), 811)
		atlas_page.visible_views = {.Inbox}
		uac_reply(env, f, `"ok":true`)
		return l
	}
	for bad_join in ([]string{
		`"ok":false,"error":"offline"`,
		`"ok":true,"data":{"proposals":[{"id":"p10","case_id":"ready"},{"id":"p1","case_id":"other"}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready"}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready"}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":false}},{"id":"p2","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"other","status":"change_ready","links_proposal":true}}]}`,
		`"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"applied","links_proposal":true}}]}`,
	}) {
		toast_clear()
		uac_reply(env, jump_v(env, vhit), bad_join)
		atlas_page_sync()
		testing.expect(t, toast.err && !atlas_inbox_reveal() && atlas_page.inbox_selected == -1)
	}
	// Tiny 8px pane disarms; paged reveal scrolls then unlocks decision.
	uac_reply(env, jump_v(env, vhit), `"ok":true,"data":{"proposals":[{"id":"p1","case_id":"ready","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`)
	atlas_page_sync()
	_ = uac_render(460, 8, .Inbox)
	testing.expect(t, !atlas_inbox_reveal() && atlas_cases.inbox_case == "" && atlas_page.inbox_selected == -1, "tiny pane disarms")
	pb := strings.builder_make(context.temp_allocator)
	strings.write_string(&pb, `"ok":true,"data":{"proposals":[`)
	for i in 0 ..< ATLAS_INBOX_PAGE_SIZE do fmt.sbprintf(&pb, `{{"id":"p1%d","case_id":"ready","summary":"S"}},`, i)
	strings.write_string(&pb, `{"id":"p1","case_id":"ready","summary":"S","case":{"case_id":"ready","status":"change_ready","links_proposal":true}}]}`)
	uac_reply(env, jump_v(env, vhit), strings.to_string(pb))
	atlas_page_sync()
	_ = uac_render(460, 480, .Inbox)
	testing.expect(t, atlas_inbox_reveal(), "scrolls to page 2")
	_ = atlas_page_event(&key_a)
	testing.expect(t, len(uac_sent(env)) == 0, "blocked before post-scroll layout")
	atlas_page_sync()
	_ = uac_render(460, 480, .Inbox)
	testing.expect(t, !atlas_inbox_reveal() && atlas_cases.inbox_case == "", "revealed")

	// Inline (in-process) focus & read against real temp home_root.
	atlas_page_cleanup()
	dir := core.tk_dir(t, "case-inbox")
	old_home, old_sock, old_att := core.home_root, client.sock, client.attached
	core.home_root, state.settings.home_dir, client.sock, client.attached = dir, dir, nil, false
	defer {core.home_root, client.sock, client.attached = old_home, old_sock, old_att}
	scroll_reset(atlas_scroll_id(.Inbox))
	cid := core.atlas_case_make_id("pc", {"deckhand", "tabs"})
	pid, _, err := core.pending_proposals_stage({kind = "fix_brief", case_id = cid, signature = core.proposal_fix_brief_signature(cid, "deckhand", "tabs"), summary = "Ex", fix_target_kind = "deckhand", fix_target_name = "tabs"})
	if !testing.expect(t, err == "" && pid != "", err) do return
	_, _, err = core.atlas_cases_upsert({case_id = cid, source_kind = "papercut", severity_tier = 2, status = "change_ready", title = "Ex", linked_proposal_id = pid})
	if !testing.expect(t, err == "", err) do return
	core.session_show_tab(core.home_session(), 812)
	atlas_page.visible_views = {.Insights}
	atlas_cases.list.cases = []core.Atlas_Wire_Case{{case_id = cid, status = "change_ready", linked_proposal_id = pid}}
	atlas_page.res[.Cases].loaded = true
	atlas_page_click({what = .Case_Inbox})
	atlas_page.visible_views = {.Inbox}
	atlas_case_inbox_poll()
	_ = uac_render(460, 480, .Inbox)
	_ = atlas_inbox_reveal()
	testing.expect(t, atlas_cases.inbox_case == "" && atlas_page.inbox_selected_id == pid && atlas_page.inbox_expanded_id == pid)
}

// ---- Test 2: Watch, fallback, private Fix case.finished validation & 19-trial case.admit consent (#557, #579) ----

@(test)
cases_watch_fix_investigation_and_admit_explorer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return

	obs :: proc(tick: i64, hits: int, step := 3, fb := false, cid := "case_err_000000000001") -> string {
		return fmt.tprintf(`"ok":true,"data":%s`, uac_obs_data(tick, hits, step, fb, cid))
	}

	// 1. Coalesced opening, case.reject (in-flight/older/visible), automatic opt-out.
	atlas_page.visible_views = {.Insights}
	atlas_res_refresh(.Cases)
	init_id, plain := uac_cmd(env, "atlas_cases_list")
	testing.expect(t, !strings.contains(plain, `"evidence":true`))
	atlas_page.visible_views = {}
	atlas_page_sync()
	uac_reply(env, init_id, `"ok":true,"data":{"cases":[]}`)
	op_id, op_p := uac_cmd(env, "atlas_cases_list")
	testing.expect(t, op_id != "" && strings.contains(op_p, `"evidence":true`))
	held := time.tick_now()._nsec
	uac_send(env, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, held))
	uac_reply(env, op_id, obs(held, 99, 30, true))
	testing.expect(t, !strings.contains(uac_render(), "Case evidence") && len(uac_sent(env)) == 0)

	atlas_insights_click({what = .Prob_Refresh})
	nid, exp := uac_cmd(env, "atlas_cases_list")
	testing.expect(t, strings.contains(exp, `"evidence":true`))
	_ = uac_sent(env)
	fresh := time.tick_now()._nsec
	uac_reply(env, nid, obs(fresh, 4, 3, false))
	testing.expect(t, strings.contains(uac_render(), "4 indexed hits on 2 days") && strings.contains(uac_render(), "12.0 s total"))
	uac_send(env, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, held))
	testing.expect(t, strings.contains(uac_render(), "Case evidence"), "older reject keeps successor")
	uac_send(env, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, fresh))
	testing.expect(t, !strings.contains(uac_render(), "Case evidence"), "revokes visible")
	core.state.atlas_pending += 1
	atlas_page_sync()
	auto_id, auto_p := uac_cmd(env, "atlas_cases_list")
	testing.expect(t, auto_id != "" && !strings.contains(auto_p, `"evidence":true`))
	uac_reply(env, auto_id, obs(time.tick_now()._nsec, 4, 3, false))
	testing.expect(t, !strings.contains(uac_render(), "Case evidence"))

	// 2. Native replica fallback: Claude+Codex dual isolation, case_reject_ns privacy, settings_refresh recovery, ABA.
	old_rep, old_fr := core.replica_process, core.app_frames_called
	core.replica_process = true
	defer {core.replica_process, core.app_frames_called = old_rep, old_fr}
	core.state.settings.claude_account_default = "/missing-synthetic-account"
	_ = core.claude_accounts(.Claude)
	fb_ts := core.atlas_case_rejected_through()
	client_facts()
	facts := strings.join(uac_sent(env), "", context.temp_allocator)
	testing.expect(t, fb_ts > fresh && strings.contains(facts, fmt.tprintf(`"case_reject_ns":%d`, fb_ts)) && !strings.contains(facts, "missing-synthetic-account"))
	core.state.settings.codex_account_default = "/missing-synthetic-codex"
	_ = core.claude_accounts(.Codex)
	core.state.settings.claude_account_default = ""
	_ = core.claude_accounts(.Claude)
	atlas_insights_click({what = .Prob_Refresh})
	f_id, f_p := uac_cmd(env, "atlas_cases_list")
	testing.expect(t, f_id != "" && !strings.contains(f_p, `"evidence":true`), "Codex fallback keeps evidence off")
	uac_reply(env, f_id, obs(time.tick_now()._nsec, 78, 3, false))
	testing.expect(t, strings.contains(uac_render(), "Refresh settings files"))

	core.state.settings.codex_account_default = ""
	before_exit := time.tick_now()._nsec
	{
		old_p, old_f := core.harness_installed_probe[.Codex], core.harness_facts_probe
		core.harness_installed_probe[.Codex] = proc() -> bool {return true}
		core.harness_facts_probe = proc() -> core.Harness_Facts {return {}}
		defer {core.harness_installed_probe[.Codex], core.harness_facts_probe = old_p, old_f; core.harness_checklist_forget(); sp_rows.built = false}
		action_run("settings_refresh")
		if !testing.expect(t, spage.open_op.active) do return
		core.state.current_session = 0
		uac_reply(env, spage.open_op.req_id, `"ok":true`)
		_ = settings_page_tick()
		core.app_frames_called += 1
		_ = ui_layout(1280, 900)
		testing.expect(t, !core.atlas_case_fallback_active() && core.atlas_case_rejected_through() > before_exit)
		settings_page_off()
		core.state.current_session = 81
	}
	// ABA fallback: held opted-in reply rejected after temporary fallback + recovery.
	atlas_res_refresh(.Cases, evidence = true)
	aba_id, _ := uac_cmd(env, "atlas_cases_list")
	core.state.settings.claude_account_default = "/missing-synthetic-account"; _ = core.claude_accounts(.Claude)
	aba_tick := time.tick_now()._nsec
	core.state.settings.claude_account_default = ""; _ = core.claude_accounts(.Claude)
	uac_reply(env, aba_id, obs(aba_tick, 81, 3, false))
	testing.expect(t, !strings.contains(uac_render(), "Case evidence"), "ABA rejected")
	core.replica_process = old_rep

	// 3. Transport swap reconnect, fallback step formatting, investigate privacy, 15m expiry.
	client.lost = true
	cw.sock_destroy(&env.sock_win); cw.sock_destroy(&env.sock_core)
	if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &env.fds) == .OK) do return
	cw.sock_open(&env.sock_win, env.fds[0]); cw.sock_open(&env.sock_core, env.fds[1])
	old_try := client_reconnect_try
	client_reconnect_try = proc() -> (string, bool) {client.lost = false; return "", false}
	client_core_tick()
	client_reconnect_try = old_try
	atlas_res_refresh(.Cases, evidence = true)
	nid, _ = uac_cmd(env, "atlas_cases_list")
	uac_reply(env, nid, obs(time.tick_now()._nsec, 3, 30, true))
	testing.expect(t, strings.contains(uac_render(), "90.0 s total") && strings.contains(uac_render(), "30 s/hit fallback"))
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	iid, iq := uac_cmd(env, "atlas_investigate")
	testing.expect(t, strings.contains(iq, `"case_id":"case_err_000000000001"`) && !strings.contains(iq, "observed") && !strings.contains(iq, "account"))
	uac_reply(env, iid, `"ok":false,"error":"stop"`)
	atlas_res_refresh(.Cases, evidence = true)
	eid, _ := uac_cmd(env, "atlas_cases_list")
	uac_reply(env, eid, obs(time.tick_add(time.tick_now(), -15 * time.Minute)._nsec, 3, 30, false))
	testing.expect(t, !strings.contains(uac_render(), "Case evidence"))

	// 4. Watch successor preservation (n=1..3), pause/resume capture, 2x2 refusal matrix, early-event overflow.
	atlas_page_cleanup(); atlas_page.res[.Overview].loaded = true
	state.settings.atlas_learns = true
	atlas_page.visible_views = {.Insights}
	atlas_res_refresh(.Cases, evidence = true)
	wid_cmd, wcmd := uac_cmd(env, "atlas_cases_list")
	watch := atlas_cases.watch.id
	if !testing.expect(t, watch > 0 && strings.contains(wcmd, `"case_watch"`)) do return
	uac_reply(env, wid_cmd, `"ok":true,"data":{"cases":[]}`)
	old_t := time.tick_now()._nsec
	uac_send(env, fmt.tprintf(`{{"type":"case.reject","through_ns":%d}}`, old_t))
	for n in 1 ..= 3 {
		uac_send(env, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":%d}}`, watch, n))
		reads := uac_sent(env)
		if !testing.expect(t, len(reads) == 1 && reads[0] == core.window_msg_case(watch, i64(n))) do return
		uac_send(env, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":%d,"data":%s}}`, watch, n, uac_obs_data(n == 2 ? old_t : time.tick_now()._nsec, n == 1 ? 4 : 0, 3, false, "c")))
		testing.expect(t, strings.contains(uac_render(), "4 indexed hits") == (n != 3))
	}
	// 2x2 refusal matrix: {investigate, mute} x {list_first false, true}.
	hits := 5
	for mute in ([]bool{false, true}) {
		for list_first in ([]bool{false, true}) {
			hits += 1
			atlas_res_refresh(.Cases, evidence = true)
			rid, _ := uac_cmd(env, "atlas_cases_list")
			atlas_cases_click({what = mute ? .Case_Mute : .Case_Investigate, idx = 0})
			aid, _ := uac_cmd(env, mute ? "atlas_case_mute" : "atlas_investigate")
			if list_first do uac_reply(env, rid, obs(time.tick_now()._nsec, hits, 3, false, "c"))
			testing.expect(t, !strings.contains(uac_render(), "Case evidence"))
			uac_reply(env, aid, `"ok":false,"error":"refused"`)
			if !list_first do uac_reply(env, rid, obs(time.tick_now()._nsec, hits, 3, false, "c"))
			testing.expectf(t, strings.contains(uac_render(), fmt.tprintf("%d indexed hits", hits)) && len(uac_sent(env)) == 0, "mute=%v lf=%v", mute, list_first)
		}
	}
	// Non-refusal action revocations: accepted Mute (reload fails), uncertain pending Mute, queued Investigate.
	for rev_kind in enum {Mute_Ok_Reload_Fail, Mute_Uncertain_Pending, Investigate_Queued} {
		atlas_res_refresh(.Cases, evidence = true)
		rid, _ := uac_cmd(env, "atlas_cases_list")
		if rev_kind == .Investigate_Queued {
			atlas_cases_click({what = .Case_Investigate, idx = 0})
			aid, _ := uac_cmd(env, "atlas_investigate")
			uac_reply(env, aid, `"ok":true,"pending":true,"data":{"case_id":"c","queued":true,"position":1}`, request_id = 44)
			uac_reply(env, rid, obs(time.tick_now()._nsec, 9, 3, false, "c"))
			for _ in 0 ..< 2 {more, _ := uac_cmd(env, "atlas_cases_list"); if more == "" do break; uac_reply(env, more, `"ok":false,"error":"down"`)}
		} else {
			atlas_cases_click({what = .Case_Mute, idx = 0})
			aid, _ := uac_cmd(env, "atlas_case_mute")
			uac_reply(env, aid, rev_kind == .Mute_Ok_Reload_Fail ? `"ok":true,"data":{"muted":true,"case_id":"c"}` : `"ok":false,"pending":true`)
			uac_reply(env, rid, obs(time.tick_now()._nsec, 9, 3, false, "c"))
			for _ in 0 ..< 2 {more, _ := uac_cmd(env, "atlas_cases_list"); if more == "" do break; uac_reply(env, more, `"ok":false,"error":"down"`)}
		}
		_ = atlas_page_tick()
		testing.expectf(t, !strings.contains(uac_render(), "Case evidence"), "%v revoked evidence", rev_kind)
		_ = uac_sent(env)
		atlas_ops_clear()
		atlas_cases_apply({ok = true, data = `{"count":1,"total":1,"cases":[{"case_id":"c","source_kind":"tool_problem","target_kind":"recurring_failure","status":"observed"}]}`})
	}
	// Pause/resume capture race: pausing revokes evidence while keeping the watch alive; a post-resume
	// case.offer arriving before replica receives learning_paused=false is preserved and pulled once
	// learning_paused flips false (ui_atlas_cases.odin:311-316).
	state.settings.learning_paused = false
	atlas_res_refresh(.Cases, evidence = true)
	pr_id, _ := uac_cmd(env, "atlas_cases_list")
	w_res := atlas_cases.watch.id
	uac_reply(env, pr_id, obs(time.tick_now()._nsec, 6, 3, false, "c"))
	testing.expect(t, w_res > 0 && atlas_cases.watch.learning && strings.contains(uac_render(), "6 indexed hits"))
	state.settings.learning_paused = true; atlas_cases_watch_check()
	testing.expect(t, atlas_cases.watch.id == w_res && !atlas_cases.watch.learning && !strings.contains(uac_render(), "Case evidence"), "pause revokes")
	uac_send(env, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":1}}`, w_res))
	testing.expect(t, len(uac_sent(env)) == 0 && atlas_cases.watch.newest == 1, "offer queued while paused")
	state.settings.learning_paused = false; _ = atlas_page_tick()
	pr_reads := uac_sent(env)
	testing.expect(t, len(pr_reads) == 1 && pr_reads[0] == core.window_msg_case(w_res, 1), "post-resume offer pulled")
	uac_send(env, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":1,"data":%s}}`, w_res, uac_obs_data(time.tick_now()._nsec, 7, 3, false, "c")))
	testing.expect(t, atlas_cases.watch.id == w_res && atlas_cases.watch.learning && strings.contains(uac_render(), "7 indexed hits"), "post-resume capture preserved")
	// Early Finished_Event overflow does not block watch offers.
	watch = atlas_cases.watch.id
	for i in 0 ..= ATLAS_CASES_EARLY_MAX do atlas_cases_on_event(core.Finished_Event{request_id = 100 + u64(i)})
	uac_send(env, fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":4}}`, watch))
	reads := uac_sent(env)
	testing.expect(t, len(reads) == 1 && reads[0] == core.window_msg_case(watch, 4))
	uac_send(env, fmt.tprintf(`{{"type":"case.snapshot","watch":%d,"nonce":4,"data":%s}}`, watch, uac_obs_data(time.tick_now()._nsec, 5, 3, false, "other")))
	testing.expect(t, strings.contains(uac_render(), "5 indexed hits"))

	// 5. Darwin-guarded Private Fix case.finished validation table & 19-trial case.admit consent matrix (#557, #579).
	atlas_cases_cleanup()
	atlas_page.visible_views = {.Insights}
	when ODIN_OS == .Darwin {
		fresh_obs :: proc(env: ^UAC_Env, uses: int) -> i64 {
			atlas_res_refresh(.Cases, evidence = true)
			id, _ := uac_cmd(env, "atlas_cases_list")
			tick := time.tick_now()._nsec
			uac_reply(env, id, fmt.tprintf(`"ok":true,"data":{{"observed_at":%d,"observed_tick_ns":%d,"step_s":3,"count":2,"total":2,"cases":[{{"case_id":"case_err_000000000001","source_kind":"tool_problem","target_kind":"recurring_failure","status":"observed","observed_hits":3,"observed_days":2,"observed_opportunities":%d}},{{"case_id":"case_err_000000000002","source_kind":"tool_problem","target_kind":"recurring_failure","status":"observed","observed_hits":3,"observed_days":2,"observed_opportunities":4}}]}}`, time.time_to_unix(time.now()), tick, uses))
			return tick
		}
		_ = fresh_obs(env, 0); _ = uac_render()
		testing.expect(t, !uac_found("atlas_case_inv_fix", 0) && uac_found("atlas_case_inv", 0))
		// Detached admit_token never falls back to ordinary Investigate.
		client.sock = nil
		a: Client_Async
		_, ready, why := client_async_start(&a, core.Atlas_Investigate{case_id = "case_err_000000000001"}, admit_token = 73)
		client.sock = &env.sock_win
		testing.expect(t, !ready && !a.active && why == LOST_NOTE)

		// 5a. case.finished validation: wrong-watch filter (client.odin:584), 5-row live-watch payload/artifact
		//     table (ui_atlas_cases.odin:695-699), and stale-observation invalidation while Queued (L788-794).
		queue_fix :: proc(t: ^testing.T, env: ^UAC_Env, rid: u64) -> i64 {
			_ = fresh_obs(env, 6)
			w := atlas_cases.watch.id
			atlas_cases_click({what = .Case_Investigate_Fix, idx = 0, uval = atlas_cases.revision})
			id, _ := uac_cmd(env, "case.investigate")
			uac_reply(env, id, `"ok":true,"pending":true`, rid)
			testing.expect(t, atlas_cases.invs[0].phase == .Queued, "fix queued")
			return w
		}
		{
			// Wrong-watch case.finished ignored while Queued.
			w := queue_fix(t, env, 801)
			uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":801,"result":{{"ok":true,"data":{{"case_id":"case_err_000000000001","admit_token":73,"finding":{{"verdict":"real_problem","summary":"Diagnosis","fix":{{"kind":"fix_brief","content":"Suggestion"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, w + 1))
			testing.expect(t, atlas_cases.invs[0].phase == .Queued && !strings.contains(uac_render(), "Diagnosis"), "wrong-watch finished ignored")
			// 5-row live-watch validation table.
			for row, idx in ([]struct {name, cid, outcome, prop_id, md, json: string}{
				{"staged", "case_err_000000000001", "staged", "", "", ""},
				{"wrong_case", "case_err_000000000002", "unverified", "", "", ""},
				{"prop_leak", "case_err_000000000001", "unverified", "p1", "", ""},
				{"md_leak", "case_err_000000000001", "unverified", "", "/tmp/f.md", ""},
				{"json_leak", "case_err_000000000001", "unverified", "", "", "/tmp/f.json"},
			}) {
				rid := u64(810 + idx)
				w = queue_fix(t, env, rid)
				uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":true,"data":{{"case_id":%q,"admit_token":73,"finding":{{"verdict":"real_problem","summary":"Diagnosis","fix":{{"kind":"fix_brief","content":"Suggestion"}}}},"routing":{{"outcome":%q,"proposal_id":%q}},"finding_md_path":%q,"finding_json_path":%q}}}}}}`, w, rid, row.cid, row.outcome, row.prop_id, row.md, row.json))
				shown := uac_render()
				testing.expectf(t, atlas_cases.invs[0].phase == .Failed && atlas_cases.invs[0].err == "Observation changed. Refresh Cases and try again." && !strings.contains(shown, "Diagnosis") && !uac_found("atlas_case_admit", 0), "case.finished %s", row.name)
			}
			// Stale-observation invalidation while Queued + late case.finished on both old and new watch.
			w = queue_fix(t, env, 820)
			_ = fresh_obs(env, 6)
			testing.expect(t, atlas_cases.invs[0].phase == .Failed, "stale obs fails queued fix")
			for tw in ([2]i64{w, atlas_cases.watch.id}) {
				uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":820,"result":{{"ok":true,"data":{{"case_id":"case_err_000000000001","admit_token":73,"finding":{{"verdict":"real_problem","summary":"Diagnosis","fix":{{"kind":"fix_brief","content":"Suggestion"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, tw))
				testing.expect(t, atlas_cases.invs[0].phase == .Failed && !strings.contains(uac_render(), "Diagnosis"), "late finished rejected")
			}
		}

		// 5b. 19-trial case.admit consent matrix.
		Trial :: enum {Nothing_To_Do, Benign, Zero_Token, Sibling_Failed_Fix, Revision, Expire, Reconnect, Watch_Id, Wrong_Watch, Refuse, Save, Offer, Burst, Sibling, Watch, Lost, Timeout, Focus, Focus_Same_Case}
		trials: bit_set[Trial]
		for tr in Trial {
			tick := fresh_obs(env, 6)
			w := atlas_cases.watch.id
			rid := 101 + int(tr)
			atlas_cases_click({what = .Case_Investigate_Fix, idx = 0, uval = atlas_cases.revision})
			id, p := uac_cmd(env, "case.investigate")
			if !testing.expectf(t, id != "" && p == core.window_msg_case_fix(id, "case_err_000000000001", w, tick), "%v: %s", tr, p) do return
			if tr == .Wrong_Watch {
				uac_send(env, fmt.tprintf(`{{"type":"case.result","watch":%d,"id":%q,"request_id":%d,"result":{{"ok":true,"pending":true}}}}`, w + 1, id, rid))
				testing.expect(t, atlas_cases.invs[0].phase == .Failed, "mismatched watch reply rejected")
				trials += {tr}; continue
			}
			uac_reply(env, id, `"ok":true,"pending":true`, u64(rid))
			verdict := tr == .Benign ? "benign" : "real_problem"
			kind := tr == .Nothing_To_Do ? "nothing_to_do" : "fix_brief"
			tok := tr == .Zero_Token ? 0 : 73
			uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":true,"data":{{"case_id":"case_err_000000000001","admit_token":%d,"finding":{{"verdict":%q,"summary":"Diagnosis","fix":{{"kind":%q,"content":"Suggestion"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, w, rid, tok, verdict, kind))
			shown := uac_render()
			if tr == .Nothing_To_Do || tr == .Benign || tr == .Zero_Token {
				atlas_cases_click({what = .Case_Admit, idx = 0, sub = rid, uval = atlas_cases.revision})
				testing.expectf(t, !uac_found("atlas_case_admit", 0) && strings.contains(shown, "Diagnosis") && uac_none(env, "case.admit"), "%v", tr)
				trials += {tr}; continue
			}
			if tr == .Sibling_Failed_Fix {
				atlas_cases_click({what = .Case_Investigate_Fix, idx = 1, uval = atlas_cases.revision})
				sid, _ := uac_cmd(env, "case.investigate")
				uac_reply(env, sid, `"ok":true,"pending":true`, u64(rid + 100))
				uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":false,"error":"model failed"}}}}`, w, rid + 100))
				shown = uac_render()
				testing.expect(t, uac_none(env, "atlas_cases_list") && strings.contains(shown, "Diagnosis") && uac_found("atlas_case_admit", 0) && atlas_cases.invs[1].phase == .Failed, "sibling fail keeps A")
				trials += {tr}; continue
			}
			click := Hit_Atlas{what = .Case_Admit, idx = 0, sub = rid, uval = atlas_cases.revision}
			stale := click; stale.uval -= 1; atlas_cases_click(stale)
			stale = click; stale.sub -= 1; atlas_cases_click(stale)
			testing.expect(t, uac_found("atlas_case_admit", 0) && uac_none(env, "case.admit"))
			if tr == .Revision || tr == .Expire || tr == .Reconnect || tr == .Watch_Id {
				if tr == .Revision do atlas_cases.revision += 1
				if tr == .Expire do atlas_cases.list.observed_at -= 901
				if tr == .Reconnect do atlas_cases_reattached()
				if tr == .Watch_Id do atlas_cases.watch.id += 1
				_ = atlas_cases_tick()
				atlas_cases_click(click)
				testing.expect(t, atlas_cases.invs[0].result.admit_token == 0 && uac_none(env, "case.admit"))
				trials += {tr}; continue
			}
			if !testing.expectf(t, uac_tab_to(click), "Tab missed Save as Finding: %v", tr) do return
			if tr == .Focus || tr == .Focus_Same_Case {
				tidx := tr == .Focus ? 1 : 0
				tcid := tr == .Focus ? "case_err_000000000002" : "case_err_000000000001"
				atlas_cases_reattached()
				_ = fresh_obs(env, 6)
				atlas_cases_click({what = .Case_Investigate_Fix, idx = tidx, uval = atlas_cases.revision})
				id, _ = uac_cmd(env, "case.investigate")
				uac_reply(env, id, `"ok":true,"pending":true`, u64(rid))
				uac_send(env, fmt.tprintf(`{{"type":"case.finished","watch":%d,"request_id":%d,"result":{{"ok":true,"data":{{"case_id":%q,"admit_token":74,"finding":{{"verdict":"real_problem","fix":{{"kind":"fix_brief","content":"Another"}}}},"routing":{{"outcome":"unverified"}}}}}}}}`, atlas_cases.watch.id, rid, tcid))
				_ = uac_render()
				testing.expectf(t, uac_found("atlas_case_admit", tidx) && uac_key(.SPACE) && uac_none(env, "case.admit") && !atlas_cases.kbd.has, "%v: focus transferred across restart", tr)
				trials += {tr}; continue
			}
			testing.expect(t, uac_key(tr == .Save ? .SPACE : .ENTER))
			id, p = uac_cmd(env, "case.admit")
			atlas_cases_click(click)
			if !testing.expectf(t, id != "" && p == core.window_msg_case_admit(id, "case_err_000000000001", w, tick, 73) && uac_none(env, "case.admit"), "%v: %s", tr, p) do return
			rj := tr == .Refuse ? `"ok":false,"error":"Finding already exists"` : `"ok":true,"data":{"case_id":"case_err_000000000001","finding_id":"f_0123456789ab"}`
			rep := fmt.tprintf(`{{"type":"case.result","id":%q,"watch":%d,"result":{{%s}}}}`, id, w, rj)
			off := fmt.tprintf(`{{"type":"case.offer","watch":%d,"nonce":1}}`, w)
			#partial switch tr {
			case .Offer:   uac_send(env, off)
			case .Burst:   _ = cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)rep); uac_send(env, off)
			case .Sibling: atlas_cases_click({what = .Case_Investigate, idx = 1}); s, _ := uac_cmd(env, "atlas_investigate"); uac_reply(env, s, `"ok":false,"error":"busy"`)
			case .Watch:   _ = fresh_obs(env, 6); testing.expect(t, w != atlas_cases.watch.id)
			case .Lost, .Timeout:
				if tr == .Lost do client.lost = true
				else do atlas_cases.invs[0].async.sent_at = time.tick_add(time.tick_now(), -ATLAS_ACTION_TIMEOUT)
				_ = atlas_page_tick()
				client.lost = false
				if tr == .Timeout do uac_send(env, rep)
				testing.expectf(t, !atlas_cases.invs[0].async.active && atlas_cases.invs[0].err == "Save not confirmed. Refresh Findings to check." && uac_none(env, "loop_findings_list"), "%v", tr)
				trials += {tr}; continue
			}
			if tr != .Burst {
				testing.expectf(t, strings.contains(uac_render(), "Saving Finding…"), "%v", tr)
				uac_send(env, rep)
			}
			shown = uac_render()
			testing.expect(t, !uac_found("atlas_case_admit", 0))
			if tr == .Refuse {
				testing.expect(t, uac_none(env, "loop_findings_list") && strings.contains(shown, "Finding already exists"))
				trials += {tr}; continue
			}
			fl, _ := uac_cmd(env, "loop_findings_list")
			testing.expectf(t, fl != "" && atlas_cases.invs[0].admitted_finding_id == "f_0123456789ab" && strings.contains(shown, "Saved as Finding f_0123456789ab"), "%v", tr)
			if fl != "" do uac_reply(env, fl, `"ok":true,"data":{"findings":[]}`)
			if tr == .Save {
				atlas_cases.list.observed_at -= 901; _ = atlas_page_tick()
				testing.expect(t, strings.contains(uac_render(), "Saved as Finding f_0123456789ab") && atlas_cases.invs[0].phase == .Done)
				_ = fresh_obs(env, 6)
				testing.expect(t, strings.contains(uac_render(), "Saved as Finding f_0123456789ab") && !strings.contains(uac_render(), "Diagnosis"))
			}
			trials += {tr}
		}
		for tr in Trial do testing.expectf(t, tr in trials, "trial %v missed", tr)
		client.hidden = true; atlas_cases_watch_check(); _ = uac_render()
		testing.expect(t, !uac_found("atlas_case_inv_fix", 0) && uac_found("atlas_case_inv", 0))
		client.hidden = false
	}

	// 6. Rapid remount: two full-state replica frames unmount old watch and open watch > old.
	{
		atlas_cases_watch_stop()
		atlas_res_refresh(.Cases, evidence = true)
		rid, _ := uac_cmd(env, "atlas_cases_list")
		uac_reply(env, rid, `"ok":true,"data":{"cases":[]}`)
		old_w := atlas_cases.watch.id
		env.has_home = false
		deferred_init(&client.deferred)
		defer {
			core.replica_free(state, deferred_allocator(&client.deferred))
			deferred_release(&client.deferred); deferred_release(&client.deferred)
			for r in client.deferred.retired do delete(r)
			client.deferred = {}
			state^ = env.saved_state
		}
		away := state^; away.current_session = 0
		for frame in ([]string{core.state_full_json(&away), core.state_full_json(state)}) {
			_ = cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)frame)
		}
		_, _ = cw.sock_flush(&env.sock_core)
		client_io(50); atlas_page_sync()
		fw, fwc := uac_cmd(env, "atlas_cases_list")
		testing.expect(t, fw != "" && strings.contains(fwc, `"case_watch"`) && atlas_cases.watch.id > old_w)
	}
}

// ---- Test 3: Drawer arbitration/reload matrix, Investigate lifecycle, Mute/Unmute & metamorphic kbd focus ----

@(test)
cases_drawers_investigate_mute_and_kbd_explorer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return

	@(static) clip: string
	clip = ""
	testing.cleanup(t, proc(_: rawptr) {context.allocator = runtime.heap_allocator(); delete(clip); clip = ""}, nil)
	win_os.set_clipboard = proc(s: string) {delete(clip); clip = strings.clone(s)}

	cases := make([]core.Atlas_Wire_Case, 5, context.temp_allocator)
	cases[0] = uac_case("case_a", "observed"); cases[0].target_kind, cases[0].core_stamped, cases[0].updated_ts = "deckhand", true, 100
	cases[1] = uac_case("case_b", "observed"); cases[1].target_kind, cases[1].unverified_source = "tool", true
	cases[2] = uac_case("case_t1", "observed", tier = 1, kind = "tool_problem")
	cases[3] = uac_case("case_mut", "observed"); cases[3].muted, cases[3].mute_expires_ts = true, time.now()._nsec / 1_000_000_000 + 3 * 86400
	cases[4] = uac_case("case_hyg", "observed", tier = 4, kind = "hygiene")
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true

	// 1. Draft Issue (deckhand-only, copy-only, overlapping A->B, cross-drawer protection, other view's form).
	shown := uac_render()
	testing.expect(t, uac_found("atlas_case_issue", 0) && !uac_found("atlas_case_issue", 1) && uac_found("atlas_case_fix", 0) && !uac_found("atlas_case_fix", 1) && strings.count(shown, "Unverified source") == 1)
	atlas_drawer_set(Atlas_Drawer_Ledger_Bulk_Undo{window_label = "Last 1h"})
	for what in ([]Atlas_Hit_Kind{.Case_Fix_Preview, .Case_Issue_Draft}) {
		toast_clear(); atlas_cases_click({what = what, idx = 0})
		_, kept := atlas_page.drawer.(Atlas_Drawer_Ledger_Bulk_Undo)
		testing.expect(t, kept && toast.err && toast.text == "Close the open form first" && len(uac_sent(env)) == 0)
	}
	atlas_drawer_clear()

	// Overlapping Draft A -> Fix Preview B -> late Draft A ignored; Draft A copy-only.
	cases[1].target_kind, cases[1].core_stamped, cases[1].unverified_source = "deckhand", true, false
	atlas_cases_click({what = .Case_Issue_Draft, idx = 0}); da, _ := uac_cmd(env, "atlas_case_issue_draft")
	atlas_cases_click({what = .Case_Fix_Preview, idx = 1}); pb, _ := uac_cmd(env, "atlas_fix_session_preview")
	uac_reply(env, da, `"ok":true,"data":{"case_id":"case_a","title":"A","body":"a","posted":false}`)
	df, is_fix := atlas_page.drawer.(Atlas_Drawer_Fix_Session)
	testing.expect(t, is_fix && df.case_id == "case_b", "late draft keeps B preview")
	uac_reply(env, pb, `"ok":true,"data":{"case_id":"case_b","prompt":"p","prompt_hash":"h","submits":false,"project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	atlas_cases_click({what = .Case_Issue_Draft, idx = 0})
	da, _ = uac_cmd(env, "atlas_case_issue_draft")
	uac_reply(env, da, `"ok":true,"data":{"case_id":"case_a","title":"T","body":"B","posted":false}`)
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	atlas_page_click({what = .Case_Issue_Copy})
	testing.expect(t, clip == "T\n\nB" && len(uac_sent(env)) == 0 && strings.contains(uac_render(), "Copied"))
	testing.expect(t, atlas_page_event(&esc) && atlas_page.drawer == nil, "Esc closes idle Case_Issue")

	// 2. Fix Session preview -> project pick -> idle Esc close -> re-open -> refusal re-preview -> Open focuses tab & NEVER submits -> Esc/kbd trap.
	send_prev :: proc(env: ^UAC_Env, id, p, h: string, proj: u64) {
		uac_reply(env, id, fmt.tprintf(`"ok":true,"data":{{"case_id":"case_a","prompt":%q,"prompt_hash":%q,"submits":false,"core_stamped":true,"project_id":%d,"suggested_project_id":5,"projects":[{{"project_id":5,"label":"deckhand","remembered":true}},{{"project_id":6,"label":"creature-town","remembered":false}}]}}`, p, h, proj))
	}
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, _ := uac_cmd(env, "atlas_fix_session_preview")
	send_prev(env, id, "line1\nline2", "h1", 0)
	testing.expect(t, atlas_cases.fix.project_id == 5 && atlas_page_event(&esc) && atlas_page.drawer == nil, "Esc closes idle Fix_Session")
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, _ = uac_cmd(env, "atlas_fix_session_preview")
	send_prev(env, id, "line1\nline2", "h1", 0)
	testing.expect_value(t, atlas_cases.fix.project_id, 5)
	atlas_page_click({what = .Case_Fix_Project_Pick})
	if !testing.expect(t, picker_open() && picker.cb.on_pick != nil) do return
	picker.cb.on_pick("6", false, {}, nil); picker_close()
	q: string
	id, q = uac_cmd(env, "atlas_fix_session_preview")
	testing.expect(t, strings.contains(q, `"project_id":6`))
	send_prev(env, id, "for ct", "h2", 6)
	// Tab trapped inside drawer; Esc blocked during Open; refusal re-previews; Open focuses & never submits.
	_ = uac_render()
	for it in atlas_cases.kbd.items do testing.expect(t, it.hit.what == .Case_Fix_Project_Pick || it.hit.what == .Case_Fix_Isolate_Toggle || it.hit.what == .Case_Fix_Open || it.hit.what == .Case_Drawer_Close)
	testing.expect(t, uac_tab_to({what = .Case_Fix_Open}) && uac_key(.ENTER))
	oid, oq := uac_cmd(env, "atlas_fix_session_open")
	testing.expect(t, strings.contains(oq, `"expected_prompt_hash":"h2"`))
	_ = atlas_page_event(&esc)
	testing.expect(t, atlas_fix_drawer_open(), "Esc blocked while Open runs")
	uac_reply(env, oid, `"ok":false,"error":"changed"`)
	id, _ = uac_cmd(env, "atlas_fix_session_preview")
	send_prev(env, id, "updated", "h3", 6)
	atlas_page_click({what = .Case_Fix_Open})
	oid, oq = uac_cmd(env, "atlas_fix_session_open")
	testing.expect(t, strings.contains(oq, `"expected_prompt_hash":"h3"`))
	uac_reply(env, oid, `"ok":true,"data":{"case_id":"case_a","project_id":6,"session":9,"tab_id":42,"prompt_hash":"h3","submits":false}`)
	focused := false
	for s in uac_sent(env) {
		if strings.contains(s, `"type":"focus_tab"`) && strings.contains(s, "42") do focused = true
		for bad in ([]string{"send", "prompt", "submit", "paste", "type_text", "input"}) {
			testing.expectf(t, !strings.contains(s, fmt.tprintf(`"type":"%s`, bad)) && !strings.contains(s, fmt.tprintf(`_%s"`, bad)), "submitted: %s", s)
		}
	}
	testing.expect(t, focused && atlas_page.drawer == nil)
	_ = uac_render(); _ = uac_key(.ENTER)
	testing.expect(t, !atlas_cases.kbd.has && len(uac_sent(env)) == 0, "hidden focus dropped")

	// 3. Reload invalidation matrix: {Case_Issue, Fix_Session} x draft_first x {same ts, changed ts, empty} + invalidated Case_Fix_Open guard.
	lr :: proc(ts: int) -> string {return fmt.tprintf(`"ok":true,"data":{{"count":1,"total":1,"cases":[{{"case_id":"case_a","status":"observed","severity_tier":2,"source_kind":"papercut","title":"t","target_kind":"deckhand","core_stamped":true,"updated_ts":%d}}]}}`, ts)}
	EMPTY :: `"ok":true,"data":{"count":0,"total":0,"cases":[]}`
	DRAFT :: `"ok":true,"data":{"case_id":"case_a","title":"T","body":"B","posted":false}`
	FIX_P :: `"ok":true,"data":{"case_id":"case_a","prompt":"p","prompt_hash":"h1","submits":false,"core_stamped":true,"project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`
	rel :: proc(env: ^UAC_Env, rep: string, undo := false) {
		if undo do atlas_ledger_undo_refresh()
		else do atlas_insights_click({what = .Prob_Refresh})
		cid, _ := uac_cmd(env, "atlas_cases_list"); uac_reply(env, cid, rep)
	}
	for is_fix_d in ([2]bool{false, true}) {
		for draft_first in ([2]bool{true, false}) {
			for rep, i in ([3]string{lr(100), lr(200), EMPTY}) {
				rel(env, lr(100))
				atlas_cases_click({what = is_fix_d ? .Case_Fix_Preview : .Case_Issue_Draft, idx = 0})
				did, _ := uac_cmd(env, is_fix_d ? "atlas_fix_session_preview" : "atlas_case_issue_draft")
				rel(env, `"ok":false,"error":"down"`, undo = true)
				if draft_first do uac_reply(env, did, is_fix_d ? FIX_P : DRAFT)
				if is_fix_d && draft_first {
					// While Cases is invalidated, Case_Fix_Open against an unconfirmed preview must be blocked (ui_atlas_cases.odin:1481).
					atlas_cases_click({what = .Case_Fix_Open})
					testing.expect(t, uac_none(env, "atlas_fix_session_open"), "invalidated Fix_Open blocked")
				}
				rel(env, rep, undo = true)
				if !draft_first do uac_reply(env, did, is_fix_d ? FIX_P : DRAFT)
				open := false
				if is_fix_d do _, open = atlas_page.drawer.(Atlas_Drawer_Fix_Session)
				else do _, open = atlas_page.drawer.(Atlas_Drawer_Case_Issue)
				testing.expectf(t, open == (i == 0), "fix=%v df=%v i=%d", is_fix_d, draft_first, i)
				atlas_drawer_clear()
			}
		}
	}

	// 4. Ordinary Investigate lifecycle: hygiene hidden, queued->finished (verified only, no admit), refused, untracked, lost link.
	atlas_cases_cleanup()
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = uac_render()
	testing.expect(t, uac_found("atlas_case_inv", 0) && !uac_found("atlas_case_inv", 4))
	atlas_cases_click({what = .Case_Investigate, idx = 0})
	atlas_cases_click({what = .Case_Investigate, idx = 0}) // dedup
	id, _ = uac_cmd(env, "atlas_investigate")
	testing.expect(t, id != "" && uac_none(env, "atlas_investigate"))
	uac_reply(env, id, `"ok":true,"pending":true,"data":{"case_id":"case_a","queued":true,"position":2}`, request_id = 77)
	testing.expect(t, atlas_cases.invs[0].phase == .Queued && strings.contains(uac_render(), "position 2"))
	uac_send(env, `{"type":"finished","request_id":77,"result":{"ok":true,"data":{"finding":{"verdict":"real_problem","summary":"Found","cause":"C","confidence":"high","evidence_refs":[{"session_id":"sess_8879d3a3aaaa0000","from_turn":14,"to_turn":14,"why":"x","verified":true},{"session_id":"sess_0000000000000bad","from_turn":2,"to_turn":3,"why":"y","verified":false}],"fix":{"kind":"fix_brief","target":"deckhand","content":"Fix"}},"case_id":"case_a","routing":{"outcome":"staged","kind":"fix_brief","proposal_id":"p1"},"finding_md_path":"/tmp/f.md","verified_citations":1,"total_citations":2}}}`)
	shown = uac_render()
	testing.expect(t, strings.contains(shown, "sess_8879d3a3#14") && !strings.contains(shown, "sess_00000000") && !uac_found("atlas_case_admit", 0))
	_ = uac_sent(env)
	// Ordinary Investigate receiving unverified outcome fails (ui_atlas_cases.odin:695).
	atlas_cases_click({what = .Case_Investigate, idx = 0}); id, _ = uac_cmd(env, "atlas_investigate")
	uac_reply(env, id, `"ok":true,"pending":true,"data":{"case_id":"case_a","queued":true,"position":0}`, request_id = 78)
	uac_send(env, `{"type":"finished","request_id":78,"result":{"ok":true,"data":{"case_id":"case_a","finding":{"verdict":"real_problem","summary":"Unverified"},"routing":{"outcome":"unverified"}}}}`)
	testing.expect(t, atlas_cases.invs[0].phase == .Failed && atlas_cases.invs[0].err == "Observation changed. Refresh Cases and try again.", "ordinary unverified rejected")
	_ = uac_sent(env)
	// Untracked (no req_id) & lost link.
	atlas_cases_click({what = .Case_Investigate, idx = 0}); id, _ = uac_cmd(env, "atlas_investigate")
	uac_reply(env, id, `"ok":true,"pending":true,"data":{"case_id":"case_a","queued":true,"position":0}`)
	testing.expect(t, atlas_cases.invs[0].phase == .Failed && strings.contains(uac_render(), "can't follow it"))
	_ = uac_sent(env)
	atlas_cases_click({what = .Case_Investigate, idx = 0}); id, _ = uac_cmd(env, "atlas_investigate")
	uac_reply(env, id, `"ok":true,"pending":true,"data":{"case_id":"case_a","queued":true,"position":0}`, request_id = 91)
	client.lost = true; _ = atlas_page_tick(); client.lost = false
	uac_send(env, `{"type":"finished","request_id":91,"result":{"ok":true,"data":{"finding":{"verdict":"benign","summary":"late"}}}}`)
	testing.expect(t, atlas_cases.invs[0].phase == .Failed && strings.contains(uac_render(), "Lost track of this investigation"))

	// 5. Tier-1 mute blocked, Mute/Unmute hold-until-reload, and metamorphic keyboard focus laws.
	atlas_cases_cleanup()
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	_ = uac_render()
	testing.expect(t, !uac_found("atlas_case_mute", 2))
	atlas_cases_click({what = .Case_Mute, idx = 2})
	testing.expect(t, uac_none(env, "atlas_case_mute"))
	atlas_cases_click({what = .Case_Mute, idx = 0})
	id, q = uac_cmd(env, "atlas_case_mute")
	testing.expect(t, strings.contains(q, `"case_id":"case_a"`) && strings.contains(q, `"days":30`))
	uac_reply(env, id, `"ok":true,"data":{"muted":true,"case_id":"case_a","expires_ts":0}`)
	lid, _ := uac_cmd(env, "atlas_cases_list")
	atlas_cases_click({what = .Case_Mute, idx = 0})
	testing.expect(t, uac_none(env, "atlas_case_mute") && atlas_op_in_flight(.Case_Mute, "case_a"), "mute held")
	testing.expect(t, uac_tab_to({what = .Case_Muted_Toggle}) && uac_key(.ENTER) && atlas_cases.show_muted)
	_ = uac_render()
	testing.expect(t, uac_tab_to({what = .Case_Unmute, idx = 3}) && uac_key(.SPACE))
	id, _ = uac_cmd(env, "atlas_case_unmute")
	uac_reply(env, id, `"ok":true,"data":{"unmuted":true,"case_id":"case_mut"}`)
	uac_reply(env, lid, `"ok":true,"data":{"cases":[]}`)
	for _ in 0 ..< 3 {more, _ := uac_cmd(env, "atlas_cases_list"); if more == "" do break; uac_reply(env, more, `"ok":true,"data":{"cases":[]}`)}
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Case_Mute) && !atlas_op_in_flight(.Case_Unmute), "holds released")

	// Metamorphic keyboard focus laws: stale layout drops; re-sort + render follows Case ID; removal drops.
	p2 := []core.Atlas_Wire_Case{uac_case("case_1", "observed"), uac_case("case_2", "observed")}
	sw := []core.Atlas_Wire_Case{p2[1], p2[0]}
	atlas_cases.list.cases = p2; _ = uac_render()
	testing.expect(t, uac_tab_to({what = .Case_Mute, idx = 0}))
	atlas_cases.list.cases = sw // mutated without render
	_ = uac_key(.ENTER)
	testing.expect(t, uac_none(env, "atlas_case_mute") && !atlas_cases.kbd.has, "stale layout drops")
	atlas_cases.list.cases = p2; _ = uac_render(); testing.expect(t, uac_tab_to({what = .Case_Mute, idx = 0}))
	atlas_cases.list.cases = sw; _ = uac_render(); _ = uac_key(.ENTER)
	id, q = uac_cmd(env, "atlas_case_mute")
	testing.expect(t, strings.contains(q, `"case_id":"case_1"`), "focus followed Case ID on reorder")
	uac_reply(env, id, `"ok":false,"error":"done"`)
	_ = uac_render(); testing.expect(t, uac_tab_to({what = .Case_Mute, idx = 0}))
	atlas_cases.list.cases = []core.Atlas_Wire_Case{uac_case("case_3", "observed")}; _ = uac_render(); _ = uac_key(.ENTER)
	testing.expect(t, uac_none(env, "atlas_case_mute") && !atlas_cases.kbd.has, "removed Case drops focus")

	// 6. Evidence chip click + Tab order (chips before row buttons, Close/More immediately after chips).
	ev_c := []core.Atlas_Wire_Case{uac_case("case_ev", "observed")}
	ev_c[0].evidence_refs = []string{"sess_8879d3a3aaaabbbb#14", "sess_941f68ebbbbb0000#6"}
	atlas_cases.list.cases = ev_c
	atlas_evidence_frame_begin(); _ = uac_render()
	f_ev, l_ev, m_ev := -1, -1, -1
	for it, i in atlas_cases.kbd.items {
		if it.hit.what == .Evidence_Open {if f_ev < 0 do f_ev = i; l_ev = i}
		if it.hit.what == .Case_Mute && m_ev < 0 do m_ev = i
	}
	testing.expect(t, f_ev >= 0 && l_ev == f_ev + 1 && m_ev > l_ev && uac_tab_to({what = .Evidence_Open, idx = 1}))
	_ = uac_key(.ENTER)
	eid, eq := uac_cmd(env, "memory_read_session")
	testing.expect(t, strings.contains(eq, `"session_id":"sess_941f68ebbbbb0000"`))
	uac_reply(env, eid, `"ok":true,"data":{"returned_from":6,"returned_to":8,"turn_count":30,"next_turn":9,"content":"[Turn 6]\ncited"}`)
	atlas_evidence_frame_begin(); shown = uac_render()
	testing.expect(t, strings.contains(shown, "cited") && clay.GetElementData(clay.ID("atlas_ev_panel")).found && uac_tab_to({what = .Evidence_Close}))
	_ = uac_key(.ENTER)
	testing.expect(t, !atlas_evidence_is_open())
}

// ---- Test 4: Status/Watching/Problem/Findings/Rule-decision matrices (#550, #564) & layout audit ----

@(test)
cases_findings_rules_settings_and_layout_contracts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return

	// 1. Exhaustive 11x2 status section matrix + Watching 3-form table.
	for x in ([]struct {s: string, sec: Atlas_Case_Section}{
		{"observed", .Main}, {"investigating", .Main}, {"change_ready", .Main}, {"applied", .Main},
		{"no_effect", .Main}, {"regressed", .Main}, {"inconclusive", .Main},
		{"verified", .Closed}, {"resolved", .Closed}, {"unverifiable", .Closed}, {"a_new_status", .Main},
	}) {
		testing.expect(t, atlas_case_section(uac_case("c", x.s)) == x.sec)
		m := uac_case("c", x.s); m.muted = true
		testing.expect(t, atlas_case_section(m) == (x.sec == .Closed ? .Closed : .Muted))
	}
	wc := make([]core.Atlas_Wire_Case, 3, context.temp_allocator)
	wc[0] = uac_case("a", "observed"); wc[0].counter_query, wc[0].baseline_hits, wc[0].baseline_uses = "bash:a", 3, 40
	wc[1] = uac_case("b", "observed"); wc[1].counter_query, wc[1].baseline_hits, wc[1].distinct_root_sessions = "bash:b", 3, 2
	wc[2] = uac_case("c", "observed"); wc[2].counter_query, wc[2].baseline_hits = "bash:c", 3
	atlas_cases.list.cases = wc
	shown := uac_render()
	testing.expect(t, strings.contains(shown, "(baseline: 3 in 40 runs)") && strings.contains(shown, "(baseline: 2 sessions)") && strings.contains(shown, "Watching: bash:c\n") && !strings.contains(shown, "(baseline: 3)"))

	// 2. Curator inventory wide-vs-narrow geometry + Clay layout audit across {CENTRE_MIN, 800, 2000}.
	long := "A very long Case title that wraps at narrowest pane: Averyveryverylongwordwithoutanyspaces"
	lc := []core.Atlas_Wire_Case{
		{case_id = "c1", source_kind = "tool_problem", severity_tier = 1, status = "change_ready", linked_proposal_id = "p1", title = long, counter_query = "detector=polling_loop;key=sleep 5", evidence_refs = []string{"sess_8879d3a3aaaa0000#14"}, cause = long, last_finding_summary = long, last_confidence = "high"},
		{case_id = "c2", source_kind = "papercut", severity_tier = 2, status = "applied", title = long, target_kind = "deckhand", core_stamped = true, applied_change_id = 42},
		{case_id = "c3", source_kind = "papercut", severity_tier = 3, status = "observed", title = long, muted = true, mute_reason = long, mute_expires_ts = time.now()._nsec / 1_000_000_000 + 86400 * 5},
		{case_id = "c4", source_kind = "skill_friction", severity_tier = 2, status = "verified", title = long, verified_summary = "7 → 1"},
	}
	atlas_cases.list.cases = lc
	atlas_cases.list.verifying = []core.Atlas_Wire_Verifying{{case_id = "c2", days_left = 6}}
	atlas_cases.list.curator_inventory = {skills = 14, agent_skills = 3, papercuts = 5, ts = time.now()._nsec / 1_000_000_000 - 2 * 86400}
	atlas_cases.show_muted, atlas_cases.show_closed = true, true
	atlas_drawer_set(Atlas_Drawer_Fix_Session{case_id = strings.clone("c2")})
	atlas_cases.fix.has_preview, atlas_cases.fix.project_id = true, 5
	atlas_cases.fix.preview = {prompt = long, projects = []core.Atlas_Wire_Fix_Session_Project{{project_id = 5, label = "deckhand", remembered = true}}}
	for w in ([]f32{px(CENTRE_MIN), 800, 2000}) {
		hgt: f32 = 9000
		ui_hit_reset(); clay.SetLayoutDimensions({w, hgt}); clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(hgt)}, layoutDirection = .TopToBottom}}) do atlas_view_pane_layout(.Insights, w)
		cmds := clay.EndLayout(0)
		for b in audit(cmds, fmt.tprintf("cases %.0f", w), w, h = hgt) do testing.expectf(t, false, "%s", b)
		col := clay.GetElementData(clay.ID("atlas_content_col", u32(core.Atlas_View.Insights)))
		fd := clay.GetElementData(clay.ID("atlas_fix_drawer"))
		testing.expect(t, fd.found && fd.boundingBox.x + fd.boundingBox.width <= col.boundingBox.x + col.boundingBox.width + 0.5)
		inv, rt := clay.GetElementData(clay.ID("atlas_curator_inv")), clay.GetElementData(clay.ID("atlas_routing_card"))
		if w >= 800 do testing.expect(t, inv.found && rt.found && inv.boundingBox.x >= rt.boundingBox.x + rt.boundingBox.width)
		else do testing.expect(t, inv.found && rt.found && inv.boundingBox.y >= rt.boundingBox.y + rt.boundingBox.height)
	}
	atlas_drawer_clear()

	// 3. Problem details miss 3-case table (<25, 25 top-25, 0).
	atlas_insights_click({what = .Case_Details_Toggle, idx = 0})
	rows25 := strings.builder_make(context.temp_allocator)
	for k in 0 ..< ATLAS_PROB_LIMIT {
		if k > 0 do strings.write_byte(&rows25, ',')
		fmt.sbprintf(&rows25, `{{"id":"prob_poll_%012x","detector":"polling_loop","title":"l%d","count":%d}}`, k + 1, k, 100 - k)
	}
	for row, idx in ([]struct {rep, want: string}{
		{`"ok":true,"data":{"problems":[{"id":"prob_poll_000000000000","detector":"polling_loop","title":"other","count":3}]}`, "No detector rows for this Case in the last 30 days."},
		{fmt.tprintf(`"ok":true,"data":{{"problems":[%s]}}`, strings.to_string(rows25)), "Not in the top 25 detector rows for the last 30 days."},
		{`"ok":true,"data":{"problems":[]}`, "No detector rows for this Case in the last 30 days."},
	}) {
		if idx > 0 do atlas_insights_click({what = .Prob_Refresh})
		for _ in 0 ..< 3 {qid, _ := uac_cmd(env, "atlas_problems"); if qid == "" do break; uac_reply(env, qid, row.rep)}
		_ = uac_sent(env)
		for res in Atlas_Resource do atlas_load_clear(&atlas_page.res[res].load, abandon = false)
		testing.expect(t, strings.contains(uac_render(), row.want), row.want)
	}

	// 4. Auto-investigate setting follows core state without optimistic flip.
	s := core.setting_by_id("atlas_auto_investigate")
	testing.expect(t, s != nil && s.label == "Auto-investigate")
	saved_cur := state.current_session
	state.current_session = 0
	state.layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}
	state.home_open = true
	settings_page_open(.Atlas)
	_ = ui_layout(1600, 2400)
	find_sw :: proc() -> int {for it, k in spage.items do if it.do_ == .Toggle_Setting && it.action == "atlas_auto_investigate" do return k; return -1}
	sw_idx := find_sw()
	if !testing.expect(t, sw_idx >= 0, "atlas_auto_investigate switch") do return
	settings_page_click(sw_idx)
	_, q := uac_cmd(env, "set_atlas_auto_investigate")
	testing.expect(t, strings.contains(q, `"on":true`) && !state.settings.atlas_auto_investigate)
	state.settings.atlas_auto_investigate = true; _ = ui_layout(1600, 2400)
	settings_page_click(find_sw())
	_, q = uac_cmd(env, "set_atlas_auto_investigate")
	testing.expect(t, strings.contains(q, `"on":false`))
	settings_page_off()
	state.current_session = saved_cur

	// 5. Inbox rule decisions (#550): Approve/Reject x {replace, insert, reorder, identical} geometry guard + ID completion.
	A :: `{"id":"rulep_a","status":"pending","why":"First"}`
	B :: `{"id":"rulep_b","status":"pending","why":"Second"}`
	click_pt :: proc(pt: [2]f32) {e := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = pt.x, mouse_y = pt.y}; event(&e); e.type = .MOUSE_UP; event(&e)}
	for reject in ([]bool{false, true}) {
		atlas_page_cleanup()
		core.session_show_tab(core.home_session(), 811)
		atlas_page.tab = .Inbox
		scroll_reset(atlas_scroll_id(.Inbox))
		atlas_page.res[.Proposals].loaded, atlas_page.res[.Mods].loaded = true, true
		atlas_rules_apply({ok = true, data = `{"proposals":[` + A + `]}`})
		for rows in ([]string{B, A + "," + B, B + "," + A, B + "," + A}) {
			_ = uac_render(view = .Inbox)
			el := clay.GetElementData(clay.ID(reject ? "atlas_inb_rp_no" : "atlas_inb_rp_ok", 0))
			pt := [2]f32{el.boundingBox.x + el.boundingBox.width / 2, el.boundingBox.y + el.boundingBox.height / 2}
			atlas_rules_apply({ok = true, data = fmt.tprintf(`{{"proposals":[%s]}}`, rows)})
			click_pt(pt)
			testing.expect(t, el.found && uac_none(env, "rule_approve") && len(atlas_page.ops) == 0, "stale geometry rejected")
		}
		_ = uac_render(view = .Inbox)
		el := clay.GetElementData(clay.ID(reject ? "atlas_inb_rp_no" : "atlas_inb_rp_ok", 0))
		pt := [2]f32{el.boundingBox.x + el.boundingBox.width / 2, el.boundingBox.y + el.boundingBox.height / 2}
		click_pt(pt)
		rid, cmd := uac_cmd(env, "rule_approve")
		testing.expect(t, rid != "" && strings.contains(cmd, `"proposal_id":"rulep_b"`) && strings.contains(cmd, `"reject":true`) == reject)
		click_pt(pt); testing.expect(t, atlas_rule_mutating("rulep_b") && uac_none(env, "rule_approve"))
		uac_reply(env, rid, `"ok":false,"error":"refused"`)
		click_pt(pt); retry, _ := uac_cmd(env, "rule_approve")
		atlas_rules_apply({ok = true, data = `{"proposals":[` + A + `,` + B + `]}`})
		uac_reply(env, retry, `"ok":true`)
		testing.expect(t, atlas_page.rule_proposals[0].status == "pending" && atlas_page.rule_proposals[1].status == (reject ? "rejected" : "approved"))
		_ = uac_sent(env)
	}

	// 6. Findings UI (#564): reconnect preserves failed/interrupted reads, diff-link sanitization, owner decisions.
	atlas_page_cleanup()
	atlas_res_refresh(.Findings)
	id, _ := uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":false,"error":"cannot read findings.json"`)
	testing.expect(t, strings.contains(uac_render(), "cannot read findings.json"))
	atlas_cases_reattached()
	testing.expect(t, strings.contains(uac_render(), "connection changed"), "failed load not empty")
	atlas_insights_click({what = .Prob_Refresh})
	id, _ = uac_cmd(env, "loop_findings_list")
	testing.expect(t, id != "")
	atlas_cases_reattached()
	testing.expect(t, strings.contains(uac_render(), "connection changed"), "interrupted load not empty")
	_ = uac_sent(env)

	@(static) opened: string
	opened = ""
	win_os.open_url = proc(url: string) -> bool {opened = url; return true}
	atlas_res_refresh(.Findings)
	read: string
	id, read = uac_cmd(env, "loop_findings_list")
	testing.expect(t, strings.contains(read, `"include_closed":true`))
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[
		{"id":"f_0123456789ab","case_id":"case_test_0123456789ab","v":2,"group":"active","status":"found","title":"Retry loop","cause":"Timeout","change":"Back off","target":{"key":"poll:build","tools":["build"],"filters":{"role":"worker"}},"actions":["later","not_this"],"attempts":[
			{"n":1,"pr":{"number":7,"url":"https://github.com/o/r/pull/7"}},
			{"n":2,"pr":{"number":8,"url":"https://github.com/o/../pull/8"}},
			{"n":3,"pr":{"number":9,"url":"javascript:alert(1)"}}]},
		{"id":"f_abcde0123456","v":4,"title":"Already handled","group":"dismissed","actions":["restore"]}]}`)
	rev := atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Details, uval = rev})
	_ = uac_render()
	testing.expect(t, uac_found("finding_diff", 0) && !uac_found("finding_diff", 1) && !uac_found("finding_diff", 2))
	atlas_page_click({what = .Finding_Diff, uval = rev}); testing.expect_value(t, opened, "https://github.com/o/r/pull/7/files")
	opened = ""
	for i in 1 ..= 2 {atlas_page_click({what = .Finding_Diff, sub = i, uval = rev}); testing.expect_value(t, opened, "")}

	atlas_page_click({what = .Finding_Action, sub = 1, uval = rev})
	testing.expect(t, strings.contains(uac_render(), "wrong fix") && uac_none(env, "loop_finding_decide"))
	atlas_page_click({what = .Finding_Note, uval = rev})
	_, foc := uac_cmd(env, "set_focus")
	testing.expect(t, strings.contains(foc, `"atlas_input"`))
	state.focus_widget = "atlas_input"
	field, _, _ := focused_field()
	if !testing.expect(t, field != nil) do return
	tf_insert(field, "try caching")
	rhit := Hit_Atlas{what = .Finding_Reason, uval = rev}
	sent: string
	atlas_page_click(rhit); id, sent = uac_cmd(env, "loop_finding_decide")
	for arg in ([]string{`"v":2`, `"id":"f_0123456789ab"`, `"kind":"not_this"`, `"reason":"wrong_fix"`, `"note":"try caching"`}) do testing.expect(t, strings.contains(sent, arg), sent)
	atlas_page_click(rhit); testing.expect(t, uac_none(env, "loop_finding_decide"))
	uac_reply(env, id, `"ok":false,"error":"changed since you looked"`)
	id, _ = uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"findings":[{"id":"f_0123456789ab","v":3,"title":"Retry loop","group":"put_off","actions":["restore"]}]}`)
	atlas_page_click({what = .Finding_Action, uval = rev}); testing.expect(t, uac_none(env, "loop_finding_decide"))
	rev = atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Group, uval = rev}); _ = uac_render()
	atlas_page_click({what = .Finding_Action, uval = rev})
	id, sent = uac_cmd(env, "loop_finding_decide")
	testing.expect(t, strings.contains(sent, `"kind":"restore"`) && strings.contains(sent, `"v":3`))
	uac_reply(env, id, `"ok":true`)
	id, _ = uac_cmd(env, "loop_findings_list"); testing.expect(t, id != "")
	atlas_cases_reattached()
	atlas_page_click({what = .Finding_Action, uval = rev})
	testing.expect(t, !strings.contains(uac_render(), "Retry loop") && uac_none(env, "loop_finding_decide"))
}

// Loop v4 Wave B Mac UI: Fix it (including pending -> Finished_Event), Stop, two-step Review & Merge ->
// Confirm Merge, Continue on Mac refusal, Revert, additive repro/live/outcome/lane telemetry, and
// immediate merge_token disarming on cancel, disconnect/reconnect, and version bump.
@(test)
ui_atlas_findings_v4_flow :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return

	@(static) opened_url: string
	opened_url = ""
	win_os.open_url = proc(url: string) -> bool {opened_url = url; return true}

	// 1. Load finding with rich additive telemetry (repro, live stages, treated-vs-control outcome,
	//    separate agent wait vs owner wait, active lane phase/blocker/worktree) and "fix" action.
	atlas_res_refresh(.Findings)
	id, _ := uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_112233445566","case_id":"case_pc_112233445566","v":2,"group":"active","status":"didnt_help",
		"title":"Retry loop","cause":"Timeout","change":"Add backoff","repo":"tools",
		"lane_phase":"failed","lane_blocker":"tests timed out","lane_worktree":"/tmp/wt/retry","lane_branch":"loop/f_112233445566-a1",
		"target":{"key":"poll:build","tools":["build"],"filters":{"harness":"pi","role":"worker"},"version":3},
		"actions":["fix","revert","later","not_this"],
		"attempts":[{
			"n":1,"end":"merged","merged_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","merged_at":1760000000,
			"pr":{"number":12,"url":"https://github.com/acme/tools/pull/12","head_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","size_known":true,"additions":14,"deletions":3,"ci":"success","ci_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","review":"approve","review_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
			"live":{"at":1760000200,"verified":true,"how":"running","installed_at":1760000060,"loaded_at":1760000120,"exposed_at":1760000200,"runtime_id":"rt-mac","commit_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
			"outcome":{
				"pre":{"from":1759900000,"to":1759999900,"hits":20,"opportunities":100,"log_ms_mean":5.10},
				"frozen_at":1760000300,"repro_checked":true,"repro_passed":true,"repro_at":1760000250,
				"has_control":true,"control_pre":{"from":1759900000,"to":1759999900,"hits":10,"opportunities":100,"log_ms_mean":4.80},
				"verdicts":[{
					"verdict":"didnt_help","why":"control dropped equally",
					"post":{"from":1760000400,"to":1760300000,"hits":10,"opportunities":100,"log_ms_mean":4.95},
					"at":1760300100,"has_control":true,
					"control_post":{"from":1760000400,"to":1760300000,"hits":5,"opportunities":100,"log_ms_mean":4.65},
					"adjusted_delta_per_1k":-10.0,"agent_wait_ms_delta":-450,"owner_time_ms_delta":-1200
				}]
			}
		}]
	}]}`)
	rev := atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Details, uval = rev})
	txt := uac_render()
	for want in ([]string{
		"Lane: failed · loop/f_112233445566-a1",
		"Lane blocker: tests timed out",
		"Worktree: /tmp/wt/retry",
		"Stages: merged → installed → loaded → exposed",
		"Repro check: passed",
		"Baseline: treated 20/100 (log-ms 5.10) · control 10/100 (log-ms 4.80)",
		"adj Δ -10.0/1k",
		"Agent wait: -450ms · Owner wait: -1.2s",
		"Fix it",
		"Revert",
	}) {
		testing.expectf(t, strings.contains(txt, want), "missing telemetry/label %q", want)
	}
	uac_check_invariants(t, "telemetry")

	// 2. Fix it: dispatches loop_finding_fix(action="fix"), handles pending=true -> Finished_Event, single-flight blocks double click.
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	fix_id, fix_cmd := uac_cmd(env, "loop_finding_fix")
	testing.expect(t, fix_id != "" && strings.contains(fix_cmd, `"action":"fix"`) && strings.contains(fix_cmd, `"v":2`), fix_cmd)
	// Second click while in-flight is ignored.
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	testing.expect(t, uac_none(env, "loop_finding_fix"), "single-flight blocks duplicate fix")
	// Core replies pending=true with request_id 501, then delivers private Finished_Event.
	uac_reply(env, fix_id, `"ok":true,"pending":true`, request_id = 501)
	uac_check_invariants(t, "pending fix")
	atlas_ops_on_event(core.Finished_Event{
		request_id = 501,
		private    = true,
		result     = {ok = true, data = `{"finding_id":"f_112233445566","attempt_n":2,"action":"fix","phase":"pr_open","pr_number":19}`},
	})
	_ = atlas_ops_poll()
	// Findings reload triggered automatically.
	id, _ = uac_cmd(env, "loop_findings_list")
	testing.expect(t, id != "", "findings reloaded after fix finished")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_112233445566","v":3,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","lane_branch":"loop/f_112233445566-a2","lane_worktree":"/tmp/wt/retry2",
		"actions":["merge_preview","stop"],
		"attempts":[{"n":2,"pr":{"number":19,"url":"https://github.com/acme/tools/pull/19","head_sha":"cccccccccccccccccccccccccccccccccccccccc","size_known":true,"additions":12,"deletions":4,"ci":"success","review":"approve"}}]
	}]}`)
	rev = atlas_cases.findings.revision
	txt = uac_render()
	testing.expect(t, strings.contains(txt, "Review & Merge") && strings.contains(txt, "Stop"), "pr_open actions")

	// 3. Review & Merge -> Continue on Mac refusal shows reason and NO Confirm Merge button!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, pv_cmd := uac_cmd(env, "loop_finding_merge_preview")
	testing.expect(t, pv_id != "" && strings.contains(pv_cmd, `"v":3`), pv_cmd)
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"continue_on_mac","continue_on_mac":true,"reason":"PR touches protected path .github/workflows/ci.yml","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":12,"deletions":4,"files":[".github/workflows/ci.yml"],"ci_state":"success","review_decision":"approve"}`)
	txt = uac_render()
	testing.expect(t, strings.contains(txt, "Continue on Mac: PR touches protected path .github/workflows/ci.yml"), txt)
	testing.expect(t, !uac_found("finding_merge_confirm", 0), "no Confirm Merge button on Continue on Mac")
	// Even a direct Confirm hit while Continue on Mac sends nothing.
	atlas_page_click({what = .Finding_Merge_Confirm, uval = rev})
	testing.expect(t, uac_none(env, "loop_finding_merge_confirm"))
	uac_check_invariants(t, "continue on mac")

	// 4. Review & Merge -> preview_ready -> clickable diff link -> Cancel clears token!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"0123456789abcdef","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":12,"deletions":4,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`)
	txt = uac_render()
	testing.expect(t, strings.contains(txt, "Confirm Merge") && strings.contains(txt, "Base: main (aaaaaaaaaaaa) · Head: cccccccccccc"), txt)
	testing.expect(t, uac_found("finding_merge_confirm", 0) && uac_found("finding_merge_diff", 0))
	atlas_page_click({what = .Finding_Merge_Diff, uval = rev})
	testing.expect_value(t, opened_url, "https://github.com/acme/tools/pull/19/files")
	// Cancel clears held merge_token immediately.
	atlas_page_click({what = .Finding_Merge_Cancel, uval = rev})
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "")

	// 5. Preview ready -> Confirm Merge sends exact token and immediately disarms held token!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"fedcba9876543210","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":12,"deletions":4,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`)
	_ = uac_render()
	atlas_page_click({what = .Finding_Merge_Confirm, uval = rev})
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "token cleared immediately on confirm click")
	cf_id, cf_cmd := uac_cmd(env, "loop_finding_merge_confirm")
	testing.expect(t, cf_id != "" && strings.contains(cf_cmd, `"merge_token":"fedcba9876543210"`) && strings.contains(cf_cmd, `"v":3`), cf_cmd)
	uac_reply(env, cf_id, `"ok":true,"data":{"ok":true,"status":"merged","merged_sha":"dddddddddddddddddddddddddddddddddddddddd","continue_on_mac":false}`)
	id, _ = uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_112233445566","v":4,"group":"active","status":"merged","title":"Retry loop","repo":"tools",
		"actions":["revert","untracked"]
	}]}`)
	rev = atlas_cases.findings.revision

	// 6. Revert sends loop_finding_fix(action="revert")!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	rv_id, rv_cmd := uac_cmd(env, "loop_finding_fix")
	testing.expect(t, rv_id != "" && strings.contains(rv_cmd, `"action":"revert"`) && strings.contains(rv_cmd, `"v":4`), rv_cmd)
	uac_reply(env, rv_id, `"ok":true,"data":{"finding_id":"f_112233445566","attempt_n":3,"action":"revert","phase":"pr_open","pr_number":20}`)
	id, _ = uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_112233445566","v":5,"group":"active","status":"reverting","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","actions":["merge_preview","stop"],
		"attempts":[{"n":3,"revert":true,"pr":{"number":20,"url":"https://github.com/acme/tools/pull/20","head_sha":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","size_known":true,"additions":4,"deletions":12,"ci":"success","review":"approve"}}]
	}]}`)
	rev = atlas_cases.findings.revision

	// 7. Disarm on version bump AND on disconnect/reconnect (atlas_cases_reattached), plus Stop!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"1111222233334444","repo":"acme/tools","pr_number":20,"pr_url":"https://github.com/acme/tools/pull/20","diff_url":"https://github.com/acme/tools/pull/20/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","additions":4,"deletions":12,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve","revert":true,"reverts_sha":"dddddddddddddddddddddddddddddddddddddddd"}`)
	testing.expect(t, atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "1111222233334444")
	// Version bump via reload immediately clears held token.
	atlas_findings_apply({ok = true, data = `{"reasons":["wrong_fix"],"findings":[{"id":"f_112233445566","v":6,"group":"active","status":"reverting","title":"Retry loop","repo":"tools","lane_phase":"pr_open","actions":["merge_preview","stop"]}]}`})
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "version bump disarms preview")

	// Stop sends loop_finding_fix(action="stop").
	rev = atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Action, sub = 1, uval = rev})
	st_id, st_cmd := uac_cmd(env, "loop_finding_fix")
	testing.expect(t, st_id != "" && strings.contains(st_cmd, `"action":"stop"`) && strings.contains(st_cmd, `"v":6`), st_cmd)
	uac_reply(env, st_id, `"ok":true,"data":{"finding_id":"f_112233445566","attempt_n":3,"action":"stop","phase":"stopped"}`)
	id, _ = uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{"id":"f_112233445566","v":7,"group":"active","status":"reverting","title":"Retry loop","repo":"tools","lane_phase":"pr_open","actions":["merge_preview","stop"]}]}`)
	rev = atlas_cases.findings.revision

	// Disconnect/reconnect disarms preview immediately!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"5555666677778888","repo":"acme/tools","pr_number":20,"pr_url":"https://github.com/acme/tools/pull/20","diff_url":"https://github.com/acme/tools/pull/20/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","additions":4,"deletions":12,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`)
	testing.expect(t, atlas_cases.findings.merge_preview.active)
	atlas_cases_reattached()
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "reconnect disarms preview")
	uac_check_invariants(t, "done")
}

// Round 1 consequential review regressions (Angle 2: P0 #9, P1 #10, P1 #11, P1 #12, P2 #13).
@(test)
ui_atlas_findings_v4_round1_regressions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return

	// Load initial finding on .Insights.
	atlas_res_refresh(.Findings)
	id, _ := uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_r10000000001","v":2,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","actions":["merge_preview","stop"],
		"attempts":[{"n":1,"pr":{"number":19,"url":"https://github.com/acme/tools/pull/19","head_sha":"cccccccccccccccccccccccccccccccccccccccc","size_known":true,"additions":12,"deletions":4,"ci":"success","review":"approve"}}]
	}]}`)
	rev := atlas_cases.findings.revision
	_ = uac_render()

	// 1. P1 #10: Real Core stale-CAS merge_preview payload ({ok:true, outcome:"continue_on_mac", reason:"Continue on Mac: changed since you looked", pr_number:0})
	//    must NOT open a broken "Review PR #0" card, must toast stale refresh, and MUST reload .Findings!
	toast_clear()
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ := uac_cmd(env, "loop_finding_merge_preview")
	testing.expect(t, pv_id != "", "merge_preview dispatched")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"continue_on_mac","continue_on_mac":true,"reason":"Continue on Mac: changed since you looked","pr_number":0}`)
	testing.expect(t, !atlas_cases.findings.merge_preview.active, "stale-CAS preview must NOT open Review PR #0 card")
	testing.expect(t, strings.contains(toast.text, "changed since you looked"), "stale-CAS preview toasts refresh")
	reload_id, _ := uac_cmd(env, "loop_findings_list")
	testing.expect(t, reload_id != "", "stale-CAS preview must reload .Findings")
	uac_reply(env, reload_id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_r10000000001","v":3,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","actions":["merge_preview","stop"],
		"attempts":[{"n":1,"pr":{"number":19,"url":"https://github.com/acme/tools/pull/19","head_sha":"cccccccccccccccccccccccccccccccccccccccc","size_known":true,"additions":12,"deletions":4,"ci":"success","review":"approve"}}]
	}]}`)
	rev = atlas_cases.findings.revision

	// 1b. P1 #10 (merge_confirm): Real Core stale-CAS merge_confirm payload ({ok:true, ok:false, status:"refused", reason:"Continue on Mac: finding changed since preview"})
	//     must toast the stale refresh message and trigger .Findings reload!
	toast_clear()
	_ = atlas_op_apply(.Finding_Merge_Confirm, {ok = true, data = `{"ok":false,"status":"refused","reason":"Continue on Mac: finding changed since preview","continue_on_mac":true}`}, "f_r10000000001", "", "", 3, false)
	testing.expect(t, strings.contains(toast.text, "changed since you looked"), "stale-CAS confirm toasts refresh")
	cf_reload_id, _ := uac_cmd(env, "loop_findings_list")
	testing.expect(t, cf_reload_id != "", "stale-CAS confirm reloads .Findings")
	uac_reply(env, cf_reload_id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_r10000000001","v":3,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","actions":["merge_preview","stop"],
		"attempts":[{"n":1,"pr":{"number":19,"url":"https://github.com/acme/tools/pull/19","head_sha":"cccccccccccccccccccccccccccccccccccccccc","size_known":true,"additions":12,"deletions":4,"ci":"success","review":"approve"}}]
	}]}`)
	rev = atlas_cases.findings.revision

	// 2. P2 #13: Real Core pre-probe continue_on_mac (pr_number:0, reason already prefixed "Continue on Mac:")
	//    must NOT double the prefix or show "Review PR #0" or "+0 −0"!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"data":{"outcome":"continue_on_mac","continue_on_mac":true,"reason":"Continue on Mac: no open PR recorded","pr_number":0}`)
	txt := uac_render()
	testing.expect(t, strings.contains(txt, "Continue on Mac: no open PR recorded"), txt)
	testing.expect(t, !strings.contains(txt, "Continue on Mac: Continue on Mac:"), "must not double Continue on Mac prefix")
	testing.expect(t, !strings.contains(txt, "Review PR #0"), "must not render Review PR #0")
	testing.expect(t, !strings.contains(txt, "+0 −0"), "must not render synthetic +0 −0 for pr_number=0")
	atlas_page_click({what = .Finding_Merge_Cancel, uval = rev})

	// 3. P1 #11: Unmatched Finished_Event must NOT be buffered, and atlas_cases_reattached() must clear & wipe buffered Finished_Events!
	atlas_ops_on_event(core.Finished_Event{
		request_id = 777,
		private    = true,
		result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"9999888877776666","pr_number":19}`},
	})
	// Now start a new merge preview that gets request_id = 777: it must NOT consume the prior unmatched event!
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"pending":true`, request_id = 777)
	_ = atlas_ops_poll()
	testing.expect(t, !atlas_cases.findings.merge_preview.active, "unmatched prior Finished_Event must not collide with later request_id 777")
	// Deliver real Finished_Event for active op 777, THEN reconnect BEFORE poll consumes it -> must be cleared!
	atlas_ops_on_event(core.Finished_Event{
		request_id = 777,
		private    = true,
		result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"1234567890abcdef","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":12,"deletions":4,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`},
	})
	atlas_cases_reattached()
	// Reload findings on the "new" core and start a preview with colliding request_id 777: must NOT consume old core's buffered event!
	atlas_res_refresh(.Findings)
	id, _ = uac_cmd(env, "loop_findings_list")
	uac_reply(env, id, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
		"id":"f_r10000000001","v":3,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
		"lane_phase":"pr_open","actions":["merge_preview","stop"]
	}]}`)
	rev = atlas_cases.findings.revision
	atlas_page_click({what = .Finding_Action, sub = 0, uval = rev})
	pv_id, _ = uac_cmd(env, "loop_finding_merge_preview")
	uac_reply(env, pv_id, `"ok":true,"pending":true`, request_id = 777)
	_ = atlas_ops_poll()
	testing.expect(t, !atlas_cases.findings.merge_preview.active, "atlas_cases_reattached must clear old buffered Finished_Event for req 777")
	// Deliver fresh preview so we can test P1 #12 disarming.
	atlas_ops_on_event(core.Finished_Event{
		request_id = 777,
		private    = true,
		result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"aaaa1111bbbb2222","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":12,"deletions":4,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`},
	})
	_ = atlas_ops_poll()
	testing.expect(t, atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "aaaa1111bbbb2222", "fresh preview armed")

	// 4. P1 #12: Leaving .Insights clears & wipes merge_preview via atlas_page_sync(), AND late arrival while hidden is dropped!
	hs := core.home_session()
	hs.active_tab = 811
	core.session_focused_pane(hs).active = 811 // .Inbox
	atlas_page_sync()
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "leaving .Insights must clear merge_preview")
	// Late arrival while .Insights is NOT visible must be dropped!
	_ = atlas_op_apply(.Finding_Merge_Preview, {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"deadbeef12345678","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19"}`}, "f_r10000000001", "", "", 3, false)
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "late merge_preview while hidden must be dropped")

	// Return to .Insights for Step 6 (while mock core socket is still live).
	hs.active_tab = 812
	core.session_focused_pane(hs).active = 812 // .Insights
	atlas_page_sync()

	// 5. R2 P1 #5a & #5b: Cross-socket Finished_Event rejection, client.lost precedence over buffered finished_ok,
	//    pre-promotion Finished_Event cleanup on cancel, and immediate single-poll completion on promotion.
	{
		// Complete the .Findings refresh that atlas_page_sync() just issued when returning to .Insights.
		id6, _ := uac_cmd(env, "loop_findings_list")
		uac_reply(env, id6, `"ok":true,"data":{"reasons":["wrong_fix"],"findings":[{
			"id":"f_r10000000001","v":3,"group":"active","status":"fixing","title":"Retry loop","repo":"tools",
			"lane_phase":"pr_open","actions":["merge_preview","stop"]
		}]}`)
		rev6 := atlas_cases.findings.revision
		// 5a: Promoted op on S1; swap client.sock to S2 before reattach -> S2's Finished_Event ignored, poll returns .Lost!
		atlas_page_click({what = .Finding_Action, sub = 0, uval = rev6})
		pv6, _ := uac_cmd(env, "loop_finding_merge_preview")
		uac_reply(env, pv6, `"ok":true,"pending":true`, request_id = 881)
		if testing.expect(t, len(atlas_page.ops) == 1 && atlas_page.ops[0].pending_req == 881, "5a: promoted op waiting on 881") {
			dummy_sock: cw.Sock_Transport
			orig_sock := client.sock
			{
				defer client.sock = orig_sock
				client.sock = &dummy_sock
				atlas_ops_on_event(core.Finished_Event{
					request_id = 881,
					private    = true,
					result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"bad00000bad00000","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19"}`},
				})
				testing.expect(t, !atlas_page.ops[0].finished_ok, "5a: cross-socket Finished_Event must be ignored")
				_ = atlas_ops_poll()
			}
			testing.expect(t, len(atlas_page.ops) == 0 && !atlas_cases.findings.merge_preview.active, "5a: swapped socket resolves as .Lost")
		}

		// 5b: client.lost = true wins over an already-buffered finished_ok!
		atlas_page_click({what = .Finding_Action, sub = 0, uval = rev6})
		pv6b, _ := uac_cmd(env, "loop_finding_merge_preview")
		uac_reply(env, pv6b, `"ok":true,"pending":true`, request_id = 882)
		atlas_ops_on_event(core.Finished_Event{
			request_id = 882,
			private    = true,
			result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"bad11111bad11111","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19"}`},
		})
		testing.expect(t, len(atlas_page.ops) == 1 && atlas_page.ops[0].finished_ok, "5b: event buffered on matching socket")
		client.lost = true
		_ = atlas_ops_poll()
		client.lost = false
		testing.expect(t, len(atlas_page.ops) == 0 && !atlas_cases.findings.merge_preview.active, "5b: client.lost wins over finished_ok and wipes preview")

		// 5c: Pre-promotion Finished_Event (client_io receives result+Finished_Event before atlas_ops_poll promotes pending_req)
		//     + atlas_op_cancel drops & wipes cleanly (zero leak, no collision on reuse of req 883)!
		atlas_page_click({what = .Finding_Action, sub = 0, uval = rev6})
		pv6c, _ := uac_cmd(env, "loop_finding_merge_preview")
		p6c := fmt.tprintf(`{{"type":"result","id":"%s","request_id":883,"result":{{"ok":true,"pending":true}}}}`, pv6c)
		_ = cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)p6c)
		_, _ = cw.sock_flush(&env.sock_core)
		client_io(50) // populates client.pending[pv6c] = 883 WITHOUT calling atlas_ops_poll()
		atlas_ops_on_event(core.Finished_Event{
			request_id = 883,
			private    = true,
			result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"bad22222bad22222","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19"}`},
		})
		testing.expect(t, len(atlas_page.ops) == 1 && atlas_page.ops[0].pending_req == 0 && atlas_page.ops[0].finished_ok, "5c: pre-promotion event stored on op")
		atlas_op_cancel(.Finding_Merge_Preview)
		testing.expect(t, len(atlas_page.ops) == 0 && !atlas_cases.findings.merge_preview.active, "5c: pre-promotion cancel wipes and removes op")

		// 5d: Pre-promotion Finished_Event + single atlas_ops_poll() completes immediately!
		atlas_page_click({what = .Finding_Action, sub = 0, uval = rev6})
		pv6d, _ := uac_cmd(env, "loop_finding_merge_preview")
		p6d := fmt.tprintf(`{{"type":"result","id":"%s","request_id":883,"result":{{"ok":true,"pending":true}}}}`, pv6d)
		_ = cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)p6d)
		_, _ = cw.sock_flush(&env.sock_core)
		client_io(50)
		atlas_ops_on_event(core.Finished_Event{
			request_id = 883,
			private    = true,
			result     = {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"good3333good3333","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19","diff_url":"https://github.com/acme/tools/pull/19/files","base_ref":"main","base_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","additions":5,"deletions":1,"files":["src/app.odin"],"ci_state":"success","review_decision":"approve"}`},
		})
		_ = atlas_ops_poll()
		testing.expect(t, len(atlas_page.ops) == 0 && atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "good3333good3333", "5d: pre-promotion Finished_Event completes in single poll")
		atlas_findings_merge_preview_clear()
	}

	// 6. Arm preview on .Insights, then verify client_core_lost() disarms it immediately!
	_ = atlas_op_apply(.Finding_Merge_Preview, {ok = true, data = `{"outcome":"preview_ready","continue_on_mac":false,"merge_token":"cccc3333dddd4444","repo":"acme/tools","pr_number":19,"pr_url":"https://github.com/acme/tools/pull/19"}`}, "f_r10000000001", "", "", 3, false)
	testing.expect(t, atlas_cases.findings.merge_preview.active, "re-armed on .Insights")
	client_core_lost()
	testing.expect(t, !atlas_cases.findings.merge_preview.active && atlas_cases.findings.merge_preview.merge_token == "", "client_core_lost must disarm merge_preview immediately")
	client.lost = false // restore for teardown

	// 7. P0 #9: In-process mode (!client.attached, client.sock == nil) must track awaits_pending ops cleanly without immediate failure!
	saved_attached, saved_sock := client.attached, client.sock
	saved_test_ev := core.window.test_event
	defer {
		client.attached, client.sock = saved_attached, saved_sock
		core.window.test_event = saved_test_ev
		core.memory_sync_shutdown()
	}
	client.attached, client.sock = false, nil
	core.window.test_event = proc(ev: core.Event) { atlas_ops_on_event(ev) }
	toast_clear()
	started := atlas_op_start(.Finding_Merge_Preview, core.Loop_Finding_Merge_Preview{id = "f_r10000000001", v = 3}, key = "f_r10000000001", uval = 3)
	testing.expect(t, started, "in-process awaits_pending op must start without immediate failure")
	testing.expect(t, len(atlas_page.ops) == 1 && atlas_page.ops[0].pending_req != 0, "in-process op must track pending_req")
	testing.expect(t, !strings.contains(toast.text, "background core reply did not finish"), "in-process op must NOT fail immediately")
	deadline := time.tick_add(time.tick_now(), 5 * time.Second)
	for len(atlas_page.ops) > 0 && time.tick_diff(time.tick_now(), deadline) > 0 {
		core.memory_sync_tick()
		_ = atlas_ops_poll()
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, len(atlas_page.ops) == 0, "in-process op completed cleanly via Finished_Event")
	uac_check_invariants(t, "findings v4 r2 closure")
}

// Opt-in isolated worktree Fix Session UI: toggle -> preview (ready / refused / prior failure) ->
// explicit confirmation -> Preparing worktree… -> Finished_Event (success & partial-recovery failure) ->
// layout geometry audit across narrow/medium/wide panes; NEVER labeled "Fix it", NEVER submits.
@(test)
ui_atlas_fix_session_isolated_worktree_flow :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := uac_setup(t, with_home = true)
	if env == nil do return
	cases := make([]core.Atlas_Wire_Case, 2, context.temp_allocator)
	cases[0] = uac_case("case_pc_0123456789ab", "observed", tier = 2, kind = "papercut")
	cases[0].target_kind, cases[0].core_stamped, cases[0].updated_ts = "deckhand", true, 100
	cases[1] = uac_case("case_pc_fedcba987654", "observed", tier = 2, kind = "papercut")
	cases[1].target_kind, cases[1].core_stamped, cases[1].updated_ts = "deckhand", true, 101
	atlas_cases.list.cases = cases
	atlas_page.res[.Cases].loaded = true
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}

	// 1. Default preview (isolate=false): never labeled "Fix it", default "Open Fix Session" unchanged.
	//    Finding #12: Isolate toggle MUST be disabled before initial preview returns (!has_preview).
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	id, q := uac_cmd(env, "atlas_fix_session_preview")
	testing.expect(t, id != "" && !strings.contains(q, `"isolate":true`), "default preview has isolate off")
	atlas_cases_click({what = .Case_Fix_Isolate_Toggle})
	testing.expect(t, !atlas_cases.fix.isolate && uac_none(env, "atlas_fix_session_preview"), "isolate toggle ignored while !has_preview")
	uac_reply(env, id, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_plain","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	shown := uac_render()
	testing.expect(t, strings.contains(shown, "Open Fix Session") && strings.contains(shown, "Open in a new isolated worktree") && !strings.contains(shown, "Fix it"))
	uac_check_invariants(t, "iso default preview")

	// 2. Toggle opt-in isolated worktree: refusal + prior partial-recovery note disables Open.
	atlas_cases_click({what = .Case_Fix_Isolate_Toggle})
	id, q = uac_cmd(env, "atlas_fix_session_preview")
	testing.expect(t, id != "" && strings.contains(q, `"isolate":true`) && strings.contains(q, `"project_id":5`), "isolate toggle sends isolate=true")
	uac_reply(env, id, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_plain","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}],"isolate":{"ready":false,"reason":"destination path already exists","prior_state":"failed","prior_error":"interrupted during checkout"}}`)
	shown = uac_render()
	testing.expect(t, strings.contains(shown, "destination path already exists") && strings.contains(shown, "interrupted during checkout"))
	atlas_cases_click({what = .Case_Fix_Open})
	testing.expect(t, uac_none(env, "atlas_fix_session_open"), "Open blocked when isolate precheck failed")

	// 3. Ready isolated preview: renders destination, branch, base SHA; layout audit passes at all widths.
	atlas_cases_click({what = .Case_Fix_Isolate_Toggle}) // off
	id, _ = uac_cmd(env, "atlas_fix_session_preview")
	uac_reply(env, id, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_plain","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	atlas_cases_click({what = .Case_Fix_Isolate_Toggle}) // on again
	id, _ = uac_cmd(env, "atlas_fix_session_preview")
	uac_reply(env, id, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_iso_1","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}],"isolate":{"ready":true,"repo_common_dir":"/work/deckhand/.git","base_branch":"main","base_sha":"0123456789abcdef0123456789abcdef01234567","branch":"fix/fix-0123456789ab","destination":"/work/deckhand-worktrees/fix-0123456789ab"}}`)
	shown = uac_render()
	testing.expect(t, strings.contains(shown, "/work/deckhand-worktrees/fix-0123456789ab") && strings.contains(shown, "fix/fix-0123456789ab") && strings.contains(shown, "0123456789ab") && !strings.contains(shown, "Fix it"))
	for w in ([]f32{px(CENTRE_MIN), 800, 2000}) {
		hgt: f32 = 4000
		ui_hit_reset(); clay.SetLayoutDimensions({w, hgt}); clay.BeginLayout()
		if clay.UI(clay.ID("root"))({layout = {sizing = {clay.SizingFixed(w), clay.SizingFixed(hgt)}, layoutDirection = .TopToBottom}}) do atlas_view_pane_layout(.Insights, w)
		cmds := clay.EndLayout(0)
		for b in audit(cmds, fmt.tprintf("iso fix %.0f", w), w, h = hgt) do testing.expectf(t, false, "%s", b)
	}

	// 4. Click Open -> needs_confirmation keeps preview intact and shows confirmation note.
	atlas_cases_click({what = .Case_Fix_Open})
	oid, oq := uac_cmd(env, "atlas_fix_session_open")
	testing.expect(t, strings.contains(oq, `"isolate":true`) && strings.contains(oq, `"expected_prompt_hash":"h_iso_1"`))
	uac_reply(env, oid, `"ok":false,"error":"needs_confirmation","confirm_summary":"Create isolated worktree?"`)
	testing.expect(t, atlas_cases.fix.has_preview && !atlas_cases.fix.note_err && strings.contains(atlas_cases.fix.note, "Confirm in the bar above"))

	// 5. Confirmed open -> Preparing worktree… (Esc blocked) -> Finished_Event failure shows partial-recovery note & re-previews.
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_1", isolate = true, confirm = "tok-1"})
	testing.expect(t, atlas_fix_opening() && strings.contains(uac_render(), "Preparing worktree…"))
	_ = atlas_page_event(&esc)
	testing.expect(t, atlas_fix_drawer_open(), "Esc blocked while preparing worktree")
	cid_open, cq := uac_cmd(env, "atlas_fix_session_open")
	testing.expect(t, strings.contains(cq, `"confirm":"tok-1"`) && strings.contains(cq, `"isolate":true`))
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_1","submits":false,"isolated":true}`, request_id = 501)
	testing.expect(t, atlas_page.fix_prep.active && atlas_page.fix_prep.req_id == 501)
	uac_send(env, `{"type":"finished","request_id":501,"result":{"ok":false,"error":"atomic branch creation refused"}}`)
	testing.expect(t, !atlas_fix_opening() && atlas_cases.fix.note_err && strings.contains(atlas_cases.fix.note, "kept (not deleted)"))
	// Re-preview after failure arrives cleanly.
	pid_re, _ := uac_cmd(env, "atlas_fix_session_preview")
	uac_reply(env, pid_re, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_iso_2","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}],"isolate":{"ready":true,"repo_common_dir":"/work/deckhand/.git","base_branch":"main","base_sha":"0123456789abcdef0123456789abcdef01234567","branch":"fix/fix-0123456789ab","destination":"/work/deckhand-worktrees/fix-0123456789ab"}}`)

	// 6. Confirmed open -> Finished_Event success while STILL viewing drawer on Atlas -> focuses tab, closes drawer, NEVER submits!
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_2", isolate = true, confirm = "tok-2"})
	cid_open, _ = uac_cmd(env, "atlas_fix_session_open")
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_2","submits":false,"isolated":true}`, request_id = 502)
	uac_send(env, `{"type":"finished","request_id":502,"result":{"ok":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"session":11,"tab_id":88,"pi_session_id":"pi-iso","prompt_hash":"h_iso_2","submits":false,"isolated":true,"worktree_path":"/work/deckhand-worktrees/fix-0123456789ab","branch":"fix/fix-0123456789ab","base_sha":"0123456789abcdef0123456789abcdef01234567"}}}`)
	focused := false
	for s in uac_sent(env) {
		if strings.contains(s, `"type":"focus_tab"`) && strings.contains(s, "88") do focused = true
		for bad in ([]string{"send", "prompt", "submit", "paste", "type_text", "input"}) {
			testing.expectf(t, !strings.contains(s, fmt.tprintf(`"type":"%s`, bad)) && !strings.contains(s, fmt.tprintf(`_%s"`, bad)), "submitted: %s", s)
		}
	}
	testing.expect(t, focused && !atlas_fix_drawer_open() && !atlas_fix_opening() && !atlas_fix_prep_in_flight())

	// 7. Findings #9 & #11: page-scoped fix_prep survives drawer navigation, does NOT clobber on second confirm,
	//    scopes "Preparing worktree…" strictly to prep_case_id == current_drawer_case_id, and surfaces failure toast!
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_3", isolate = true, confirm = "tok-3"})
	cid_open, _ = uac_cmd(env, "atlas_fix_session_open")
	// Second confirm while prep_async is active MUST NOT clobber active prep_async or send a second command!
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_fedcba987654", project_id = 5, expected_prompt_hash = "h_iso_other", isolate = true, confirm = "tok-clobber"})
	testing.expect(t, uac_none(env, "atlas_fix_session_open"), "second confirm must not clobber active prep_async")
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_3","submits":false,"isolated":true}`, request_id = 503)
	testing.expect(t, atlas_page.fix_prep.active && atlas_page.fix_prep.req_id == 503 && atlas_page.fix_prep.case_id == "case_pc_0123456789ab")
	// Navigate away / clear drawer (simulating Skills/Instructions switch): fix_prep MUST survive!
	atlas_drawer_clear()
	testing.expect(t, atlas_page.fix_prep.active && atlas_page.fix_prep.req_id == 503, "fix_prep survives atlas_drawer_clear")
	// Opening Case 2's drawer while Case 1 prepares MUST NOT show "Preparing worktree…" or disable Case 2's drawer!
	atlas_cases_click({what = .Case_Fix_Preview, idx = 1})
	id_c2, _ := uac_cmd(env, "atlas_fix_session_preview")
	uac_reply(env, id_c2, `"ok":true,"data":{"case_id":"case_pc_fedcba987654","prompt":"Case 2 text","prompt_hash":"h_c2","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}]}`)
	shown_c2 := uac_render()
	testing.expect(t, !atlas_fix_opening("case_pc_fedcba987654") && !strings.contains(shown_c2, "Preparing worktree…"), "Preparing worktree UI scoped strictly to preparing case_id")
	// Failure Finished_Event for req_id=503 still arrives cleanly and clears fix_prep even though Case 2's drawer is open!
	uac_send(env, `{"type":"finished","request_id":503,"result":{"ok":false,"error":"disk full"}}`)
	testing.expect(t, !atlas_fix_prep_in_flight() && atlas_page.fix_prep.req_id == 0, "Finished_Event failure handled after drawer navigation")
	atlas_drawer_clear()

	// 8. Finding #9 / Post-R2: Case 1's Fix Session drawer stays OPEN during prep across:
	//    (8a) intra-Atlas tab switch to Inbox (atlas_session_active() still true!),
	//    (8b) switching away from Atlas (state.current_session = 99999),
	//    (8c) staying on Insights with state.focus_widget != "" (e.g. command palette/filter open).
	//    In all three cases: zero focus_tab sent, stale drawer closed (!atlas_fix_drawer_open()),
	//    and !atlas_fix_prep_in_flight().
	open_case1_drawer :: proc(t: ^testing.T, env: ^UAC_Env) {
		core.session_show_tab(core.home_session(), 812) // Insights
		atlas_drawer_clear()
		atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
		pid, _ := uac_cmd(env, "atlas_fix_session_preview")
		uac_reply(env, pid, `"ok":true,"data":{"case_id":"case_pc_0123456789ab","prompt":"Fix Session text","prompt_hash":"h_iso_step8","submits":false,"core_stamped":true,"project_id":5,"suggested_project_id":5,"projects":[{"project_id":5,"label":"deckhand","remembered":true}],"isolate":{"ready":true,"repo_common_dir":"/work/deckhand/.git","base_branch":"main","base_sha":"0123456789abcdef0123456789abcdef01234567","branch":"fix/fix-0123456789ab","destination":"/work/deckhand-worktrees/fix-0123456789ab"}}`)
		testing.expect(t, atlas_fix_drawer_open() && atlas_fix_drawer_case() == "case_pc_0123456789ab", "case 1 drawer open")
	}
	// (8a) Intra-Atlas tab switch to Inbox while Case 1 drawer stays open.
	open_case1_drawer(t, env)
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_step8", isolate = true, confirm = "tok-8a"})
	cid_open, _ = uac_cmd(env, "atlas_fix_session_open")
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_step8","submits":false,"isolated":true}`, request_id = 504)
	_ = uac_sent(env)
	core.session_show_tab(core.home_session(), 811) // Inbox
	testing.expect(t, atlas_session_active(), "8a: still in Atlas session on Inbox tab")
	testing.expect(t, atlas_fix_drawer_open(), "8a: Case 1 drawer still open before finish")
	uac_send(env, `{"type":"finished","request_id":504,"result":{"ok":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"session":12,"tab_id":89,"pi_session_id":"pi-iso-8a","prompt_hash":"h_iso_step8","submits":false,"isolated":true,"worktree_path":"/work/deckhand-worktrees/fix-0123456789ab","branch":"fix/fix-0123456789ab","base_sha":"0123456789abcdef0123456789abcdef01234567"}}}`)
	testing.expect(t, uac_none(env, "focus_tab"), "8a: MUST NOT yank focus_tab when switched to Inbox")
	testing.expect(t, !atlas_fix_drawer_open() && !atlas_fix_prep_in_flight(), "8a: stale drawer cleared and prep finished")
	core.session_show_tab(core.home_session(), 812) // back to Insights

	// (8b) Switching away from Atlas (another project session active) while Case 1 drawer stays open.
	open_case1_drawer(t, env)
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_step8", isolate = true, confirm = "tok-8b"})
	cid_open, _ = uac_cmd(env, "atlas_fix_session_open")
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_step8","submits":false,"isolated":true}`, request_id = 505)
	_ = uac_sent(env)
	prev_sess := state.current_session
	state.current_session = 99999
	testing.expect(t, !atlas_session_active(), "8b: switched away from Atlas")
	testing.expect(t, atlas_fix_drawer_open(), "8b: Case 1 drawer still open before finish")
	uac_send(env, `{"type":"finished","request_id":505,"result":{"ok":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"session":13,"tab_id":90,"pi_session_id":"pi-iso-8b","prompt_hash":"h_iso_step8","submits":false,"isolated":true,"worktree_path":"/work/deckhand-worktrees/fix-0123456789ab","branch":"fix/fix-0123456789ab","base_sha":"0123456789abcdef0123456789abcdef01234567"}}}`)
	testing.expect(t, uac_none(env, "focus_tab"), "8b: MUST NOT yank focus_tab when switched away from Atlas")
	testing.expect(t, !atlas_fix_drawer_open() && !atlas_fix_prep_in_flight(), "8b: stale drawer cleared and prep finished")
	state.current_session = prev_sess

	// (8c) Staying on Insights with state.focus_widget != "" (e.g. command palette/filter open) while Case 1 drawer stays open.
	open_case1_drawer(t, env)
	atlas_fix_confirm_open(core.Atlas_Fix_Session_Open{case_id = "case_pc_0123456789ab", project_id = 5, expected_prompt_hash = "h_iso_step8", isolate = true, confirm = "tok-8c"})
	cid_open, _ = uac_cmd(env, "atlas_fix_session_open")
	uac_reply(env, cid_open, `"ok":true,"pending":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"prompt_hash":"h_iso_step8","submits":false,"isolated":true}`, request_id = 506)
	_ = uac_sent(env)
	prev_focus := state.focus_widget
	state.focus_widget = "palette"
	testing.expect(t, atlas_fix_drawer_open(), "8c: Case 1 drawer still open before finish")
	uac_send(env, `{"type":"finished","request_id":506,"result":{"ok":true,"data":{"case_id":"case_pc_0123456789ab","project_id":5,"session":14,"tab_id":91,"pi_session_id":"pi-iso-8c","prompt_hash":"h_iso_step8","submits":false,"isolated":true,"worktree_path":"/work/deckhand-worktrees/fix-0123456789ab","branch":"fix/fix-0123456789ab","base_sha":"0123456789abcdef0123456789abcdef01234567"}}}`)
	testing.expect(t, uac_none(env, "focus_tab"), "8c: MUST NOT yank focus_tab while another widget has focus")
	testing.expect(t, !atlas_fix_drawer_open() && !atlas_fix_prep_in_flight(), "8c: stale drawer cleared and prep finished")
	state.focus_widget = prev_focus

	// 9. Post-R2: sync transport error (client.lost == true on separate-core link) on .Case_Fix_Preview
	//    and .Case_Fix_Isolate_Toggle sets atlas_cases.fix.note_err + note and clears "Building the text…".
	client.lost = true
	atlas_cases_click({what = .Case_Fix_Preview, idx = 0})
	testing.expect(t, atlas_cases.fix.note_err && atlas_cases.fix.note == LOST_NOTE, "9a: sync preview failure sets note_err and note")
	testing.expect(t, !strings.contains(uac_render(), "Building the text…"), "9a: sync preview failure does not stay stuck on Building the text…")
	client.lost = false
	atlas_drawer_clear()

	open_case1_drawer(t, env)
	client.lost = true
	atlas_cases_click({what = .Case_Fix_Isolate_Toggle})
	testing.expect(t, atlas_cases.fix.note_err && atlas_cases.fix.note == LOST_NOTE, "9b: sync isolate toggle failure sets note_err and note")
	testing.expect(t, !strings.contains(uac_render(), "Building the text…"), "9b: sync isolate toggle failure does not stay stuck on Building the text…")
	client.lost = false
	atlas_drawer_clear()
	_ = uac_sent(env)
	uac_check_invariants(t, "iso finished success")
}
