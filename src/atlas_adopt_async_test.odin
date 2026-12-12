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
	atlas_load_clear(l, abandon = false)
}

@(private = "file")
aa_atlas_cleanup :: proc() {
	atlas_page_cleanup()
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Instruction adopt preview: non-blocking dispatch, no parse error toast while pending,
	//    superseding with a second preview abandons the first so a late first reply cannot overwrite.
	t0 := time.tick_now()
	atlas_inst_adopt_preview("/tmp/home/.claude/CLAUDE.md", "global")
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "atlas_inst_adopt_preview must not block for CLIENT_WAIT")
	testing.expect(t, atlas_op_in_flight(.Inst_Adopt_Preview, "/tmp/home/.claude/CLAUDE.md"), "inst adopt preview loading")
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
	_, ia_stale := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	testing.expect(t, !ia_stale && atlas_op_in_flight(.Inst_Adopt_Preview), "stale first preview reply ignored")

	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/pi.md","target":"pi","harness":"pi","account":"default","digest":"fresh2","bytes":42,"conflict":true,"has_symlink_ancestor":false,"can_archive":true}}}}}}`, inst_id2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Inst_Adopt_Preview), "inst adopt preview loading cleared")
	if ia_d, ia_ok := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt); testing.expect(t, ia_ok, "inst adopt preview banner active") {
		testing.expect_value(t, ia_d.digest, "fresh2")
		testing.expect_value(t, ia_d.target, "pi")
		testing.expect_value(t, ia_d.bytes, 42)
		testing.expect(t, ia_d.can_archive && ia_d.archive_source, "can_archive defaults archive_source true")
	}
	testing.expect_value(t, toast.text, "")

	// 2. Single skill adopt preview: non-blocking dispatch, populates skill_adopt on late reply.
	t1 := time.tick_now()
	atlas_skill_adopt_preview("/tmp/home/.agents/skills/tdd")
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "atlas_skill_adopt_preview must not block for CLIENT_WAIT")
	testing.expect(t, atlas_op_in_flight(.Skill_Adopt_Preview), "skill adopt preview loading")
	testing.expect_value(t, toast.text, "")
	sk_id := aa_read_cmd_id(&sock_core, `"skill_adopt"`)
	testing.expect(t, sk_id != "", "received skill_adopt preview")

	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.agents/skills/tdd","slug":"tdd","description":"Test driven","harness":"pi","account":"default","digest":"skdig1","file_count":1,"asset_files":["scripts/run.sh"],"conflict":false,"has_symlink_ancestor":false,"can_archive":true}}}}}}`, sk_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Skill_Adopt_Preview), "skill adopt preview loading cleared")
	if sa_d, sa_ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, sa_ok, "skill adopt banner active") {
		testing.expect_value(t, sa_d.slug, "tdd")
		testing.expect_value(t, sa_d.digest, "skdig1")
		testing.expect_value(t, sa_d.file_count, 1)
	}
	testing.expect_value(t, toast.text, "")

	// 3. Single and bulk previews supersede each other, but a second bulk click is ignored.
	atlas_skills_adopt_all_preview()
	old_bulk := aa_read_cmd_id(&sock_core, `"skills_adopt_all"`)
	atlas_skill_adopt_preview("/tmp/demo")
	old_single := aa_read_cmd_id(&sock_core, `"skill_adopt"`)
	testing.expect(t, old_bulk in client.abandoned, "single preview supersedes bulk")
	t2 := time.tick_now()
	atlas_skills_adopt_all_preview()
	testing.expectf(t, time.tick_since(t2) < CLIENT_WAIT, "atlas_skills_adopt_all_preview must not block for CLIENT_WAIT")
	testing.expect(t, old_single in client.abandoned, "bulk preview supersedes single")
	testing.expect(t, atlas_op_in_flight(.Skills_Adopt_All_Preview), "bulk adopt preview loading")
	testing.expect_value(t, toast.text, "")

	// Double-click while in flight must NOT dispatch a second skills_adopt_all command.
	atlas_skills_adopt_all_preview()
	bulk_ids := aa_read_cmd_ids_now(&sock_core, `"skills_adopt_all"`)
	testing.expect_value(t, len(bulk_ids), 1)
	if len(bulk_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"count":3,"digest":"bulkdig1","skipped":[{{"name":"dup"}}]}}}}}}`, bulk_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_op_in_flight(.Skills_Adopt_All_Preview), "bulk preview loading cleared")
		_, single_still := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
		testing.expect(t, !single_still, "single skill adopt banner cleared by bulk preview")
		if ba_d, ba_ok := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All); testing.expect(t, ba_ok, "bulk adopt banner active") {
			testing.expect_value(t, ba_d.count, 3)
			testing.expect_value(t, ba_d.skipped_count, 1)
			testing.expect_value(t, ba_d.digest, "bulkdig1")
		}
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Instruction adopt confirm: non-blocking, guards double-submit, refreshes ONLY after reply.
	atlas_drawer_set(Atlas_Drawer_Inst_Adopt{
		source_path    = strings.clone("/tmp/home/.pi/agent/AGENTS.md"),
		dest_path      = strings.clone("/tmp/notes/AGENTS.md"),
		target         = strings.clone("global"),
		harness        = strings.clone("pi"),
		account        = strings.clone("default"),
		digest         = strings.clone("instdig"),
		can_archive    = true,
		archive_source = true,
	})
	t0 := time.tick_now()
	atlas_page_click({what = .Inst_Adopt_Confirm})
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "Inst_Adopt_Confirm must not block")
	testing.expect(t, atlas_op_in_flight(.Inst_Adopt_Confirm), "inst confirm in flight")
	testing.expect(t, !atlas_page.res[.Instructions].load.async.active, "refresh must NOT start before confirm completes")

	// Double-click confirm and cancel must both be ignored while confirm is in flight.
	atlas_page_click({what = .Inst_Adopt_Confirm})
	atlas_page_click({what = .Inst_Adopt_Cancel})
	_, ia_open := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
	testing.expect(t, ia_open, "banner stays open while confirm is in flight")
	inst_c_ids := aa_read_cmd_ids_now(&sock_core, `"instructions_adopt"`)
	testing.expect_value(t, len(inst_c_ids), 1)
	if len(inst_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopt_id":"ad1"}}}}}}`, inst_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		_, ia_after := atlas_page.drawer.(Atlas_Drawer_Inst_Adopt)
		testing.expect(t, !ia_after && !atlas_op_in_flight(.Inst_Adopt_Confirm), "inst adopt cleared after confirm reply")
		testing.expect_value(t, toast.text, "Adopted instructions into global")
		testing.expect(t, !toast.err, "no error toast on confirm success")
		testing.expect(t, atlas_page.res[.Instructions].load.async.active, "instructions refresh triggered after confirm reply")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	for res in Atlas_Resource do aa_load_clear(&atlas_page.res[res].load)

	// 2. Single skill adopt confirm: non-blocking, guards double-submit, refreshes after reply.
	toast_clear()
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
		source_path    = strings.clone("/tmp/home/.agents/skills/tdd"),
		slug           = strings.clone("tdd"),
		harness        = strings.clone("pi"),
		account        = strings.clone("default"),
		digest         = strings.clone("skdig"),
		can_archive    = true,
		archive_source = true,
	})
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	atlas_page_click({what = .Native_Skill_Adopt_Confirm}) // duplicate ignored
	sk_c_ids := aa_read_cmd_ids_now(&sock_core, `"skill_adopt"`)
	testing.expect_value(t, len(sk_c_ids), 1)
	testing.expect(t, !atlas_page.res[.Skills].load.async.active, "skills refresh waits for confirm reply")
	if len(sk_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopt_id":"ad2","slug":"tdd"}}}}}}`, sk_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		_, sa_after := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
		testing.expect(t, !sa_after && !atlas_op_in_flight(.Skill_Adopt_Confirm), "skill adopt cleared")
		testing.expect_value(t, toast.text, "Adopted skill tdd into Deckhand")
		testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh triggered after confirm reply")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	for res in Atlas_Resource do aa_load_clear(&atlas_page.res[res].load)

	// 3. Bulk adopt-all confirm: non-blocking, double-submit guarded, parses adopted_count on late reply.
	toast_clear()
	atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{
		count          = 2,
		digest         = strings.clone("bulkdig2"),
		archive_source = true,
	})
	atlas_skills_adopt_all_confirm()
	atlas_skills_adopt_all_confirm() // duplicate ignored
	testing.expect_value(t, toast.text, "")
	bulk_c_ids := aa_read_cmd_ids_now(&sock_core, `"skills_adopt_all"`)
	testing.expect_value(t, len(bulk_c_ids), 1)
	if len(bulk_c_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"adopted_count":2,"failed":[]}}}}}}`, bulk_c_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		_, ba_after := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
		testing.expect(t, !ba_after && !atlas_op_in_flight(.Skills_Adopt_All_Confirm), "bulk adopt cleared")
		testing.expect_value(t, toast.text, "Adopted 2 native skill(s) into Deckhand")
		testing.expect(t, !toast.err, "bulk adopt ok toast")
		testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh triggered after bulk confirm")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	for res in Atlas_Resource do aa_load_clear(&atlas_page.res[res].load)

	// 4. Skills trust-all: non-blocking, double-submit guarded, parses trusted_count on late reply.
	toast_clear()
	atlas_skills_trust_all_run()
	atlas_skills_trust_all_run() // duplicate ignored
	testing.expect(t, atlas_op_in_flight(.Skills_Trust_All), "trust-all loading")
	testing.expect_value(t, toast.text, "")
	testing.expect(t, !atlas_page.res[.Skills].load.async.active, "skills refresh waits for trust-all reply")
	tr_ids := aa_read_cmd_ids_now(&sock_core, `"skills_trust_all"`)
	testing.expect_value(t, len(tr_ids), 1)
	if len(tr_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"trusted_count":3,"failed":[]}}}}}}`, tr_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_op_in_flight(.Skills_Trust_All), "trust-all cleared")
		testing.expect_value(t, toast.text, "Synced updated files for 3 skill(s)")
		testing.expect(t, !toast.err, "trust-all ok toast")
		testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh triggered after trust-all")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// 5. Adoption restore: conflict opens overwrite confirm banner, then confirm succeeds asynchronously.
	toast_clear()
	atlas_page.tab = .History_Safety
	aa := atlas_res_reset_arena(.Adoptions)
	adopts := make([dynamic]core.Atlas_Wire_Adoption, 0, 1, aa)
	append(&adopts, core.Atlas_Wire_Adoption{
		id          = strings.clone("adopt-1", aa),
		kind        = strings.clone("instruction", aa),
		harness     = strings.clone("pi", aa),
		account     = strings.clone("default", aa),
		source_path = strings.clone("/tmp/home/.pi/agent/AGENTS.md", aa),
		dest_path   = strings.clone("/tmp/notes/AGENTS.md", aa),
		archived    = true,
		restored    = false,
	})
	atlas_page.adoptions = adopts[:]
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0})
	atlas_page_click({what = .Adoption_Restore_Keep, idx = 0}) // duplicate ignored
	rest_ids1 := aa_read_cmd_ids_now(&sock_core, `"adoption_restore"`)
	testing.expect_value(t, len(rest_ids1), 1)
	if len(rest_ids1) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"file already exists at source_path"}}}}`, rest_ids1[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.adopt_restore_async.active, "restore loading cleared on conflict")
		ar_c, ar_ok := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
		testing.expect(t, ar_ok && ar_c.force_overwrite, "conflict opens overwrite confirmation banner")
	}
	atlas_page_click({what = .Adoption_Restore_Confirm})
	rest_ids2 := aa_read_cmd_ids_now(&sock_core, `"adoption_restore"`)
	testing.expect_value(t, len(rest_ids2), 1)
	if len(rest_ids2) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"id":"adopt-1","source_path":"/tmp/home/.pi/agent/AGENTS.md","dest_path":"/tmp/notes/AGENTS.md","restored":true,"removed_deckhand_copy":false}}}}}}`, rest_ids2[0]))
		client_io(50)
		_ = atlas_page_tick()
		_, ar_after := atlas_page.drawer.(Atlas_Drawer_Adopt_Restore)
		testing.expect(t, !ar_after && !atlas_page.adopt_restore_async.active, "restore confirm cleared")
		testing.expect_value(t, toast.text, "Restored original AGENTS.md")
	}
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	for res in Atlas_Resource do aa_load_clear(&atlas_page.res[res].load)

	// 6. Skill_Set_Scope (atlas_skill_toggle_harness): non-blocking + refreshes after reply.
	toast_clear()
	atlas_page.tab = .Skills_Rules
	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 1, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name    = strings.clone("demo-sk", sa),
		version = 1,
	})
	atlas_skill_toggle_harness(atlas_page.skills[0], 1) // All -> pi
	atlas_skill_toggle_harness(atlas_page.skills[0], 2) // duplicate ignored while in flight
	sc_ids := aa_read_cmd_ids_now(&sock_core, `"skill_set_scope"`)
	testing.expect_value(t, len(sc_ids), 1)
	testing.expect(t, !atlas_page.res[.Skills].load.async.active, "skills refresh waits for skill_set_scope reply")
	if len(sc_ids) == 1 {
		aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"demo-sk","version":2}}}}}}`, sc_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_op_in_flight(.Skill_Scope), "skill scope cleared")
		testing.expect_value(t, toast.text, "demo-sk → pi")
		testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh started after scope update")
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	// 1. Confirm error keeps banner open and toasts the error.
	atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{
		count          = 2,
		digest         = strings.clone("olddig"),
		archive_source = true,
	})
	atlas_skills_adopt_all_confirm()
	err_id := aa_read_cmd_id(&sock_core, `"skills_adopt_all"`)
	testing.expect(t, err_id != "", "sent bulk confirm")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"expected_digest mismatch"}}}}`, err_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Skills_Adopt_All_Confirm), "loading cleared on error")
	_, ba_open := atlas_page.drawer.(Atlas_Drawer_Skills_Adopt_All)
	testing.expect(t, ba_open, "banner kept open on error so user can cancel or retry")
	testing.expect(t, toast.err && toast.text == "expected_digest mismatch", "error toast shown")
	atlas_drawer_clear()

	// 2. Cancel during an in-flight preview abandons it so a late reply does not pop open a banner.
	toast_clear()
	atlas_skill_adopt_preview("/tmp/home/.agents/skills/late")
	cancel_id := aa_read_cmd_id(&sock_core, `"skill_adopt"`)
	testing.expect(t, cancel_id != "", "sent skill preview")
	atlas_page_click({what = .Native_Skill_Adopt_Cancel})
	testing.expect(t, !atlas_op_in_flight(.Skill_Adopt_Preview), "cancel cleared preview loading")
	testing.expect(t, cancel_id in client.abandoned, "cancelled preview request abandoned")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":true,"source_path":"/tmp/home/.agents/skills/late","slug":"late","digest":"d1","can_archive":true}}}}}}`, cancel_id))
	client_io(50)
	_ = atlas_page_tick()
	_, sa_reopen := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	testing.expect(t, !sa_reopen, "late cancelled preview must not reopen banner")

	// 3. Timeout past ATLAS_ACTION_TIMEOUT abandons req_id, clears loading, toasts background status, and refreshes.
	toast_clear()
	atlas_skills_trust_all_run()
	to_id := aa_read_cmd_id(&sock_core, `"skills_trust_all"`)
	testing.expect(t, to_id != "", "sent trust-all")
	atlas_page.ops[0].async.sent_at = time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Skills_Trust_All), "trust-all loading cleared on timeout")
	testing.expect(t, to_id in client.abandoned, "timed-out action abandoned")
	testing.expect(t, !toast.err && toast.text == "Still running in the background — refreshing", "background refresh toast shown")

	// 4. Link loss clears in-flight preview and toasts LOST_NOTE.
	toast_clear()
	atlas_inst_adopt_preview("/tmp/home/.pi/agent/AGENTS.md", "global")
	_ = aa_read_cmd_id(&sock_core, `"instructions_adopt"`)
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, !atlas_op_in_flight(.Inst_Adopt_Preview), "inst adopt loading cleared on link loss")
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
	// and verify option ordering, no 12-row cap, search, and moved/missing assigned project retention.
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
	// the one project picker's options (sp_project_options; its own test has the rest of the order)
	all_opts := sp_project_options(selected_init[:])

	// Excluded projects must never appear; the moved selected project must, checked and badged.
	for o in all_opts {
		testing.expect(t, o.label != "remote-one" && o.label != "temp-one" && o.label != "chats-one", "excluded project leaked into picker")
	}
	testing.expect_value(t, len(all_opts), 1204) // uncapped (ui_picker virtualizes): 1200 + pinned + open + focused + moved selected
	if len(all_opts) == 1204 {
		testing.expect_value(t, all_opts[0].id, "/moved/legacy-repo")
		testing.expect(t, all_opts[0].checked && all_opts[0].badge == "missing", "currently selected missing/moved project sorts first, checked")
		testing.expect_value(t, all_opts[1].id, "/fake/workspace/open-app") // open
		testing.expect_value(t, all_opts[2].id, "/fake/workspace/pinned-app") // then pinned
		testing.expect_value(t, all_opts[3].id, "/fake/workspace/proj-1199") // then the newest
		testing.expect_value(t, all_opts[4].id, "/fake/workspace/proj-1198")
	}

	// Search across all 1,200+ projects finds a deep match beyond row 12.
	hits := 0
	for o in all_opts {
		if _, _, _, ok := picker_score_option("proj-0042", o); ok {
			hits += 1
			testing.expect_value(t, o.id, "/fake/workspace/proj-0042")
		}
	}
	testing.expect_value(t, hits, 1)

	// Scope pill label formatting
	p1 := [1]string{"/a/deckhand"}
	p2 := [2]string{"/a/deckhand", "/b/keel"}
	p3 := [3]string{"/a/p1", "/b/p2", "/c/p3"}
	testing.expect_value(t, atlas_skill_scope_pill_label(core.Atlas_Wire_Deckhand_Skill{}, context.temp_allocator), "Scope: All projects ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(core.Atlas_Wire_Deckhand_Skill{scope_projects = p1[:]}, context.temp_allocator), "Scope: deckhand ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(core.Atlas_Wire_Deckhand_Skill{scope_projects = p2[:]}, context.temp_allocator), "Scope: deckhand, keel ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(core.Atlas_Wire_Deckhand_Skill{scope_projects = p3[:]}, context.temp_allocator), "Scope: 3 projects ▾")
	testing.expect_value(t, atlas_skill_scope_pill_label(core.Atlas_Wire_Deckhand_Skill{scope_invalid = true}, context.temp_allocator), "Scope: Invalid — Fix ▾")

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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 2, sa)
	sp_moved := make([]string, 1, sa)
	sp_moved[0] = strings.clone("/moved/legacy-repo", sa)
	sh_pi := make([]string, 1, sa)
	sh_pi[0] = strings.clone("pi", sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name           = strings.clone("multi-sk", sa),
		version        = 2,
		status         = strings.clone("active", sa),
		scope_projects = sp_moved,
	})
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name            = strings.clone("bad-scope-sk", sa),
		version         = 4,
		status          = strings.clone("active", sa),
		scope_harnesses = sh_pi,
		scope_invalid   = true,
	})

	// 1. Open floating picker on multi-sk, remove moved project, add two projects, press Enter (Apply) -> sends canonical CSV.
	aa_toggle_opt :: proc(raw_path: string) {
		canon := core.scope_canonical_project(raw_path, context.temp_allocator)
		for &opt in picker.options {
			if opt.id == canon {
				opt.checked = !opt.checked
				if picker.cb.on_toggle != nil do picker.cb.on_toggle(opt.id, opt.checked, picker.cb.user_data)
				return
			}
		}
	}
	aa_preset :: proc(pid: string) {
		for pr, pi in picker.presets {
			if pr.id == pid {
				picker_run_preset(pi)
				return
			}
		}
	}
	enter_ev := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect(t, picker_is(.Skill_Scope), "floating skill scope picker open")
	testing.expect_value(t, picker_checked_count(), 1)
	aa_toggle_opt("/moved/legacy-repo")
	testing.expect_value(t, picker_checked_count(), 0)
	aa_toggle_opt("/fake/workspace/focused-app")
	aa_toggle_opt("/fake/workspace/open-app")
	testing.expect(t, picker_event(&enter_ev), "Enter applies floating multi-select picker")
	testing.expect(t, !picker_open(), "floating picker closes on Apply")
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	testing.expect(t, atlas_op_in_flight(.Skill_Scope), "skill_set_scope in flight")

	sc_id, sc_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc_id != "", "sent skill_set_scope")
	// the order follows sp_project_options (Settings' project first; none here, so the open one)
	testing.expect(t, strings.contains(sc_payload, `"projects":"/fake/workspace/open-app,/fake/workspace/focused-app"`), sc_payload)
	testing.expect(t, !strings.contains(sc_payload, `"harnesses"`), "valid skill should not overwrite harnesses on project-only Apply")
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"multi-sk","version":3}}}}}}`, sc_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	testing.expect(t, !atlas_op_in_flight(.Skill_Scope), "scope load cleared")
	testing.expect(t, strings.contains(toast.text, "multi-sk"), toast.text)
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// 2. Fixing an invalid-scope skill passes harnesses alongside projects so core clears scope_invalid.
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 1})
	aa_preset("only_focused")
	testing.expect(t, picker_event(&enter_ev), "Enter applies only_focused")
	fix_id, fix_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, fix_id != "", "sent invalid-scope fix")
	testing.expect(t, strings.contains(fix_payload, `"projects":"/fake/workspace/focused-app"`), fix_payload)
	testing.expect(t, strings.contains(fix_payload, `"harnesses":"pi"`), fix_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"bad-scope-sk","version":5}}}}}}`, fix_id))
	client_io(50)
	_ = atlas_page_tick()
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// 3. Single-skill Adopt with multi-project scope applies projects on Done (not live before Done), then passes canonical CSV in Skill_Adopt.
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
		source_path    = strings.clone("/tmp/home/.agents/skills/new-tool"),
		slug           = strings.clone("new-tool"),
		digest         = strings.clone("dig-adopt-1"),
		can_archive    = true,
		archive_source = true,
	})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Adopt_Single)
	aa_toggle_opt("/fake/workspace/focused-app")
	aa_toggle_opt("/fake/workspace/open-app")
	if sa_d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok, "adopt drawer open") {
		testing.expect_value(t, sa_d.projects, "")
	}
	testing.expect(t, picker_event(&enter_ev), "Enter (Done) commits adopt project scope")
	if sa_d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok, "adopt drawer open") {
		testing.expect_value(t, sa_d.projects, "/fake/workspace/open-app,/fake/workspace/focused-app") // sp_project_options' order
	}
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	ad_id, ad_payload := aa_read_cmd_frame(&sock_core, `"skill_adopt"`)
	testing.expect(t, ad_id != "", "sent skill_adopt confirm")
	testing.expect(t, strings.contains(ad_payload, `"projects":"/fake/workspace/open-app,/fake/workspace/focused-app"`), ad_payload) // sp_project_options' order
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"slug":"new-tool"}}}}}}`, ad_id))
	client_io(50)
	_ = atlas_page_tick()
	_, sa_closed := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	testing.expect(t, !sa_closed, "adopt banner closed after confirm")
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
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
	testing.expect(t, atlas_skill_mutating(atlas_page.skills[1].name), "archived skill marked mutating")
	un_id, un_payload := aa_read_cmd_frame(&sock_core, `"skill_write"`)
	testing.expect(t, un_id != "", "sent skill_write unarchive")
	testing.expect(t, strings.contains(un_payload, `"op":"unarchive"`) && strings.contains(un_payload, `"expected_version":3`), un_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"arch-sk","version":4,"status":"active"}}}}}}`, un_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_skill_mutating(atlas_page.skills[1].name), "mutating cleared on unarchive reply")
	testing.expect_value(t, toast.text, "Restored skill arch-sk")
	testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills refresh started after unarchive")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	for res in Atlas_Resource do aa_load_clear(&atlas_page.res[res].load)

	// 4. Deckhand Skill_Remove inline confirm + async dispatch + skills_load & adopt_load refresh.
	toast_clear()
	atlas_page_click({what = .Skill_Remove_Start, idx = 0})
	rm_d1, rm_ok1 := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, rm_ok1 && rm_d1.kind == "deckhand", "deckhand confirm active")
	testing.expect_value(t, len(aa_read_cmd_ids_now(&sock_core, `"skill_remove"`)), 0)

	atlas_page_click({what = .Skill_Remove_Confirm})
	testing.expect(t, atlas_skill_mutating(atlas_page.skills[0].name), "deckhand skill marked mutating")
	rm_dh_id, rm_dh_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_dh_id != "", "sent deckhand skill_remove")
	testing.expect(t, strings.contains(rm_dh_payload, `"kind":"deckhand"`) && strings.contains(rm_dh_payload, `"name":"active-sk"`) && strings.contains(rm_dh_payload, `"expected_version":2`), rm_dh_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"kind":"deckhand","name":"active-sk","source_path":"/tmp/notes/skills/active-sk","backup_id":"rm_1","archived":true,"was_symlink":false}}}}}}`, rm_dh_id))
	client_io(50)
	_ = atlas_page_tick()
	_, rm_still1 := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, !rm_still1, "confirm cleared on success")
	testing.expect(t, strings.contains(toast.text, "Removed skill active-sk"), toast.text)
	testing.expect(t, atlas_page.res[.Skills].load.async.active && atlas_page.res[.Adoptions].load.async.active, "both skills_load and adopt_load refresh after removal")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)
	aa_load_clear(&atlas_page.res[.Adoptions].load)

	// 5. Native regular dir Skill_Remove with cleanup_symlinks toggle & error recovery.
	toast_clear()
	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 2}) // copilot read-only -> ignored
	_, rm_ro := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, !rm_ro, "read-only native skill cannot open remove confirm")

	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 0})
	rm_d2, rm_ok2 := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, rm_ok2 && rm_d2.cleanup_symlinks, "cleanup_symlinks defaults true when linked_paths present")
	atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
	rm_d3, _ := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, !rm_d3.cleanup_symlinks, "cleanup_symlinks toggled false")
	atlas_page_click({what = .Skill_Remove_Toggle_Symlinks})
	rm_d4, _ := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, rm_d4.cleanup_symlinks, "cleanup_symlinks toggled back true")
	atlas_page_click({what = .Skill_Remove_Confirm})
	testing.expect(t, atlas_row_mutating(.Skill_Remove, atlas_page.native_skills[0].source_path), "native skill marked mutating")
	rm_nat_id, rm_nat_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_nat_id != "", "sent native skill_remove")
	testing.expect(t, strings.contains(rm_nat_payload, `"kind":"native"`) && strings.contains(rm_nat_payload, `"cleanup_symlinks":true`), rm_nat_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"permission denied"}}}}`, rm_nat_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_row_mutating(.Skill_Remove, atlas_page.native_skills[0].source_path), "native mutating cleared on error")
	_, rm_err_open := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, rm_err_open, "confirm stays open on error so user can cancel or retry")
	testing.expect(t, toast.err && toast.text == "permission denied", toast.text)
	testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills_load refresh triggered on Skill_Remove error")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// 6. Native direct symlink Skill_Remove -> toast mentions symlink and refreshes skills_load + adopt_load.
	toast_clear()
	atlas_page_click({what = .Native_Skill_Remove_Start, idx = 1})
	rm_d5, rm_ok5 := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, rm_ok5 && rm_d5.is_symlink, "symlink confirm active")
	atlas_page_click({what = .Skill_Remove_Confirm})
	rm_sym_id, rm_sym_payload := aa_read_cmd_frame(&sock_core, `"skill_remove"`)
	testing.expect(t, rm_sym_id != "", "sent native symlink skill_remove")
	testing.expect(t, strings.contains(rm_sym_payload, `"kind":"native"`) && !strings.contains(rm_sym_payload, `"cleanup_symlinks":true`), rm_sym_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"kind":"native","name":"nat-link","source_path":"/tmp/home/.claude/skills/nat-link","backup_id":"rm_2","archived":true,"was_symlink":true}}}}}}`, rm_sym_id))
	client_io(50)
	_ = atlas_page_tick()
	_, rm_sym_after := atlas_page.drawer.(Atlas_Drawer_Skill_Remove)
	testing.expect(t, !rm_sym_after, "symlink confirm cleared")
	testing.expect(t, strings.contains(toast.text, "Removed the link nat-link. Restore it from Settings › Skills › Archived."), toast.text)
	testing.expect(t, atlas_page.res[.Skills].load.async.active && atlas_page.res[.Adoptions].load.async.active, "skills_load and adopt_load refreshed after symlink removal")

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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()
	defer {
		client.attached = false
		client.sock = nil
	}

	// 1. Open floating picker on a skill at version 2, type "proj-0042" into picker search,
	// navigate + press SPACE to toggle proj-0042 (without renaming state.projects[0]!).
	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 2, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name    = strings.clone("cas-sk", sa),
		version = 2,
		status  = strings.clone("active", sa),
	})
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect(t, picker_is(.Skill_Scope), "floating picker open")
	testing.expect_value(t, len(picker.options), 1200)

	for ch in "proj-0042" {
		cev := sapp.Event{type = .CHAR, char_code = u32(ch)}
		testing.expect(t, picker_event(&cev), "CHAR consumed by picker_event")
	}
	testing.expect_value(t, tf_text(&picker.search), "proj-0042")
	testing.expect_value(t, len(picker.rows), 1)
	down_ev := sapp.Event{type = .KEY_DOWN, key_code = .DOWN}
	space_ev := sapp.Event{type = .KEY_DOWN, key_code = .SPACE}
	enter_ev := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	testing.expect(t, picker_event(&down_ev), "DOWN activates nav")
	testing.expect(t, picker_event(&space_ev), "SPACE toggles proj-0042")

	canon42 := core.scope_canonical_project("/tmp/dh-rev-proj/proj-0042", context.temp_allocator)
	testing.expect_value(t, state.projects[0].name, "proj-0000")
	sel_now := picker_selected_ids(context.temp_allocator)
	testing.expect(t, atlas_skill_picker_has_selected(sel_now, canon42), "SPACE on sole visible match must toggle proj-0042")

	// Switch to attached socketpair mode for async Apply / Adopt tests.
	client.attached = true
	client.sock = &sock_win

	// 2. CAS expected_version captured on open (2 even if row mutates to 5);
	// on Apply, floating picker closes cleanly and skill_picker clears so CAS error never leaves stale invisible state!
	atlas_page.skills[0].version = 5
	testing.expect(t, picker_event(&enter_ev), "Enter applies skill scope")
	testing.expect(t, !picker_open(), "floating picker closed on Apply")
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	testing.expect(t, atlas_op_in_flight(.Skill_Scope), "Skill_Set_Scope in flight")

	// While Apply is in flight, reopening Scope picker must be ignored.
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect(t, !picker_open(), "cannot reopen picker while Skill_Set_Scope is in flight")

	sc_id, sc_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc_id != "", "sent skill_set_scope")
	testing.expect(t, strings.contains(sc_payload, `"expected_version":2`), fmt.tprintf("must send captured expected_version 2, got: %s", sc_payload))

	// Reply with CAS error -> skill_picker stays .None (not stuck invisible!), Esc isn't swallowed, error toasted, skills_load refreshed, next click opens immediately!
	toast_clear()
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"version mismatch for skill cas-sk"}}}}`, sc_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	testing.expect(t, !picker_open(), "picker not stuck open after CAS error")
	esc_ev := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	testing.expect(t, !atlas_page_event(&esc_ev), "Esc not swallowed after CAS error")
	testing.expect(t, toast.err && strings.contains(toast.text, "version mismatch"), toast.text)
	testing.expect(t, atlas_page.res[.Skills].load.async.active, "skills_load refreshed on Apply error")
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// Re-open Scope immediately after CAS error -> succeeds on first click and submits fresh version 5!
	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect(t, picker_is(.Skill_Scope), "next Scope click opens immediately after error")
	testing.expect(t, picker_event(&enter_ev), "Enter submits retry")
	sc2_id, sc2_payload := aa_read_cmd_frame(&sock_core, `"skill_set_scope"`)
	testing.expect(t, sc2_id != "", "sent retry skill_set_scope")
	testing.expect(t, strings.contains(sc2_payload, `"expected_version":5`), sc2_payload)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"name":"cas-sk","version":6}}}}}}`, sc2_id))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)
	_ = aa_read_cmd_ids_now(&sock_core, `"type":"command"`)
	aa_load_clear(&atlas_page.res[.Skills].load)

	// 3. Single_Confirm adopt in flight closes/locks Scope picker so confirm cannot be mutated in flight.
	atlas_drawer_set(Atlas_Drawer_Skill_Adopt{
		source_path    = strings.clone("/tmp/home/.agents/skills/lock-tool"),
		slug           = strings.clone("lock-tool"),
		digest         = strings.clone("dig-lock-1"),
		can_archive    = true,
		archive_source = true,
	})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Adopt_Single)
	for &opt in picker.options {
		if opt.id == canon42 { opt.checked = true; break }
	}
	testing.expect(t, picker_event(&enter_ev), "Done commits adopt scope")
	if sa_d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok, "adopt drawer open") {
		testing.expect_value(t, sa_d.projects, canon42)
	}

	// Start Single_Confirm -> in flight!
	atlas_page_click({what = .Native_Skill_Adopt_Confirm})
	testing.expect(t, atlas_op_in_flight(.Skill_Adopt_Confirm), "Single_Confirm in flight")

	// Attempts to open scope picker or mutate adopt scope while Single_Confirm is in flight MUST be ignored!
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Pick})
	atlas_page_click({what = .Native_Skill_Adopt_Scope_Global})
	testing.expect(t, !picker_open(), "scope picker cannot open during Single_Confirm")
	if sa_d, ok := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt); testing.expect(t, ok, "adopt drawer open") {
		testing.expect_value(t, sa_d.projects, canon42)
	}

	ad_id, _ := aa_read_cmd_frame(&sock_core, `"skill_adopt"`)
	aa_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"dry_run":false,"slug":"lock-tool"}}}}}}`, ad_id))
	client_io(50)
	_ = atlas_page_tick()
	_, sa_cleared := atlas_page.drawer.(Atlas_Drawer_Skill_Adopt)
	testing.expect(t, !sa_cleared, "adopt cleared on reply")
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.None)

	// 4. Archived (N) count respects tab scope filter and search query q (item 11).
	atlas_set_tab_scope_filter("/tmp/proj-a", "pi", "")
	defer atlas_clear_tab_scope_filter()
	sh_claude := make([]string, 1, sa)
	sh_claude[0] = strings.clone("claude", sa)
	clear(&atlas_page.skills)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name        = strings.clone("arch-match-a", sa),
		description = strings.clone("deploy helper", sa),
		status      = strings.clone("archived", sa),
	})
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name            = strings.clone("arch-out-of-scope", sa),
		description     = strings.clone("deploy other", sa),
		status          = strings.clone("archived", sa),
		scope_harnesses = sh_claude,
	})
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name        = strings.clone("arch-match-b", sa),
		description = strings.clone("lint helper", sa),
		status      = strings.clone("archived", sa),
	})
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name        = strings.clone("active-deploy", sa),
		description = strings.clone("deploy active", sa),
		status      = strings.clone("active", sa),
	})
	testing.expect_value(t, archived_skills_count(""), 2)
	testing.expect_value(t, archived_skills_count("deploy"), 1)
	testing.expect_value(t, archived_skills_count("lint"), 1)
	testing.expect_value(t, archived_skills_count("nomatch"), 0)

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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer aa_atlas_cleanup()

	sa := atlas_res_reset_arena(.Skills)
	atlas_page.skills = make([dynamic]core.Atlas_Wire_Deckhand_Skill, 0, 1, sa)
	sp_canon := make([]string, 1, sa)
	sp_canon[0] = strings.clone(canon, sa)
	append(&atlas_page.skills, core.Atlas_Wire_Deckhand_Skill{
		name           = strings.clone("sym-sk", sa),
		version        = 1,
		status         = strings.clone("active", sa),
		scope_projects = sp_canon,
	})

	atlas_page_click({what = .Skill_Scope_Toggle, idx = 0})
	testing.expect_value(t, atlas_page.skill_picker.mode, Atlas_Skill_Scope_Picker_Mode.Deckhand_Skill)
	testing.expect(t, picker_is(.Skill_Scope), "floating picker open")
	testing.expect_value(t, len(picker.options), 1)
	testing.expect_value(t, len(picker.rows), 1)
	if len(picker.options) == 1 {
		opt := picker.options[0]
		testing.expect(t, opt.checked, "single canonical row must be selected")
		testing.expect_value(t, opt.label, "real-repo") // sp_project_options: the repo's own folder name
		testing.expect_value(t, opt.id, canon)
	}

	// "Only <name>" preset is active and matches the single canonical selected project.
	focused_proj := core.scope_canonical_project(link_dir, context.temp_allocator)
	testing.expect_value(t, focused_proj, canon)
	sel := picker_selected_ids(context.temp_allocator)
	testing.expect(t, len(sel) == 1 && sel[0] == focused_proj, "Only <name> must be active")

	// Toggling row 0 via SPACE deselects the single canonical entry, and toggling again re-selects it.
	space_ev := sapp.Event{type = .KEY_DOWN, key_code = .SPACE}
	testing.expect(t, picker_event(&space_ev), "SPACE deselects row 0")
	testing.expect_value(t, picker_checked_count(), 0)
	testing.expect(t, picker_event(&space_ev), "SPACE re-selects row 0")
	sel2 := picker_selected_ids(context.temp_allocator)
	testing.expect_value(t, len(sel2), 1)
	if len(sel2) == 1 do testing.expect_value(t, sel2[0], canon)

	// Clicking "Global" and "Only <name>" presets sets the exact same canonical selection.
	for pr, pi in picker.presets {
		if pr.id == "global" do picker_run_preset(pi)
	}
	testing.expect_value(t, picker_checked_count(), 0)
	for pr, pi in picker.presets {
		if pr.id == "only_focused" do picker_run_preset(pi)
	}
	sel3 := picker_selected_ids(context.temp_allocator)
	testing.expect_value(t, len(sel3), 1)
	if len(sel3) == 1 do testing.expect_value(t, sel3[0], canon)
	picker_close()
}

// The archived skills that match the tab filter and a search (as Atlas's old Skills & Rules tab
// counted them for its "Archived (N)" pill).
@(private = "file")
archived_skills_count :: proc(q: string) -> int {
	n := 0
	for sk in atlas_page.skills {
		if sk.status != "archived" || !atlas_skill_matches_scope(sk) do continue
		if !atlas_search_matches(q, sk.name, sk.description, sk.status, sk.created_by, atlas_join_csv(sk.scope_projects), atlas_join_csv(sk.scope_harnesses), atlas_join_csv(sk.scope_models)) do continue
		n += 1
	}
	return n
}

@(test)
atlas_native_action_failures :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	saved_atlas, saved_toast, saved_redraw := atlas_page, toast, app.redraw
	atlas_page = {}
	toast = {}
	defer {
		atlas_page_cleanup()
		toast_clear()
		atlas_page, toast, app.redraw = saved_atlas, saved_toast, saved_redraw
	}

	for action in ([]struct {
		kind:  Atlas_Op_Kind,
		fail:  string,
		start: proc(),
	}{
		{.Inst_Adopt_Preview, "Could not preview adoption", proc() {atlas_inst_adopt_preview("/tmp/AGENTS.md", "global")}},
		{.Skill_Adopt_Preview, "Could not preview skill adoption", proc() {atlas_skill_adopt_preview("/tmp/demo")}},
		{.Skills_Adopt_All_Preview, "Could not preview bulk skill adoption", atlas_skills_adopt_all_preview},
		{.Inst_Adopt_Confirm, "Could not adopt instructions", proc() {
			atlas_drawer_set(Atlas_Drawer_Inst_Adopt{target = strings.clone("global")})
			atlas_inst_adopt_confirm()
		}},
		{.Skill_Adopt_Confirm, "Could not adopt skill", proc() {
			atlas_drawer_set(Atlas_Drawer_Skill_Adopt{slug = strings.clone("demo")})
			atlas_skill_adopt_confirm()
		}},
		{.Skills_Adopt_All_Confirm, "Could not bulk adopt skills", proc() {
			atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{count = 2})
			atlas_skills_adopt_all_confirm()
		}},
		{.Skills_Trust_All, "Could not sync skill files", atlas_skills_trust_all_run},
		{.Skill_Scope, "Could not update skill harnesses", proc() {atlas_skill_toggle_harness({name = "demo"}, 1)}},
	}) {
		for failure in enum {Error, Pending, Lost, Timeout} {
			toast_clear()
			action.start()
			if !testing.expectf(t, atlas_op_in_flight(action.kind), "%v not dispatched", action.kind) do return
			armed := atlas_page.drawer != nil
			req := &atlas_page.ops[0].async
			id := strings.clone(req.req_id, context.temp_allocator)
			want := action.fail
			background := false
			switch failure {
			case .Error:
				client.results[strings.clone(id)] = {}
			case .Pending:
				client.results[strings.clone(id)] = {ok = true, pending = true}
				want = fmt.tprintf("%s — background core reply did not finish", action.fail)
			case .Lost:
				client.lost = true
				want = LOST_NOTE
			case .Timeout:
				req.sent_at = time.tick_add(time.tick_now(), -(ATLAS_ACTION_TIMEOUT + time.Second))
				background = armed || action.kind == .Skills_Trust_All
				want = background ? "Still running in the background — refreshing" : "Timed out loading preview"
				if action.kind == .Skill_Scope do want = "Timed out waiting for Deckhand's background core"
			}
			_ = atlas_page_tick()
			client.lost = false
			testing.expectf(t, toast.err == !background && toast.text == want, "%v %v: %s", action.kind, failure, toast.text)
			testing.expect_value(t, len(atlas_page.ops), 0)
			testing.expect_value(t, id in client.abandoned, failure == .Timeout)
			testing.expect_value(t, atlas_page.drawer != nil, armed && !background)
			testing.expect_value(t, atlas_page.res[.Overview].load.async.active, background)
			testing.expect_value(t, atlas_page.res[.Skills].load.async.active, action.kind == .Skill_Scope && (failure == .Error || failure == .Pending))
			atlas_page_cleanup()
		}
	}
}

@(test)
atlas_adopt_preview_and_confirm_navigation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	saved_atlas, saved_state, saved_redraw := atlas_page, state^, app.redraw
	atlas_page = {tab = .Skills_Rules}
	state^ = {home = 1, current_session = 1, home_open = true}
	hs := core.Open_Session{id = 1, home = true, active_tab = 2}
	append(&hs.tabs, core.Tab{id = 2, kind = core.Atlas_View_Tab{view = .Skills_Rules}})
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	defer {
		delete(hs.tabs)
		delete(hs.panes)
		delete(hs.nodes)
		delete(hs.pane_mru)
		delete(state.open_sessions)
		atlas_page_cleanup()
		atlas_page, state^, app.redraw = saved_atlas, saved_state, saved_redraw
	}
	esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
	for pair in ([]struct {
		section:          core.Setting_Section,
		arm:              proc(),
		preview, confirm: proc(),
	}{
		{.Instructions, proc() {atlas_drawer_set(Atlas_Drawer_Inst_Adopt{})}, proc() {atlas_inst_adopt_preview("/tmp/AGENTS.md", "global")}, atlas_inst_adopt_confirm},
		{.Skills, proc() {atlas_drawer_set(Atlas_Drawer_Skill_Adopt{})}, proc() {atlas_skill_adopt_preview("/tmp/demo")}, atlas_skill_adopt_confirm},
		{.Skills, proc() {atlas_drawer_set(Atlas_Drawer_Skills_Adopt_All{})}, atlas_skills_adopt_all_preview, atlas_skills_adopt_all_confirm},
	}) {
		for nav in enum {Atlas_Esc, Settings_Esc, Tab_Change} {
			pair.arm()
			pair.preview()
			pair.confirm() // blocked during preview
			if !testing.expect_value(t, len(atlas_page.ops), 1) do return
			id := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
			switch nav {
			case .Atlas_Esc:    testing.expect(t, atlas_page_event(&esc))
			case .Settings_Esc: testing.expect(t, sp_md_escape(pair.section))
			case .Tab_Change:   atlas_after_file_tab_change()
			}
			testing.expectf(t, atlas_page.drawer == nil && id in client.abandoned && len(atlas_page.ops) == 0, "%v cancels preview", nav)
		}

		pair.arm()
		pair.confirm()
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		id := strings.clone(atlas_page.ops[0].async.req_id, context.temp_allocator)
		pair.preview()
		if pair.section == .Skills {
			atlas_skills_adopt_all_preview()
			atlas_skill_adopt_preview("/tmp/other")
		}
		testing.expect(t, atlas_page_event(&esc))
		testing.expect(t, sp_md_escape(pair.section))
		atlas_after_file_tab_change()
		testing.expect(t, atlas_page.drawer != nil, "confirm stays armed")
		atlas_drawer_set(Atlas_Drawer_Skill_Remove{})
		if !testing.expect_value(t, len(atlas_page.ops), 1) do return
		testing.expect_value(t, atlas_page.ops[0].async.req_id, id)
		testing.expect(t, id not_in client.abandoned, "confirm survives navigation and drawer replacement")
		atlas_page_cleanup()
	}
}
