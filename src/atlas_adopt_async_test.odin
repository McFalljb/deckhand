package main

// Separate-core async tests for Atlas adoption previews, confirms, bulk adopt, trust-all,
// adoption restore, and skill scope toggles.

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
import sapp "../vendor/sokol-odin/sokol/app"

@(private = "file")
aa_read_cmd_frame :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> (id: string, payload: string) {
	for _ in 0 ..< 16 {
		cw.sock_wait(sock_core, 50)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if strings.contains(text, want_type) {
			found_id := ""
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 {
					found_id = strings.clone(rest[:end], context.temp_allocator)
				}
			}
			return found_id, strings.clone(text, context.temp_allocator)
		}
	}
	return "", ""
}

@(private = "file")
aa_read_cmd_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
	id, _ := aa_read_cmd_frame(sock_core, want_type)
	return id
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
	atlas_skill_picker_clear()
	atlas_skill_remove_confirm_clear()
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

@(test)
atlas_skill_scope_picker_scale_ordering_and_apply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	saved_projs := state.projects
	saved_sessions := state.open_sessions
	saved_pinned := state.sidebar.pinned_projects
	saved_sel_proj := state.selected_project
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state.projects = saved_projs
		state.open_sessions = saved_sessions
		state.sidebar.pinned_projects = saved_pinned
		state.selected_project = saved_sel_proj
		core.scope_canonical_project_cache_reset()
	}

	// Build 1,200 local projects plus special entries (focused, open, pinned, remote, temp, chats)
	// and verify option ordering, 12-row cap, substring search, and moved/missing assigned project retention.
	projs := make([dynamic]core.Project, 0, 1210, context.temp_allocator)
	for i in 0 ..< 1200 {
		append(&projs, core.Project{
			id     = u64(1000 + i),
			group  = .Projects,
			name   = fmt.tprintf("proj-%04d", i),
			cwd    = fmt.tprintf("/fake/workspace/proj-%04d", i),
			newest = time.Time{_nsec = i64(i + 1) * 1_000_000_000},
		})
	}
	// Excluded entries: remote, temp, Chats group
	append(&projs, core.Project{id = 9001, machine = 2, group = .Projects, name = "remote-one", cwd = "/fake/workspace/remote-one"})
	append(&projs, core.Project{id = 9002, group = .Projects, temp = true, name = "temp-one", cwd = "/fake/workspace/temp-one"})
	append(&projs, core.Project{id = 9003, group = .Chats, name = "chats-one", cwd = "/fake/workspace/chats-one"})
	// Special local projects: pinned (id 9010), open (id 9011), focused (id 9012)
	append(&projs, core.Project{id = 9010, group = .Projects, name = "pinned-app", cwd = "/fake/workspace/pinned-app", newest = time.Time{_nsec = 10}})
	append(&projs, core.Project{id = 9011, group = .Projects, name = "open-app", cwd = "/fake/workspace/open-app", newest = time.Time{_nsec = 20}})
	append(&projs, core.Project{id = 9012, group = .Projects, name = "focused-app", cwd = "/fake/workspace/focused-app", newest = time.Time{_nsec = 5}})
	state.projects = projs
	state.selected_project = 9012

	sessions := make([dynamic]core.Open_Session, 0, 1, context.temp_allocator)
	append(&sessions, core.Open_Session{id = 501, project_id = 9011, cwd = "/fake/workspace/open-app"})
	state.open_sessions = sessions

	pinned := make([dynamic]string, 0, 1, context.temp_allocator)
	append(&pinned, "/fake/workspace/pinned-app")
	state.sidebar.pinned_projects = pinned

	selected_init := [1]string{"/moved/legacy-repo"}
	all_opts := atlas_skill_picker_collect_all(selected_init[:], "/fake/workspace/focused-app", context.temp_allocator)

	// Excluded projects must never appear; moved selected project MUST appear.
	for o in all_opts {
		testing.expect(t, o.name != "remote-one" && o.name != "temp-one" && o.name != "chats-one", "excluded project leaked into picker")
	}

	vis, total := atlas_skill_picker_filter_and_cap(all_opts[:], selected_init[:], "", ATLAS_SKILL_PICKER_MAX_ROWS, context.temp_allocator)
	testing.expect_value(t, len(vis), ATLAS_SKILL_PICKER_MAX_ROWS)
	testing.expect_value(t, total, 1204) // 1200 + pinned + open + focused + moved selected
	testing.expect_value(t, vis[0].canonical, "/moved/legacy-repo")
	testing.expect(t, vis[0].selected, "currently selected missing/moved project must sort first")
	testing.expect_value(t, vis[1].canonical, "/fake/workspace/focused-app")
	testing.expect(t, vis[1].focused, "focused project sorts right after selected")
	testing.expect_value(t, vis[2].canonical, "/fake/workspace/open-app")
	testing.expect(t, vis[2].open, "open-session project sorts after focused")
	testing.expect_value(t, vis[3].canonical, "/fake/workspace/pinned-app")
	testing.expect(t, vis[3].pinned, "pinned project sorts after open")
	testing.expect_value(t, vis[4].canonical, "/fake/workspace/proj-1199")
	testing.expect_value(t, vis[5].canonical, "/fake/workspace/proj-1198")

	// Substring filtering across all 1,200+ projects finds deep match beyond row 12.
	vis_q, total_q := atlas_skill_picker_filter_and_cap(all_opts[:], selected_init[:], "proj-0042", ATLAS_SKILL_PICKER_MAX_ROWS, context.temp_allocator)
	testing.expect_value(t, total_q, 1)
	testing.expect_value(t, len(vis_q), 1)
	testing.expect_value(t, vis_q[0].canonical, "/fake/workspace/proj-0042")

	// Scope pill label formatting
	testing.expect_value(t, atlas_skill_scope_pill_label(Atlas_Skill_Row{}, context.temp_allocator), "Scope: Global ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(Atlas_Skill_Row{scope_projects = "/a/deckhand"}, context.temp_allocator), "Scope: deckhand ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(Atlas_Skill_Row{scope_projects = "/a/deckhand, /b/keel"}, context.temp_allocator), "Scope: deckhand, keel ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(Atlas_Skill_Row{scope_projects = "/a/p1, /b/p2, /c/p3"}, context.temp_allocator), "Scope: 3 projects ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(Atlas_Skill_Row{scope_invalid = true}, context.temp_allocator), "Scope: Invalid — Fix ▾")

	// Separate-core socketpair for multi-project Apply, invalid-scope fix, and Adopt-with-projects.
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

	// Keep small project list for interactive picker tests below.
	small_projs := make([dynamic]core.Project, 0, 2, context.temp_allocator)
	append(&small_projs, core.Project{id = 9011, group = .Projects, name = "open-app", cwd = "/fake/workspace/open-app"})
	append(&small_projs, core.Project{id = 9012, group = .Projects, name = "focused-app", cwd = "/fake/workspace/focused-app"})
	state.projects = small_projs

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	sa := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 2, sa)
	append(&atlas_page.skills, Atlas_Skill_Row{
		name           = strings.clone("multi-sk", sa),
		version        = 2,
		status         = strings.clone("active", sa),
		scope_projects = strings.clone("/moved/legacy-repo", sa),
	})
	append(&atlas_page.skills, Atlas_Skill_Row{
		name            = strings.clone("bad-scope-sk", sa),
		version         = 4,
		status          = strings.clone("active", sa),
		scope_harnesses = strings.clone("pi", sa),
		scope_invalid   = true,
	})

	// 1. Open picker on multi-sk, remove moved project, add two projects, click Apply -> sends canonical CSV.
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 1)
	atlas_skill_picker_toggle_path("/moved/legacy-repo")
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 0)
	atlas_skill_picker_toggle_path("/fake/workspace/focused-app")
	atlas_skill_picker_toggle_path("/fake/workspace/open-app")
	atlas_page_click({what = .Skill_Picker_Apply})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect(t, atlas_page.skill_picker.applying, "picker stays open with applying=true while in flight")

	sc_id, sc_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc_id != "", "sent skill_set_scope")
	testing.expect(t, strings.contains(sc_payload, `"projects":"/fake/workspace/focused-app,/fake/workspace/open-app"`), sc_payload)
	testing.expect(t, !strings.contains(sc_payload, `"harnesses"`), "valid skill should not overwrite harnesses on project-only Apply")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"multi-sk","version":3}}}}}}`, sc_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	testing.expect(t, !atlas_page.skill_scope_load.loading, "scope load cleared")
	testing.expect(t, strings.contains(toast.text, "multi-sk"), toast.text)
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// 2. Fixing an invalid-scope skill passes harnesses alongside projects so core clears scope_invalid.
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 1})
	atlas_page_click({what = .Skill_Picker_Only_Focused})
	atlas_page_click({what = .Skill_Picker_Apply})
	fix_id, fix_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, fix_id != "", "sent invalid-scope fix")
	testing.expect(t, strings.contains(fix_payload, `"projects":"/fake/workspace/focused-app"`), fix_payload)
	testing.expect(t, strings.contains(fix_payload, `"harnesses":"pi"`), fix_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"bad-scope-sk","version":5}}}}}}`, fix_id))
	client_io(50)
	_ = atlas_page_tick()
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// 3. Single-skill Adopt with multi-project scope passes canonical CSV in Skill_Adopt{projects = ...}.
	atlas_page.skill_adopt = {
		active         = true,
		source_path    = strings.clone("/tmp/home/.agents/skills/new-tool"),
		slug           = strings.clone("new-tool"),
		digest         = strings.clone("dig-adopt-1"),
		can_archive    = true,
		archive_source = true,
	}
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Adopt_Single)
	atlas_skill_picker_toggle_path("/fake/workspace/focused-app")
	atlas_skill_picker_toggle_path("/fake/workspace/open-app")
	testing.expect_value(t, atlas_page.skill_adopt.projects, "/fake/workspace/focused-app,/fake/workspace/open-app")
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	ad_id, ad_payload := aa_read_cmd_frame(&sock_core, `"skill_adopt"`)
	testing.expect(t, ad_id != "", "sent skill_adopt confirm")
	testing.expect(t, strings.contains(ad_payload, `"projects":"/fake/workspace/focused-app,/fake/workspace/open-app"`), ad_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"slug":"new-tool"}}}}}}`, ad_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_adopt.active, "adopt banner closed after confirm")
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)

	client.sock = nil
}

@(test)
atlas_skills_archived_unarchive_and_remove_async :: proc(t: ^testing.T) {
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

	// 1. Parse inventory containing active + archived Deckhand skills and removable dir + symlink + read-only native skills.
	inv_json := `{"deckhand_skills":[{"name":"active-sk","description":"Active","status":"active","created_by":"user","version":2,"usage_count":1,"locked":false,"pinned":false,"allow_atlas_patches":false,"scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"skills/active-sk/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]},{"name":"arch-sk","description":"Archived","status":"archived","created_by":"user","version":3,"usage_count":0,"locked":false,"pinned":false,"allow_atlas_patches":false,"scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"skills/arch-sk/SKILL.md","assets":{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false},"shadowed_by":[]}],"native_skills":[{"name":"nat-dir","description":"Dir","harness":"pi","also_codex":true,"account":"default","source_path":"/tmp/home/.agents/skills/nat-dir","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":["/tmp/home/.pi/agent/skills/nat-dir"],"already_in_deckhand":false},{"name":"nat-link","description":"Link","harness":"claude","also_codex":false,"account":"default","source_path":"/tmp/home/.claude/skills/nat-link","is_symlink":true,"has_symlink_ancestor":false,"can_archive":false,"can_remove":true,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false},{"name":"cop-ro","description":"RO","harness":"copilot","also_codex":false,"account":"default","source_path":"/tmp/home/.copilot/skills/cop-ro","is_symlink":false,"has_symlink_ancestor":false,"can_archive":false,"can_remove":false,"file_count":0,"asset_files":[],"linked_paths":[],"already_in_deckhand":false}]}`
	atlas_skills_apply(core.Result{ok = true, data = inv_json})
	testing.expect_value(t, len(atlas_page.skills), 2)
	testing.expect_value(t, len(atlas_page.native_skills), 3)
	testing.expect(t, atlas_page.native_skills[0].can_remove && !atlas_page.native_skills[0].is_symlink, "regular native skill can_remove=true")
	testing.expect(t, atlas_page.native_skills[1].can_remove && atlas_page.native_skills[1].is_symlink, "direct symlink can_remove=true")
	testing.expect(t, !atlas_page.native_skills[2].can_remove, "copilot read-only can_remove=false")

	// 2. Archived filter pill click works.
	atlas_page_click({what = .Skill_Filter, idx = int(Atlas_Skill_Filter.Archived)})
	testing.expect_value(t, atlas_page.skill_filter, Atlas_Skill_Filter.Archived)

	// 3. Skill_Unarchive async flow on archived skill.
	toast_clear()
	atlas_page_click({what = .Skill_Unarchive, idx = 1})
	atlas_page_click({what = .Skill_Unarchive, idx = 1}) // duplicate ignored while in flight
	testing.expect(t, atlas_page.skills[1].mutating, "archived skill marked mutating")
	un_id, un_payload := aa_read_cmd_frame(&sock_core, `"skill_write"`)
	testing.expect(t, un_id != "", "sent skill_write unarchive")
	testing.expect(t, strings.contains(un_payload, `"op":"unarchive"`) && strings.contains(un_payload, `"expected_version":3`), un_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"arch-sk","version":4,"status":"active"}}}}}}`, un_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills[1].mutating, "mutating cleared on unarchive reply")
	testing.expect_value(t, toast.text, "Unarchived skill arch-sk")
	testing.expect(t, atlas_page.skills_load.loading, "skills refresh started after unarchive")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)
	aa_load_clear(&atlas_page.inst_load)
	aa_load_clear(&atlas_page.pol_load)
	aa_load_clear(&atlas_page.rules_load)

	// 4. Deckhand Skill_Remove inline confirm + async dispatch + skills_load & adopt_load refresh.
	toast_clear()
	atlas_page_click({what = .Skill_Remove_Start, idx = 0})
	testing.expect(t, atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.kind == "deckhand", "deckhand confirm active")
	testing.expect_value(t, len(aa_read_cmd_ids_now(&sock_core, `"skill_remove"`)), 0)

	atlas_page_click({what = .Skill_Remove_Confirm})
	testing.expect(t, atlas_page.skills[0].mutating, "deckhand skill marked mutating")
	rm_dh_id, rm_dh_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_dh_id != "", "sent deckhand skill_remove")
	testing.expect(t, strings.contains(rm_dh_payload, `"kind":"deckhand"`) && strings.contains(rm_dh_payload, `"name":"active-sk"`) && strings.contains(rm_dh_payload, `"expected_version":2`), rm_dh_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"kind":"deckhand","name":"active-sk","source_path":"/tmp/notes/skills/active-sk","backup_id":"rm_1","archived":true,"was_symlink":false}}}}}}`, rm_dh_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_remove_confirm.active, "confirm cleared on success")
	testing.expect(t, strings.contains(toast.text, "Removed skill active-sk"), toast.text)
	testing.expect(t, atlas_page.skills_load.loading && atlas_page.adopt_load.loading, "both skills_load and adopt_load refresh after removal")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)
	aa_load_clear(&atlas_page.adopt_load)

	// 5. Native regular dir Skill_Remove with cleanup_symlinks toggle & error recovery.
	toast_clear()
	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 2}) // copilot read-only -> ignored
	testing.expect(t, !atlas_page.skill_remove_confirm.active, "read-only native skill cannot open remove confirm")

	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 0})
	testing.expect(t, atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.cleanup_symlinks, "cleanup_symlinks defaults true when linked_paths present")
	atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
	testing.expect(t, !atlas_page.skill_remove_confirm.cleanup_symlinks, "cleanup_symlinks toggled false")
	atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
	testing.expect(t, atlas_page.skill_remove_confirm.cleanup_symlinks, "cleanup_symlinks toggled back true")
	atlas_page_click({what = .Skill_Remove_Confirm})
	testing.expect(t, atlas_page.native_skills[0].mutating, "native skill marked mutating")
	rm_nat_id, rm_nat_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_nat_id != "", "sent native skill_remove")
	testing.expect(t, strings.contains(rm_nat_payload, `"kind":"native"`) && strings.contains(rm_nat_payload, `"cleanup_symlinks":true`), rm_nat_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"permission denied"}}}}`, rm_nat_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.native_skills[0].mutating, "native mutating cleared on error")
	testing.expect(t, atlas_page.skill_remove_confirm.active, "confirm stays open on error so user can cancel or retry")
	testing.expect(t, toast.err && toast.text == "permission denied", toast.text)
	testing.expect(t, atlas_page.skills_load.loading, "skills_load refresh triggered on Skill_Remove error")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// 6. Native direct symlink Skill_Remove -> toast mentions symlink and refreshes skills_load + adopt_load.
	toast_clear()
	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 1})
	testing.expect(t, atlas_page.skill_remove_confirm.active && atlas_page.skill_remove_confirm.is_symlink, "symlink confirm active")
	atlas_page_click({what = .Skill_Remove_Confirm})
	rm_sym_id, rm_sym_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_sym_id != "", "sent native symlink skill_remove")
	testing.expect(t, strings.contains(rm_sym_payload, `"kind":"native"`) && !strings.contains(rm_sym_payload, `"cleanup_symlinks":true`), rm_sym_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"kind":"native","name":"nat-link","source_path":"/tmp/home/.claude/skills/nat-link","backup_id":"rm_2","archived":true,"was_symlink":true}}}}}}`, rm_sym_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_remove_confirm.active, "symlink confirm cleared")
	testing.expect(t, strings.contains(toast.text, "Removed symlink for nat-link"), toast.text)
	testing.expect(t, atlas_page.skills_load.loading && atlas_page.adopt_load.loading, "skills_load and adopt_load refreshed after symlink removal")

	client.sock = nil
}

@(test)
atlas_skills_review_regressions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	saved_state := state^
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state^ = saved_state
	}

	client = {}
	client.attached = false
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	defer {
		delete(client.focus_wait, heap)
		client.focus_wait = ""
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

	// Build 1,200 projects for end-to-end focus/filter/Enter regression test.
	projs := make([dynamic]core.Project, 0, 1200, context.temp_allocator)
	for i in 0 ..< 1200 {
		append(&projs, core.Project{
			id     = u64(20000 + i),
			group  = .Projects,
			name   = fmt.tprintf("proj-%04d", i),
			cwd    = fmt.tprintf("/tmp/dh-rev-proj/proj-%04d", i),
			newest = time.Time{_nsec = i64(1000 + i)},
		})
	}
	state.projects = projs
	state.selected_project = projs[0].id
	state.home_open = true
	state.focus_widget = ""

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()
	defer {
		client.attached = false
		client.sock = nil
	}

	// 1. In-process Core (`client.attached = false`): open picker on a skill at version 2,
	// focus "atlas_skill_proj_filter", type "proj-0042", and press ENTER via widget_event.
	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	sa := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 2, sa)
	append(&atlas_page.skills, Atlas_Skill_Row{
		name           = strings.clone("cas-sk", sa),
		version        = 2,
		status         = strings.clone("active", sa),
		scope_projects = strings.clone("", sa),
	})
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)

	// Set_Focus{"atlas_skill_proj_filter"} MUST be accepted by Core (FOCUS_WIDGETS).
	focus_res := core.run_command(core.Set_Focus{"atlas_skill_proj_filter"}, core.Caller{kind = .UI})
	testing.expectf(t, focus_res.ok, "Set_Focus atlas_skill_proj_filter must succeed: %s", focus_res.error)
	testing.expect_value(t, state.focus_widget, "atlas_skill_proj_filter")

	// Type "proj-0042" via widget_event, then press ENTER via widget_event.
	// Must toggle proj-0042, keep focus on atlas_skill_proj_filter, and NOT rename state.projects[0]!
	for ch in "proj-0042" {
		cev := sapp.Event{type = .CHAR, char_code = u32(ch)}
		testing.expect(t, widget_event(&cev), "CHAR consumed by widget_event")
	}
	testing.expect_value(t, tf_text(&atlas_page.skill_picker.filter), "proj-0042")
	enter_ev := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, widget_event(&enter_ev), "ENTER consumed by widget_event")
	core.inbox_drain()

	canon42 := core.scope_canonical_project("/tmp/dh-rev-proj/proj-0042", context.temp_allocator)
	testing.expect_value(t, state.focus_widget, "atlas_skill_proj_filter")
	testing.expect_value(t, state.projects[0].name, "proj-0000")
	testing.expect(t, atlas_skill_picker_has_selected(atlas_page.skill_picker.selected[:], canon42), "ENTER on sole visible match must toggle proj-0042")

	// Verify picker visible cache (item 7): calling ensure_visible repeatedly without changes does NOT recompute!
	atlas_skill_picker_ensure_visible()
	rc_before := atlas_page.skill_picker.recompute_count
	atlas_skill_picker_ensure_visible()
	atlas_skill_picker_ensure_visible()
	testing.expect_value(t, atlas_page.skill_picker.recompute_count, rc_before)
	tf_set(&atlas_page.skill_picker.filter, "proj-0099")
	atlas_skill_picker_ensure_visible()
	testing.expect_value(t, atlas_page.skill_picker.recompute_count, rc_before + 1)
	testing.expect_value(t, len(atlas_page.skill_picker.visible), 1)
	testing.expect_value(t, atlas_page.skill_picker.visible[0].name, "proj-0099")

	// Clear focus before switching to attached socketpair mode so no synchronous Set_Focus runs without a responder.
	unfocus_res := core.run_command(core.Set_Focus{""}, core.Caller{kind = .UI})
	testing.expectf(t, unfocus_res.ok, "Set_Focus clear must succeed: %s", unfocus_res.error)
	testing.expect_value(t, state.focus_widget, "")

	// Switch to attached socketpair mode for async Apply / Adopt tests.
	client.attached = true
	client.sock = &sock_win

	// 2. CAS expected_version captured on open (item 5) + picker stays open while applying and on error (item 6).
	atlas_page.skills[0].version = 5
	atlas_page_click({what = .Skill_Picker_Apply})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)

	// While Apply is in flight, toggling/canceling must be ignored.
	atlas_page_click({what = .Skill_Picker_Cancel})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	atlas_page_click({what = .Skill_Picker_Global})
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 1)

	sc_id, sc_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc_id != "", "sent skill_set_scope")
	testing.expect(t, strings.contains(sc_payload, `"expected_version":2`), fmt.tprintf("must send captured expected_version 2, got: %s", sc_payload))

	// Reply with CAS error -> picker MUST stay open with selections intact, error toasted, skills_load refreshed.
	toast_clear()
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"version mismatch for skill cas-sk"}}}}`, sc_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 1)
	testing.expect(t, toast.err && strings.contains(toast.text, "version mismatch"), toast.text)
	testing.expect(t, atlas_page.skills_load.loading, "skills_load refreshed on Apply error")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// Retry Apply -> reply ok -> picker MUST close!
	atlas_page_click({what = .Skill_Picker_Apply})
	sc2_id, _ := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc2_id != "", "sent retry skill_set_scope")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"cas-sk","version":3}}}}}}`, sc2_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.skills_load)

	// 3. Single_Confirm adopt in flight locks picker row toggles / pills / cancel (item 10).
	atlas_page.skill_adopt = {
		active         = true,
		source_path    = strings.clone("/tmp/home/.agents/skills/lock-tool"),
		slug           = strings.clone("lock-tool"),
		digest         = strings.clone("dig-lock-1"),
		can_archive    = true,
		archive_source = true,
	}
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Adopt_Single)
	atlas_skill_picker_toggle_path("/tmp/dh-rev-proj/proj-0042")
	testing.expect_value(t, atlas_page.skill_adopt.projects, canon42)

	// Start Single_Confirm -> in flight!
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	testing.expect(t, atlas_page.skill_adopt_load.loading && atlas_page.skill_adopt_op == .Single_Confirm, "Single_Confirm in flight")

	// Attempts to toggle rows / set global / cancel picker MUST be ignored while Single_Confirm is in flight!
	if len(atlas_page.skill_picker.visible_paths) > 0 {
		atlas_page_click({what = .Skill_Picker_Toggle_Row, idx = 0})
	}
	atlas_page_click({what = .Skill_Picker_Global})
	atlas_page_click({what = .Skill_Picker_Cancel})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Adopt_Single)
	testing.expect_value(t, atlas_page.skill_adopt.projects, canon42)

	ad_id, _ := aa_read_cmd_frame(&sock_core, `"skill_adopt"`)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"slug":"lock-tool"}}}}}}`, ad_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skill_adopt.active, "adopt cleared on reply")
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)

	// 4. Archived (N) count respects matches_tab_scope and search query q (item 11).
	clear(&atlas_page.skills)
	append(&atlas_page.skills, Atlas_Skill_Row{
		name              = strings.clone("arch-match-a", sa),
		description       = strings.clone("deploy helper", sa),
		status            = strings.clone("archived", sa),
		matches_tab_scope = true,
	})
	append(&atlas_page.skills, Atlas_Skill_Row{
		name              = strings.clone("arch-out-of-scope", sa),
		description       = strings.clone("deploy other", sa),
		status            = strings.clone("archived", sa),
		matches_tab_scope = false,
	})
	append(&atlas_page.skills, Atlas_Skill_Row{
		name              = strings.clone("arch-match-b", sa),
		description       = strings.clone("lint helper", sa),
		status            = strings.clone("archived", sa),
		matches_tab_scope = true,
	})
	append(&atlas_page.skills, Atlas_Skill_Row{
		name              = strings.clone("active-deploy", sa),
		description       = strings.clone("deploy active", sa),
		status            = strings.clone("active", sa),
		matches_tab_scope = true,
	})
	testing.expect_value(t, atlas_archived_skills_count(""), 2)
	testing.expect_value(t, atlas_archived_skills_count("deploy"), 1)
	testing.expect_value(t, atlas_archived_skills_count("lint"), 1)
	testing.expect_value(t, atlas_archived_skills_count("nomatch"), 0)

	client.sock = nil
}

@(test)
atlas_skill_picker_symlink_canonical_no_duplicate :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	tmp_root := fmt.tprintf("/tmp/dh-sk-sym-%d", time.now()._nsec)
	real_dir := fmt.tprintf("%s/real-repo", tmp_root)
	link_dir := fmt.tprintf("%s/link-repo", tmp_root)
	testing.expect(t, os.make_directory_all(real_dir) == nil, "mkdir real_dir")
	defer os.remove_all(tmp_root)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_dir, context.temp_allocator), strings.clone_to_cstring(link_dir, context.temp_allocator)) == .OK, "symlink link_dir -> real_dir")

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_toast := toast
	saved_state := state^
	toast = {}
	defer {
		toast_clear()
		toast = saved_toast
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state^ = saved_state
	}

	client = {}
	client.attached = false
	client.main = sync.current_thread_id()

	canon := core.scope_canonical_project(real_dir, context.temp_allocator)
	testing.expect(t, canon != "" && canon != link_dir, fmt.tprintf("expected canonical real path distinct from symlink, got canon=%q link=%q", canon, link_dir))

	projs := make([dynamic]core.Project, 0, 1, context.temp_allocator)
	append(&projs, core.Project{
		id     = 31001,
		group  = .Projects,
		name   = "Symlinked App",
		cwd    = link_dir,
		newest = time.Time{_nsec = 5000},
	})
	state.projects = projs
	state.selected_project = 31001
	state.home_open = true
	state.focus_widget = ""
	state.open_sessions = {}
	state.sidebar.pinned_projects = {}

	atlas_page = {tab = .Skills_Rules, prev_tab = .Skills_Rules, active_file = -1, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	sa := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 1, sa)
	append(&atlas_page.skills, Atlas_Skill_Row{
		name           = strings.clone("sym-sk", sa),
		version        = 1,
		status         = strings.clone("active", sa),
		scope_projects = strings.clone(canon, sa),
	})

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect_value(t, len(atlas_page.skill_picker.all_options), 1)
	testing.expect_value(t, len(atlas_page.skill_picker.visible), 1)
	if len(atlas_page.skill_picker.visible) == 1 {
		row := atlas_page.skill_picker.visible[0]
		testing.expect(t, row.selected, "single canonical row must be selected")
		testing.expect(t, row.focused, "single canonical row must keep focused badge")
		testing.expect_value(t, row.name, "Symlinked App")
		testing.expect_value(t, row.canonical, canon)
	}

	// "Only <name>" pill matches the single canonical selected project, and clicking it keeps the same canonical path.
	focused_proj := core.scope_canonical_project(link_dir, context.temp_allocator)
	testing.expect_value(t, focused_proj, canon)
	testing.expect(t, len(atlas_page.skill_picker.selected) == 1 && atlas_page.skill_picker.selected[0] == focused_proj, "Only <name> must be active")

	// Toggling row 0 deselects the single canonical entry, and toggling again re-selects it.
	atlas_page_click({what = .Skill_Picker_Toggle_Row, idx = 0})
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 0)
	atlas_page_click({what = .Skill_Picker_Toggle_Row, idx = 0})
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 1)
	if len(atlas_page.skill_picker.selected) == 1 {
		testing.expect_value(t, atlas_page.skill_picker.selected[0], canon)
	}
	// Clicking "Only <name>" also sets the exact same single canonical selection.
	atlas_page_click({what = .Skill_Picker_Global})
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 0)
	atlas_page_click({what = .Skill_Picker_Only_Focused})
	testing.expect_value(t, len(atlas_page.skill_picker.selected), 1)
	if len(atlas_page.skill_picker.selected) == 1 {
		testing.expect_value(t, atlas_page.skill_picker.selected[0], canon)
	}
}
