package main

// Separate-core client transport (client_core.odin, client_async.odin, window_requests.odin) and
// Atlas async loader/mutation state machines:
//   1. Read-only structural invariants (cc_check_invariants) checked after every step & teardown
//   2. Core transport contracts: bounded client_wait, client_call_wait timeout abandonment,
//      Path_Changed redraw/now routing, and other-login replacement table
//   3. Bounded-exhaustive depth-3 DFS explorer (6^3 = 216 sequences) with naive reference twin and
//      paired sometimes witnesses over Atlas_Load (refresh/force/reply/err/timeout/link-loss), plus
//      all-10-resource non-blocking dispatch & late-reply matrix
//   4. Overview sync in-flight guard and error-recovery without retry loops
//   5. Memory Search/Browse/Open_Hit supersede orders, stale-hit hiding, preserve_pages staging
//   6. Mutation dedup, stale pre-mutation refresh protection, and failed-mutation unlock table

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"

// ---- Composable LIFO fixture, structural invariants & non-blocking wire helpers ----

@(private = "file")
CC_Env :: struct {
	t:                 ^testing.T,
	fc:                Tk_Fake_Client,
	saved_atlas:       Atlas_Page_State,
	saved_redraw:      bool,
	saved_home:        bool,
	saved_pending:     int,
	saved_sessions:    [dynamic]core.Open_Session,
	saved_home_id:     u64,
	saved_cur_session: u64,
	has_home:          bool,
}

@(private = "file")
cc_setup :: proc(t: ^testing.T, tab := Atlas_Tab.Skills_Rules, mem_mode := Atlas_Mem_Mode.Browse, with_home := false, home_inbox := false) -> (^CC_Env, runtime.Allocator) {
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	context.allocator = heap
	env := new(CC_Env, heap)
	env.t = t
	env.saved_atlas = atlas_page
	env.saved_redraw = app.redraw
	env.saved_home = state.home_open
	env.saved_pending = state.atlas_pending
	toast_clear()
	tk_fake_client(t, &env.fc)
	atlas_page = {tab = tab, inbox_expanded = -1, mem_mode = mem_mode}
	if with_home {
		env.saved_sessions = state.open_sessions
		env.saved_home_id = state.home
		env.saved_cur_session = state.current_session
		state.open_sessions = {}
		hs := core.Open_Session{id = 9001, home = true, cwd = "/tmp"}
		append(&hs.tabs, core.Tab{id = 9010, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
		if home_inbox {
			append(&hs.tabs, core.Tab{id = 9011, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true, status = .Running})
			hs.active_tab = 9011
		} else {
			hs.active_tab = 9010
		}
		core.session_panes_init(&hs)
		append(&state.open_sessions, hs)
		state.home, state.current_session, state.home_open = 9001, 9001, true
		state.atlas_pending = 0
		env.has_home = true
	}
	testing.cleanup(t, proc(raw: rawptr) {
		heap := runtime.heap_allocator()
		context.allocator = heap
		e := (^CC_Env)(raw)
		cc_check_invariants(e.t, "teardown")
		atlas_page_cleanup()
		toast_clear()
		if e.has_home {
			for &s in state.open_sessions {
				delete(s.tabs)
				delete(s.panes)
				delete(s.nodes)
				delete(s.pane_mru)
			}
			delete(state.open_sessions)
			state.open_sessions = e.saved_sessions
			state.home = e.saved_home_id
			state.current_session = e.saved_cur_session
		}
		tk_fake_client_done(&e.fc)
		atlas_page = e.saved_atlas
		app.redraw = e.saved_redraw
		state.home_open = e.saved_home
		state.atlas_pending = e.saved_pending
		free(e, heap)
	}, env)
	cc_check_invariants(t, "setup")
	return env, heap
}

@(private = "file")
cc_check_invariants :: proc(t: ^testing.T, where_: string, loc := #caller_location) {
	for r in Atlas_Resource {
		l := &atlas_page.res[r].load
		if l.async.active {
			testing.expectf(t, l.async.req_id != "", "%s: active %v missing req_id", where_, r, loc = loc)
			testing.expectf(t, !(l.async.req_id in client.abandoned), "%s: active %v req_id %q already abandoned", where_, r, l.async.req_id, loc = loc)
		} else {
			testing.expectf(t, l.async.req_id == "", "%s: idle %v kept req_id %q", where_, r, l.async.req_id, loc = loc)
			testing.expectf(t, !l.dirty, "%s: idle %v kept dirty=true", where_, r, loc = loc)
		}
	}
	for op in atlas_page.ops {
		if op.async.active {
			testing.expectf(t, op.async.req_id != "", "%s: active op %v missing req_id", where_, op.kind, loc = loc)
		}
	}
	if atlas_page.res[.Mem_Open].load.async.active {
		testing.expectf(t, atlas_page.mem_open_req_id != "", "%s: active Mem_Open missing mem_open_req_id", where_, loc = loc)
	} else if atlas_page.mem_open_req_id != "" {
		testing.expectf(t, atlas_page.mem_open_req_id == atlas_page.mem_open_id || atlas_page.mem_open_req_id == atlas_page.mem_open_err_id, "%s: idle Mem_Open req_id %q matches neither open %q nor err %q", where_, atlas_page.mem_open_req_id, atlas_page.mem_open_id, atlas_page.mem_open_err_id, loc = loc)
	}
	for k in client.results {
		testing.expectf(t, !(k in client.abandoned), "%s: req_id %q in both results and abandoned", where_, k, loc = loc)
	}
}

@(private = "file")
cc_extract_id :: proc(text: string) -> string {
	if idx := strings.index(text, `"id":"`); idx >= 0 {
		rest := text[idx + 6:]
		if end := strings.index_byte(rest, '"'); end > 0 {
			return strings.clone(rest[:end], context.temp_allocator)
		}
	}
	return ""
}

// Drains all currently queued command frames from sock_core (non-blocking) and returns matching ids.
@(private = "file")
cc_drain_ids :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> [dynamic]string {
	out := make([dynamic]string, 0, 4, context.temp_allocator)
	for _ in 0 ..< 64 {
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if want_type == "" || strings.contains(text, want_type) {
			if id := cc_extract_id(text); id != "" do append(&out, id)
		}
	}
	return out
}

@(private = "file")
cc_read_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
	for _ in 0 ..< 32 {
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None {
			if !cw.sock_wait(sock_core, 20) do break
			f, err = cw.sock_recv(sock_core, context.temp_allocator)
			if err != .None do break
		}
		text := string(f.payload)
		if strings.contains(text, want_type) do return cc_extract_id(text)
	}
	return ""
}

@(private = "file")
cc_send :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string, loc := #caller_location) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None, loc = loc)
	cw.sock_flush(sock_core)
}

@(private = "file")
cc_pump :: proc() {
	client_io(20)
	_ = atlas_page_tick()
}

@(private = "file")
cc_skills_json :: proc(id: string, count: int) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[`, id)
	for i in 0 ..< count {
		if i > 0 do strings.write_byte(&b, ',')
		fmt.sbprintf(&b, `{{"name":"sk-%d","description":"Skill %d","status":"active","created_by":"user","version":1,"usage_count":0,"locked":false,"pinned":false,"allow_atlas_patches":true,"scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/sk-%d/SKILL.md","assets":{{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false}},"shadowed_by":[]}}`, i + 1, i + 1, i + 1)
	}
	strings.write_string(&b, `],"native_skills":[]}}}`)
	return strings.to_string(b)
}

@(private = "file")
cc_stop_ok :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return true}
@(private = "file")
cc_stop_fails :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return false}

// 1. Core transport contracts: bounded client_wait, client_call_wait timeout & late-reply cleanup,
//    Path_Changed redraw/now routing (#160), and other-login replacement table (#204).
@(test)
client_core_wait_timeout_path_changed_and_other_login :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t)
	context.allocator = alloc

	// (a) client_wait is bounded by CLIENT_WAIT, marks abandoned, increments client_wait_gave_up.
	gave0 := client_wait_gave_up
	t0 := time.tick_now()
	rw := client_wait("c1")
	took := time.tick_since(t0)
	testing.expect(t, rw.ok && rw.pending, "client_wait shows as pending")
	testing.expectf(t, took >= CLIENT_WAIT && took < CLIENT_WAIT + 750 * time.Millisecond, "waited %v", took)
	testing.expect_value(t, client_wait_gave_up, gave0 + 1)
	testing.expect(t, "c1" in client.abandoned, "timed-out id marked abandoned")

	// (b) client_call_wait fails on timeout, abandons id, and drops late reply cleanly.
	r_to, _ := client_call_wait(core.Instructions_Get{}, 20 * time.Millisecond)
	testing.expect(t, !r_to.ok, "client_call_wait fails on timeout")
	to_id := cc_read_id(&env.fc.core, `"instructions_get"`)
	testing.expect(t, to_id != "" && (to_id in client.abandoned), "timed-out call abandoned")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{}}}}}}}}`, to_id))
	client_io(20)
	testing.expect(t, !(to_id in client.results) && !(to_id in client.abandoned), "late reply dropped & abandoned entry cleaned")

	// (c) Path_Changed redraws idle window and sets now=true only for matching checkout when count==1.
	saved_repos := core.changes_repos
	defer core.changes_repos = saved_repos
	a := core.Changes_Repo{root = "/tmp/dh-changes-a", loaded = true}
	b := core.Changes_Repo{root = "/tmp/dh-changes-b", loaded = true}
	core.changes_repos = make([dynamic]^core.Changes_Repo, context.temp_allocator)
	append(&core.changes_repos, &a, &b)
	app.redraw = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-path-changed/n.md"})
	testing.expect(t, app.redraw, "idle window asked to redraw on Path_Changed")
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-a", count = 1})
	testing.expect(t, a.stale && a.now && !b.now, "count=1 marks only matching checkout now")
	b.stale = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-b"})
	testing.expect(t, !b.now, "plain Path_Changed keeps debounce")

	// (d) Other-login replacement table: first ok, second refused, stop-fail refused, start==0 ok.
	Login_Case :: struct {
		pid:           i32,
		start:         i64,
		init_replaced: bool,
		stop:          proc(pid: i32, start: i64, wait: time.Duration) -> bool,
		want_replaced: bool,
		want_substrs:  [2]string,
	}
	for tc, i in ([?]Login_Case{
		{4242, 99, false, cc_stop_ok, true, {"", ""}},
		{4243, 99, true, cc_stop_ok, true, {"pid 4243", "earlier login"}},
		{4244, 99, false, cc_stop_fails, false, {"pid 4244", "could not be stopped"}},
		{4245, 0, false, cc_stop_fails, true, {"", ""}},
	}) {
		rep := tc.init_replaced
		why := client_core_replace_other_login(tc.pid, tc.start, &rep, tc.stop)
		testing.expectf(t, rep == tc.want_replaced, "login case %d: replaced=%v want %v", i, rep, tc.want_replaced)
		if tc.want_substrs[0] == "" {
			testing.expectf(t, why == "", "login case %d: expected empty why, got %q", i, why)
		} else {
			testing.expectf(t, strings.contains(why, tc.want_substrs[0]) && strings.contains(why, tc.want_substrs[1]), "login case %d: %q", i, why)
		}
	}
}

// 2. Bounded-exhaustive DFS explorer (depth 3, 6^3 = 216 sequences) over Atlas_Load against a naive
//    reference twin + paired sometimes witnesses, followed by the all-10-resource late-reply matrix.
@(test)
client_atlas_load_state_machine_and_resource_matrix :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t)
	context.allocator = alloc

	// ---- Part A: Depth-3 exhaustive Atlas_Load state machine vs naive twin ----
	Op :: enum { Refresh, Force, Reply_Ok, Reply_Err, Timeout, Link_Lost }
	Witness :: enum {
		Dirty_Coalesced,
		Followup_Sent,
		Force_Abandoned,
		Stale_Dropped,
		Err_Kept_Rows,
		Timeout_Abandoned,
		Link_Lost_Cleared,
		Recovered_After_Err,
	}
	Twin :: struct {
		loaded:     bool,
		active:     bool,
		dirty:      bool,
		has_err:    bool,
		lost_err:   bool,
		ever_erred: bool,
		count:      int,
		next_count: int,
		cur_id:     string,
		stale_id:   string,
	}

	witnesses: bit_set[Witness]
	for seq in 0 ..< 216 {
		// Reset clean state for each 3-step sequence (using heap-backed fake client).
		atlas_page_cleanup()
		atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
		client.lost = false
		for k, r in client.results { delete(k, runtime.heap_allocator()); core.result_free(r) }
		clear(&client.results)
		for k in client.abandoned do delete(k, runtime.heap_allocator())
		clear(&client.abandoned)
		_ = cc_drain_ids(&env.fc.core, "")

		// Seed 1 initial skill on odd seqs (row preservation), and a prior error on seq%4==2 (recovery).
		twin := Twin{next_count = 1}
		if seq % 2 == 1 {
			atlas_skills_refresh()
			ids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
			testing.expect_value(t, len(ids), 1)
			cc_send(t, &env.fc.core, cc_skills_json(ids[0], 1))
			cc_pump()
			twin.loaded, twin.count, twin.next_count = true, 1, 2
		} else if seq % 4 == 2 {
			atlas_skills_refresh()
			ids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
			testing.expect_value(t, len(ids), 1)
			cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"init fail"}}}}`, ids[0]))
			cc_pump()
			twin.has_err, twin.ever_erred = true, true
		}

		ops := [3]Op{Op(seq % 6), Op((seq / 6) % 6), Op((seq / 36) % 6)}
		for op, step in ops {
			tag := fmt.tprintf("seq=%d step=%d op=%v", seq, step, op)
			switch op {
			case .Refresh:
				atlas_skills_refresh(force = false)
				ids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
				if twin.active {
					testing.expectf(t, len(ids) == 0, "%s: non-forced refresh must coalesce", tag)
					twin.dirty = true
					witnesses += {.Dirty_Coalesced}
				} else {
					testing.expectf(t, len(ids) == 1, "%s: idle refresh sends 1 cmd", tag)
					if len(ids) == 1 {
						twin.active = true
						twin.has_err, twin.lost_err = false, false
						twin.cur_id = ids[0]
					}
				}
			case .Force:
				was_active := twin.active
				prev_id := twin.cur_id
				atlas_skills_refresh(force = true)
				ids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
				testing.expectf(t, len(ids) == 1, "%s: force sends 1 cmd", tag)
				if was_active && prev_id != "" {
					testing.expectf(t, prev_id in client.abandoned, "%s: prev id abandoned", tag)
					twin.stale_id = prev_id
					witnesses += {.Force_Abandoned}
				}
				if len(ids) == 1 {
					twin.active = true
					twin.dirty = false
					twin.has_err, twin.lost_err = false, false
					twin.cur_id = ids[0]
				}
			case .Reply_Ok:
				// If a stale abandoned id exists, deliver it first to prove it is dropped!
				if twin.stale_id != "" {
					cc_send(t, &env.fc.core, cc_skills_json(twin.stale_id, 9))
					cc_pump()
					testing.expectf(t, !(twin.stale_id in client.results) && !(twin.stale_id in client.abandoned), "%s: stale cleaned", tag)
					testing.expectf(t, len(atlas_page.skills) == twin.count, "%s: stale reply did not overwrite rows", tag)
					twin.stale_id = ""
					witnesses += {.Stale_Dropped}
				}
				if twin.active {
					want_n := twin.next_count
					twin.next_count += 1
					cc_send(t, &env.fc.core, cc_skills_json(twin.cur_id, want_n))
					cc_pump()
					twin.loaded, twin.count, twin.has_err, twin.lost_err = true, want_n, false, false
					if twin.ever_erred {
						witnesses += {.Recovered_After_Err}
						twin.ever_erred = false
					}
					if twin.dirty {
						fids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
						testing.expectf(t, len(fids) == 1 && fids[0] != twin.cur_id, "%s: dirty triggers 1 fresh follow-up", tag)
						twin.dirty = false
						twin.active = true
						if len(fids) == 1 do twin.cur_id = fids[0]
						witnesses += {.Followup_Sent}
					} else {
						twin.active = false
						twin.cur_id = ""
					}
				}
			case .Reply_Err:
				if twin.active {
					cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"disk busy"}}}}`, twin.cur_id))
					cc_pump()
					twin.ever_erred = true
					if twin.count > 0 do witnesses += {.Err_Kept_Rows}
					if twin.dirty {
						fids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
						testing.expectf(t, len(fids) == 1, "%s: dirty follow-up after error", tag)
						twin.dirty = false
						twin.active = true
						twin.has_err, twin.lost_err = false, false
						if len(fids) == 1 do twin.cur_id = fids[0]
					} else {
						twin.active = false
						twin.has_err, twin.lost_err = true, false
						twin.cur_id = ""
					}
				}
			case .Timeout:
				if twin.active {
					atlas_page.res[.Skills].load.async.sent_at = time.tick_add(time.tick_now(), -(ATLAS_LOAD_TIMEOUT + time.Second))
					_ = atlas_page_tick()
					testing.expectf(t, twin.cur_id in client.abandoned, "%s: timed-out req abandoned", tag)
					twin.stale_id = twin.cur_id
					twin.ever_erred = true
					witnesses += {.Timeout_Abandoned}
					if twin.dirty {
						fids := cc_drain_ids(&env.fc.core, `"skills_inventory"`)
						testing.expectf(t, len(fids) == 1, "%s: dirty follow-up after timeout", tag)
						twin.dirty = false
						twin.active = true
						twin.has_err, twin.lost_err = false, false
						if len(fids) == 1 do twin.cur_id = fids[0]
					} else {
						twin.active = false
						twin.has_err, twin.lost_err = true, false
						twin.cur_id = ""
					}
				}
			case .Link_Lost:
				client.lost = true
				_ = atlas_page_tick()
				if twin.active {
					twin.active, twin.dirty, twin.cur_id = false, false, ""
					twin.has_err, twin.lost_err, twin.ever_erred = true, true, true
					witnesses += {.Link_Lost_Cleared}
				}
				client.lost = false
			}
			// Compare real state with twin + structural invariants after EVERY step.
			slot := &atlas_page.res[.Skills]
			testing.expectf(t, slot.loaded == twin.loaded, "%s: loaded=%v want %v", tag, slot.loaded, twin.loaded)
			testing.expectf(t, slot.load.async.active == twin.active, "%s: active=%v want %v", tag, slot.load.async.active, twin.active)
			testing.expectf(t, slot.load.dirty == twin.dirty, "%s: dirty=%v want %v", tag, slot.load.dirty, twin.dirty)
			testing.expectf(t, (slot.load.err != "") == twin.has_err, "%s: err=%q want_err=%v", tag, slot.load.err, twin.has_err)
			if twin.lost_err do testing.expectf(t, slot.load.err == LOST_NOTE, "%s: err=%q want LOST_NOTE", tag, slot.load.err)
			testing.expectf(t, len(atlas_page.skills) == twin.count, "%s: count=%d want %d", tag, len(atlas_page.skills), twin.count)
			cc_check_invariants(t, tag)
		}
		free_all(context.temp_allocator)
	}
	for w in Witness do testing.expectf(t, w in witnesses, "DFS witness %v never reached", w)

	// ---- Part B: All-10-resource non-blocking dispatch, past-CLIENT_WAIT survival & late decode ----
	atlas_page_cleanup()
	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Browse}
	client.lost = false
	_ = cc_drain_ids(&env.fc.core, "")
	tf_set(&atlas_page.mem_field, "alpha")

	t0 := time.tick_now()
	atlas_skills_refresh()
	atlas_instructions_refresh()
	atlas_adoptions_refresh()
	atlas_overview_refresh()
	atlas_proposals_refresh()
	atlas_rejections_refresh()
	atlas_mods_refresh()
	atlas_memory_browse_refresh(reset = true)
	atlas_memory_do_search()
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "9 back-to-back loaders must not block")

	// None prematurely loaded/searched while replies are pending.
	for r in ([?]Atlas_Resource{.Skills, .Instructions, .Adoptions, .Overview, .Proposals, .Rejections, .Mods, .Mem_Browse}) {
		testing.expectf(t, !atlas_page.res[r].loaded && atlas_page.res[r].load.async.active, "%v loading without premature loaded", r)
	}
	testing.expect(t, !atlas_page.mem_searched && atlas_page.res[.Mem_Search].load.async.active, "mem search loading")

	// Capture every req_id and verify survival past CLIENT_WAIT (never prematurely abandoned).
	ids: [Atlas_Resource]string
	for r in ([?]Atlas_Resource{.Skills, .Instructions, .Adoptions, .Overview, .Proposals, .Rejections, .Mods, .Mem_Browse, .Mem_Search}) {
		ids[r] = strings.clone(atlas_page.res[r].load.async.req_id, context.temp_allocator)
		testing.expectf(t, ids[r] != "", "%v dispatched", r)
	}
	_ = cc_drain_ids(&env.fc.core, "")
	time.sleep(CLIENT_WAIT + 25 * time.Millisecond)
	client_io(0)
	_ = atlas_page_tick()
	for r in ([?]Atlas_Resource{.Skills, .Instructions, .Adoptions, .Overview, .Proposals, .Rejections, .Mods, .Mem_Browse, .Mem_Search}) {
		testing.expectf(t, !(ids[r] in client.abandoned) && atlas_page.res[r].load.async.active, "%v survives past CLIENT_WAIT", r)
	}

	// Send late replies for all 9 resources and verify decoding.
	replies := [?]struct { res: Atlas_Resource, data: string }{
		{.Skills, `{"deckhand_skills":[{"name":"alpha-skill","description":"Deckhand alpha","status":"active","created_by":"user","version":1,"usage_count":2,"locked":false,"pinned":false,"allow_atlas_patches":true,"scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/alpha/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]}],"native_skills":[{"name":"beta-native","description":"Native beta","harness":"pi","also_codex":true,"account":"default","source_path":"/tmp/beta","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"file_count":1,"asset_files":["scripts/run.sh"],"linked_paths":[],"already_in_deckhand":false}]}`},
		{.Instructions, `{"global":{"path":"/tmp/AGENTS.md","exists":true,"text":"hi","bytes":2,"lines":1,"hash":"abc","estimated_tokens":1},"harnesses":{}}`},
		{.Adoptions, `{"adoptions":[{"id":"a1","kind":"skill","harness":"pi","account":"default","source_path":"/tmp/src","dest_path":"/tmp/dst","archived":true,"restored":false,"ts":1,"restored_ts":0}]}`},
		{.Overview, `{"pending_proposals":3,"total_pending":3,"paths":{"user_md":"/tmp/USER.md"}}`},
		{.Proposals, `{"proposals":[{"id":"p1","kind":"memory","summary":"Use rg","mem_text":"Use rg"}]}`},
		{.Rejections, `{"entries":[{"id":"r1","signature":"sig1","target_surface":"memory","summary":"Dismissed one"}]}`},
		{.Mods, `{"mods":[{"id":"m1","name":"Mod One","status":"loaded","hash":"h1"}]}`},
		{.Mem_Browse, `{"total":1,"has_more":false,"next_cursor":"","items":[{"id":"mem_1","version":1,"tier":"loaded","kind":"fact","preview":"Remember X","text":"Remember X"}]}`},
		{.Mem_Search, `{"note":"","hits":[{"id":"h1","kind":"memory","title":"Hit One","excerpt":"alpha excerpt"}]}`},
	}
	for rep in replies {
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, ids[rep.res], rep.data))
	}
	cc_pump()
	testing.expect(t, atlas_page.res[.Skills].loaded && len(atlas_page.skills) == 1 && atlas_page.skills[0].name == "alpha-skill" && len(atlas_page.native_skills) == 1 && atlas_page.native_skills[0].name == "beta-native", "skills decoded")
	testing.expect(t, atlas_page.res[.Instructions].loaded && atlas_page.instructions.global.exists, "instructions decoded")
	testing.expect(t, atlas_page.res[.Adoptions].loaded && len(atlas_page.adoptions) == 1, "adoptions decoded")
	testing.expect(t, atlas_page.res[.Overview].loaded && atlas_page.overview.pending_proposals == 3 && atlas_page.overview.paths.user_md == "/tmp/USER.md", "overview decoded")
	testing.expect(t, atlas_page.res[.Proposals].loaded && len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "p1", "proposals decoded")
	testing.expect(t, atlas_page.res[.Rejections].loaded && len(atlas_page.rejections) == 1 && atlas_page.rejections[0].id == "r1", "rejections decoded")
	testing.expect(t, atlas_page.res[.Mods].loaded && len(atlas_page.mods) == 1 && atlas_page.mods[0].id == "m1", "mods decoded")
	testing.expect(t, atlas_page.res[.Mem_Browse].loaded && len(atlas_page.mem_items) == 1 && atlas_page.mem_items[0].id == "mem_1", "browse decoded")
	testing.expect(t, atlas_page.mem_searched && len(atlas_page.mem_hits) == 1 && atlas_page.mem_hits[0].id == "h1", "search decoded")

	// 10th resource: Mem_Open late reply + error row preservation on Proposals + link-loss on Mods.
	atlas_memory_open_hit(0)
	open_id := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	testing.expect(t, open_id != "" && atlas_page.mem_open_id == "" && atlas_page.res[.Mem_Open].load.async.active, "memory_open pending")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"Full hit body"}}}}}}`, open_id))
	atlas_proposals_refresh()
	prop_err_id := strings.clone(atlas_page.res[.Proposals].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"proposals busy"}}}}`, prop_err_id))
	cc_pump()
	testing.expect(t, atlas_page.mem_open_id == "h1" && atlas_page.mem_open_body == "Full hit body", "memory_open applied")
	testing.expect(t, atlas_page.res[.Proposals].load.err == "proposals busy" && len(atlas_page.proposals) == 1, "proposals error kept rows")

	atlas_mods_refresh()
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.res[.Mods].load.async.active && atlas_page.res[.Mods].load.err == LOST_NOTE && len(atlas_page.mods) == 1, "mods link-loss kept rows")
	cc_check_invariants(t, "part-b-end")
}

// 3. Overview sync in-flight guard & error recovery without per-frame retry loops (Chat & Inbox).
@(test)
client_atlas_overview_sync_and_error_recovery :: proc(t: ^testing.T) {
	// (a) Chat tab: 4 sync frames send 1 overview, error stops retrying, force refresh recovers.
	env, alloc := cc_setup(t, tab = .Chat, with_home = true, home_inbox = false)
	context.allocator = alloc
	t0 := time.tick_now()
	for _ in 0 ..< 4 do atlas_page_sync()
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "atlas_page_sync must not block")
	testing.expect(t, !atlas_page.res[.Overview].loaded && atlas_page.res[.Overview].load.async.active && !atlas_page.res[.Overview].load.dirty, "in-flight guard")
	ids := cc_drain_ids(&env.fc.core, `"atlas_overview"`)
	testing.expect_value(t, len(ids), 1)
	if len(ids) == 1 {
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"temporary error"}}}}`, ids[0]))
		client_io(20)
		for _ in 0 ..< 3 do atlas_page_sync()
		testing.expect(t, !atlas_page.res[.Overview].loaded && atlas_page.res[.Overview].load.err == "temporary error", "initial error recorded")
		testing.expect_value(t, len(cc_drain_ids(&env.fc.core, `"atlas_overview"`)), 0)

		atlas_refresh_all(force = true)
		ids2 := cc_drain_ids(&env.fc.core, `"atlas_overview"`)
		testing.expect_value(t, len(ids2), 1)
		if len(ids2) == 1 {
			cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"pending_proposals":2,"total_pending":2}}}}}}`, ids2[0]))
			cc_pump()
			testing.expect(t, atlas_page.res[.Overview].loaded && atlas_page.overview.pending_proposals == 2, "force refresh recovered")
			testing.expect_value(t, len(cc_drain_ids(&env.fc.core, `"atlas_overview"`)), 0)
		}
	}

	// (b) Inbox tab: overview error does NOT block Inbox loaders; atlas_pending change retries once.
	atlas_page_cleanup()
	atlas_page = {tab = .Inbox, inbox_expanded = -1}
	hs := core.find_session(9001)
	if !testing.expect(t, hs != nil, "home session 9001 exists") do return
	core.session_panes_free(hs)
	append(&hs.tabs, core.Tab{id = 9011, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true, status = .Running})
	hs.active_tab = 9011
	core.session_panes_init(hs)
	state.atlas_pending = 0
	_ = cc_drain_ids(&env.fc.core, "")

	atlas_page_sync()
	ov1 := strings.clone(atlas_page.res[.Overview].load.async.req_id, context.temp_allocator)
	pr1 := strings.clone(atlas_page.res[.Proposals].load.async.req_id, context.temp_allocator)
	ru1 := strings.clone(atlas_page.res[.Rules].load.async.req_id, context.temp_allocator)
	mo1 := strings.clone(atlas_page.res[.Mods].load.async.req_id, context.temp_allocator)
	testing.expect(t, ov1 != "" && pr1 != "", "overview + proposals dispatched")
	_ = cc_drain_ids(&env.fc.core, "")

	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"overview failed"}}}}`, ov1))
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[]}}}}}}`, pr1))
	if ru1 != "" do cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[],"rules":[]}}}}}}`, ru1))
	if mo1 != "" do cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"mods":[]}}}}}}`, mo1))
	client_io(20)
	for _ in 0 ..< 3 do atlas_page_sync()
	testing.expect(t, !atlas_page.res[.Overview].loaded && atlas_page.res[.Overview].load.err == "overview failed", "overview failed without loop")
	testing.expect_value(t, len(cc_drain_ids(&env.fc.core, `"atlas_overview"`)), 0)

	state.atlas_pending = 2
	for _ in 0 ..< 3 do atlas_page_sync()
	testing.expect(t, atlas_page.res[.Overview].load.async.active && !atlas_page.res[.Overview].load.dirty, "overview retried once on atlas_pending")
	testing.expect(t, atlas_page.res[.Proposals].load.async.active, "Inbox refreshed despite prior overview error")
	ov_retry := cc_drain_ids(&env.fc.core, `"atlas_overview"`)
	testing.expect_value(t, len(ov_retry), 1)
	if len(ov_retry) == 1 {
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"still failed"}}}}`, ov_retry[0]))
		client_io(20)
		for _ in 0 ..< 3 do atlas_page_sync()
		testing.expect_value(t, len(cc_drain_ids(&env.fc.core, `"atlas_overview"`)), 0)
	}
	cc_check_invariants(t, "overview-sync-end")
}

// 4. Memory Search/Browse/Open_Hit supersede orders, stale-hit visibility, Forget disarming,
//    and preserve_pages multi-page staging + arena swap + page-2 error rollback.
@(test)
client_atlas_memory_supersede_browse_staging_and_open_hit :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t, tab = .Memory, mem_mode = .Search)
	context.allocator = alloc

	// (a) Search supersede in both reply orders (A-then-B and B-then-A).
	for b_first in ([2]bool{false, true}) {
		tf_set(&atlas_page.mem_field, b_first ? "query-a2" : "query-a")
		atlas_memory_do_search()
		id_a := strings.clone(atlas_page.res[.Mem_Search].load.async.req_id, context.temp_allocator)
		tf_set(&atlas_page.mem_field, b_first ? "query-b2" : "query-b")
		atlas_memory_do_search()
		id_b := strings.clone(atlas_page.res[.Mem_Search].load.async.req_id, context.temp_allocator)
		testing.expect(t, id_a != "" && id_b != "" && id_b != id_a && (id_a in client.abandoned), "search supersede abandoned A")
		rep_a := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-a","title":"A"}}]}}}}}`, id_a)
		rep_b := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-b","title":"B"}}]}}}}}`, id_b)
		if b_first {
			cc_send(t, &env.fc.core, rep_b); cc_pump()
			cc_send(t, &env.fc.core, rep_a); cc_pump()
		} else {
			cc_send(t, &env.fc.core, rep_a); cc_pump()
			testing.expect_value(t, len(atlas_page.mem_hits), 0)
			cc_send(t, &env.fc.core, rep_b); cc_pump()
		}
		testing.expect(t, len(atlas_page.mem_hits) == 1 && atlas_page.mem_hits[0].id == "hit-b", "B wins in both reply orders")
	}

	// (b) Search stale-hit visibility: same query keeps hits on load/err; new query hides on load/err.
	testing.expect(t, atlas_memory_search_hits_visible(), "query-b2 hits visible")
	atlas_memory_do_search(force = true)
	same_id := strings.clone(atlas_page.res[.Mem_Search].load.async.req_id, context.temp_allocator)
	testing.expect(t, atlas_page.res[.Mem_Search].load.async.active && atlas_memory_search_hits_visible(), "same-query refresh keeps hits visible")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"temporary"}}}}`, same_id))
	cc_pump()
	testing.expect(t, atlas_page.res[.Mem_Search].load.err == "temporary" && atlas_memory_search_hits_visible(), "same-query error keeps hits visible")

	tf_set(&atlas_page.mem_field, "query-c")
	atlas_memory_do_search()
	c_id := strings.clone(atlas_page.res[.Mem_Search].load.async.req_id, context.temp_allocator)
	testing.expect(t, !atlas_memory_search_hits_visible(), "new query hides stale hits while loading")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"search boom"}}}}`, c_id))
	cc_pump()
	testing.expect(t, atlas_page.res[.Mem_Search].load.err == "search boom" && !atlas_memory_search_hits_visible(), "new query error keeps stale hits hidden")
	atlas_memory_do_search(force = true)
	c2_id := strings.clone(atlas_page.res[.Mem_Search].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-1","title":"Hit 1"}},{{"id":"hit-2","title":"Hit 2"}}]}}}}}`, c2_id))
	cc_pump()
	testing.expect(t, atlas_memory_search_hits_visible() && len(atlas_page.mem_hits) == 2, "retry succeeds & reveals new hits")

	// (c) Open_Hit supersede + click-open-hit cancels loading + click-loading-hit cancels itself.
	atlas_memory_open_hit(0)
	o1 := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	atlas_memory_open_hit(1)
	o2 := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"body-2"}}}}}}`, o2)); cc_pump()
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"body-1"}}}}}}`, o1)); cc_pump()
	testing.expect(t, atlas_page.mem_open_id == "hit-2" && atlas_page.mem_open_body == "body-2", "late earlier open_hit dropped")

	atlas_memory_open_hit(0)
	oh1 := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"b1"}}}}}}`, oh1)); cc_pump()
	atlas_memory_open_hit(1)
	oh2 := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	testing.expect(t, atlas_page.res[.Mem_Open].load.async.active && atlas_page.mem_open_req_id == "hit-2", "hit-2 loading")
	atlas_memory_open_hit(0) // click currently-open hit-1 -> cancels hit-2, keeps hit-1
	testing.expect(t, !atlas_page.res[.Mem_Open].load.async.active && atlas_page.mem_open_id == "hit-1" && atlas_page.mem_open_body == "b1", "clicking open hit cancels peer load")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"late-b2"}}}}}}`, oh2)); cc_pump()
	testing.expect(t, atlas_page.mem_open_id == "hit-1" && atlas_page.mem_open_body == "b1", "cancelled peer late reply dropped")

	atlas_memory_open_hit(1)
	oh2c := strings.clone(atlas_page.res[.Mem_Open].load.async.req_id, context.temp_allocator)
	atlas_memory_open_hit(1) // clicking loading hit cancels it
	testing.expect(t, !atlas_page.res[.Mem_Open].load.async.active && atlas_page.mem_open_req_id == "", "clicking loading hit cancels it")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"cancelled-b2"}}}}}}`, oh2c)); cc_pump()
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")

	// (d) Browse load-more vs reset supersede (both orders) + Forget disarming.
	atlas_page.mem_mode = .Browse
	mem_item :: proc(id: string, ver: int) -> string {
		return fmt.tprintf(`{{"id":"%s","version":%d,"tier":"loaded","kind":"fact","preview":"%s v%d","text":"%s v%d"}}`, id, ver, id, ver, id, ver)
	}
	send_browse :: proc(t: ^testing.T, sock: ^cw.Sock_Transport, id: string, total: int, more: bool, cursor: string, items: ..string) {
		cc_send(t, sock, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":%d,"has_more":%v,"next_cursor":"%s","items":[%s]}}}}}}`, id, total, more, cursor, strings.join(items, ",", context.temp_allocator)))
		cc_pump()
	}

	atlas_memory_browse_refresh(reset = true)
	send_browse(t, &env.fc.core, strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator), 4, true, "c1", mem_item("m1", 1), mem_item("m2", 1))
	for reset_first in ([2]bool{true, false}) {
		atlas_memory_browse_refresh(reset = false)
		id_more := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
		atlas_memory_browse_refresh(reset = true)
		id_rst := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
		if reset_first do atlas_page.mem_forget_confirm_id = strings.clone("m1")
		if reset_first {
			send_browse(t, &env.fc.core, id_rst, 2, true, "c2", mem_item("m10", 1))
			testing.expect_value(t, atlas_page.mem_forget_confirm_id, "")
			send_browse(t, &env.fc.core, id_more, 4, false, "", mem_item("m3", 1), mem_item("m4", 1))
			testing.expect(t, len(atlas_page.mem_items) == 1 && atlas_page.mem_items[0].id == "m10", "reset wins over late load-more")
		} else {
			send_browse(t, &env.fc.core, id_more, 2, false, "", mem_item("m99", 1))
			send_browse(t, &env.fc.core, id_rst, 3, true, "c1", mem_item("m1", 1), mem_item("m2", 1))
			testing.expect(t, len(atlas_page.mem_items) == 2 && atlas_page.mem_items[0].id == "m1" && atlas_page.mem_items[1].id == "m2", "reset wins when stale load-more arrived first")
		}
	}

	// (e) preserve_pages staging: 3 items across 2 pages -> dirty coalesced preserve_pages never
	//     shrinks visible list or clamps scroll mid-chain, swaps arena cleanly, supports Load More
	//     after swap, and preserves v3 rows on page-2 error.
	atlas_memory_browse_refresh(reset = false)
	send_browse(t, &env.fc.core, strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator), 3, false, "", mem_item("m3", 1))
	testing.expect_value(t, len(atlas_page.mem_items), 3)

	atlas_page.mem_view_h = ATLAS_MEM_ROW_H * 2
	_, _, saved_scroll := core.files_visible(len(atlas_page.mem_rows), ATLAS_MEM_ROW_H * 2, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	atlas_page.mem_scroll = saved_scroll

	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	c1_p1 := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	testing.expect(t, atlas_page.res[.Mem_Browse].load.dirty, "second preserve refresh coalesced")

	send_browse(t, &env.fc.core, c1_p1, 3, true, "c1", mem_item("m1", 2))
	_, _, sc1 := core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	testing.expect(t, len(atlas_page.mem_items) == 3 && sc1 == saved_scroll, "visible list & scroll preserved on dirty chain p1")

	c2_p1 := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
	testing.expect(t, c2_p1 != "" && c2_p1 != c1_p1, "follow-up preserve chain p1 dispatched")
	send_browse(t, &env.fc.core, c2_p1, 3, true, "c2", mem_item("m1", 3))
	_, _, sc2 := core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	testing.expect(t, len(atlas_page.mem_items) == 3 && atlas_page.mem_items[0].version == 1 && sc2 == saved_scroll, "mid-chain stays staged")

	c2_p2 := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
	testing.expect(t, c2_p2 != "" && c2_p2 != c2_p1, "follow-up preserve chain p2 dispatched")
	// Include duplicate m1 to also verify dedup across staged pages.
	send_browse(t, &env.fc.core, c2_p2, 4, true, "c3", mem_item("m1", 3), mem_item("m2", 3), mem_item("m3", 3))
	testing.expect(t, len(atlas_page.mem_items) == 3 && atlas_page.mem_items[0].version == 3 && atlas_page.mem_items[2].id == "m3" && atlas_page.mem_scroll == saved_scroll, "staged swap committed cleanly")

	// Load More after staged swap uses swapped arena cleanly.
	atlas_memory_browse_refresh(reset = false)
	send_browse(t, &env.fc.core, strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator), 4, false, "", mem_item("m4", 3))
	testing.expect_value(t, len(atlas_page.mem_items), 4)

	// Page-2 error preserves all 4 v3 items and surfaces error.
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	send_browse(t, &env.fc.core, strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator), 4, true, "ce1", mem_item("m1", 4))
	err_p2 := strings.clone(atlas_page.res[.Mem_Browse].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"page 2 boom"}}}}`, err_p2))
	cc_pump()
	testing.expect(t, atlas_page.res[.Mem_Browse].load.err == "page 2 boom" && len(atlas_page.mem_items) == 4 && atlas_page.mem_items[0].version == 3, "page-2 error keeps v3 rows")
	cc_check_invariants(t, "memory-end")
}

// 5. Declarative mutation guards: in-flight double-click dedup, stale pre-mutation refresh protection,
//    and failed-mutation unlock across Policies, Skills, Instructions, Proposals, Weekly_Learned, Mods.
@(test)
client_atlas_mutation_dedup_stale_refresh_and_refusal :: proc(t: ^testing.T) {
	env, alloc := cc_setup(t, tab = .Skills_Rules)
	context.allocator = alloc

	// Seed 1 policy, 1 skill (dirty assets), 1 instruction harness, 2 proposals, 1 weekly_learned, 1 mod.
	pa := atlas_res_reset_arena(.Policies)
	atlas_page.policies = make([dynamic]core.Atlas_Wire_Policy, 0, 1, pa)
	append(&atlas_page.policies, core.Atlas_Wire_Policy{id = strings.clone("pol1", pa), kind = strings.clone(core.POLICY_KIND_ERROR_STREAK, pa), enabled = true, threshold = 3})
	atlas_page.res[.Policies].loaded = true

	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 1, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{name = strings.clone("sk1", sa), status = strings.clone("active", sa), assets = {has_assets = true, dirty = true}})
	atlas_page.res[.Skills].loaded = true

	ia := atlas_res_reset_arena(.Instructions)
	atlas_page.res[.Instructions].loaded = true
	atlas_page.instructions.harnesses.pi = core.Atlas_Wire_Harness_Instructions{mode = strings.clone("inherit", ia)}

	drain_res :: proc(t: ^testing.T, sock: ^cw.Sock_Transport, res: Atlas_Resource, reply_data: string) {
		for atlas_page.res[res].load.async.req_id != "" {
			rid := strings.clone(atlas_page.res[res].load.async.req_id, context.temp_allocator)
			cc_send(t, sock, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, rid, reply_data))
			cc_pump()
		}
		_ = cc_drain_ids(sock, "")
	}

	// Table of 3 in-place mutations with dedup + stale-refresh protection:
	Mut_Spec :: struct {
		name:       string,
		hit:        Hit_Atlas,
		cmd_needle: string,
		res:        Atlas_Resource,
		mut_reply:  string,
		stale_data: string,
		fresh_data: string,
		refresh:    proc(),
		verify:     proc() -> bool,
	}
	specs := [?]Mut_Spec{
		{
			name       = "Policy_Toggle",
			hit        = {what = .Policy_Toggle, idx = 0},
			cmd_needle = `"policy_set"`,
			res        = .Policies,
			mut_reply  = `{"policy":{"id":"pol1","enabled":true}}`,
			stale_data = `{"policies":[{"id":"pol1","kind":"error_streak_redirect","enabled":false,"threshold":3}]}`,
			fresh_data = `{"policies":[{"id":"pol1","kind":"error_streak_redirect","enabled":true,"threshold":3}]}`,
			refresh    = proc() {atlas_policies_refresh()},
			verify     = proc() -> bool {return atlas_page.policies[0].enabled},
		},
		{
			name       = "Skill_Trust_Assets",
			hit        = {what = .Skill_Trust_Assets, idx = 0},
			cmd_needle = `"skill_trust_assets"`,
			res        = .Skills,
			mut_reply  = `{}`,
			stale_data = `{"deckhand_skills":[{"name":"sk1","status":"active","assets":{"has_assets":true,"dirty":true,"trusted":false}}],"native_skills":[]}`,
			fresh_data = `{"deckhand_skills":[{"name":"sk1","status":"active","assets":{"has_assets":true,"dirty":false,"trusted":true}}],"native_skills":[]}`,
			refresh    = proc() {atlas_skills_refresh()},
			verify     = proc() -> bool {return !atlas_page.skills[0].assets.dirty && atlas_page.skills[0].assets.trusted},
		},
		{
			name       = "Inst_Set_Mode",
			hit        = {what = .Inst_Set_Mode, idx = 1},
			cmd_needle = `"instructions_set"`,
			res        = .Instructions,
			mut_reply  = `{}`,
			stale_data = `{"global":{},"harnesses":{"pi":{"mode":"inherit"}}}`,
			fresh_data = `{"global":{},"harnesses":{"pi":{"mode":"append"}}}`,
			refresh    = proc() {atlas_instructions_refresh()},
			verify     = proc() -> bool {return atlas_page.instructions.harnesses.pi.mode == "append"},
		},
	}

	for sp in specs {
		drain_res(t, &env.fc.core, sp.res, sp.stale_data)
		// Gap (a): double-click sends only 1 command while mutating.
		atlas_page_click(sp.hit)
		ids1 := cc_drain_ids(&env.fc.core, sp.cmd_needle)
		testing.expectf(t, len(ids1) == 1, "%s: first click sends 1 cmd", sp.name)
		atlas_page_click(sp.hit)
		testing.expectf(t, len(cc_drain_ids(&env.fc.core, sp.cmd_needle)) == 0, "%s: second click deduped while mutating", sp.name)
		// Complete first mutation & drain refresh back to pre-mutation state for Gap (b).
		if len(ids1) == 1 {
			cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, ids1[0], sp.mut_reply))
			cc_pump()
		}
		drain_res(t, &env.fc.core, sp.res, sp.stale_data)

		// Gap (b): start stale refresh before mutating; stale reply must NOT revert in-place update!
		sp.refresh()
		id_stale := strings.clone(atlas_page.res[sp.res].load.async.req_id, context.temp_allocator)
		_ = cc_drain_ids(&env.fc.core, "")
		next_id := fmt.tprintf("w%d", client.next + 1)
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, next_id, sp.mut_reply))
		atlas_page_click(sp.hit)
		cc_pump()
		testing.expectf(t, sp.verify(), "%s: in-place mutation applied", sp.name)

		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, id_stale, sp.stale_data))
		cc_pump()
		testing.expectf(t, sp.verify(), "%s: stale pre-mutation refresh did not revert state", sp.name)
		id_fresh := strings.clone(atlas_page.res[sp.res].load.async.req_id, context.temp_allocator)
		testing.expectf(t, id_fresh != "" && id_fresh != id_stale, "%s: follow-up refresh dispatched", sp.name)
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":%s}}}}`, id_fresh, sp.fresh_data))
		cc_pump()
		testing.expectf(t, sp.verify() && !atlas_page.res[sp.res].load.async.active, "%s: fresh refresh applied", sp.name)
	}

	// Proposal_Approve: in-place removal + stale Proposal_List does not resurrect p1.
	atlas_page.tab = .Inbox
	pra := atlas_prop_reset_arena()
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = strings.clone("p1", pra), kind = strings.clone("memory", pra), summary = strings.clone("One", pra)})
	append(&atlas_page.proposals, core.Atlas_Wire_Proposal{id = strings.clone("p2", pra), kind = strings.clone("memory", pra), summary = strings.clone("Two", pra)})
	atlas_page.res[.Proposals].loaded = true
	atlas_proposals_refresh()
	pr_stale := strings.clone(atlas_page.res[.Proposals].load.async.req_id, context.temp_allocator)
	next_pr := fmt.tprintf("w%d", client.next + 1)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, next_pr))
	atlas_page_click(atlas_proposal_hit(.Proposal_Approve, 0))
	cc_pump()
	testing.expect(t, len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "p2", "p1 removed in place")
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[{{"id":"p1","kind":"memory","summary":"One"}},{{"id":"p2","kind":"memory","summary":"Two"}}]}}}}}}`, pr_stale))
	cc_pump()
	testing.expect(t, len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "p2", "stale proposal_list did not resurrect p1")

	// Failed Weekly_Learned_Undo + retry + hold-until-overview-lands + failed Mod_Approve unlock.
	atlas_page_cleanup()
	atlas_page = {tab = .Inbox, inbox_expanded = -1}
	_ = cc_drain_ids(&env.fc.core, "")
	oa := atlas_res_reset_arena(.Overview)
	wl := make([]core.Atlas_Wire_Weekly_Learned, 1, oa)
	wl[0] = core.Atlas_Wire_Weekly_Learned{text = strings.clone("Learned X", oa), change_id = 42}
	atlas_page.overview = core.Atlas_Wire_Overview{weekly_learned = wl}
	atlas_page.res[.Overview].loaded = true
	ma := atlas_res_reset_arena(.Mods)
	mods := make([dynamic]core.Atlas_Wire_Mod, 0, 1, ma)
	append(&mods, core.Atlas_Wire_Mod{id = strings.clone("m1", ma), name = strings.clone("Mod 1", ma), status = strings.clone("pending_approval", ma), hash = strings.clone("h1", ma)})
	atlas_page.mods = mods[:]
	atlas_page.res[.Mods].loaded = true

	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	fail_undo := cc_read_id(&env.fc.core, `"ledger_undo"`)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"cannot undo"}}}}`, fail_undo))
	cc_pump()
	testing.expect(t, !atlas_weekly_mutating("", 42) && len(atlas_page.overview.weekly_learned) == 0, "refused undo unlocked & cleared weekly rows")
	refused_ov := strings.clone(atlas_page.res[.Overview].load.async.req_id, context.temp_allocator)
	testing.expect(t, refused_ov != "", "refusal triggered overview refresh")
	_ = cc_drain_ids(&env.fc.core, "")
	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	testing.expect_value(t, len(cc_drain_ids(&env.fc.core, `"ledger_undo"`)), 0)

	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"weekly_learned":[{{"text":"Learned X","change_id":42}}]}}}}}}`, refused_ov))
	cc_pump()
	testing.expect(t, len(atlas_page.overview.weekly_learned) == 1 && atlas_page.overview.weekly_learned[0].change_id == 42, "fresh overview restored row")
	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	testing.expect(t, atlas_weekly_mutating("", 42), "weekly row mutating while in flight")
	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	retry_ids := cc_drain_ids(&env.fc.core, `"ledger_undo"`)
	testing.expect_value(t, len(retry_ids), 1)
	if len(retry_ids) == 1 {
		cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, retry_ids[0]))
		cc_pump()
	}
	testing.expect(t, atlas_page.res[.Overview].load.async.active && atlas_weekly_mutating("", 42) && len(atlas_page.overview.weekly_learned) == 0, "success holds mutating until overview lands")
	ok_ov := strings.clone(atlas_page.res[.Overview].load.async.req_id, context.temp_allocator)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"weekly_learned":[]}}}}}}`, ok_ov))
	cc_pump()
	testing.expect(t, !atlas_weekly_mutating("", 42) && len(atlas_page.ops) == 0, "mutating cleared once overview landed")

	// Failed Mod_Approve never leaves mod row disabled.
	fail_mod := fmt.tprintf("w%d", client.next + 1)
	cc_send(t, &env.fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"mod changed"}}}}`, fail_mod))
	atlas_page_click({what = .Mod_Approve, idx = 0})
	cc_pump()
	testing.expect(t, !atlas_mod_mutating(atlas_page.mods[0].id), "failed mod approve did not disable row")
	cc_check_invariants(t, "mutations-end")
}
