package core

// CI-bound Odin ITF trace-replay tests for:
//   1. `tests/formal/traces/window_core_reconnect.itf.json` -> REAL `src/core/window_link.odin`
//      (`core_attach_window_sock`, `core_detach_window`, `window_msg_subscribe`, `window_msg_facts`,
//      `window_msg_case_admit`, `window_msg_parse`, `Window_Link.serial`, `atlas_fix_mount`,
//      `link.following`, `window_link_finished`, `link_fix_offer`, `link_take_fix_offer`,
//      `investigate_fix_forget`, `atlas_fix_native_current`).
//   2. `tests/formal/traces/recoverable_undo.itf.json` -> REAL `src/core/ledger.odin` +
//      `src/core/pending_proposals.odin` + `src/core/skills.odin` (3 real opted-in `skill_patch`
//      groups driven through `apply_ledger_undo` across `Available -> Restoring -> restore_disk_bytes
//      -> Held -> Released`, cold crash-restart resume via `ledger_reset` + cache resets,
//      stop-on-first-late-failure leaving later groups untouched, double-undo refusal, and real
//      spent `patch_attempt` `Proposal_Approve` refusal after restoring original `SKILL.md` bytes).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import cw "../corewire"
import jg "../jsonguard"
import "../trust"

@(private = "file")
core_itf_str :: proc(obj: json.Object, key: string) -> string {
	v, ok := obj[key].(json.String)
	return ok ? string(v) : ""
}

@(private = "file")
core_itf_bool :: proc(obj: json.Object, key: string) -> bool {
	v, ok := obj[key].(json.Boolean)
	return ok ? bool(v) : false
}

@(private = "file")
core_itf_bigint :: proc(obj: json.Object, key: string) -> i64 {
	raw, exists := obj[key]
	if !exists do return 0
	if n, ok := raw.(json.Integer); ok do return n
	if wrap, ok := raw.(json.Object); ok {
		if s, sok := wrap["#bigint"].(json.String); sok {
			val, _ := strconv.parse_i64(string(s))
			return val
		}
	}
	return 0
}

@(private = "file")
core_itf_set_objs :: proc(obj: json.Object, key: string, allocator := context.temp_allocator) -> []json.Object {
	wrap, ok := obj[key].(json.Object)
	if !ok do return nil
	arr, aok := wrap["#set"].(json.Array)
	if !aok do return nil
	out := make([dynamic]json.Object, 0, len(arr), allocator)
	for item in arr {
		if o, ook := item.(json.Object); ook do append(&out, o)
	}
	return out[:]
}

@(private = "file")
core_itf_req_diff :: proc(a, b: []json.Object) -> (req_id, epoch: u64, ok: bool) {
	for ra in a {
		id := u64(core_itf_bigint(ra, "reqId"))
		found := false
		for rb in b do if u64(core_itf_bigint(rb, "reqId")) == id { found = true; break }
		if !found do return id, u64(core_itf_bigint(ra, "epoch")), true
	}
	return 0, 0, false
}

@(private = "file")
core_itf_load_states :: proc(t: ^testing.T, rel_trace: string, allocator := context.temp_allocator) -> (json.Array, bool) {
	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core")
	trace_path := fmt.tprintf("%s/%s", root, rel_trace)
	raw_bytes, rerr := os.read_entire_file(trace_path, allocator)
	if !testing.expectf(t, rerr == nil, "read %s: %v", trace_path, rerr) do return nil, false
	parsed, perr := jg.parse_string(string(raw_bytes), .JSON, true, allocator)
	if !testing.expectf(t, perr == nil, "parse %s: %v", trace_path, perr) do return nil, false
	root_obj, rok := parsed.(json.Object)
	if !testing.expect(t, rok, "ITF root not object") do return nil, false
	states, sok := root_obj["states"].(json.Array)
	if !testing.expectf(t, sok && len(states) >= 2, "ITF trace %s must have >= 2 states", rel_trace) do return nil, false
	return states, true
}

@(private = "file")
win_send_text :: proc(win: ^cw.Sock_Transport, text: string) {
	_ = cw.sock_send(win, cw.JSON_CHANNEL, .Data, transmute([]u8)text)
	cw.sock_flush(win)
	window_link_pump()
	inbox_drain()
	window_link_io()
}

@(private = "file")
win_recv_msg :: proc(win: ^cw.Sock_Transport) -> (m: Window_Msg, got: bool, err: string) {
	f, rerr := cw.sock_recv(win, context.temp_allocator)
	if rerr != .None do return {}, false, ""
	m, err = window_msg_parse(string(f.payload))
	return m, true, err
}

// ============================================================================
// 1. Real Odin ITF Trace Replay: Window <-> Core Reconnect (`window_link.odin`)
// ============================================================================

@(test)
formal_itf_replay_window_core_reconnect :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	states, ok := core_itf_load_states(t, "tests/formal/traces/window_core_reconnect.itf.json")
	if !ok do return

	Win_Replay_Env :: struct {
		old_separate: bool,
		old_state:    State,
		win:          cw.Sock_Transport,
		has_win:      bool,
		insights_tab: u64,
	}
	env := new(Win_Replay_Env, runtime.heap_allocator())
	env.old_separate = core_separate
	env.old_state = state
	core_separate = true
	state = State{
		version = 1,
		layout  = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT},
	}
	// Home session with a visible native Insights tab so atlas_fix_native_current runs live on macOS.
	env.insights_tab = 701
	home_tabs := make([dynamic]Tab, 0, 1, runtime.heap_allocator())
	append(&home_tabs, Tab{id = env.insights_tab, kind = Atlas_View_Tab{view = .Insights}})
	open_sessions := make([dynamic]Open_Session, 0, 1, runtime.heap_allocator())
	append(&open_sessions, Open_Session{id = 1, home = true, machine = 0, tabs = home_tabs, active_tab = env.insights_tab})
	state.open_sessions = open_sessions
	state.current_session = 1
	state.home = 1
	state.home_open = true

	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		e := (^Win_Replay_Env)(p)
		if e.has_win {
			core_detach_window()
			cw.sock_destroy(&e.win)
			e.has_win = false
		} else {
			core_detach_window()
		}
		inbox_drain()
		for &s in state.open_sessions do delete(s.tabs)
		delete(state.open_sessions)
		state = e.old_state
		core_separate = e.old_separate
		free(e, runtime.heap_allocator())
	}, env)

	core_detach_window()
	inbox_drain()

	Recorded_Offer :: struct {
		token:   u64,
		case_id: string,
		req:     Atlas_Fix_Request,
	}
	known_offers := make(map[u64]Recorded_Offer, 16)
	defer delete(known_offers)
	wire_finished := make(map[u64]Window_Msg, 16)
	defer delete(wire_finished)

	has_base_serial := false
	base_serial: u64 = 0
	prev_serial: u64 = 0
	base_mount := sync.atomic_load(&atlas_fix_mount)
	ui_armed := false
	ui_armed_serial: u64 = 0
	ui_armed_version: u64 = 0

	hits_attach := 0
	hits_disconnect := 0
	hits_send_req := 0
	hits_emit_fin := 0
	hits_deliver_ok := 0
	hits_drop_stale := 0
	hits_reg_offer := 0
	hits_admit_ok := 0
	hits_refuse_spent := 0
	hits_refuse_cross_epoch := 0
	hits_arm_ui := 0
	hits_state_bump := 0

	prev_st: json.Object
	for state_val, idx in states {
		s_obj, sok := state_val.(json.Object)
		if !testing.expectf(t, sok, "state[%d] not object", idx) do return
		cur, cok := s_obj["st"].(json.Object)
		if !testing.expectf(t, cok, "state[%d].st not object", idx) do return

		ev := core_itf_str(cur, "lastEvent")
		connected := core_itf_bool(cur, "connected")
		trace_serial := u64(core_itf_bigint(cur, "serial"))
		trace_mount := u64(core_itf_bigint(cur, "mount"))
		trace_watch := core_itf_bigint(cur, "watch")
		trace_capture := core_itf_bigint(cur, "capture")
		trace_ver := u64(core_itf_bigint(cur, "stateVersion"))
		last_tok := u64(core_itf_bigint(cur, "lastTokenId"))
		cur_following := core_itf_set_objs(cur, "coreFollowing")
		cur_inflight := core_itf_set_objs(cur, "inFlightFinished")
		cur_offers := core_itf_set_objs(cur, "fixOffers")
		cur_ui_obj, _ := cur["uiArmedPreview"].(json.Object)
		cur_ui_active := core_itf_bool(cur_ui_obj, "active")

		if idx == 0 {
			testing.expect_value(t, ev, "init")
			testing.expect(t, !window_attached(), "initial window must be detached")
			prev_st = cur
			continue
		}

		prev_following := core_itf_set_objs(prev_st, "coreFollowing")
		prev_inflight := core_itf_set_objs(prev_st, "inFlightFinished")

		switch ev {
		case "attach":
			fds: [2]posix.FD
			if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK, "socketpair") do return
			if !testing.expect(t, core_attach_window_sock(fds[0], nil, trust.peer_read(fds[0])), "core_attach_window_sock") {
				posix.close(fds[0])
				posix.close(fds[1])
				return
			}
			cw.sock_open(&env.win, fds[1])
			env.has_win = true
			// Drive real link_message subscribe + visible window.facts so production code sets
			// l.subscribed, l.has_facts, l.facts.hidden, and l.case_watch.visible_serial.
			win_send_text(&env.win, window_msg_subscribe())
			facts := Window_Facts{hidden = false}
			win_send_text(&env.win, window_msg_facts(&facts))
			// Drain initial state.full / case.reject frames from window end.
			for _ in 0 ..< 8 {
				_, got, _ := win_recv_msg(&env.win)
				if !got do break
			}
			l := window_link_for_test()
			if !testing.expect(t, l != nil && l.subscribed && l.has_facts && !l.facts.hidden && l.case_watch.visible_serial == l.serial, "attach handshake failed") do return
			l.case_watch.id = trace_watch
			l.case_watch.capture = trace_capture
			l.case_watch.insights_tab = env.insights_tab
			l.case_watch.fix_revision = 1
			if !has_base_serial {
				base_serial = l.serial - 1
				has_base_serial = true
			} else {
				testing.expectf(t, l.serial == prev_serial + 1, "step %d: serial not monotonic (%d vs %d)", idx, l.serial, prev_serial)
			}
			prev_serial = l.serial
			clear(&wire_finished)
			ui_armed = false
			hits_attach += 1

		case "disconnect":
			mount_before := sync.atomic_load(&atlas_fix_mount)
			core_detach_window()
			if env.has_win {
				cw.sock_destroy(&env.win)
				env.has_win = false
			}
			mount_after := sync.atomic_load(&atlas_fix_mount)
			testing.expectf(t, mount_after == mount_before + 1, "step %d: core_detach_window did not bump atlas_fix_mount (%d -> %d)", idx, mount_before, mount_after)
			testing.expect(t, !window_attached() && window_link_for_test() == nil, "link still attached after core_detach_window")
			clear(&wire_finished)
			ui_armed = false
			hits_disconnect += 1

		case "send_request":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "send_request while detached") do return
			added_id, added_epoch, aok := core_itf_req_diff(cur_following, prev_following)
			testing.expectf(t, aok && added_id > 0 && added_epoch == trace_serial, "step %d: send_request missing new reqId", idx)
			l.following[added_id] = true
			hits_send_req += 1

		case "emit_finished":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "emit_finished while detached") do return
			finished_id, fin_epoch, fok := core_itf_req_diff(prev_following, cur_following)
			testing.expectf(t, fok && finished_id > 0 && fin_epoch == trace_serial && finished_id in l.following, "step %d: emit_finished reqId %d not in link.following", idx, finished_id)
			window_link_finished(Finished_Event{request_id = finished_id, result = {ok = true}})
			testing.expectf(t, finished_id not_in l.following, "step %d: window_link_finished did not remove %d from following", idx, finished_id)
			cw.sock_flush(l.sock)
			saw_fin := false
			for _ in 0 ..< 8 {
				m, got, perr := win_recv_msg(&env.win)
				if !got do break
				testing.expect_value(t, perr, "")
				if m.kind == .Finished && m.request_id == finished_id {
					testing.expect(t, m.result.ok, "emitted Finished_Event not ok")
					wire_finished[finished_id] = m
					saw_fin = true
				}
			}
			testing.expectf(t, saw_fin, "step %d: window end did not receive Finished_Event for reqId=%d", idx, finished_id)
			hits_emit_fin += 1

		case "deliver_finished_ok":
			testing.expect(t, window_link_for_test() != nil, "deliver_finished_ok while detached")
			fin_id, fin_epoch, fok := core_itf_req_diff(prev_inflight, cur_inflight)
			testing.expectf(t, fok && fin_epoch == trace_serial, "step %d: deliver_finished_ok bad epoch %d vs %d", idx, fin_epoch, trace_serial)
			wf, has_wf := wire_finished[fin_id]
			testing.expectf(t, has_wf && wf.kind == .Finished && wf.request_id == fin_id && wf.result.ok, "step %d: missing wire Finished_Event for reqId=%d", idx, fin_id)
			delete_key(&wire_finished, fin_id)
			hits_deliver_ok += 1

		case "drop_stale_finished":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "drop_stale_finished while detached") do return
			stale_id, stale_epoch, sok_d := core_itf_req_diff(prev_inflight, cur_inflight)
			testing.expectf(t, sok_d && stale_epoch < trace_serial && stale_id not_in l.following,
				"step %d: drop_stale_finished expected prior-epoch untracked req (id=%d epoch=%d serial=%d)", idx, stale_id, stale_epoch, trace_serial)
			window_link_finished(Finished_Event{request_id = stale_id, result = {ok = true}})
			cw.sock_flush(l.sock)
			_, rerr := cw.sock_recv(&env.win, context.temp_allocator)
			testing.expect_value(t, rerr, cw.Recv_Error.Empty)
			hits_drop_stale += 1

		case "register_fix_offer":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "register_fix_offer while detached") do return
			cid := ""
			for o in cur_offers {
				if u64(core_itf_bigint(o, "tokenId")) == last_tok {
					cid = core_itf_str(o, "caseId")
					break
				}
			}
			testing.expectf(t, last_tok > 0 && cid != "", "step %d: register_fix_offer missing token/caseId", idx)
			req := Atlas_Fix_Request{
				mount   = sync.atomic_load(&atlas_fix_mount),
				serial  = l.serial,
				watch   = l.case_watch.id,
				capture = l.case_watch.capture,
			}
			p := new(Investigate_Fix_Offer, runtime.heap_allocator())
			_ = virtual.arena_init_growing(&p.check.arena)
			pa := virtual.arena_allocator(&p.check.arena)
			p.token = last_tok
			p.candidate.case_id = strings.clone(cid, pa)
			p.check.fix = req
			when ODIN_OS == .Darwin {
				synth_rid := u64(50_000 + idx)
				l.following[synth_rid] = true
				got_tok := link_fix_offer(p, synth_rid)
				delete_key(&l.following, synth_rid)
				testing.expect_value(t, got_tok, last_tok)
			} else {
				if l.fix_offers == nil do l.fix_offers = make([dynamic]^Investigate_Fix_Offer, runtime.heap_allocator())
				append(&l.fix_offers, p)
			}
			known_offers[last_tok] = Recorded_Offer{token = last_tok, case_id = cid, req = req}
			hits_reg_offer += 1

		case "admit_fix_ok":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "admit_fix_ok while detached") do return
			rec, known := known_offers[last_tok]
			if !testing.expectf(t, known, "step %d: admit_fix_ok unknown token %d", idx, last_tok) do return
			cur_req := Atlas_Fix_Request{sync.atomic_load(&atlas_fix_mount), l.serial, l.case_watch.id, l.case_watch.capture}
			when ODIN_OS == .Darwin {
				p := link_take_fix_offer(rec.case_id, cur_req, last_tok)
				if !testing.expectf(t, p != nil, "step %d: link_take_fix_offer failed for live token=%d", idx, last_tok) do return
				investigate_fix_offer_free(p)
			} else {
				found_idx := -1
				for p, fi in l.fix_offers {
					if p.token == last_tok && p.candidate.case_id == rec.case_id && p.check.fix == cur_req {
						found_idx = fi
						break
					}
				}
				if !testing.expectf(t, found_idx >= 0, "step %d: live offer token=%d not found in link.fix_offers", idx, last_tok) do return
				p := l.fix_offers[found_idx]
				unordered_remove(&l.fix_offers, found_idx)
				investigate_fix_offer_free(p)
			}
			hits_admit_ok += 1

		case "refuse_stale_admit":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "refuse_stale_admit while detached") do return
			rec, known := known_offers[last_tok]
			if !testing.expectf(t, known, "step %d: refuse_stale_admit unknown token %d", idx, last_tok) do return
			cur_req := Atlas_Fix_Request{sync.atomic_load(&atlas_fix_mount), l.serial, l.case_watch.id, l.case_watch.capture}

			expect_stale_admit :: proc(t: ^testing.T, win: ^cw.Sock_Transport, req_id, cid: string, watch, capture: i64, tok: u64, step_idx: int) {
				win_send_text(win, window_msg_case_admit(req_id, cid, watch, capture, tok))
				saw := false
				for _ in 0 ..< 8 {
					m, got, perr := win_recv_msg(win)
					if !got do break
					testing.expect_value(t, perr, "")
					if m.kind == .Result && m.id == req_id {
						testing.expectf(t, !m.result.ok && m.result.error == ATLAS_FIX_STALE,
							"step %d (%s): expected ATLAS_FIX_STALE, got ok=%v err=%q", step_idx, req_id, m.result.ok, m.result.error)
						saw = true
					}
				}
				testing.expectf(t, saw, "step %d (%s): no case.admit reply received", step_idx, req_id)
			}

			expect_stale_admit(t, &env.win, "admit", rec.case_id, rec.req.watch, rec.req.capture, rec.token, idx)
			if rec.req.mount != cur_req.mount || rec.req.serial != cur_req.serial {
				// Cross-epoch post-disconnect offer: ALSO verify forged current (watch, capture) is rejected!
				expect_stale_admit(t, &env.win, "admit-forged", rec.case_id, l.case_watch.id, l.case_watch.capture, rec.token, idx)
				when ODIN_OS == .Darwin {
					testing.expectf(t, !atlas_fix_native_current(rec.req), "step %d: cross-epoch req still passed atlas_fix_native_current", idx)
				}
				hits_refuse_cross_epoch += 1
			} else {
				hits_refuse_spent += 1
			}

		case "arm_ui_preview":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "arm_ui_preview while detached") do return
			ui_armed = true
			ui_armed_serial = l.serial
			ui_armed_version = state.version
			hits_arm_ui += 1

		case "state_bump":
			state.version += 1
			ui_armed = false
			hits_state_bump += 1

		case:
			testing.expectf(t, false, "step %d: unexpected reconnect ITF event %q", idx, ev)
			return
		}

		// Step-by-step real Window_Link agreement with Quint ITF trace
		testing.expectf(t, window_attached() == connected, "step %d (%s): connected mismatch", idx, ev)
		testing.expectf(t, state.version == trace_ver, "step %d (%s): state.version real=%d trace=%d", idx, ev, state.version, trace_ver)
		testing.expectf(t, sync.atomic_load(&atlas_fix_mount) - base_mount == trace_mount - 1, "step %d (%s): atlas_fix_mount delta mismatch", idx, ev)
		testing.expectf(t, ui_armed == cur_ui_active, "step %d (%s): ui_armed mismatch", idx, ev)
		if ui_armed {
			l := window_link_for_test()
			testing.expect(t, l != nil && ui_armed_serial == l.serial && ui_armed_version == state.version, "ui_armed stale epoch/version")
		}
		if connected {
			l := window_link_for_test()
			testing.expectf(t, l.serial - base_serial == trace_serial, "step %d (%s): serial delta real=%d trace=%d", idx, ev, l.serial - base_serial, trace_serial)
			testing.expectf(t, len(l.following) == len(cur_following), "step %d (%s): following len real=%d trace=%d", idx, ev, len(l.following), len(cur_following))
			testing.expectf(t, len(l.fix_offers) == len(cur_offers), "step %d (%s): fix_offers len real=%d trace=%d", idx, ev, len(l.fix_offers), len(cur_offers))
		} else {
			testing.expect(t, len(cur_offers) == 0 && len(cur_following) == 0, "disconnected trace must have empty offers/following")
		}
		prev_st = cur
	}

	testing.expectf(t, hits_attach > 0 && hits_disconnect > 0 && hits_send_req > 0 && hits_emit_fin > 0 && hits_deliver_ok > 0 && hits_drop_stale > 0 && hits_reg_offer > 0 && hits_admit_ok > 0 && hits_refuse_spent > 0 && hits_refuse_cross_epoch > 0 && hits_arm_ui > 0 && hits_state_bump > 0,
		"missing coverage in window_core_reconnect ITF replay: attach=%d disc=%d req=%d emit=%d ok=%d stale=%d reg=%d admit=%d spent=%d cross=%d arm=%d bump=%d",
		hits_attach, hits_disconnect, hits_send_req, hits_emit_fin, hits_deliver_ok, hits_drop_stale, hits_reg_offer, hits_admit_ok, hits_refuse_spent, hits_refuse_cross_epoch, hits_arm_ui, hits_state_bump)
}

// ============================================================================
// 2. Real Odin ITF Trace Replay: Recoverable Undo (`ledger.odin` + `pending_proposals.odin`)
// ============================================================================

@(private = "file")
formal_undo_fail_countdown: int

@(private = "file")
formal_undo_countdown_hook :: proc() -> bool {
	formal_undo_fail_countdown -= 1
	return formal_undo_fail_countdown == 0
}

@(private = "file")
formal_undo_fail_cases_once :: proc(path: string) -> bool {
	return strings.has_suffix(path, "/atlas-cases.json")
}

@(private = "file")
undo_itf_group_state :: proc(st: json.Object, g: int) -> (phase, disk_bytes, pin_status: string, ok: bool) {
	groups_wrap, gok := st["groups"].(json.Object)
	if !gok do return "", "", "", false
	entries, eok := groups_wrap["#map"].(json.Array)
	if !eok do return "", "", "", false
	for entry in entries {
		pair, pok := entry.(json.Array)
		if !pok || len(pair) != 2 do continue
		gid: i64 = 0
		if n, nok := pair[0].(json.Integer); nok {
			gid = n
		} else if w, wok := pair[0].(json.Object); wok {
			if s, sok := w["#bigint"].(json.String); sok {
				gid, _ = strconv.parse_i64(string(s))
			}
		}
		if int(gid) != g do continue
		gobj, ook := pair[1].(json.Object)
		if !ook do return "", "", "", false
		return core_itf_str(gobj, "phase"), core_itf_str(gobj, "diskBytes"), core_itf_str(gobj, "pinStatus"), true
	}
	return "", "", "", false
}

@(private = "file")
undo_itf_read :: proc(path: string) -> string {
	b, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(b) : ""
}

@(private = "file")
undo_itf_disk_phase :: proc(t: ^testing.T, orig_cid: u64, entry_id: string) -> string {
	body := undo_itf_read(ledger_file_path())
	d, ok, why := ledger_parse(body, context.temp_allocator)
	if !testing.expectf(t, ok, "ledger_parse: %s", why) do return "Invalid"
	testing.expect_value(t, ledger_data_check(&d), "")
	for grp in d.groups {
		for m in grp.members {
			if m.entry.change_id == orig_cid {
				switch grp.phase {
				case .Available: return "Available"
				case .Restoring: return "Restoring"
				case .Held:      return "Held"
				case .Released:  return "Released"
				case .Denied:    return "Denied"
				}
			}
		}
	}
	for e in d.entries {
		if e.change_id == orig_cid {
			return e.status == .Reverted ? "Released" : "Available"
		}
	}
	// After release, e.change_id advances to the revert change_id while e.id stays entry_id and status is .Reverted.
	for e in d.entries {
		if e.id == entry_id && e.status == .Reverted do return "Released"
	}
	return "Missing"
}

@(test)
formal_itf_replay_recoverable_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	states, ok := core_itf_load_states(t, "tests/formal/traces/recoverable_undo.itf.json")
	if !ok do return

	raw_dir := tk_dir(t, "dh-formal-undo")
	dir := raw_dir
	if r := fs_real(raw_dir); r != "" do dir = strings.trim_right(r, "/")

	Undo_Replay_Env :: struct {
		prev_home:     string,
		prev_home_dir: string,
		prev_learns:   bool,
		prev_paused:   bool,
		prev_pending:  int,
		prev_mem_hook: proc(path: string) -> bool,
		notes:         string,
		ddir:          string,
	}
	heap := runtime.heap_allocator()
	env := new(Undo_Replay_Env, heap)
	env.prev_home = home_root
	env.prev_home_dir = state.settings.home_dir
	env.prev_learns = state.settings.atlas_learns
	env.prev_paused = state.settings.learning_paused
	env.prev_pending = state.atlas_pending
	env.prev_mem_hook = memory_write_get_fail_hook()
	env.notes = fmt.aprintf("%s/notes", dir, allocator = heap)
	env.ddir = fmt.aprintf("%s/data", dir, allocator = heap)

	home_d := fmt.tprintf("%s/home", dir)
	claude_d := fmt.tprintf("%s/claude", dir)
	pi_d := fmt.tprintf("%s/pi", dir)
	codex_d := fmt.tprintf("%s/codex", dir)
	copilot_d := fmt.tprintf("%s/copilot", dir)
	for d in ([]string{fmt.tprintf("%s/memory/recall", env.notes), env.ddir, home_d, claude_d, pi_d, codex_d, copilot_d}) {
		_ = os.make_directory_all(d)
	}
	tk_env(t, "DECKHAND_DATA_DIR", env.ddir)
	tk_env(t, "HOME", home_d)
	tk_env(t, "CLAUDE_CONFIG_DIR", claude_d)
	tk_env(t, "PI_CODING_AGENT_DIR", pi_d)
	tk_env(t, "CODEX_HOME", codex_d)
	tk_env(t, "COPILOT_HOME", copilot_d)
	home_root = dir
	state.settings.home_dir = env.notes
	state.settings.atlas_learns = true
	state.settings.learning_paused = false
	state.atlas_pending = 0

	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		e := (^Undo_Replay_Env)(p)
		ledger_write_fail_hook = nil
		ledger_sync_fail_hook = nil
		formal_undo_fail_countdown = 0
		memory_write_set_fail_hook(e.prev_mem_hook)
		pending_proposals_reset_cache_for_test()
		atlas_cases_reset_for_test()
		skills_snapshot_reset_for_test()
		memory_sync_reset()
		ledger_reset()
		state.atlas_pending = e.prev_pending
		home_root = e.prev_home
		state.settings.home_dir = e.prev_home_dir
		state.settings.atlas_learns = e.prev_learns
		state.settings.learning_paused = e.prev_paused
		delete(e.notes)
		delete(e.ddir)
		free(e, runtime.heap_allocator())
	}, env)

	memory_sync_reset()
	ledger_reset(dir)
	pending_proposals_reset_cache_for_test()
	atlas_cases_reset_for_test()
	skills_snapshot_reset_for_test()

	// Unify onto 3 real opted-in skill_patch groups (`formal-undo-1..3`).
	Skill_Undo_Fixture :: struct {
		name:       string,
		entry_id:   string,
		path:       string,
		before_raw: string,
		after_raw:  string,
		orig_cid:   u64,
		saved_cmd:  Proposal_Approve,
	}
	fixtures: [4]Skill_Undo_Fixture // 1-indexed [1..3]
	defer for g in 1 ..= 3 {
		delete(fixtures[g].name)
		delete(fixtures[g].entry_id)
		delete(fixtures[g].path)
		delete(fixtures[g].before_raw)
		delete(fixtures[g].after_raw)
		delete(fixtures[g].saved_cmd.id)
		delete(fixtures[g].saved_cmd.patch_review)
		delete(fixtures[g].saved_cmd.base_hash)
	}

	ui := Caller{kind = .UI}
	// Step A: create all 3 skills and inject allow_atlas_patches: true\n.
	for g in 1 ..= 3 {
		name := fmt.aprintf("formal-undo-%d", g, allocator = heap)
		w, _ := skill_write_apply(Skill_Write{
			op          = "add",
			name        = name,
			description = fmt.tprintf("Formal undo skill %d", g),
			body        = fmt.tprintf("1. Run `formal-%d check` and verify exit 0.", g),
		}, ui)
		if !testing.expectf(t, w.ok, "add skill %s: %s", name, w.error) {
			delete(name)
			return
		}
		path := fmt.aprintf("%s/skills/%s/SKILL.md", env.notes, name, allocator = heap)
		raw, _, rerr := memory_read_text_nofollow(path)
		if !testing.expectf(t, rerr == "", "read %s: %s", path, rerr) {
			delete(name); delete(path)
			return
		}
		opted, _ := strings.replace_all(raw, "status: active\n", "status: active\nallow_atlas_patches: true\n", context.temp_allocator)
		testing.expect(t, os.write_entire_file(path, transmute([]u8)opted) == nil, "write opted-in SKILL.md")
		fixtures[g].name = name
		fixtures[g].entry_id = fmt.aprintf("skill:%s", name, allocator = heap)
		fixtures[g].path = path
		fixtures[g].before_raw = strings.clone(opted, heap)
	}
	// Reset ledger.json so each skill's baseline snapshot recorded by Proposal_Approve is `before_raw` (with allow_atlas_patches: true).
	_ = os.remove(ledger_file_path())
	ledger_reset(dir)
	skills_snapshot_reset_for_test()

	// Step B: upsert real Atlas_Case, stage real skill_patch, link, list via Proposal_List, and approve with
	// one-shot /atlas-cases.json write failure so patch_attempt stays durably recorded on the proposal card!
	for g in 1 ..= 3 {
		c := Atlas_Case{
			case_id       = fmt.tprintf("case_skfr_00000000000%d", g),
			status        = "observed",
			severity_tier = 2,
			source_kind   = "skill_friction",
			target_kind   = "skill",
			target_name   = fixtures[g].name,
		}
		_, _, _ = atlas_cases_upsert(c)
		staged := atlas_stage_typed_fix({
			kind      = "skill_patch",
			target    = fixtures[g].name,
			op        = "append_step",
			content   = fmt.tprintf("Run `formal-%d test` and verify exit 0.", g),
			has_case  = true,
			case_snap = c,
		})
		if !testing.expectf(t, staged.proposal_id != "", "stage skill_patch grp %d: %s", g, staged.note) do return
		_, _ = atlas_cases_end_investigation(c.case_id, "real_problem", "", "", "high", staged.proposal_id)

		list: Atlas_Wire_Proposal_List
		list_res := run_command(Proposal_List{}, ui)
		if !testing.expectf(t, list_res.ok && wire_check(t, "proposal_list", list_res.data, &list), "Proposal_List grp %d: %s", g, list_res.error) do return
		found_row := false
		for row in list.proposals {
			if row.id != staged.proposal_id do continue
			fixtures[g].saved_cmd = Proposal_Approve{
				id           = strings.clone(row.id, heap),
				patch_review = strings.clone(row.patch_review, heap),
				base_hash    = strings.clone(row.current_body_hash, heap),
			}
			found_row = true
			break
		}
		if !testing.expectf(t, found_row && fixtures[g].saved_cmd.patch_review != "", "missing review card for grp %d", g) do return

		memory_write_set_fail_hook(formal_undo_fail_cases_once)
		partial := run_command(fixtures[g].saved_cmd, ui)
		memory_write_set_fail_hook(nil)
		pa: Atlas_Wire_Proposal_Approve
		if !testing.expectf(t, partial.ok && wire_check(t, "partial_approve", partial.data, &pa), "approve grp %d: %s", g, partial.error) do return
		cid := proposal_extract_json_u64(pa.detail, "change_id")
		if !testing.expectf(t, pa.approved && cid > 0, "grp %d missing change_id in pa.detail=%q", g, pa.detail) do return
		fixtures[g].orig_cid = cid
		after_now, _, aerr := memory_read_text_nofollow(fixtures[g].path)
		if !testing.expectf(t, aerr == "" && after_now != fixtures[g].before_raw, "grp %d SKILL.md not updated", g) do return
		fixtures[g].after_raw = strings.clone(after_now, heap)
	}
	testing.expect_value(t, ledger_store_check(), "")

	hits_start := 0
	hits_begin := 0
	hits_restore_disk := 0
	hits_commit_held := 0
	hits_late_stop := 0
	hits_finalize := 0
	hits_crash := 0
	hits_resume := 0
	hits_refuse_pin := 0
	crashed_after_disk_before_held := 0

	for state_val, idx in states {
		s_obj, sok := state_val.(json.Object)
		if !testing.expectf(t, sok, "state[%d] not object", idx) do return
		cur, cok := s_obj["st"].(json.Object)
		if !testing.expectf(t, cok, "state[%d].st not object", idx) do return

		ev := core_itf_str(cur, "lastEvent")
		g := int(core_itf_bigint(cur, "lastGroup"))

		if idx == 0 {
			testing.expect_value(t, ev, "init")
			for k in 1 ..= 3 do testing.expect_value(t, undo_itf_read(fixtures[k].path), fixtures[k].after_raw)
			continue
		}

		switch ev {
		case "start_batch":
			testing.expect_value(t, ledger_store_check(), "")
			hits_start += 1

		case "begin_restore":
			testing.expect(t, g >= 1 && g <= 3, "begin_restore group range")
			formal_undo_fail_countdown = 1
			ledger_sync_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, ui)
			ledger_sync_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected Restoring sync stop", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].after_raw)
			hits_begin += 1

		case "restore_disk_bytes":
			testing.expect(t, g >= 1 && g <= 3, "restore_disk_bytes group range")
			formal_undo_fail_countdown = 2 // #1 = Restoring publish, #2 = Held publish fails right after disk restore
			ledger_write_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, ui)
			ledger_write_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected stop before Held write", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].before_raw)
			hits_restore_disk += 1

		case "commit_held_receipt":
			testing.expect(t, g >= 1 && g <= 3, "commit_held_receipt group range")
			formal_undo_fail_countdown = 3 // #1 = Restoring, #2 = Held succeeds, #3 = Released fails
			ledger_write_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, ui)
			ledger_write_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected stop before Released write", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].before_raw)
			hits_commit_held += 1

		case "late_failure_stop":
			testing.expect(t, g >= 1 && g <= 3, "late_failure_stop group range")
			for k in g + 1 ..= 3 {
				testing.expect_value(t, undo_itf_read(fixtures[k].path), fixtures[k].after_raw)
			}
			hits_late_stop += 1

		case "finalize_release":
			testing.expect(t, g >= 1 && g <= 3, "finalize_release group range")
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, ui)
			testing.expectf(t, r.ok, "step %d: finalize_release failed: %s", idx, r.error)
			dup_res, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, ui)
			testing.expectf(t, !dup_res.ok, "step %d: Released group %d allowed double-undo!", idx, g)
			// Once Released (ledger's in-flight Undo guard gone), the spent approval pin STILL cannot revive!
			skills_snapshot_reset_for_test()
			pending_proposals_reset_cache_for_test()
			spent_after_rel := run_command(fixtures[g].saved_cmd, ui)
			testing.expectf(t, !spent_after_rel.ok && strings.contains(spent_after_rel.error, "Interrupted"),
				"step %d: Released group %d revived spent approval pin! ok=%v err=%q", idx, g, spent_after_rel.ok, spent_after_rel.error)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].before_raw)
			hits_finalize += 1

		case "crash":
			ledger_reset(dir)
			pending_proposals_reset_cache_for_test()
			atlas_cases_reset_for_test()
			skills_snapshot_reset_for_test()
			for k in 1 ..= 3 {
				ph, db, _, gok := undo_itf_group_state(cur, k)
				if gok && ph == "Restoring" && db == "before" {
					crashed_after_disk_before_held += 1
				}
			}
			hits_crash += 1

		case "restart_resume":
			ledger_reset(dir)
			pending_proposals_reset_cache_for_test()
			atlas_cases_reset_for_test()
			skills_snapshot_reset_for_test()
			testing.expect_value(t, ledger_store_check(), "")
			for k in 1 ..= 3 {
				want_phase, want_bytes, _, gok := undo_itf_group_state(cur, k)
				testing.expect(t, gok, "missing group in ITF state")
				got_phase := undo_itf_disk_phase(t, fixtures[k].orig_cid, fixtures[k].entry_id)
				testing.expectf(t, got_phase == want_phase, "step %d (restart): grp %d phase real=%q trace=%q", idx, k, got_phase, want_phase)
				want_raw := want_bytes == "before" ? fixtures[k].before_raw : fixtures[k].after_raw
				testing.expectf(t, undo_itf_read(fixtures[k].path) == want_raw, "step %d (restart): grp %d bytes mismatch", idx, k)
			}
			hits_resume += 1

		case "refuse_spent_pin":
			testing.expect(t, g >= 1 && g <= 3, "refuse_spent_pin group range")
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].before_raw)
			skills_snapshot_reset_for_test()
			pending_proposals_reset_cache_for_test()
			// Real Proposal_Approve replay with the ORIGINAL valid (id, patch_review, base_hash) MUST be
			// refused with "Interrupted" because the spent patch_attempt never revives when bytes return to before_raw!
			r := run_command(fixtures[g].saved_cmd, ui)
			testing.expectf(t, !r.ok && strings.contains(r.error, "Interrupted"),
				"step %d: expected Interrupted refusal for spent approval pin grp %d, got ok=%v err=%q", idx, g, r.ok, r.error)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), fixtures[g].before_raw)
			hits_refuse_pin += 1

		case:
			testing.expectf(t, false, "step %d: unexpected undo ITF event %q", idx, ev)
			return
		}

		// Step-by-step real ledger.json + SKILL.md disk agreement with Quint ITF trace
		testing.expect_value(t, ledger_store_check(), "")
		for k in 1 ..= 3 {
			want_phase, want_bytes, _, gok := undo_itf_group_state(cur, k)
			testing.expect(t, gok, "group missing in ITF")
			got_phase := undo_itf_disk_phase(t, fixtures[k].orig_cid, fixtures[k].entry_id)
			testing.expectf(t, got_phase == want_phase, "step %d (%s): grp %d phase real=%q trace=%q", idx, ev, k, got_phase, want_phase)
			want_raw := want_bytes == "before" ? fixtures[k].before_raw : fixtures[k].after_raw
			testing.expectf(t, undo_itf_read(fixtures[k].path) == want_raw, "step %d (%s): grp %d diskBytes mismatch", idx, ev, k)
		}
	}

	// Also verify real `apply_ledger_undo` bulk serial stop-on-first-late-failure leaves later groups untouched.
	stop_dir := fmt.tprintf("%s/bulk-stop", dir)
	_ = os.make_directory_all(stop_dir, {.Read_User, .Write_User, .Execute_User})
	ledger_reset(stop_dir)
	bulk_paths: [2]string
	for i in 0 ..< 2 {
		id := fmt.tprintf("bulk-%d", i)
		p := fmt.tprintf("%s/%s.md", stop_dir, id)
		bulk_paths[i] = p
		testing.expect(t, tk_write(p, "before"), "bulk before")
		item := [1]Ledger_Record_Item{{id = id, kind = .Prompt, path = p, link_group = true}}
		_, ok1, _ := ledger_record_batch_internal(item[:])
		testing.expect(t, ok1, "bulk baseline")
		testing.expect(t, tk_write(p, "after"), "bulk after")
		_, ok2, _ := ledger_record_batch_internal(item[:])
		testing.expect(t, ok2, "bulk applied")
	}
	formal_undo_fail_countdown = 2
	ledger_write_fail_hook = formal_undo_countdown_hook
	bulk_res, _ := apply_ledger_undo(Ledger_Undo{since_ts = 1}, ui)
	ledger_write_fail_hook = nil
	testing.expect(t, !bulk_res.ok && strings.contains(bulk_res.error, "Undo stopped"), "bulk undo must stop on first late failure")
	testing.expect_value(t, undo_itf_read(bulk_paths[0]), "after")
	testing.expect_value(t, ledger_store_check(), "")

	testing.expectf(t, hits_start > 0 && hits_begin > 0 && hits_restore_disk > 0 && hits_commit_held > 0 && hits_late_stop > 0 && hits_finalize > 0 && hits_crash > 0 && hits_resume > 0 && hits_refuse_pin > 0 && crashed_after_disk_before_held > 0,
		"missing coverage in recoverable_undo ITF replay: start=%d begin=%d disk=%d held=%d stop=%d fin=%d crash=%d resume=%d pin=%d diskCrash=%d",
		hits_start, hits_begin, hits_restore_disk, hits_commit_held, hits_late_stop, hits_finalize, hits_crash, hits_resume, hits_refuse_pin, crashed_after_disk_before_held)
}
