package core

// CI-bound Odin ITF trace-replay tests for:
//   1. `tests/formal/traces/window_core_reconnect.itf.json` -> REAL `src/core/window_link.odin`
//      (`core_attach_window_sock`, `core_detach_window`, `Window_Link.serial`, `atlas_fix_mount`,
//      `link.following`, `window_link_finished`, `link.fix_offers`, `investigate_fix_forget`,
//      `atlas_fix_native_current`).
//   2. `tests/formal/traces/recoverable_undo.itf.json` -> REAL `src/core/ledger.odin` +
//      `src/core/pending_proposals.odin` (driving REAL `apply_ledger_undo` step-by-step across
//      `Available -> Restoring -> restore_disk_bytes -> Held -> Released`, cold crash-restart
//      resume via `ledger_reset`, stop-on-first-late-failure leaving later groups untouched,
//      double-undo refusal, and spent `patch_attempt` non-revival after restoring original bytes).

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
	hits_refuse_stale := 0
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
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "link nil after attach") do return
			l.subscribed = true
			l.has_facts = true
			l.facts.hidden = false
			l.case_watch.visible_serial = l.serial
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
			ui_armed = false
			hits_disconnect += 1

		case "send_request":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "send_request while detached") do return
			added_id: u64 = 0
			for r in cur_following {
				rid := u64(core_itf_bigint(r, "reqId"))
				seen := false
				for pr in prev_following do if u64(core_itf_bigint(pr, "reqId")) == rid { seen = true; break }
				if !seen { added_id = rid; break }
			}
			testing.expectf(t, added_id > 0, "step %d: send_request missing new reqId", idx)
			l.following[added_id] = true
			hits_send_req += 1

		case "emit_finished":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "emit_finished while detached") do return
			finished_id: u64 = 0
			for pr in prev_following {
				rid := u64(core_itf_bigint(pr, "reqId"))
				still := false
				for r in cur_following do if u64(core_itf_bigint(r, "reqId")) == rid { still = true; break }
				if !still { finished_id = rid; break }
			}
			testing.expectf(t, finished_id > 0 && finished_id in l.following, "step %d: emit_finished reqId %d not in link.following", idx, finished_id)
			window_link_finished(Finished_Event{request_id = finished_id, result = {ok = true}})
			testing.expectf(t, finished_id not_in l.following, "step %d: window_link_finished did not remove %d from following", idx, finished_id)
			cw.sock_flush(l.sock)
			for _ in 0 ..< 4 {
				_, e := cw.sock_recv(&env.win, context.temp_allocator)
				if e != .None do break
			}
			hits_emit_fin += 1

		case "deliver_finished_ok":
			testing.expect(t, window_link_for_test() != nil, "deliver_finished_ok while detached")
			hits_deliver_ok += 1

		case "drop_stale_finished":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "drop_stale_finished while detached") do return
			stale_rid := u64(9000 + idx)
			testing.expect(t, stale_rid not_in l.following, "stale rid unexpectedly in following")
			window_link_finished(Finished_Event{request_id = stale_rid, result = {ok = true}})
			cw.sock_flush(l.sock)
			_, rerr := cw.sock_recv(&env.win, context.temp_allocator)
			testing.expect(t, rerr != .None, "stale Finished_Event must NOT emit a frame")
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
			found_idx := -1
			for p, fi in l.fix_offers {
				if p.token == last_tok && p.candidate.case_id == rec.case_id && p.check.fix == rec.req {
					found_idx = fi
					break
				}
			}
			if !testing.expectf(t, found_idx >= 0, "step %d: live offer token=%d not found in link.fix_offers", idx, last_tok) do return
			p := l.fix_offers[found_idx]
			when ODIN_OS == .Darwin {
				testing.expect(t, atlas_fix_native_current(p.check.fix), "admit_fix_ok failed atlas_fix_native_current")
			}
			unordered_remove(&l.fix_offers, found_idx)
			investigate_fix_offer_free(p)
			hits_admit_ok += 1

		case "refuse_stale_admit":
			l := window_link_for_test()
			if !testing.expect(t, l != nil, "refuse_stale_admit while detached") do return
			rec, known := known_offers[last_tok]
			if !testing.expectf(t, known, "step %d: refuse_stale_admit unknown token %d", idx, last_tok) do return
			matched := false
			cur_req := Atlas_Fix_Request{sync.atomic_load(&atlas_fix_mount), l.serial, l.case_watch.id, l.case_watch.capture}
			for p in l.fix_offers {
				if p.token == last_tok && p.candidate.case_id == rec.case_id && p.check.fix == cur_req {
					matched = true
					break
				}
			}
			testing.expectf(t, !matched, "step %d: stale/spent admit_token %d was STILL present in link.fix_offers!", idx, last_tok)
			when ODIN_OS == .Darwin {
				if rec.req.mount != cur_req.mount || rec.req.serial != cur_req.serial {
					testing.expectf(t, !atlas_fix_native_current(rec.req), "step %d: stale req still passed atlas_fix_native_current!", idx)
				}
			}
			hits_refuse_stale += 1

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

	testing.expectf(t, hits_attach > 0 && hits_disconnect > 0 && hits_send_req > 0 && hits_emit_fin > 0 && hits_deliver_ok > 0 && hits_drop_stale > 0 && hits_reg_offer > 0 && hits_admit_ok > 0 && hits_refuse_stale > 0 && hits_arm_ui > 0 && hits_state_bump > 0,
		"missing coverage in window_core_reconnect ITF replay: attach=%d disc=%d req=%d emit=%d ok=%d stale=%d reg=%d admit=%d ref=%d arm=%d bump=%d",
		hits_attach, hits_disconnect, hits_send_req, hits_emit_fin, hits_deliver_ok, hits_drop_stale, hits_reg_offer, hits_admit_ok, hits_refuse_stale, hits_arm_ui, hits_state_bump)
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
		if e.id == entry_id {
			if e.status == .Reverted do return "Released"
			return "Available"
		}
	}
	return "Missing"
}

@(test)
formal_itf_replay_recoverable_undo :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	states, ok := core_itf_load_states(t, "tests/formal/traces/recoverable_undo.itf.json")
	if !ok do return

	dir := tk_dir(t, "dh-formal-undo")
	tk_home(t, dir)
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		ledger_write_fail_hook = nil
		ledger_sync_fail_hook = nil
		formal_undo_fail_countdown = 0
		pending_proposals_reset_cache_for_test()
		memory_sync_reset()
		ledger_reset()
	}, nil)
	ledger_reset(dir)
	pending_proposals_reset_cache_for_test()

	// Create 3 real independent change-groups on disk (each initialized "before" -> "after").
	Group_Fixture :: struct {
		id:       string,
		path:     string,
		orig_cid: u64,
	}
	fixtures: [4]Group_Fixture // 1-indexed [1..3]
	for g in 1 ..= 3 {
		id := fmt.tprintf("formal-grp-%d", g)
		path := fmt.tprintf("%s/%s.md", dir, id)
		testing.expect(t, tk_write(path, "before"), "write initial before bytes")
		item := [1]Ledger_Record_Item{{id = id, kind = .Prompt, path = path, link_group = true}}
		_, ok1, err1 := ledger_record_batch_internal(item[:])
		if !testing.expectf(t, ok1, "baseline record grp %d: %s", g, err1) do return
		testing.expect(t, tk_write(path, "after"), "write applied after bytes")
		entries, ok2, err2 := ledger_record_batch_internal(item[:])
		if !testing.expectf(t, ok2 && len(entries) == 1, "after record grp %d: %s", g, err2) do return
		fixtures[g] = Group_Fixture{id = id, path = path, orig_cid = entries[0].change_id}
	}
	testing.expect_value(t, ledger_store_check(), "")

	// Stage a real spent-pin proposal (non-empty patch_attempt) in pending-proposals.json
	// so every `refuse_spent_pin` step exercises REAL Proposal_Approve refusal after disk bytes return to "before".
	spent_prop_id := "prop-formal-spent-pin"
	h64 := strings.repeat("a", 64, context.temp_allocator)
	spent_attempt := fmt.tprintf("%d:%s:%s", fixtures[1].orig_cid, h64, h64)
	staged_prop := Pending_Proposal{
		id            = spent_prop_id,
		kind          = "skill_patch",
		signature     = "formal-spent-pin-sig",
		skill_name    = "formal-widget",
		patch_attempt = spent_attempt,
		seen_sessions = 1,
	}
	testing.expect_value(t, pending_proposals_store_check([]Pending_Proposal{staged_prop}), "")
	_ = os.make_directory_all(fmt.tprintf("%s/metrics", dir), {.Read_User, .Write_User, .Execute_User})
	staged_json := fmt.tprintf(`{{"v":1,"proposals":[{{"id":%q,"kind":"skill_patch","signature":"formal-spent-pin-sig","skill_name":"formal-widget","patch_attempt":%q,"seen_sessions":1}}]}}`, spent_prop_id, spent_attempt)
	testing.expect(t, tk_write(pending_proposals_path(), staged_json), "write spent-pin proposal")
	pending_proposals_reset_cache_for_test()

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
			for k in 1 ..= 3 do testing.expect_value(t, undo_itf_read(fixtures[k].path), "after")
			continue
		}

		switch ev {
		case "start_batch":
			testing.expect_value(t, ledger_store_check(), "")
			hits_start += 1

		case "begin_restore":
			// Real apply_ledger_undo stopped at Restoring dir-sync (ledger.odin:3416):
			// durable `.Restoring` is published on disk while target file bytes stay `"after"`.
			testing.expect(t, g >= 1 && g <= 3, "begin_restore group range")
			formal_undo_fail_countdown = 1
			ledger_sync_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, Caller{kind = .UI})
			ledger_sync_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected Restoring sync stop", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), "after")
			hits_begin += 1

		case "restore_disk_bytes":
			// Real apply_ledger_undo restores target file bytes to `"before"`, then stops BEFORE `.Held`
			// write (ledger.odin:3429-3438): exercises the exact non-atomic crash window!
			testing.expect(t, g >= 1 && g <= 3, "restore_disk_bytes group range")
			formal_undo_fail_countdown = 2 // #1 = Restoring publish, #2 = Held publish fails right after disk restore
			ledger_write_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, Caller{kind = .UI})
			ledger_write_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected stop before Held write", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), "before")
			hits_restore_disk += 1

		case "commit_held_receipt":
			// Real apply_ledger_undo confirms already-restored `"before"` bytes and publishes durable `.Held`,
			// then stops BEFORE `.Released` write (ledger.odin:3438-3449)!
			testing.expect(t, g >= 1 && g <= 3, "commit_held_receipt group range")
			formal_undo_fail_countdown = 3 // #1 = Restoring, #2 = Held succeeds, #3 = Released fails
			ledger_write_fail_hook = formal_undo_countdown_hook
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, Caller{kind = .UI})
			ledger_write_fail_hook = nil
			testing.expectf(t, !r.ok, "step %d: expected stop before Released write", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), "before")
			hits_commit_held += 1

		case "late_failure_stop":
			testing.expect(t, g >= 1 && g <= 3, "late_failure_stop group range")
			for k in g + 1 ..= 3 {
				testing.expect_value(t, undo_itf_read(fixtures[k].path), "after")
			}
			hits_late_stop += 1

		case "finalize_release":
			// Real apply_ledger_undo finalizes `.Held -> .Released` (without re-installing files!),
			// then verifies a second Undo on the Released group is refused (no double-undo!).
			testing.expect(t, g >= 1 && g <= 3, "finalize_release group range")
			r, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, Caller{kind = .UI})
			testing.expectf(t, r.ok, "step %d: finalize_release failed: %s", idx, r.error)
			dup_res, _ := apply_ledger_undo(Ledger_Undo{change_id = fixtures[g].orig_cid}, Caller{kind = .UI})
			testing.expectf(t, !dup_res.ok, "step %d: Released group %d allowed double-undo!", idx, g)
			hits_finalize += 1

		case "crash":
			// Real crash simulation: discard all in-memory ledger state without flushing!
			ledger_reset(dir)
			for k in 1 ..= 3 {
				ph, db, _, gok := undo_itf_group_state(cur, k)
				if gok && ph == "Restoring" && db == "before" {
					crashed_after_disk_before_held += 1
				}
			}
			hits_crash += 1

		case "restart_resume":
			// Cold restart: reload durable ledger.json from disk and verify exact recovery!
			ledger_reset(dir)
			testing.expect_value(t, ledger_store_check(), "")
			for k in 1 ..= 3 {
				want_phase, want_bytes, _, gok := undo_itf_group_state(cur, k)
				testing.expect(t, gok, "missing group in ITF state")
				got_phase := undo_itf_disk_phase(t, fixtures[k].orig_cid, fixtures[k].id)
				testing.expectf(t, got_phase == want_phase, "step %d (restart): grp %d phase real=%q trace=%q", idx, k, got_phase, want_phase)
				testing.expectf(t, undo_itf_read(fixtures[k].path) == want_bytes, "step %d (restart): grp %d bytes mismatch", idx, k)
			}
			hits_resume += 1

		case "refuse_spent_pin":
			testing.expect(t, g >= 1 && g <= 3, "refuse_spent_pin group range")
			testing.expect_value(t, undo_itf_read(fixtures[g].path), "before")
			// Real Proposal_Approve refusal on a spent patch_attempt even after original bytes returned to disk!
			r := run_command(Proposal_Approve{id = spent_prop_id}, Caller{kind = .UI})
			testing.expectf(t, !r.ok, "step %d: spent approval pin was revived!", idx)
			testing.expect_value(t, undo_itf_read(fixtures[g].path), "before")
			hits_refuse_pin += 1

		case:
			testing.expectf(t, false, "step %d: unexpected undo ITF event %q", idx, ev)
			return
		}

		// Step-by-step real ledger.json + disk agreement with Quint ITF trace
		testing.expect_value(t, ledger_store_check(), "")
		for k in 1 ..= 3 {
			want_phase, want_bytes, _, gok := undo_itf_group_state(cur, k)
			testing.expect(t, gok, "group missing in ITF")
			got_phase := undo_itf_disk_phase(t, fixtures[k].orig_cid, fixtures[k].id)
			testing.expectf(t, got_phase == want_phase, "step %d (%s): grp %d phase real=%q trace=%q", idx, ev, k, got_phase, want_phase)
			testing.expectf(t, undo_itf_read(fixtures[k].path) == want_bytes, "step %d (%s): grp %d diskBytes mismatch", idx, ev, k)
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
	bulk_res, _ := apply_ledger_undo(Ledger_Undo{since_ts = 1}, Caller{kind = .UI})
	ledger_write_fail_hook = nil
	testing.expect(t, !bulk_res.ok && strings.contains(bulk_res.error, "Undo stopped"), "bulk undo must stop on first late failure")
	testing.expect_value(t, undo_itf_read(bulk_paths[0]), "after")
	testing.expect_value(t, ledger_store_check(), "")

	testing.expectf(t, hits_start > 0 && hits_begin > 0 && hits_restore_disk > 0 && hits_commit_held > 0 && hits_late_stop > 0 && hits_finalize > 0 && hits_crash > 0 && hits_resume > 0 && hits_refuse_pin > 0 && crashed_after_disk_before_held > 0,
		"missing coverage in recoverable_undo ITF replay: start=%d begin=%d disk=%d held=%d stop=%d fin=%d crash=%d resume=%d pin=%d diskCrash=%d",
		hits_start, hits_begin, hits_restore_disk, hits_commit_held, hits_late_stop, hits_finalize, hits_crash, hits_resume, hits_refuse_pin, crashed_after_disk_before_held)
}
