package main

// The window's side of a separate core (client_core.odin): a command's result is waited for at
// most CLIENT_WAIT, then it shows as pending and the late one is dropped (design Q9).

import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "base:runtime"
import "core"
import cw "corewire"

@(test)
client_wait_is_bounded :: proc(t: ^testing.T) {
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	defer posix.close(fds[1])
	heap := runtime.heap_allocator()
	saved := client
	defer client = saved
	client = {}
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	defer delete(client.results)
	defer delete(client.abandoned)
	sock: cw.Sock_Transport
	cw.sock_open(&sock, fds[0])
	defer cw.sock_destroy(&sock)
	client.sock = &sock
	gave0 := client_wait_gave_up
	start := time.tick_now()
	r := client_wait("c1") // a core that never answers
	took := time.tick_since(start)
	testing.expect(t, r.ok && r.pending, "shows as pending")
	testing.expectf(t, took >= CLIENT_WAIT && took < CLIENT_WAIT + 200 * time.Millisecond, "waited %v", took)
	testing.expect_value(t, client_wait_gave_up, gave0 + 1)
	testing.expect(t, "c1" in client.abandoned, "the late result will be dropped")
	for k in client.abandoned do delete(k, heap)
	client.sock = nil
}

// A separate core's path_changed (its own file command) reaches an idle window: the listings
// forget the path and a frame is asked for, so the Files tree reads it again even when the command
// sent this window no state delta (a control caller's file, changed = false).
@(test)
client_path_changed_redraws :: proc(t: ^testing.T) {
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	defer posix.close(fds[1])
	saved, saved_redraw := client, app.redraw
	defer {
		client = saved
		app.redraw = saved_redraw
	}
	client = {}
	sock: cw.Sock_Transport
	cw.sock_open(&sock, fds[0])
	defer cw.sock_destroy(&sock)
	client.sock = &sock // a separate core's window
	app.redraw = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-path-changed/n.md"})
	testing.expect(t, app.redraw, "an idle window was not asked to draw the Files tree again")
	client.sock = nil
}

// A separate core's Changes action ended (path_changed, count 1: the checkout's root): this
// window's own list of that checkout is read again at once (now), as in process, not after its
// watcher's event and the debounce; another checkout's is left alone (#160).
@(test)
client_changes_action_reads_list_now :: proc(t: ^testing.T) {
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	defer posix.close(fds[1])
	saved, saved_redraw, saved_repos := client, app.redraw, core.changes_repos
	defer {
		client = saved
		app.redraw = saved_redraw
		core.changes_repos = saved_repos
	}
	client = {}
	sock: cw.Sock_Transport
	cw.sock_open(&sock, fds[0])
	defer cw.sock_destroy(&sock)
	client.sock = &sock // a separate core's window
	a := core.Changes_Repo{root = "/tmp/dh-changes-a", loaded = true}
	b := core.Changes_Repo{root = "/tmp/dh-changes-b", loaded = true}
	core.changes_repos = make([dynamic]^core.Changes_Repo, context.temp_allocator)
	append(&core.changes_repos, &a, &b)
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-a", count = 1})
	testing.expect(t, a.stale && a.now, "the action's checkout is not read again at once")
	testing.expect(t, !b.now, "another checkout is read at once too")
	b.stale = false
	window_request_run({op = .Path_Changed, path = "/tmp/dh-changes-b"}) // a file command's path: the debounce as before
	testing.expect(t, !b.now, "a plain path_changed reads the list at once")
	client.sock = nil
}

// #204 review, item 1: a core from another login is replaced at most once per dial, and one that
// can't be stopped is a reason, never a loop.
@(private = "file")
cc_stop_ok :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return true}
@(private = "file")
cc_stop_fails :: proc(pid: i32, start: i64, wait: time.Duration) -> bool {return false}

@(test)
client_core_other_login_once :: proc(t: ^testing.T) {
	replaced := false
	why := client_core_replace_other_login(4242, 99, &replaced, cc_stop_ok)
	testing.expect_value(t, why, "")
	testing.expect(t, replaced, "the first one is replaced")
	why = client_core_replace_other_login(4243, 99, &replaced, cc_stop_ok)
	testing.expectf(t, strings.contains(why, "pid 4243") && strings.contains(why, "earlier login"), "a second one in the same dial: %q", why)
	replaced = false
	why = client_core_replace_other_login(4244, 99, &replaced, cc_stop_fails)
	testing.expectf(t, strings.contains(why, "pid 4244") && strings.contains(why, "could not be stopped"), "one that won't stop: %q", why)
	testing.expect(t, !replaced)
	// no start time: it exited as the window connected; gone, never a "could not be stopped"
	// (#204 round 2), and it counts as this dial's one replacement
	why = client_core_replace_other_login(4245, 0, &replaced, cc_stop_fails)
	testing.expect_value(t, why, "")
	testing.expect(t, replaced)
}

@(private = "file")
test_read_cmd_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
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

@(test)
atlas_skills_pending_then_late_result :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	defer {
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
	defer {
		if atlas_page.skills_arena_init do virtual.arena_destroy(&atlas_page.skills_arena)
		if atlas_page.inst_arena_init do virtual.arena_destroy(&atlas_page.inst_arena)
		if atlas_page.adopt_arena_init do virtual.arena_destroy(&atlas_page.adopt_arena)
		delete(atlas_page.skills_load.req_id, heap)
		delete(atlas_page.skills_load.err, heap)
		delete(atlas_page.inst_load.req_id, heap)
		delete(atlas_page.inst_load.err, heap)
		delete(atlas_page.adopt_load.req_id, heap)
		delete(atlas_page.adopt_load.err, heap)
	}

	// 1. Trigger refresh while the core has not replied yet: must return without blocking for CLIENT_WAIT.
	t0 := time.tick_now()
	atlas_skills_refresh()
	dispatch_took := time.tick_since(t0)
	testing.expectf(t, dispatch_took < CLIENT_WAIT, "atlas_skills_refresh blocked for %v", dispatch_took)

	// Must NOT be marked loaded-and-empty while waiting on a slow core reply.
	testing.expect(t, !atlas_page.skills_loaded, "skills_loaded must stay false while reply is pending")
	testing.expect(t, atlas_page.skills_load.loading, "skills_load.loading must be true while pending")
	testing.expect_value(t, atlas_page.skills_load.err, "")
	testing.expect_value(t, len(atlas_page.skills), 0)
	testing.expect_value(t, len(atlas_page.native_skills), 0)

	// Fake core reads the window.command frame and extracts its id.
	cmd_id := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	testing.expect(t, cmd_id != "", "fake core received skills_inventory command with id")

	// Wait past CLIENT_WAIT before sending the late reply: must still be pending and not abandoned.
	time.sleep(CLIENT_WAIT + 30 * time.Millisecond)
	client_io(0)
	_ = atlas_page_tick()
	testing.expect(t, !(cmd_id in client.abandoned), "slow skills_inventory reply must not be abandoned at CLIENT_WAIT")
	testing.expect(t, !atlas_page.skills_loaded && atlas_page.skills_load.loading, "still loading past CLIENT_WAIT")

	// Fake core sends the late Skills_Inventory result.
	payload := fmt.tprintf(
		`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[{{"name":"alpha-skill","description":"Deckhand alpha","status":"active","created_by":"user","version":1,"usage_count":2,"locked":false,"pinned":false,"allow_atlas_patches":true,"scope_harnesses":[],"scope_projects":[],"scope_models":[],"scope_invalid":false,"path":"/tmp/alpha/SKILL.md","assets":{{"file_count":0,"total_bytes":0,"has_assets":false,"trusted":true,"dirty":false}},"shadowed_by":[]}}],"native_skills":[{{"name":"beta-native","description":"Native beta","harness":"pi","also_codex":true,"account":"default","source_path":"/tmp/beta","is_symlink":false,"has_symlink_ancestor":false,"can_archive":true,"file_count":1,"asset_files":["scripts/run.sh"],"linked_paths":[],"already_in_deckhand":false}}]}}}}}}`,
		cmd_id,
	)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(&sock_core)

	client_io(100)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.skills_loaded, "late result marks skills loaded")
	testing.expect(t, !atlas_page.skills_load.loading, "loading clears once result applied")
	testing.expect_value(t, atlas_page.skills_load.err, "")
	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect_value(t, len(atlas_page.native_skills), 1)
	if len(atlas_page.skills) == 1 do testing.expect_value(t, atlas_page.skills[0].name, "alpha-skill")
	if len(atlas_page.native_skills) == 1 do testing.expect_value(t, atlas_page.native_skills[0].name, "beta-native")

	// 2. A subsequent refresh that fails must keep existing rows and surface the error.
	atlas_skills_refresh()
	testing.expect(t, atlas_page.skills_load.loading, "refresh sets loading")
	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect_value(t, len(atlas_page.native_skills), 1)
	err_id := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	testing.expect(t, err_id != "", "received second skills_inventory id")
	err_payload := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"disk busy"}}}}`, err_id)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)err_payload), cw.Send_Error.None)
	cw.sock_flush(&sock_core)
	client_io(100)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills_load.loading, "loading clears on error")
	testing.expect_value(t, atlas_page.skills_load.err, "disk busy")
	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect_value(t, len(atlas_page.native_skills), 1)

	// 3. A request that never arrives past ATLAS_LOAD_TIMEOUT sets an error and preserves rows.
	atlas_skills_refresh()
	timeout_id := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	testing.expect(t, timeout_id != "", "received third skills_inventory id")
	atlas_page.skills_load.sent_at = time.tick_add(time.tick_now(), -(ATLAS_LOAD_TIMEOUT + time.Second))
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills_load.loading, "loading clears on timeout")
	testing.expect(t, atlas_page.skills_load.err != "", "timeout records an error")
	testing.expect(t, timeout_id in client.abandoned, "timed-out request is abandoned")
	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect_value(t, len(atlas_page.native_skills), 1)

	// 4. Issuing instructions + skills + adoptions back-to-back does not stack bounded waits.
	t1 := time.tick_now()
	atlas_instructions_refresh()
	atlas_skills_refresh()
	atlas_adoptions_refresh()
	three_took := time.tick_since(t1)
	testing.expectf(t, three_took < CLIENT_WAIT, "three back-to-back loaders blocked for %v", three_took)
	testing.expect(t, !atlas_page.instructions.loaded && atlas_page.inst_load.loading, "instructions loading")
	testing.expect(t, !atlas_page.adopt_loaded && atlas_page.adopt_load.loading, "adoptions loading")

	inst_id := test_read_cmd_id(&sock_core, `"instructions_get"`)
	sk_id := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	ad_id := test_read_cmd_id(&sock_core, `"adoption_list"`)
	testing.expect(t, inst_id != "" && sk_id != "" && ad_id != "", "all three commands dispatched without waiting")

	inst_reply := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{"path":"/tmp/AGENTS.md","exists":true,"text":"hi","bytes":2,"lines":1,"hash":"abc","estimated_tokens":1}},"harnesses":{{}}}}}}}}`, inst_id)
	ad_reply := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"adoptions":[{{"id":"a1","kind":"skill","harness":"pi","account":"default","source_path":"/tmp/src","dest_path":"/tmp/dst","archived":true,"restored":false,"ts":1,"restored_ts":0}}]}}}}}}`, ad_id)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)inst_reply), cw.Send_Error.None)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)ad_reply), cw.Send_Error.None)
	cw.sock_flush(&sock_core)
	client_io(100)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.instructions.loaded && atlas_page.instructions.global_exists, "instructions late reply applied")
	testing.expect(t, atlas_page.adopt_loaded && len(atlas_page.adoptions) == 1, "adoptions late reply applied")

	client.sock = nil
}

@(private = "file")
test_skills_reply_json :: proc(id: string, count: int) -> string {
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
test_read_cmd_ids_now :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> [dynamic]string {
	out := make([dynamic]string, 0, 4, context.temp_allocator)
	for _ in 0 ..< 32 {
		cw.sock_wait(sock_core, 10)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if strings.contains(text, want_type) {
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 {
					append(&out, strings.clone(rest[:end], context.temp_allocator))
				}
			}
		}
	}
	return out
}

@(test)
atlas_skills_force_refresh_abandon_and_link_lost :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	defer {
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
	defer {
		if atlas_page.skills_arena_init do virtual.arena_destroy(&atlas_page.skills_arena)
		delete(atlas_page.skills_load.req_id, heap)
		delete(atlas_page.skills_load.err, heap)
	}

	// (a) Refresh, then explicit force-refresh before reply 1 arrives.
	atlas_skills_refresh()
	id1 := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	testing.expect(t, id1 != "", "received first skills_inventory id")

	atlas_skills_refresh(force = true)
	id2 := test_read_cmd_id(&sock_core, `"skills_inventory"`)
	testing.expect(t, id2 != "" && id2 != id1, "received distinct second skills_inventory id")
	testing.expect(t, id1 in client.abandoned, "first id abandoned on explicit force-refresh")

	// Send reply 1 (1 skill) then reply 2 (2 skills).
	r1 := test_skills_reply_json(id1, 1)
	r2 := test_skills_reply_json(id2, 2)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)r1), cw.Send_Error.None)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)r2), cw.Send_Error.None)
	cw.sock_flush(&sock_core)

	client_io(100)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.skills_loaded, "skills marked loaded from reply 2")
	testing.expect(t, !atlas_page.skills_load.loading, "loading cleared")
	testing.expect_value(t, len(atlas_page.skills), 2)
	testing.expect(t, !(id1 in client.results), "id1 cleaned from client.results")
	testing.expect(t, !(id2 in client.results), "id2 cleaned from client.results")
	testing.expect(t, !(id1 in client.abandoned), "id1 cleaned from client.abandoned")
	testing.expect(t, !(id2 in client.abandoned), "id2 cleaned from client.abandoned")

	// (b) Link lost while a load is in flight -> err == LOST_NOTE and loading cleared.
	atlas_skills_refresh()
	testing.expect(t, atlas_page.skills_load.loading, "load in flight before disconnect")
	_ = test_read_cmd_id(&sock_core, `"skills_inventory"`)
	client.lost = true
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.skills_load.err, LOST_NOTE)
	testing.expect(t, !atlas_page.skills_load.loading, "loading cleared when client.lost is true")
	testing.expect(t, !atlas_page.skills_load.dirty, "dirty cleared on link loss")

	client.sock = nil
}

@(test)
atlas_skills_coalesce_dirty_refreshes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	defer {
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
	defer {
		if atlas_page.skills_arena_init do virtual.arena_destroy(&atlas_page.skills_arena)
		delete(atlas_page.skills_load.req_id, heap)
		delete(atlas_page.skills_load.err, heap)
	}

	// Start 1 in-flight load, then issue 3 more non-forced refreshes while it is in flight.
	atlas_skills_refresh()
	atlas_skills_refresh()
	atlas_skills_refresh()
	atlas_skills_refresh()

	ids1 := test_read_cmd_ids_now(&sock_core, `"skills_inventory"`)
	testing.expect_value(t, len(ids1), 1)
	testing.expect(t, atlas_page.skills_load.loading, "first load stays in flight")
	testing.expect(t, atlas_page.skills_load.dirty, "section marked dirty while in flight")
	testing.expect_value(t, len(client.abandoned), 0)

	// Reply 1 arrives -> applies 1 skill and sends exactly ONE follow-up request.
	r1 := test_skills_reply_json(ids1[0], 1)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)r1), cw.Send_Error.None)
	cw.sock_flush(&sock_core)
	client_io(100)
	_ = atlas_page_tick()

	testing.expect_value(t, len(atlas_page.skills), 1)
	testing.expect(t, atlas_page.skills_load.loading, "follow-up load is now in flight")
	testing.expect(t, !atlas_page.skills_load.dirty, "dirty cleared once follow-up sent")

	ids2 := test_read_cmd_ids_now(&sock_core, `"skills_inventory"`)
	testing.expect_value(t, len(ids2), 1)
	if len(ids2) == 1 {
		testing.expect(t, ids2[0] != ids1[0], "follow-up has a fresh id")

		// Reply 2 arrives -> applies 2 skills and sends NO further requests.
		r2 := test_skills_reply_json(ids2[0], 2)
		testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)r2), cw.Send_Error.None)
		cw.sock_flush(&sock_core)
		client_io(100)
		_ = atlas_page_tick()

		testing.expect_value(t, len(atlas_page.skills), 2)
		testing.expect(t, !atlas_page.skills_load.loading, "loading cleared after follow-up reply")
		testing.expect(t, !atlas_page.skills_load.dirty, "dirty remains false")
		ids3 := test_read_cmd_ids_now(&sock_core, `"skills_inventory"`)
		testing.expect_value(t, len(ids3), 0)
	}

	client.sock = nil
}

@(test)
client_call_wait_abandons_on_timeout :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	defer client = saved_client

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

	r, _ := client_call_wait(core.Instructions_Get{}, 20 * time.Millisecond)
	testing.expect(t, !r.ok, "client_call_wait fails on timeout")

	id := test_read_cmd_id(&sock_core, `"instructions_get"`)
	testing.expect(t, id != "", "fake core received timed-out instructions_get")
	testing.expect(t, id in client.abandoned, "timed-out id marked abandoned so late reply does not leak")

	late := fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{}}}}}}}}`, id)
	testing.expect_value(t, cw.sock_send(&sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)late), cw.Send_Error.None)
	cw.sock_flush(&sock_core)
	client_io(100)

	testing.expect(t, !(id in client.results), "late reply dropped instead of leaking in client.results")
	testing.expect(t, !(id in client.abandoned), "abandoned entry cleaned up once late reply arrives")

	client.sock = nil
}
