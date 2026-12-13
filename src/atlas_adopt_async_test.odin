package main

// Separate-core verification for Atlas adoption previews/confirms, trust-all, adoption restore (#553),
// Atlas_Async_Op unification (#556), archived/remove flows, and skill scope picker properties.
//
// Structured around:
//   1. Pure read-only structural invariants (aaa_check_invariants) checked after every step
//   2. Bounded-exhaustive state-machine explorer (depth 3) + naive reference twin + sometimes witnesses
//   3. Exhaustive 8x4 failure matrix, 3x3 nav matrix, and 4-kind skill archive/remove table
//   4. Metamorphic scale/order/filter properties and minimal shrunk CAS/confirm-lock/symlink regressions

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
import sapp "../vendor/sokol-odin/sokol/app"

// ---- Composable LIFO fixture & wire helpers (aaa_* file-private) ----

@(private = "file")
AAA_Env :: struct {
	t:            ^testing.T,
	sock_win:     cw.Sock_Transport,
	sock_core:    cw.Sock_Transport,
	has_sock:     bool,
	has_home:     bool,
	saved_client: Client,
	saved_atlas:  Atlas_Page_State,
	saved_redraw: bool,
	saved_toast:  type_of(toast),
	saved_state:  core.State,
}

@(private = "file")
aaa_setup :: proc(t: ^testing.T, with_home := false) -> ^AAA_Env {
	// Register temp_allocator cleanup FIRST so it runs LAST in LIFO teardown.
	testing.cleanup(t, proc(_: rawptr) {free_all(context.temp_allocator)}, nil)
	heap := runtime.heap_allocator()
	env := new(AAA_Env, heap)
	env.t, env.saved_client, env.saved_atlas, env.saved_redraw, env.saved_toast, env.saved_state =
		t, client, atlas_page, app.redraw, toast, state^
	toast = {}
	client = {
		attached       = true,
		main           = sync.current_thread_id(),
		results        = make(map[string]core.Result, heap),
		abandoned      = make(map[string]bool, heap),
		tab_facts_sent = make(map[u64]string, heap),
	}
	fds: [2]posix.FD
	if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK, "socketpair") {
		aaa_teardown(env)
		return nil
	}
	cw.sock_open(&env.sock_win, fds[0])
	cw.sock_open(&env.sock_core, fds[1])
	env.has_sock = true
	client.sock = &env.sock_win
	if with_home {
		state^ = {home = 1, current_session = 1, home_open = true}
		hs := core.Open_Session{id = 1, home = true, active_tab = 2}
		append(&hs.tabs, core.Tab{id = 2, kind = core.Atlas_View_Tab{view = .Skills_Rules}})
		core.session_panes_init(&hs)
		append(&state.open_sessions, hs)
		env.has_home = true
	}
	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	testing.cleanup(t, proc(raw: rawptr) {aaa_teardown((^AAA_Env)(raw))}, env)
	aaa_check_invariants(t, "setup")
	return env
}

@(private = "file")
aaa_teardown :: proc(env: ^AAA_Env) {
	heap := runtime.heap_allocator()
	context.allocator = heap
	aaa_check_invariants(env.t, "teardown")
	picker_close()
	atlas_page_cleanup()
	toast_clear()
	core.scope_canonical_project_cache_reset()
	if env.has_sock {
		cw.sock_destroy(&env.sock_win)
		cw.sock_destroy(&env.sock_core)
		env.has_sock = false
	}
	delete(client.focus_wait, heap)
	for k, r in client.results {core.result_free(r); delete(k, heap)}
	delete(client.results)
	for k in client.abandoned do delete(k, heap)
	delete(client.abandoned)
	for k in client.pending do delete(k, heap)
	delete(client.pending)
	for _, v in client.tab_facts_sent do delete(v, heap)
	delete(client.tab_facts_sent)
	delete(client.facts_sent, heap)
	if env.has_home && len(state.open_sessions) > 0 {
		core.session_panes_free(&state.open_sessions[0])
		delete(state.open_sessions[0].tabs)
		delete(state.open_sessions)
	}
	toast, client, atlas_page, app.redraw, state^ = env.saved_toast, env.saved_client, env.saved_atlas, env.saved_redraw, env.saved_state
	free(env, heap)
}

@(private = "file")
aaa_reset_step :: proc(env: ^AAA_Env) {
	heap := runtime.heap_allocator()
	picker_close()
	atlas_page_cleanup()
	toast_clear()
	client.lost = false
	for k, r in client.results {core.result_free(r); delete(k, heap)}
	clear(&client.results)
	for k in client.abandoned do delete(k, heap)
	clear(&client.abandoned)
	_ = aaa_drain(env, "")
	atlas_page.tab = .Skills_Rules
}

// ---- Pure read-only structural invariant checker (Rule 1) ----

@(private = "file")
aaa_check_invariants :: proc(t: ^testing.T, stage: string) {
	SINGLE_FLIGHT :: bit_set[Atlas_Op_Kind]{
		.Inst_Adopt_Preview, .Skill_Adopt_Preview, .Skills_Adopt_All_Preview,
		.Inst_Adopt_Confirm, .Skill_Adopt_Confirm, .Skills_Adopt_All_Confirm,
		.Skills_Trust_All, .Skill_Scope,
	}
	seen := bit_set[Atlas_Op_Kind]{}
	for op in atlas_page.ops {
		if op.await_res != {} {
			testing.expectf(t, !op.async.active, "%s: await_res op %v active", stage, op.kind)
		} else {
			testing.expectf(t, op.async.active && op.async.req_id != "", "%s: op %v missing req_id", stage, op.kind)
			testing.expectf(t, op.async.req_id not_in client.abandoned, "%s: active op %v abandoned", stage, op.kind)
		}
		if op.kind in SINGLE_FLIGHT {
			testing.expectf(t, op.kind not_in seen, "%s: duplicate %v", stage, op.kind)
			seen += {op.kind}
		}
	}
	testing.expectf(t, !(.Skill_Adopt_Preview in seen && .Skills_Adopt_All_Preview in seen), "%s: single+bulk preview overlap", stage)

	// #553 Adoption restore dual-owner integrity & independent heap buffers.
	req := &atlas_page.adopt_restore_req
	testing.expectf(t, atlas_page.adopt_restore_async.active == (req.item.id != ""), "%s: restore active/req mismatch", stage)
	if atlas_page.adopt_restore_async.active {
		testing.expectf(t, atlas_page.adopt_restore_async.req_id != "" && atlas_page.adopt_restore_async.req_id not_in client.abandoned, "%s: restore req_id bad", stage)
		if d, ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore); ok {
			if len(d.id) > 0 && len(req.item.id) > 0 do testing.expectf(t, raw_data(d.id) != raw_data(req.item.id), "%s: restore id alias", stage)
			if len(d.source_path) > 0 && len(req.item.source_path) > 0 do testing.expectf(t, raw_data(d.source_path) != raw_data(req.item.source_path), "%s: restore src alias", stage)
			if len(d.dest_path) > 0 && len(req.item.dest_path) > 0 do testing.expectf(t, raw_data(d.dest_path) != raw_data(req.item.dest_path), "%s: restore dst alias", stage)
		}
	}

	// Skill scope picker & confirm-lock invariants.
	if atlas_page.skill_picker.mode == .Adopt_Single {
		_, is_adopt := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
		testing.expectf(t, is_adopt, "%s: Adopt_Single picker without drawer", stage)
	}
	if atlas_page.skill_picker.mode != .None {
		testing.expectf(t, picker_is(.Skill_Scope) && !atlas_op_in_flight(.Skill_Adopt_Confirm) && !atlas_op_in_flight(.Skill_Scope), "%s: skill_picker desynced or open during confirm/scope", stage)
	}
	if picker_is(.Skill_Scope) {
		ids := make(map[string]bool, len(picker.options), context.temp_allocator)
		checked := 0
		for opt in picker.options {
			testing.expectf(t, opt.id != "" && !ids[opt.id], "%s: duplicate/empty picker id %q", stage, opt.id)
			ids[opt.id] = true
			if opt.checked do checked += 1
		}
		testing.expectf(t, checked == picker_checked_count(), "%s: picker_checked_count mismatch", stage)
	}
}

@(private = "file")
aaa_cmd :: proc(env: ^AAA_Env, want_type: string) -> (id, payload: string) {
	needle := fmt.tprintf(`"%s"`, want_type)
	for _ in 0 ..< 16 {
		cw.sock_wait(&env.sock_core, 20)
		f, err := cw.sock_recv(&env.sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if !strings.contains(text, needle) do continue
		if idx := strings.index(text, `"id":"`); idx >= 0 {
			rest := text[idx + 6:]
			if end := strings.index_byte(rest, '"'); end > 0 do return strings.clone(rest[:end], context.temp_allocator), strings.clone(text, context.temp_allocator)
		}
	}
	return "", ""
}

@(private = "file")
aaa_drain :: proc(env: ^AAA_Env, filter: string) -> []string {
	ids := make([dynamic]string, 0, 4, context.temp_allocator)
	for _ in 0 ..< 64 {
		f, err := cw.sock_recv(&env.sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if filter != "" && !strings.contains(text, filter) do continue
		if idx := strings.index(text, `"id":"`); idx >= 0 {
			rest := text[idx + 6:]
			if end := strings.index_byte(rest, '"'); end > 0 do append(&ids, strings.clone(rest[:end], context.temp_allocator))
		}
	}
	return ids[:]
}

@(private = "file")
aaa_reply :: proc(env: ^AAA_Env, id, result_fields: string, stage := "reply") {
	payload := fmt.tprintf(`{{"type":"result","id":"%s","result":{{%s}}}}`, id, result_fields)
	testing.expect_value(env.t, cw.sock_send(&env.sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(&env.sock_core)
	client_io(20)
	_ = atlas_page_tick()
	aaa_check_invariants(env.t, stage)
}

@(private = "file")
aaa_clear_loads :: proc(env: ^AAA_Env) {
	_ = aaa_drain(env, "")
	for res in Atlas_Resource do atlas_load_clear(&atlas_page.res[res].load, abandon = false)
}

// ---- Test 1: Bounded-exhaustive state-machine explorer (depth 3) + reference twin (#553, #556) ----

@(test)
atlas_adopt_state_machine_explorer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := aaa_setup(t, with_home = true)
	if env == nil do return

	// Small-scope exhaustive search: all 7^3 = 343 transition sequences over single/bulk skill
	// adopt preview, confirm, Esc cancel, ok reply, error reply, timeout, and late stale reply,
	// compared step-by-step against a naive reference twin.
	Action :: enum {Skill_Preview, Bulk_Preview, Confirm, Cancel_Esc, Reply_Ok, Reply_Err, Timeout}
	Drawer_Kind :: enum {None, Skill, Bulk}
	Op_Kind :: enum {None, Skill_Preview, Bulk_Preview, Skill_Confirm, Bulk_Confirm}
	Twin :: struct {
		drawer:       Drawer_Kind,
		op:           Op_Kind,
		req_id:       string,
		abandoned_id: string,
	}
	Witness :: enum {
		Skill_Supersedes_Bulk,
		Bulk_Supersedes_Skill,
		Bulk_Dedup,
		Cancel_Drops_Preview_And_Late,
		Confirm_Survives_Esc_And_Preview,
		Confirm_Err_Keeps_Drawer,
		Confirm_Ok_Clears_And_Refreshes,
		Confirm_Timeout_Clears_Bg,
	}
	hit: bit_set[Witness]

	esc_ev := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	sync_twin :: proc(t: ^testing.T, tw: Twin, stage: string) {
		aaa_check_invariants(t, stage)
		real_drawer: Drawer_Kind = .None
		#partial switch _ in atlas_page.drawer {
		case Atlas_Drawer_Skill_Adopt:      real_drawer = .Skill
		case Atlas_Drawer_Skills_Adopt_All: real_drawer = .Bulk
		}
		testing.expectf(t, real_drawer == tw.drawer, "%s: drawer real=%v twin=%v", stage, real_drawer, tw.drawer)
		real_op: Op_Kind = .None
		if atlas_op_in_flight(.Skill_Adopt_Preview) do real_op = .Skill_Preview
		else if atlas_op_in_flight(.Skills_Adopt_All_Preview) do real_op = .Bulk_Preview
		else if atlas_op_in_flight(.Skill_Adopt_Confirm) do real_op = .Skill_Confirm
		else if atlas_op_in_flight(.Skills_Adopt_All_Confirm) do real_op = .Bulk_Confirm
		testing.expectf(t, real_op == tw.op, "%s: op real=%v twin=%v", stage, real_op, tw.op)
		testing.expectf(t, len(atlas_page.ops) == (tw.op == .None ? 0 : 1), "%s: ops len=%d twin=%v", stage, len(atlas_page.ops), tw.op)
		if tw.op != .None {
			testing.expectf(t, atlas_page.ops[0].async.req_id == tw.req_id, "%s: req_id real=%q twin=%q", stage, atlas_page.ops[0].async.req_id, tw.req_id)
		}
		if tw.abandoned_id != "" {
			testing.expectf(t, tw.abandoned_id in client.abandoned, "%s: expected %q abandoned", stage, tw.abandoned_id)
		}
	}

	N_ACT :: len(Action)
	run_step :: proc(t: ^testing.T, env: ^AAA_Env, tw: ^Twin, act: Action, stage: string, esc_ev: ^sapp.Event, hit: ^bit_set[Witness]) {
		switch act {
		case .Skill_Preview:
			prev := tw.op
			old_id := tw.req_id
			atlas_skill_adopt_preview("/tmp/home/.agents/skills/tdd")
			if prev == .Skill_Confirm || prev == .Bulk_Confirm {
				hit^ += {.Confirm_Survives_Esc_And_Preview}
			} else {
				if prev == .Bulk_Preview {tw.abandoned_id = old_id; hit^ += {.Skill_Supersedes_Bulk}}
				if prev == .Skill_Preview do tw.abandoned_id = old_id
				if tw.drawer == .Bulk do tw.drawer = .None
				tw.op = .Skill_Preview
				tw.req_id = strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
			}
		case .Bulk_Preview:
			prev := tw.op
			old_id := tw.req_id
			atlas_skills_adopt_all_preview()
			if prev == .Skill_Confirm || prev == .Bulk_Confirm {
				hit^ += {.Confirm_Survives_Esc_And_Preview}
			} else if prev == .Bulk_Preview {
				hit^ += {.Bulk_Dedup}
			} else {
				if prev == .Skill_Preview {tw.abandoned_id = old_id; hit^ += {.Bulk_Supersedes_Skill}}
				if tw.drawer == .Skill do tw.drawer = .None
				tw.op = .Bulk_Preview
				tw.req_id = strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
			}
		case .Confirm:
			if tw.op == .None && tw.drawer != .None {
				if tw.drawer == .Skill {
					atlas_page_click({what = .Native_Skill_Adopt_Confirm})
					tw.req_id = strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
					atlas_page_click({what = .Native_Skill_Adopt_Confirm}) // dedup must keep exact req_id
					tw.op = .Skill_Confirm
				} else {
					atlas_skills_adopt_all_confirm()
					tw.req_id = strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
					atlas_skills_adopt_all_confirm() // dedup must keep exact req_id
					tw.op = .Bulk_Confirm
				}
			} else if tw.drawer == .Skill {
				atlas_page_click({what = .Native_Skill_Adopt_Confirm})
			} else if tw.drawer == .Bulk {
				atlas_skills_adopt_all_confirm()
			}
		case .Cancel_Esc:
			_ = atlas_page_event(esc_ev)
			if tw.op == .Skill_Confirm || tw.op == .Bulk_Confirm {
				hit^ += {.Confirm_Survives_Esc_And_Preview}
			} else if tw.drawer != .None {
				if (tw.drawer == .Skill && tw.op == .Skill_Preview) || (tw.drawer == .Bulk && tw.op == .Bulk_Preview) {
					tw.abandoned_id = tw.req_id
					tw.op, tw.req_id = .None, ""
					// Late reply to the cancelled preview must NOT reopen drawer.
					aaa_reply(env, tw.abandoned_id, `"ok":true,"data":{"dry_run":true,"source_path":"/tmp/x","slug":"x","digest":"d","count":1,"can_archive":true}`, stage)
					tw.abandoned_id = ""
					hit^ += {.Cancel_Drops_Preview_And_Late}
				}
				tw.drawer = .None
			}
		case .Reply_Ok:
			if tw.op != .None {
				switch tw.op {
				case .Skill_Preview:
					aaa_reply(env, tw.req_id, `"ok":true,"data":{"dry_run":true,"source_path":"/tmp/home/.agents/skills/tdd","slug":"tdd","digest":"sk1","file_count":1,"can_archive":true}`, stage)
					tw.drawer = .Skill
				case .Bulk_Preview:
					aaa_reply(env, tw.req_id, `"ok":true,"data":{"dry_run":true,"count":3,"digest":"bk1","skipped":[{"name":"dup"}]}`, stage)
					tw.drawer = .Bulk
				case .Skill_Confirm:
					aaa_reply(env, tw.req_id, `"ok":true,"data":{"dry_run":false,"adopt_id":"a1","slug":"tdd"}`, stage)
					testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh")
					tw.drawer = .None
					hit^ += {.Confirm_Ok_Clears_And_Refreshes}
				case .Bulk_Confirm:
					aaa_reply(env, tw.req_id, `"ok":true,"data":{"dry_run":false,"adopted_count":3,"failed":[]}`, stage)
					testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh")
					tw.drawer = .None
					hit^ += {.Confirm_Ok_Clears_And_Refreshes}
				case .None:
				}
				tw.op, tw.req_id = .None, ""
				aaa_clear_loads(env)
			}
		case .Reply_Err:
			if tw.op != .None {
				was_confirm := tw.op == .Skill_Confirm || tw.op == .Bulk_Confirm
				aaa_reply(env, tw.req_id, `"ok":false,"error":"expected_digest mismatch"`, stage)
				testing.expect(t, toast.err && toast.text == "expected_digest mismatch", toast.text)
				if was_confirm do hit^ += {.Confirm_Err_Keeps_Drawer}
				tw.op, tw.req_id = .None, ""
			}
		case .Timeout:
			if tw.op != .None {
				was_confirm := tw.op == .Skill_Confirm || tw.op == .Bulk_Confirm
				atlas_page.ops[0].async.sent_at = time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))
				_ = atlas_page_tick()
				tw.abandoned_id = tw.req_id
				tw.op, tw.req_id = .None, ""
				if was_confirm {
					tw.drawer = .None
					testing.expect(t, !toast.err && toast.text == "Still running in the background — refreshing", toast.text)
					hit^ += {.Confirm_Timeout_Clears_Bg}
				}
				aaa_clear_loads(env)
			}
		}
		sync_twin(t, tw^, stage)
	}

	// Exhaustive depth-3 from empty (343 sequences) + depth-2 from pre-armed Skill & Bulk drawers (98 sequences) = 441 traces.
	for seq in 0 ..< N_ACT * N_ACT * N_ACT {
		aaa_reset_step(env)
		tw: Twin
		steps := [3]Action{Action(seq % N_ACT), Action((seq / N_ACT) % N_ACT), Action((seq / (N_ACT * N_ACT)) % N_ACT)}
		for act, d in steps {
			run_step(t, env, &tw, act, fmt.tprintf("empty seq=%d d=%d act=%v", seq, d, act), &esc_ev, &hit)
		}
	}
	for init_drawer in ([2]Drawer_Kind{.Skill, .Bulk}) {
		for seq in 0 ..< N_ACT * N_ACT {
			aaa_reset_step(env)
			heap := runtime.heap_allocator()
			if init_drawer == .Skill {
				atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
					source_path = strings.clone("/tmp/home/.agents/skills/tdd", heap),
					slug        = strings.clone("tdd", heap),
					digest      = strings.clone("sk1", heap),
					can_archive = true, archive_source = true,
				})
			} else {
				atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{count = 3, digest = strings.clone("bk1", heap)})
			}
			tw := Twin{drawer = init_drawer}
			steps := [2]Action{Action(seq % N_ACT), Action((seq / N_ACT) % N_ACT)}
			for act, d in steps {
				run_step(t, env, &tw, act, fmt.tprintf("armed=%v seq=%d d=%d act=%v", init_drawer, seq, d, act), &esc_ev, &hit)
			}
		}
	}

	// Real socketpair instruction supersede + stale reply drop + confirm.
	aaa_reset_step(env)
	t0 := time.tick_now()
	atlas_inst_adopt_preview("/tmp/home/.claude/CLAUDE.md", "global")
	testing.expect(t, time.tick_since(t0) < CLIENT_WAIT, "non-blocking preview")
	id1, _ := aaa_cmd(env, "instructions_adopt")
	atlas_inst_adopt_preview("/tmp/home/.pi/agent/AGENTS.md", "pi")
	id2, _ := aaa_cmd(env, "instructions_adopt")
	if !testing.expect(t, id1 != "" && id2 != "" && id1 != id2 && id1 in client.abandoned) do return
	aaa_reply(env, id1, `"ok":true,"data":{"dry_run":true,"source_path":"/tmp/a","dest_path":"/tmp/b","target":"global","digest":"stale","can_archive":true}`, "inst stale")
	_, stale_open := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	testing.expect(t, !stale_open && atlas_op_in_flight(.Inst_Adopt_Preview), "stale inst ignored")
	aaa_reply(env, id2, `"ok":true,"data":{"dry_run":true,"source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/pi.md","target":"pi","digest":"fresh","bytes":42,"can_archive":true}`, "inst fresh")
	ia, ia_ok := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	testing.expect(t, ia_ok && ia.digest == "fresh" && ia.can_archive && ia.archive_source, "inst hydrated")
	atlas_page_click({what = .Inst_Adopt_Confirm})
	atlas_page_click({what = .Inst_Adopt_Cancel}) // blocked during confirm
	cid, _ := aaa_cmd(env, "instructions_adopt")
	testing.expect(t, cid != "" && atlas_page.drawer != nil && !atlas_page.res[.Instructions].load.async.active)
	aaa_reply(env, cid, `"ok":true,"data":{"dry_run":false,"adopt_id":"ad1"}`, "inst confirm")
	testing.expect(t, atlas_page.drawer == nil && toast.text == "Adopted instructions into pi" && atlas_page.res[.Instructions].load.async.active)

	// #553 Adoption restore: double-click guard, conflict promotes force_overwrite with dual-owner
	// heap independence checked by aaa_check_invariants, then confirm succeeds.
	aaa_reset_step(env)
	atlas_page.tab = .History_Safety
	aa := atlas_res_reset_arena(.Adoptions)
	adopts := make([dynamic]core.Atlas_Wire_Adoption, 0, 1, aa)
	append(&adopts, core.Atlas_Wire_Adoption{
		id = strings.clone("adopt-1", aa), kind = strings.clone("instruction", aa),
		harness = strings.clone("pi", aa), account = strings.clone("default", aa),
		source_path = strings.clone("/tmp/home/.pi/agent/AGENTS.md", aa),
		dest_path = strings.clone("/tmp/notes/AGENTS.md", aa), archived = true,
	})
	atlas_page.adoptions = adopts[:]
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0})
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0})
	r1 := aaa_drain(env, `"adoption_restore"`)
	if !testing.expect_value(t, len(r1), 1) do return
	aaa_reply(env, r1[0], `"ok":false,"error":"file already exists at source_path"`, "restore conflict")
	ar, ar_ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
	if !testing.expect(t, ar_ok && ar.force_overwrite && !atlas_page.adopt_restore_async.active, "conflict opens overwrite") do return
	atlas_page_click({what = .Adoption_Restore_Confirm})
	aaa_check_invariants(t, "restore dual-owner live")
	r2 := aaa_drain(env, `"adoption_restore"`)
	if !testing.expect_value(t, len(r2), 1) do return
	aaa_reply(env, r2[0], `"ok":true,"data":{"id":"adopt-1","source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/AGENTS.md","restored":true,"removed_deckhand_copy":false}`, "restore ok")
	testing.expect(t, atlas_page.drawer == nil && !atlas_page.adopt_restore_async.active && toast.text == "Restored original AGENTS.md")

	for w in Witness do testing.expectf(t, w in hit, "sometimes witness %v never reached", w)
}

// ---- Test 2: Exhaustive 8x4 failure matrix, 3x3 nav matrix (#556), and skill unarchive/remove table ----

@(test)
atlas_adopt_failure_nav_and_remove_matrices :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := aaa_setup(t, with_home = true)
	if env == nil do return

	// 1. 8 Atlas_Async_Op actions x 4 failure modes = 32 cells.
	Failure :: enum {Error, Pending, Lost, Timeout}
	actions := []struct {kind: Atlas_Op_Kind, fail: string, start: proc()}{
		{.Inst_Adopt_Preview, "Could not preview adoption", proc() {atlas_inst_adopt_preview("/tmp/AGENTS.md", "global")}},
		{.Skill_Adopt_Preview, "Could not preview skill adoption", proc() {atlas_skill_adopt_preview("/tmp/demo")}},
		{.Skills_Adopt_All_Preview, "Could not preview bulk skill adoption", atlas_skills_adopt_all_preview},
		{.Inst_Adopt_Confirm, "Could not adopt instructions", proc() {atlas_drawer_set(Atlas_Drawer_Inst_Adopt{target = strings.clone("global")}); atlas_inst_adopt_confirm()}},
		{.Skill_Adopt_Confirm, "Could not adopt skill", proc() {atlas_drawer_set(Atlas_Drawer_Skill_Adopt{slug = strings.clone("demo")}); atlas_skill_adopt_confirm()}},
		{.Skills_Adopt_All_Confirm, "Could not bulk adopt skills", proc() {atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{count = 2}); atlas_skills_adopt_all_confirm()}},
		{.Skills_Trust_All, "Could not sync skill files", atlas_skills_trust_all_run},
		{.Skill_Scope, "Could not update skill harnesses", proc() {atlas_skill_toggle_harness({name = "demo"}, 1)}},
	}
	cells := 0
	for a in actions {
		for f in Failure {
			aaa_reset_step(env)
			a.start()
			if !testing.expectf(t, atlas_op_in_flight(a.kind), "%v not dispatched", a.kind) do return
			aaa_check_invariants(t, "matrix start")
			armed := atlas_page.drawer != nil
			id := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
			want, bg := a.fail, false
			switch f {
			case .Error:   client.results[strings.clone(id)] = {}
			case .Pending: client.results[strings.clone(id)] = {ok = true, pending = true}; want = fmt.tprintf("%s — background core reply did not finish", a.fail)
			case .Lost:    client.lost = true; want = LOST_NOTE
			case .Timeout:
				atlas_page.ops[0].async.sent_at = time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))
				bg = armed || a.kind == .Skills_Trust_All
				want = a.kind == .Skill_Scope ? "Timed out waiting for Deckhand's background core" : (bg ? "Still running in the background — refreshing" : "Timed out loading preview")
			}
			_ = atlas_page_tick()
			client.lost = false
			aaa_check_invariants(t, "matrix settle")
			testing.expectf(t, toast.err == !bg && toast.text == want, "%v %v: %s", a.kind, f, toast.text)
			testing.expect(t, len(atlas_page.ops) == 0 && (id in client.abandoned) == (f == .Timeout) && (atlas_page.drawer != nil) == (armed && !bg), "op/drawer state")
			testing.expect(t, atlas_page.res[.Overview].load.async.active == bg && atlas_page.res[.Skills].load.async.active == (bg || (a.kind == .Skill_Scope && (f == .Error || f == .Pending))), "refresh flags")
			cells += 1
		}
	}
	testing.expect_value(t, cells, 32)

	// 1b. Skills_Trust_All double-click dedup & 4-branch completion decode (ui_atlas_skills.odin:318-341).
	for row in ([]struct {rep, want_toast: string, want_err: bool}{
		{`"ok":true,"data":{"trusted_count":2,"failed":[]}`, "Synced updated files for 2 skill(s)", false},
		{`"ok":true,"data":{"trusted_count":0,"failed":[]}`, "All skill files are already synced", false},
		{`"ok":true,"data":{"trusted_count":1,"failed":[{"name":"bad"}]}`, "Synced 1 skill(s), 1 failed", true},
		{`"ok":true,"data":{"trusted_count":0,"failed":[{"name":"bad"}]}`, "Failed to sync 1 skill(s)", true},
	}) {
		aaa_reset_step(env)
		atlas_skills_trust_all_run()
		atlas_skills_trust_all_run() // dedup
		tids := aaa_drain(env, `"skills_trust_all"`)
		if !testing.expect_value(t, len(tids), 1) do return
		aaa_reply(env, tids[0], row.rep, "trust all")
		testing.expectf(t, toast.err == row.want_err && toast.text == row.want_toast && atlas_page.res[.Skills].load.async.active, "%s", toast.text)
	}

	// 2. 3 adopt pairs x 3 nav cancels (preview) + confirm immunity across nav & drawer swap.
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	pairs := []struct {sec: core.Setting_Section, arm, preview, confirm: proc()}{
		{.Instructions, proc() {atlas_drawer_set(Atlas_Drawer_Inst_Adopt{})}, proc() {atlas_inst_adopt_preview("/tmp/AGENTS.md", "global")}, atlas_inst_adopt_confirm},
		{.Skills, proc() {atlas_drawer_set(Atlas_Drawer_Skill_Adopt{})}, proc() {atlas_skill_adopt_preview("/tmp/demo")}, atlas_skill_adopt_confirm},
		{.Skills, proc() {atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{})}, atlas_skills_adopt_all_preview, atlas_skills_adopt_all_confirm},
	}
	for p in pairs {
		for nav in enum {Atlas_Esc, Settings_Esc, Tab_Change} {
			aaa_reset_step(env)
			p.arm(); p.preview(); p.confirm()
			if !testing.expect_value(t, len(atlas_page.ops), 1) do return
			id := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
			switch nav {
			case .Atlas_Esc:    testing.expect(t, atlas_page_event(&esc))
			case .Settings_Esc: testing.expect(t, sp_md_escape(p.sec))
			case .Tab_Change:   atlas_after_file_tab_change()
			}
			testing.expect(t, atlas_page.drawer == nil && id in client.abandoned && len(atlas_page.ops) == 0, "nav cancels preview")
		}
		aaa_reset_step(env)
		p.arm(); p.confirm()
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		id := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
		p.preview()
		testing.expect(t, atlas_page_event(&esc) && sp_md_escape(p.sec))
		atlas_after_file_tab_change()
		testing.expect(t, atlas_page.drawer != nil, "confirm armed")
		atlas_drawer_set(Atlas_Drawer_Skill_Remove{})
		testing.expect(t, len(atlas_page.ops) == 1 && atlas_page.ops[0].async.req_id == id && id not_in client.abandoned, "confirm survives nav & drawer swap")
	}

	// 3. Skill Unarchive & Remove matrix (Deckhand, Native dir w/ symlinks + error, Native symlink, Native RO refused).
	aaa_reset_step(env)
	atlas_skills_apply({ok = true, data = `{"deckhand_skills":[{"name":"active-sk","status":"active","version":2,"path":"s/a"},{"name":"arch-sk","status":"archived","version":3,"path":"s/b"}],"native_skills":[{"name":"nat-dir","harness":"pi","source_path":"/tmp/nat-dir","can_remove":true,"linked_paths":["/tmp/lnk"]},{"name":"nat-link","harness":"claude","source_path":"/tmp/nat-link","is_symlink":true,"can_remove":true},{"name":"cop-ro","harness":"copilot","source_path":"/tmp/cop-ro","can_remove":false}]}`})
	atlas_page_click({what = .Skill_Filter, idx = int(Atlas_Skill_Filter.Archived)})
	testing.expect_value(t, atlas_page.skill_filter, Atlas_Skill_Filter.Archived)
	atlas_page_click({what = .Skill_Unarchive, idx = 1})
	atlas_page_click({what = .Skill_Unarchive, idx = 1}) // dedup
	uid, up := aaa_cmd(env, "skill_write")
	testing.expect(t, uid != "" && atlas_skill_mutating("arch-sk") && strings.contains(up, `"op":"unarchive"`) && strings.contains(up, `"expected_version":3`))
	aaa_reply(env, uid, `"ok":true,"data":{"name":"arch-sk","version":4,"status":"active"}`, "unarchive")
	testing.expect(t, !atlas_skill_mutating("arch-sk") && toast.text == "Restored skill arch-sk" && atlas_page.res[.Skills].load.async.active)
	aaa_clear_loads(env)

	// Read-only native refused.
	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 2})
	testing.expect(t, atlas_page.drawer == nil, "RO native cannot remove")

	// Table over Deckhand ok, Native dir toggle+err, Native symlink ok.
	for row in ([]struct {start: Hit_Atlas, toggle: bool, want_in, want_out, reply, toast_sub: string, want_err, want_drawer, want_adopt_ref: bool}{
		{{what = .Skill_Remove_Start, idx = 0}, false, `"kind":"deckhand"`, "", `"ok":true,"data":{"kind":"deckhand","name":"active-sk","was_symlink":false}`, "Removed skill active-sk", false, false, true},
		{{what = .Native_Skill_Remove_Start, idx = 0}, true, `"cleanup_symlinks":true`, "", `"ok":false,"error":"permission denied"`, "permission denied", true, true, false},
		{{what = .Native_Skill_Remove_Start, idx = 1}, false, `"kind":"native"`, `"cleanup_symlinks":true`, `"ok":true,"data":{"kind":"native","name":"nat-link","was_symlink":true}`, "Removed the link nat-link", false, false, true},
	}) {
		toast_clear()
		atlas_page_click(row.start)
		if row.toggle {
			atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
			atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
		}
		atlas_page_click({what = .Skill_Remove_Confirm})
		rid, rp := aaa_cmd(env, "skill_remove")
		if !testing.expect(t, rid != "" && strings.contains(rp, row.want_in) && (row.want_out == "" || !strings.contains(rp, row.want_out)), rp) do return
		aaa_reply(env, rid, row.reply, "remove")
		testing.expect(t, toast.err == row.want_err && strings.contains(toast.text, row.toast_sub), toast.text)
		testing.expect(t, (atlas_page.drawer != nil) == row.want_drawer && atlas_page.res[.Skills].load.async.active && atlas_page.res[.Adoptions].load.async.active == row.want_adopt_ref)
		aaa_clear_loads(env)
	}
}

// ---- Test 3: Skill scope picker scale/ordering properties, CAS, confirm-lock & symlink dedup ----

@(test)
atlas_skill_scope_picker_properties_cas_and_symlinks :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := aaa_setup(t)
	if env == nil do return

	// 1. 1,200-project scale + metamorphic exclusion/ordering + deep search + pill label table.
	projs := make([dynamic]core.Project, 0, 1210, context.temp_allocator)
	for i in 0 ..< 1200 {
		append(&projs, core.Project{id = u64(1000 + i), group = .Projects, name = fmt.tprintf("proj-%04d", i), cwd = fmt.tprintf("/fake/workspace/proj-%04d", i), newest = time.Time{_nsec = i64(i + 1) * 1_000_000_000}})
	}
	append(&projs, core.Project{id = 9001, machine = 2, group = .Projects, name = "remote-one", cwd = "/fake/r"})
	append(&projs, core.Project{id = 9002, group = .Projects, temp = true, name = "temp-one", cwd = "/fake/t"})
	append(&projs, core.Project{id = 9003, group = .Chats, name = "chats-one", cwd = "/fake/c"})
	append(&projs, core.Project{id = 9010, group = .Projects, name = "pinned-app", cwd = "/fake/workspace/pinned-app", newest = time.Time{_nsec = 10}})
	append(&projs, core.Project{id = 9011, group = .Projects, name = "open-app", cwd = "/fake/workspace/open-app", newest = time.Time{_nsec = 20}})
	append(&projs, core.Project{id = 9012, group = .Projects, name = "focused-app", cwd = "/fake/workspace/focused-app", newest = time.Time{_nsec = 5}})
	state.projects, state.selected_project, state.home_open, state.focus_widget = projs, 9012, true, ""
	sessions := make([dynamic]core.Open_Session, 0, 1, context.temp_allocator)
	append(&sessions, core.Open_Session{id = 501, project_id = 9011, cwd = "/fake/workspace/open-app"})
	state.open_sessions = sessions
	pinned := make([dynamic]string, 0, 1, context.temp_allocator)
	append(&pinned, "/fake/workspace/pinned-app")
	state.sidebar.pinned_projects = pinned

	sel_init := [1]string{"/moved/legacy-repo"}
	opts := sp_project_options(sel_init[:])
	for o in opts do testing.expect(t, o.label != "remote-one" && o.label != "temp-one" && o.label != "chats-one", "excluded leaked")
	if !testing.expect_value(t, len(opts), 1204) do return
	testing.expect(t, opts[0].id == "/moved/legacy-repo" && opts[0].checked && opts[0].badge == "missing" && opts[1].id == "/fake/workspace/open-app" && opts[2].id == "/fake/workspace/pinned-app" && opts[3].id == "/fake/workspace/proj-1199", "ordering")

	p1, p2, p3 := [1]string{"/a/deckhand"}, [2]string{"/a/deckhand", "/b/keel"}, [3]string{"/a/p1", "/b/p2", "/c/p3"}
	for pc in ([]struct {sk: core.Atlas_Wire_Deckhand_Skill, want: string}{
		{{}, "Scope: All projects ▾"}, {{scope_projects = p1[:]}, "Scope: deckhand ▾"},
		{{scope_projects = p2[:]}, "Scope: deckhand, keel ▾"}, {{scope_projects = p3[:]}, "Scope: 3 projects ▾"},
		{{scope_invalid = true}, "Scope: Invalid — Fix ▾"},
	}) {
		testing.expect_value(t, atlas_skill_scope_pill_label(pc.sk, context.temp_allocator), pc.want)
	}

	// 2. Interactive 1,200-project CHAR search -> DOWN -> SPACE + CAS expected_version capture/retry
	//    + invalid-scope harness preservation + Adopt-Single confirm-lock.
	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 2, sa)
	sh_pi := make([]string, 1, sa)
	sh_pi[0] = strings.clone("pi", sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{name = strings.clone("cas-sk", sa), version = 2, status = strings.clone("active", sa)})
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{name = strings.clone("bad-sk", sa), version = 4, status = strings.clone("active", sa), scope_harnesses = sh_pi, scope_invalid = true})

	enter_ev := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	down_ev := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	space_ev := sapp.Event{type = .KEY_DOWN, key_code = .SPACE}
	esc_ev := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	aaa_check_invariants(t, "1200 picker open")
	for ch in "proj-0042" {cev := sapp.Event{type = .CHAR, char_code = u32(ch)}; testing.expect(t, picker_event(&cev))}
	testing.expect(t, len(picker.rows) == 1 && picker_event(&down_ev) && picker_event(&space_ev))
	canon42 := core.scope_canonical_project("/fake/workspace/proj-0042", context.temp_allocator)
	testing.expect(t, state.projects[0].name == "proj-0000" && atlas_skill_picker_has_selected(picker_selected_ids(context.temp_allocator), canon42))

	// Mutate row version 2 -> 5 before Enter: CAS sends captured 2, blocks reopen in flight, error leaves Esc unswallowed, retry sends 5.
	atlas_page.skills[0].version = 5
	testing.expect(t, picker_event(&enter_ev) && !picker_open() && atlas_op_in_flight(.Skill_Scope))
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect(t, !picker_open(), "reopen blocked in flight")
	cas_id, cas_p := aaa_cmd(env, "skill_set_scope")
	testing.expect(t, cas_id != "" && strings.contains(cas_p, `"expected_version":2`) && !strings.contains(cas_p, `"harnesses"`), cas_p)
	aaa_reply(env, cas_id, `"ok":false,"error":"version mismatch"`, "cas err")
	testing.expect(t, atlas_page.skill_picker.mode == .None && !atlas_page_event(&esc_ev) && toast.err && atlas_page.res[.Skills].load.async.active)
	aaa_clear_loads(env)

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect(t, picker_is(.Skill_Scope) && picker_event(&enter_ev))
	c2, c2p := aaa_cmd(env, "skill_set_scope")
	testing.expect(t, c2 != "" && strings.contains(c2p, `"expected_version":5`), c2p)
	aaa_reply(env, c2, `"ok":true,"data":{"name":"cas-sk","version":6}`, "cas retry")
	aaa_clear_loads(env)

	// Multi-project CSV serialization & removing a pre-selected "missing" project (ui_atlas_skills.odin:446-450).
	sp_mix := make([]string, 2, sa)
	sp_mix[0] = strings.clone("/moved/legacy-repo", sa)
	sp_mix[1] = strings.clone("/fake/workspace/open-app", sa)
	atlas_page.skills[0].scope_projects = sp_mix
	atlas_page.skills[0].version = 6
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	aaa_check_invariants(t, "multi-proj picker")
	found_missing := false
	for &opt in picker.options {
		if opt.id == "/moved/legacy-repo" {
			found_missing = opt.badge == "missing" && opt.checked
			opt.checked = false // remove pre-selected missing project
		} else if opt.id == "/fake/workspace/pinned-app" {
			opt.checked = true
		}
	}
	if !testing.expect(t, found_missing, "pre-selected missing option") do return
	testing.expect(t, picker_event(&enter_ev))
	mid, mp := aaa_cmd(env, "skill_set_scope")
	testing.expect(t, mid != "" && strings.contains(mp, `"projects":"/fake/workspace/open-app,/fake/workspace/pinned-app"`) && !strings.contains(mp, "legacy-repo"), mp)
	aaa_reply(env, mid, `"ok":true,"data":{"name":"cas-sk","version":7}`, "multi csv")
	aaa_clear_loads(env)

	// Invalid-scope fix passes harnesses alongside projects.
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 1})
	for pr, pi in picker.presets do if pr.id == "only_focused" {picker_run_preset(pi); break}
	testing.expect(t, picker_event(&enter_ev))
	fid, fp := aaa_cmd(env, "skill_set_scope")
	testing.expect(t, fid != "" && strings.contains(fp, `"projects":"/fake/workspace/focused-app"`) && strings.contains(fp, `"harnesses":"pi"`), fp)
	aaa_reply(env, fid, `"ok":true,"data":{"name":"bad-sk","version":5}`, "invalid fix")
	aaa_clear_loads(env)

	// Adopt-Single commits only on Done and locks scope during Skill_Adopt_Confirm.
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{source_path = strings.clone("/tmp/sk"), slug = strings.clone("sk"), digest = strings.clone("d"), can_archive = true})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	for &opt in picker.options do if opt.id == canon42 {opt.checked = true; break}
	if d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok) do testing.expect_value(t, d.projects, "")
	testing.expect(t, picker_event(&enter_ev))
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Global})
	aaa_check_invariants(t, "adopt confirm lock")
	if d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok) do testing.expect(t, !picker_open() && d.projects == canon42)
	aid, ap := aaa_cmd(env, "skill_adopt")
	testing.expect(t, aid != "" && strings.contains(ap, fmt.tprintf(`"projects":%q`, canon42)), ap)
	aaa_reply(env, aid, `"ok":true,"data":{"dry_run":false,"slug":"sk"}`, "adopt confirm")

	// 3. Real symlink canonicalization in isolated tk_dir: 1 deduplicated row, SPACE & presets preserve canon.
	tmp := core.tk_dir(t, "sk-sym")
	real_dir, link_dir := fmt.tprintf("%s/real-repo", tmp), fmt.tprintf("%s/link-repo", tmp)
	if !testing.expect(t, os.make_directory_all(real_dir) == nil && posix.symlink(strings.clone_to_cstring(real_dir, context.temp_allocator), strings.clone_to_cstring(link_dir, context.temp_allocator)) == .OK) do return
	core.scope_canonical_project_cache_reset()
	canon := core.scope_canonical_project(real_dir, context.temp_allocator)
	testing.expect(t, canon != "" && canon != link_dir && canon == core.scope_canonical_project(link_dir, context.temp_allocator))
	sym_projs := make([dynamic]core.Project, 0, 1, context.temp_allocator)
	append(&sym_projs, core.Project{id = 31001, group = .Projects, name = "Symlinked App", cwd = link_dir})
	state.projects, state.selected_project, state.open_sessions, state.sidebar.pinned_projects = sym_projs, 31001, {}, {}
	sa = atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 1, sa)
	sp_c := make([]string, 1, sa)
	sp_c[0] = strings.clone(canon, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{name = strings.clone("sym-sk", sa), version = 1, status = strings.clone("active", sa), scope_projects = sp_c})

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	aaa_check_invariants(t, "symlink picker")
	testing.expect(t, len(picker.options) == 1 && picker.options[0].checked && picker.options[0].label == "real-repo" && picker.options[0].id == canon)
	testing.expect(t, picker_event(&space_ev) && picker_checked_count() == 0 && picker_event(&space_ev) && picker_checked_count() == 1)
	for pr, pi in picker.presets do if pr.id == "global" do picker_run_preset(pi)
	testing.expect_value(t, picker_checked_count(), 0)
	for pr, pi in picker.presets do if pr.id == "only_focused" do picker_run_preset(pi)
	sel := picker_selected_ids(context.temp_allocator)
	testing.expect(t, len(sel) == 1 && sel[0] == canon, "only_focused canonical")
	picker_close()
}
