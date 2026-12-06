package main

// Separate-core async tests for Atlas adoption previews, confirms, bulk adopt, trust-all,
// adoption restore, and skill scope toggles.

import "base:runtime"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"

@(private = "file")
aa_read_cmd_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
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
aa_read_cmd_ids_now :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> [dynamic]string {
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
aa_send_reply :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(sock_core)
}

@(private = "file")
aa_load_clear :: proc(l: ^Atlas_Async_Load) {
	heap := runtime.heap_allocator()
	delete(l.req_id, heap)
	delete(l.err, heap)
	l^ = {}
}

@(private = "file")
aa_atlas_cleanup :: proc() {
	heap := runtime.heap_allocator()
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
	atlas_inst_adopt_clear()
	atlas_skill_adopt_clear()
	atlas_skills_adopt_all_clear()
	atlas_adopt_confirm_clear()
	atlas_ops_clear()
	delete(atlas_page.inst_adopt_req_source, heap)
	delete(atlas_page.inst_adopt_req_target, heap)
	delete(atlas_page.skill_adopt_req_source, heap)
	delete(atlas_page.skill_adopt_req_slug, heap)
	delete(atlas_page.adopt_restore_req.id, heap)
	delete(atlas_page.adopt_restore_req.source_path, heap)
	delete(atlas_page.adopt_restore_req.dest_path, heap)
	delete(atlas_page.skill_scope_req.name, heap)
	delete(atlas_page.skill_scope_req.label, heap)
	delete(atlas_page.skill_scope_req.err_fallback, heap)
}

@(test)
atlas_adopt_previews_async_no_parse_error :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Instruction adopt preview: non-blocking dispatch, no parse error toast while pending,
	//    superseding with a second preview abandons the first so a late first reply cannot overwrite.
	t0 := time.tick_now()
	atlas_inst_adopt_preview("/tmp/home/.claude/CLAUDE.md", "global")
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "atlas_inst_adopt_preview must not block for CLIENT_WAIT")
	testing.expect(t, atlas_page.inst_adopt_load.loading, "inst adopt preview loading")
	testing.expect_value(t, atlas_page.inst_adopt_op, Atlas_Inst_Adopt_Op.Preview)
	testing.expect_value(t, toast.text, "")
	inst_id1 := aa_read_cmd_id(&sock_core, `"instructions_adopt"`)
	testing.expect(t, inst_id1 != "", "received first instructions_adopt preview")

	// Supersede with second target before first reply arrives.
	atlas_inst_adopt_preview("/tmp/home/.pi/agent/AGENTS.md", "pi")
	inst_id2 := aa_read_cmd_id(&sock_core, `"instructions_adopt"`)
	testing.expect(t, inst_id2 != "" && inst_id2 != inst_id1, "received second instructions_adopt preview")
	testing.expect(t, inst_id1 in client.abandoned, "superseded preview request abandoned")

	// Stale first reply arrives -> dropped; second reply arrives -> populates banner cleanly.
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.claude/CLAUDE.md","dest_path":"/tmp/notes/AGENTS.md","target":"global","harness":"claude","account":"default","digest":"stale1","bytes":10,"conflict":false,"has_symlink_ancestor":false,"can_archive":true}}}}}}`, inst_id1))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.inst_adopt.active && atlas_page.inst_adopt_load.loading, "stale first preview reply ignored")

	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/pi.md","target":"pi","harness":"pi","account":"default","digest":"fresh2","bytes":42,"conflict":true,"has_symlink_ancestor":false,"can_archive":true}}}}}}`, inst_id2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.inst_adopt_load.loading, "inst adopt preview loading cleared")
	testing.expect(t, atlas_page.inst_adopt.active, "inst adopt preview banner active")
	testing.expect_value(t, atlas_page.inst_adopt.digest, "fresh2")
	testing.expect_value(t, atlas_page.inst_adopt.target, "pi")
	testing.expect_value(t, atlas_page.inst_adopt.bytes, 42)
	testing.expect(t, atlas_page.inst_adopt.can_archive && atlas_page.inst_adopt.archive_source, "can_archive defaults archive_source true")
	testing.expect_value(t, toast.text, "")

	// 2. Single skill adopt preview: non-blocking dispatch, populates skill_adopt on late reply.
	t1 := time.tick_now()
	atlas_skill_adopt_preview("/tmp/home/.agents/skills/tdd")
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "atlas_skill_adopt_preview must not block for CLIENT_WAIT")
	testing.expect(t, atlas_page.skill_adopt_load.loading, "skill adopt preview loading")
	testing.expect_value(t, atlas_page.skill_adopt_op, Atlas_Skill_Adopt_Op.Single_Preview)
	testing.expect_value(t, toast.text, "")
	sk_id := aa_read_cmd_id(&sock_core, `"skill_adopt"`)
	testing.expect(t, sk_id != "", "received skill_adopt preview")

	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.agents/skills/tdd","slug":"tdd","description":"Test driven","harness":"pi","account":"default","digest":"skdig1","file_count":1,"asset_files":["scripts/run.sh"],"conflict":false,"has_symlink_ancestor":false,"can_archive":true}}}}}}`, sk_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_adopt_load.loading, "skill adopt preview loading cleared")
	testing.expect(t, atlas_page.skill_adopt.active, "skill adopt banner active")
	testing.expect_value(t, atlas_page.skill_adopt.slug, "tdd")
	testing.expect_value(t, atlas_page.skill_adopt.digest, "skdig1")
	testing.expect_value(t, atlas_page.skill_adopt.file_count, 1)
	testing.expect_value(t, toast.text, "")

	// 3. Bulk skills adopt-all preview: non-blocking dispatch, double-click ignored while in flight,
	//    late reply populates skills_adopt_all and clears single skill_adopt without parse error toast.
	t2 := time.tick_now()
	atlas_skills_adopt_all_preview()
	testing.expectf(t, time.tick_since(t2) < CLIENT_WAIT, "atlas_skills_adopt_all_preview must not block for CLIENT_WAIT")
	testing.expect(t, atlas_page.skill_adopt_load.loading, "bulk adopt preview loading")
	testing.expect_value(t, atlas_page.skill_adopt_op, Atlas_Skill_Adopt_Op.Bulk_Preview)
	testing.expect_value(t, toast.text, "")

	// Double-click while in flight must NOT dispatch a second skills_adopt_all command.
	atlas_skills_adopt_all_preview()
	bulk_ids := aa_read_cmd_ids_now(&sock_core, `"skills_adopt_all"`)
	testing.expect_value(t, len(bulk_ids), 1)
	if len(bulk_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"count":3,"digest":"bulkdig1","skipped":[{{"name":"dup"}}]}}}}}}`, bulk_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.skill_adopt_load.loading, "bulk preview loading cleared")
		testing.expect(t, atlas_page.skills_adopt_all.active, "bulk adopt banner active")
		testing.expect(t, !atlas_page.skill_adopt.active, "single skill adopt banner cleared by bulk preview")
		testing.expect_value(t, atlas_page.skills_adopt_all.count, 3)
		testing.expect_value(t, atlas_page.skills_adopt_all.skipped_count, 1)
		testing.expect_value(t, atlas_page.skills_adopt_all.digest, "bulkdig1")
		testing.expect_value(t, toast.text, "")
	}

	client.sock = nil
}

@(test)
atlas_adopt_confirms_and_trust_all_async :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Instruction adopt confirm: non-blocking, guards double-submit, refreshes ONLY after reply.
	atlas_page.inst_adopt = {
		active         = true,
		source_path    = strings.clone("/tmp/home/.pi/agent/AGENTS.md"),
		dest_path      = strings.clone("/tmp/notes/AGENTS.md"),
		target         = strings.clone("global"),
		harness        = strings.clone("pi"),
		account        = strings.clone("default"),
		digest         = strings.clone("instdig"),
		can_archive    = true,
		archive_source = true,
	}
	t0 := time.tick_now()
	atlas_page_click({what = .Inst_Adopt_Confirm})
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "Inst_Adopt_Confirm must not block")
	testing.expect(t, atlas_page.inst_adopt_load.loading && atlas_page.inst_adopt_op == .Confirm, "inst confirm in flight")
	testing.expect(t, !atlas_page.inst_load.loading, "refresh must NOT start before confirm completes")

	// Double-click confirm and cancel must both be ignored while confirm is in flight.
	atlas_page_click({what = .Inst_Adopt_Confirm})
	atlas_page_click({what = .Inst_Adopt_Cancel})
	testing.expect(t, atlas_page.inst_adopt.active, "banner stays open while confirm is in flight")
	inst_c_ids := aa_read_cmd_ids_now(&sock_core, `"instructions_adopt"`)
	testing.expect_value(t, len(inst_c_ids), 1)
	if len(inst_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopt_id":"ad1"}}}}}}`, inst_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.inst_adopt.active && !atlas_page.inst_adopt_load.loading, "inst adopt cleared after confirm reply")
		testing.expect_value(t, toast.text, "Adopted instructions into global")
		testing.expect(t, !toast.err, "no error toast on confirm success")
		testing.expect(t, atlas_page.inst_load.loading, "instructions refresh triggered after confirm reply")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.ov_load)
	aa_load_clear(&atlas_page.inst_load)
	aa_load_clear(&atlas_page.skills_load)
	aa_load_clear(&atlas_page.adopt_load)
	aa_load_clear(&atlas_page.pol_load)
	aa_load_clear(&atlas_page.rules_load)
	aa_load_clear(&atlas_page.led_load)

	// 2. Single skill adopt confirm: non-blocking, guards double-submit, refreshes after reply.
	toast_clear()
	atlas_page.skill_adopt = {
		active         = true,
		source_path    = strings.clone("/tmp/home/.agents/skills/tdd"),
		slug           = strings.clone("tdd"),
		harness        = strings.clone("pi"),
		account        = strings.clone("default"),
		digest         = strings.clone("skdig"),
		can_archive    = true,
		archive_source = true,
	}
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	atlas_page_click({what = .Native_Skill_Adopt_Confirm}) // duplicate ignored
	sk_c_ids := aa_read_cmd_ids_now(&sock_core, `"skill_adopt"`)
	testing.expect_value(t, len(sk_c_ids), 1)
	testing.expect(t, !atlas_page.skills_load.loading, "skills refresh waits for confirm reply")
	if len(sk_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopt_id":"ad2","slug":"tdd"}}}}}}`, sk_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.skill_adopt.active && !atlas_page.skill_adopt_load.loading, "skill adopt cleared")
		testing.expect_value(t, toast.text, "Adopted skill tdd into Deckhand")
		testing.expect(t, atlas_page.skills_load.loading, "skills refresh triggered after confirm reply")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.ov_load)
	aa_load_clear(&atlas_page.inst_load)
	aa_load_clear(&atlas_page.skills_load)
	aa_load_clear(&atlas_page.adopt_load)
	aa_load_clear(&atlas_page.pol_load)
	aa_load_clear(&atlas_page.rules_load)
	aa_load_clear(&atlas_page.led_load)

	// 3. Bulk adopt-all confirm: non-blocking, double-submit guarded, parses adopted_count on late reply.
	toast_clear()
	atlas_page.skills_adopt_all = {
		active         = true,
		count          = 2,
		digest         = strings.clone("bulkdig2"),
		archive_source = true,
	}
	atlas_skills_adopt_all_confirm()
	atlas_skills_adopt_all_confirm() // duplicate ignored
	testing.expect_value(t, toast.text, "")
	bulk_c_ids := aa_read_cmd_ids_now(&sock_core, `"skills_adopt_all"`)
	testing.expect_value(t, len(bulk_c_ids), 1)
	if len(bulk_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopted_count":2,"failed":[]}}}}}}`, bulk_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.skills_adopt_all.active && !atlas_page.skill_adopt_load.loading, "bulk adopt cleared")
		testing.expect_value(t, toast.text, "Adopted 2 native skill(s) into Deckhand")
		testing.expect(t, !toast.err, "bulk adopt ok toast")
		testing.expect(t, atlas_page.skills_load.loading, "skills refresh triggered after bulk confirm")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.ov_load)
	aa_load_clear(&atlas_page.inst_load)
	aa_load_clear(&atlas_page.skills_load)
	aa_load_clear(&atlas_page.adopt_load)
	aa_load_clear(&atlas_page.pol_load)
	aa_load_clear(&atlas_page.rules_load)
	aa_load_clear(&atlas_page.led_load)

	// 4. Skills trust-all: non-blocking, double-submit guarded, parses trusted_count on late reply.
	toast_clear()
	atlas_skills_trust_all_run()
	atlas_skills_trust_all_run() // duplicate ignored
	testing.expect(t, atlas_page.skills_trust_all_load.loading, "trust-all loading")
	testing.expect_value(t, toast.text, "")
	testing.expect(t, !atlas_page.skills_load.loading, "skills refresh waits for trust-all reply")
	tr_ids := aa_read_cmd_ids_now(&sock_core, `"skills_trust_all"`)
	testing.expect_value(t, len(tr_ids), 1)
	if len(tr_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"trusted_count":3,"failed":[]}}}}}}`, tr_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.skills_trust_all_load.loading, "trust-all cleared")
		testing.expect_value(t, toast.text, "Synced updated files for 3 skill(s)")
		testing.expect(t, !toast.err, "trust-all ok toast")
		testing.expect(t, atlas_page.skills_load.loading, "skills refresh triggered after trust-all")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// 5. Adoption restore: conflict opens overwrite confirm banner, then confirm succeeds asynchronously.
	toast_clear()
	atlas_page.tab = .History_Safety
	aa := atlas_adopt_reset_arena()
	append(&atlas_page.adoptions, Atlas_Adoption_Row{
		id          = strings.clone("adopt-1", aa),
		kind        = strings.clone("instruction", aa),
		harness     = strings.clone("pi", aa),
		account     = strings.clone("default", aa),
		source_path = strings.clone("/tmp/home/.pi/agent/AGENTS.md", aa),
		dest_path   = strings.clone("/tmp/notes/AGENTS.md", aa),
		archived    = true,
		restored    = false,
	})
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0})
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0}) // duplicate ignored
	rest_ids1 := aa_read_cmd_ids_now(&sock_core, `"adoption_restore"`)
	testing.expect_value(t, len(rest_ids1), 1)
	if len(rest_ids1) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"file already exists at source_path"}}}}`, rest_ids1[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.adopt_restore_load.loading, "restore loading cleared on conflict")
		testing.expect(t, atlas_page.adopt_confirm.active && atlas_page.adopt_confirm.force_overwrite, "conflict opens overwrite confirmation banner")
	}
	atlas_page_click({what = .Adoption_Restore_Confirm})
	rest_ids2 := aa_read_cmd_ids_now(&sock_core, `"adoption_restore"`)
	testing.expect_value(t, len(rest_ids2), 1)
	if len(rest_ids2) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"id":"adopt-1","source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/AGENTS.md","restored":true,"removed_deckhand_copy":false}}}}}}`, rest_ids2[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.adopt_confirm.active && !atlas_page.adopt_restore_load.loading, "restore confirm cleared")
		testing.expect_value(t, toast.text, "Restored original AGENTS.md")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.ov_load)
	aa_load_clear(&atlas_page.led_load)
	aa_load_clear(&atlas_page.rej_load)
	aa_load_clear(&atlas_page.adopt_load)

	// 6. Skill_Set_Scope (atlas_skill_toggle_harness): non-blocking + refreshes after reply.
	toast_clear()
	atlas_page.tab = .Skills_Rules
	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	sa := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 1, sa)
	append(&atlas_page.skills, Atlas_Skill_Row{
		name            = strings.clone("demo-sk", sa),
		version         = 1,
		scope_harnesses = "",
	})
	atlas_skill_toggle_harness(atlas_page.skills[0], 1) // All -> pi
	atlas_skill_toggle_harness(atlas_page.skills[0], 2) // duplicate ignored while in flight
	sc_ids := aa_read_cmd_ids_now(&sock_core, `"skill_set_scope"`)
	testing.expect_value(t, len(sc_ids), 1)
	testing.expect(t, !atlas_page.skills_load.loading, "skills refresh waits for skill_set_scope reply")
	if len(sc_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"demo-sk","version":2}}}}}}`, sc_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.skill_scope_load.loading, "skill scope cleared")
		testing.expect_value(t, toast.text, "demo-sk → pi")
		testing.expect(t, atlas_page.skills_load.loading, "skills refresh started after scope update")
	}

	client.sock = nil
}

@(test)
atlas_adopt_async_errors_cancel_and_timeouts :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Confirm error keeps banner open and toasts the error.
	atlas_page.skills_adopt_all = {
		active         = true,
		count          = 2,
		digest         = strings.clone("olddig"),
		archive_source = true,
	}
	atlas_skills_adopt_all_confirm()
	err_id := aa_read_cmd_id(&sock_core, `"skills_adopt_all"`)
	testing.expect(t, err_id != "", "sent bulk confirm")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"expected_digest mismatch"}}}}`, err_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_adopt_load.loading, "loading cleared on error")
	testing.expect(t, atlas_page.skills_adopt_all.active, "banner kept open on error so user can cancel or retry")
	testing.expect(t, toast.err && toast.text == "expected_digest mismatch", "error toast shown")
	atlas_skills_adopt_all_clear()

	// 2. Cancel during an in-flight preview abandons it so a late reply does not pop open a banner.
	toast_clear()
	atlas_skill_adopt_preview("/tmp/home/.agents/skills/late")
	cancel_id := aa_read_cmd_id(&sock_core, `"skill_adopt"`)
	testing.expect(t, cancel_id != "", "sent skill preview")
	atlas_page_click({what = .Native_Skill_Adopt_Cancel})
	testing.expect(t, !atlas_page.skill_adopt_load.loading, "cancel cleared preview loading")
	testing.expect(t, cancel_id in client.abandoned, "cancelled preview request abandoned")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.agents/skills/late","slug":"late","digest":"d1","can_archive":true}}}}}}`, cancel_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_adopt.active, "late cancelled preview must not reopen banner")

	// 3. Timeout past ATLAS_ACTION_TIMEOUT abandons req_id, clears loading, and toasts error.
	toast_clear()
	atlas_skills_trust_all_run()
	to_id := aa_read_cmd_id(&sock_core, `"skills_trust_all"`)
	testing.expect(t, to_id != "", "sent trust-all")
	atlas_page.skills_trust_all_load.sent_at = time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills_trust_all_load.loading, "trust-all loading cleared on timeout")
	testing.expect(t, to_id in client.abandoned, "timed-out action abandoned")
	testing.expect(t, toast.err && strings.contains(toast.text, "Timed out"), "timeout toast shown")

	// 4. Link loss clears in-flight preview and toasts LOST_NOTE.
	toast_clear()
	atlas_inst_adopt_preview("/tmp/home/.pi/agent/AGENTS.md", "global")
	_ = aa_read_cmd_id(&sock_core, `"instructions_adopt"`)
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.inst_adopt_load.loading, "inst adopt loading cleared on link loss")
	testing.expect_value(t, atlas_page.inst_adopt_op, Atlas_Inst_Adopt_Op.None)
	testing.expect(t, toast.err && toast.text == LOST_NOTE, "link-loss toast shown")

	client.sock = nil
}
