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
	testing.expectf(t, took >= CLIENT_WAIT && took < CLIENT_WAIT + 750 * time.Millisecond, "waited %v", took)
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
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

@(private = "file")
test_read_cmd_payload :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> (id: string, payload: string) {
	for _ in 0 ..< 32 {
		cw.sock_wait(sock_core, 50)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		text := string(f.payload)
		if strings.contains(text, want_type) {
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 {
					return strings.clone(rest[:end], context.temp_allocator), strings.clone(text, context.temp_allocator)
				}
			}
			return "", strings.clone(text, context.temp_allocator)
		}
	}
	return "", ""
}

@(private = "file")
test_send_reply :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(sock_core)
}

@(private = "file")
test_atlas_page_cleanup :: proc() {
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
	delete(atlas_page.mem_search_req_query, heap)
	delete(atlas_page.mem_search_shown_query, heap)
	delete(atlas_page.mem_search_pending_q, heap)
	delete(atlas_page.mem_open_req_id, heap)
	delete(atlas_page.mem_open_err_id, heap)
	delete(atlas_page.inbox_selected_id)
	delete(atlas_page.inbox_expanded_id)
	delete(atlas_page.mem_selected_id)
	delete(atlas_page.mem_forget_confirm_id)
	delete(atlas_page.mem_curate_err)
	delete(atlas_page.mem_field.buf)
}

@(test)
atlas_other_loaders_pending_then_late_result :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Browse}
	defer test_atlas_page_cleanup()

	// Dispatch overview, proposals, rejections, mods, memory browse, memory search without blocking.
	tf_set(&atlas_page.mem_field, "alpha")
	t0 := time.tick_now()
	atlas_overview_refresh()
	atlas_proposals_refresh()
	atlas_rejections_refresh()
	atlas_mods_refresh()
	atlas_memory_browse_refresh(reset = true)
	atlas_memory_do_search()
	took := time.tick_since(t0)
	testing.expectf(t, took < CLIENT_WAIT, "six loaders blocked for %v", took)

	// None may be marked loaded-and-empty while waiting on slow replies; all must report loading.
	testing.expect(t, !atlas_page.overview.loaded && atlas_page.ov_load.loading, "overview loading without premature loaded")
	testing.expect(t, !atlas_page.prop_loaded && atlas_page.prop_load.loading, "proposals loading without premature loaded")
	testing.expect(t, !atlas_page.rej_loaded && atlas_page.rej_load.loading, "rejections loading without premature loaded")
	testing.expect(t, !atlas_page.mods_loaded && atlas_page.mods_load.loading, "mods loading without premature loaded")
	testing.expect(t, !atlas_page.mem_browse_loaded && atlas_page.mem_browse_load.loading, "mem browse loading without premature loaded")
	testing.expect(t, !atlas_page.mem_searched && atlas_page.mem_search_load.loading, "mem search loading without premature searched")

	ov_id := test_read_cmd_id(&sock_core, `"atlas_overview"`)
	prop_id := test_read_cmd_id(&sock_core, `"proposal_list"`)
	rej_id := test_read_cmd_id(&sock_core, `"rejection_list"`)
	mod_id := test_read_cmd_id(&sock_core, `"mod_list"`)
	mb_id := test_read_cmd_id(&sock_core, `"memory_list"`)
	ms_id := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, ov_id != "" && prop_id != "" && rej_id != "" && mod_id != "" && mb_id != "" && ms_id != "", "all six commands dispatched")

	// Wait past CLIENT_WAIT before sending late replies: none abandoned, none prematurely loaded.
	time.sleep(CLIENT_WAIT + 30 * time.Millisecond)
	client_io(0)
	_ = atlas_page_tick()
	testing.expect(t, !(ov_id in client.abandoned), "overview not abandoned at CLIENT_WAIT")
	testing.expect(t, !(prop_id in client.abandoned), "proposals not abandoned at CLIENT_WAIT")
	testing.expect(t, !(rej_id in client.abandoned), "rejections not abandoned at CLIENT_WAIT")
	testing.expect(t, !(mod_id in client.abandoned), "mods not abandoned at CLIENT_WAIT")
	testing.expect(t, !(mb_id in client.abandoned), "memory_list not abandoned at CLIENT_WAIT")
	testing.expect(t, !(ms_id in client.abandoned), "memory_search not abandoned at CLIENT_WAIT")

	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"pending_proposals":3,"total_pending":3,"paths":{{"user_md":"/tmp/USER.md"}}}}}}}}`, ov_id))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[{{"id":"p1","kind":"memory","summary":"Use rg","mem_text":"Use rg"}}]}}}}}`, prop_id))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"entries":[{{"id":"r1","signature":"sig1","target_surface":"memory","summary":"Dismissed one"}}]}}}}}`, rej_id))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"mods":[{{"id":"m1","name":"Mod One","status":"loaded","hash":"h1"}}]}}}}}`, mod_id))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":1,"has_more":false,"next_cursor":"","items":[{{"id":"mem_1","version":1,"tier":"loaded","kind":"fact","preview":"Remember X","text":"Remember X"}}]}}}}}`, mb_id))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"h1","kind":"memory","title":"Hit One","excerpt":"alpha excerpt"}}]}}}}}`, ms_id))

	client_io(100)
	_ = atlas_page_tick()

	testing.expect(t, atlas_page.overview.loaded && !atlas_page.ov_load.loading && atlas_page.overview.pending_proposals == 3 && atlas_page.overview.user_md == "/tmp/USER.md", "overview populated from late reply")
	testing.expect(t, atlas_page.prop_loaded && !atlas_page.prop_load.loading && len(atlas_page.proposals) == 1 && atlas_page.proposals[0].id == "p1", "proposals populated from late reply")
	testing.expect(t, atlas_page.rej_loaded && !atlas_page.rej_load.loading && len(atlas_page.rejections) == 1 && atlas_page.rejections[0].id == "r1", "rejections populated from late reply")
	testing.expect(t, atlas_page.mods_loaded && !atlas_page.mods_load.loading && len(atlas_page.mods) == 1 && atlas_page.mods[0].id == "m1", "mods populated from late reply")
	testing.expect(t, atlas_page.mem_browse_loaded && !atlas_page.mem_browse_load.loading && len(atlas_page.mem_items) == 1 && atlas_page.mem_items[0].id == "mem_1", "memory browse populated from late reply")
	testing.expect(t, atlas_page.mem_searched && !atlas_page.mem_search_load.loading && len(atlas_page.mem_hits) == 1 && atlas_page.mem_hits[0].id == "h1", "memory search populated from late reply")

	// A failed subsequent refresh must preserve existing rows and surface the error.
	atlas_proposals_refresh()
	prop_err_id := test_read_cmd_id(&sock_core, `"proposal_list"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"proposals busy"}}}}`, prop_err_id))
	client_io(100)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.prop_load.err, "proposals busy")
	testing.expect_value(t, len(atlas_page.proposals), 1)

	// Open hit asynchronously (late reply past CLIENT_WAIT).
	if len(atlas_page.mem_hits) == 1 {
		t1 := time.tick_now()
		atlas_memory_open_hit(0)
		testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "atlas_memory_open_hit blocked")
		testing.expect(t, atlas_page.mem_open_id == "" && atlas_page.mem_open_load.loading, "memory_open loading without premature open")
		open_id := test_read_cmd_id(&sock_core, `"memory_open"`)
		testing.expect(t, open_id != "", "memory_open dispatched")
		time.sleep(CLIENT_WAIT + 30 * time.Millisecond)
		client_io(0)
		_ = atlas_page_tick()
		testing.expect(t, !(open_id in client.abandoned), "memory_open not abandoned at CLIENT_WAIT")
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"Full hit body"}}}}}}`, open_id))
		client_io(100)
		_ = atlas_page_tick()
		testing.expect(t, !atlas_page.mem_open_load.loading && atlas_page.mem_open_load.err == "", "memory_open finished cleanly")
		testing.expect_value(t, atlas_page.mem_open_id, "h1")
		testing.expect_value(t, atlas_page.mem_open_body, "Full hit body")
	}

	// Link loss clears loading and records LOST_NOTE while keeping existing rows.
	atlas_mods_refresh()
	_ = test_read_cmd_id(&sock_core, `"mod_list"`)
	testing.expect(t, atlas_page.mods_load.loading, "mods loading before disconnect")
	client.lost = true
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.mods_load.loading && atlas_page.mods_load.err == LOST_NOTE, "mods records LOST_NOTE on link loss")
	testing.expect_value(t, len(atlas_page.mods), 1)

	client.sock = nil
}

@(test)
atlas_overview_sync_in_flight_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_home := state.home_open
	defer {
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state.home_open = saved_home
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

	hs := core.Open_Session{id = 9001, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 9010, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
	hs.active_tab = 9010
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 9001
	state.current_session = 9001
	state.home_open = true
	atlas_page = {tab = .Chat, inbox_expanded = -1}
	defer {
		test_atlas_page_cleanup()
		if len(state.open_sessions) > 0 {
			for &s in state.open_sessions {
				delete(s.tabs)
				delete(s.panes)
				delete(s.nodes)
				delete(s.pane_mru)
			}
			clear(&state.open_sessions)
		}
		state.home = 0
		state.current_session = 0
		state.home_open = false
	}

	// Simulate 4 layout frames before the first overview reply arrives.
	t0 := time.tick_now()
	for _ in 0 ..< 4 {
		atlas_page_sync()
	}
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "atlas_page_sync must not block")
	testing.expect(t, !atlas_page.overview.loaded && atlas_page.ov_load.loading, "overview stays unloaded & loading while in flight")
	testing.expect(t, !atlas_page.ov_load.dirty, "atlas_page_sync must not mark ov_load dirty every frame")

	ids := test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)
	testing.expect_value(t, len(ids), 1)
	if len(ids) == 1 {
		// Error before initial load must not trigger a retry loop on subsequent atlas_page_sync frames.
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"temporary error"}}}}`, ids[0]))
		client_io(100)
		for _ in 0 ..< 3 {
			atlas_page_sync()
		}
		testing.expect(t, !atlas_page.overview.loaded && atlas_page.ov_load.err == "temporary error", "initial overview error recorded")
		retry_loop := test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)
		testing.expect_value(t, len(retry_loop), 0)

		// Explicit force refresh restarts and loads overview cleanly.
		atlas_refresh_all(force = true)
		ids2 := test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)
		testing.expect_value(t, len(ids2), 1)
		if len(ids2) == 1 {
			test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"pending_proposals":2,"total_pending":2}}}}}}`, ids2[0]))
			client_io(100)
			_ = atlas_page_tick()
			testing.expect(t, atlas_page.overview.loaded && atlas_page.overview.pending_proposals == 2, "overview applied")
			extra := test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)
			testing.expect_value(t, len(extra), 0)
		}
	}

	client.sock = nil
}

@(test)
atlas_memory_search_supersede_both_orders :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Search}
	defer test_atlas_page_cleanup()

	// Order 1: A in flight, B issued, replies arrive A then B -> rows are B's.
	tf_set(&atlas_page.mem_field, "query-a")
	atlas_memory_do_search()
	id_a := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, id_a != "", "query A dispatched")

	tf_set(&atlas_page.mem_field, "query-b")
	atlas_memory_do_search()
	id_b := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, id_b != "" && id_b != id_a, "query B dispatched with fresh id")
	testing.expect(t, id_a in client.abandoned, "superseded query A abandoned")

	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-a","title":"Result A"}}]}}}}}`, id_a))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_hits), 0) // A must not show under query B
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-b","title":"Result B"}}]}}}}}`, id_b))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_hits), 1)
	if len(atlas_page.mem_hits) == 1 do testing.expect_value(t, atlas_page.mem_hits[0].id, "hit-b")

	// Order 2: A2 in flight, B2 issued, replies arrive B2 then A2 -> rows are B2's.
	tf_set(&atlas_page.mem_field, "query-a2")
	atlas_memory_do_search()
	id_a2 := test_read_cmd_id(&sock_core, `"memory_search"`)
	tf_set(&atlas_page.mem_field, "query-b2")
	atlas_memory_do_search()
	id_b2 := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, id_a2 != "" && id_b2 != "" && id_b2 != id_a2, "A2 and B2 dispatched")

	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-b2","title":"Result B2"}}]}}}}}`, id_b2))
	client_io(50)
	_ = atlas_page_tick()
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-a2","title":"Result A2"}}]}}}}}`, id_a2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_hits), 1)
	if len(atlas_page.mem_hits) == 1 do testing.expect_value(t, atlas_page.mem_hits[0].id, "hit-b2")

	client.sock = nil
}

@(test)
atlas_memory_browse_load_more_after_reset :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Browse}
	defer test_atlas_page_cleanup()

	// Load page 1 with has_more=true.
	atlas_memory_browse_refresh(reset = true)
	id_p1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_p1 != "", "page 1 dispatched")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":4,"has_more":true,"next_cursor":"c1","items":[{{"id":"m1","version":1,"tier":"loaded","kind":"fact","preview":"One","text":"One"}},{{"id":"m2","version":1,"tier":"loaded","kind":"fact","preview":"Two","text":"Two"}}]}}}}}}`, id_p1))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 2)

	// Start load-more, then reset before load-more replies.
	atlas_memory_browse_refresh(reset = false)
	id_more := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_more != "", "load-more dispatched")

	atlas_memory_browse_refresh(reset = true)
	id_reset := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_reset != "" && id_reset != id_more, "reset dispatched with fresh id")

	// Arm Forget while reset is in flight -> landing reset must disarm Forget confirmation.
	atlas_page.mem_forget_confirm_id = strings.clone("m1")

	// Reset reply arrives first, then stale load-more reply arrives late: must NOT append m3/m4.
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":2,"has_more":true,"next_cursor":"c2","items":[{{"id":"m10","version":1,"tier":"loaded","kind":"fact","preview":"Fresh","text":"Fresh"}}]}}}}}}`, id_reset))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_forget_confirm_id, "")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":4,"has_more":false,"next_cursor":"","items":[{{"id":"m3","version":1,"tier":"loaded","kind":"fact","preview":"Old3","text":"Old3"}},{{"id":"m4","version":1,"tier":"loaded","kind":"fact","preview":"Old4","text":"Old4"}}]}}}}}}`, id_more))
	client_io(50)
	_ = atlas_page_tick()

	testing.expect_value(t, len(atlas_page.mem_items), 1)
	if len(atlas_page.mem_items) == 1 do testing.expect_value(t, atlas_page.mem_items[0].id, "m10")

	// Reverse order too: load-more reply arrives BEFORE reset reply -> dropped, reset wins cleanly.
	atlas_memory_browse_refresh(reset = false)
	id_more2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	atlas_memory_browse_refresh(reset = true)
	id_reset2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":2,"has_more":false,"next_cursor":"","items":[{{"id":"m99","version":1,"tier":"loaded","kind":"fact","preview":"Stale","text":"Stale"}}]}}}}}}`, id_more2))
	client_io(50)
	_ = atlas_page_tick()
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":2,"has_more":true,"next_cursor":"cp1","items":[{{"id":"m20","version":1,"tier":"loaded","kind":"fact","preview":"Twenty","text":"Twenty"}},{{"id":"m21","version":1,"tier":"loaded","kind":"fact","preview":"TwentyOne","text":"TwentyOne"}}]}}}}}}`, id_reset2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 2)
	if len(atlas_page.mem_items) == 2 {
		testing.expect_value(t, atlas_page.mem_items[0].id, "m20")
		testing.expect_value(t, atlas_page.mem_items[1].id, "m21")
	}

	// Async preserve_pages across 2 pages: with 2 items loaded, reset+preserve_pages fetches page 1 (1 item, has_more) then page 2 (1 item).
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	pp_id1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, pp_id1 != "", "preserve_pages page 1 sent")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":2,"has_more":true,"next_cursor":"pp_c1","items":[{{"id":"m20","version":2,"tier":"loaded","kind":"fact","preview":"Twenty v2","text":"Twenty v2"}}]}}}}}}`, pp_id1))
	client_io(50)
	_ = atlas_page_tick()
	pp_id2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, pp_id2 != "" && pp_id2 != pp_id1, "preserve_pages page 2 sent automatically")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":2,"has_more":false,"next_cursor":"","items":[{{"id":"m20","version":2,"tier":"loaded","kind":"fact","preview":"Dup","text":"Dup"}},{{"id":"m21","version":1,"tier":"loaded","kind":"fact","preview":"TwentyOne","text":"TwentyOne"}}]}}}}}}`, pp_id2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 2)
	if len(atlas_page.mem_items) == 2 {
		testing.expect_value(t, atlas_page.mem_items[0].id, "m20")
		testing.expect_value(t, atlas_page.mem_items[1].id, "m21")
	}

	client.sock = nil
}

@(test)
atlas_memory_open_hit_late_earlier_reply_dropped :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Search}
	defer test_atlas_page_cleanup()

	_ = virtual.arena_init_growing(&atlas_page.mem_arena)
	atlas_page.mem_arena_init = true
	ma := virtual.arena_allocator(&atlas_page.mem_arena)
	atlas_page.mem_hits = make([dynamic]Atlas_Mem_Hit, ma)
	append(&atlas_page.mem_hits, Atlas_Mem_Hit{id = strings.clone("hit-1", ma), title = strings.clone("Hit 1", ma)})
	append(&atlas_page.mem_hits, Atlas_Mem_Hit{id = strings.clone("hit-2", ma), title = strings.clone("Hit 2", ma)})
	atlas_page.mem_searched = true

	// Click hit 1 then hit 2 before reply 1 arrives.
	atlas_memory_open_hit(0)
	id1 := test_read_cmd_id(&sock_core, `"memory_open"`)
	atlas_memory_open_hit(1)
	id2 := test_read_cmd_id(&sock_core, `"memory_open"`)
	testing.expect(t, id1 != "" && id2 != "" && id2 != id1, "both memory_open commands dispatched")

	// Reply 2 arrives first, reply 1 arrives last -> must keep hit 2's content.
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"body-for-hit-2"}}}}}}`, id2))
	client_io(50)
	_ = atlas_page_tick()
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"body-for-hit-1"}}}}}}`, id1))
	client_io(50)
	_ = atlas_page_tick()

	testing.expect_value(t, atlas_page.mem_open_id, "hit-2")
	testing.expect_value(t, atlas_page.mem_open_body, "body-for-hit-2")

	// Hit 1 open -> click hit 2 (starts loading) -> click hit 1 while hit 2 loads:
	// must cancel hit 2 and leave hit 1 open (not close everything).
	atlas_memory_open_hit(0)
	id_h1 := test_read_cmd_id(&sock_core, `"memory_open"`)
	testing.expect(t, id_h1 != "", "hit 1 memory_open dispatched")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"body-1"}}}}}}`, id_h1))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")

	atlas_memory_open_hit(1)
	id_h2 := test_read_cmd_id(&sock_core, `"memory_open"`)
	testing.expect(t, id_h2 != "", "hit 2 memory_open dispatched")
	testing.expect(t, atlas_page.mem_open_load.loading && atlas_page.mem_open_req_id == "hit-2", "hit 2 loading")

	atlas_memory_open_hit(0) // click hit 1 while hit 2 is loading
	testing.expect(t, !atlas_page.mem_open_load.loading, "hit 2 load cancelled")
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")
	testing.expect_value(t, atlas_page.mem_open_body, "body-1")
	// Late reply for cancelled hit 2 must be dropped.
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"late-body-2"}}}}}}`, id_h2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")
	testing.expect_value(t, atlas_page.mem_open_body, "body-1")

	// Clicking the hit that is currently loading cancels it.
	atlas_memory_open_hit(1)
	id_h2_cancel := test_read_cmd_id(&sock_core, `"memory_open"`)
	testing.expect(t, id_h2_cancel != "" && atlas_page.mem_open_load.loading && atlas_page.mem_open_req_id == "hit-2", "hit 2 loading again")
	atlas_memory_open_hit(1)
	testing.expect(t, !atlas_page.mem_open_load.loading && atlas_page.mem_open_req_id == "", "clicking loading hit 2 cancels it")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"content":"cancelled-body-2"}}}}}}`, id_h2_cancel))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_open_id, "hit-1")

	client.sock = nil
}

@(test)
atlas_mutation_pending_and_stale_inflight_guards :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Skills_Rules, inbox_expanded = -1}
	defer test_atlas_page_cleanup()

	// Seed one policy (enabled=true), one skill (assets_dirty=true), one instruction harness (mode="inherit").
	_ = virtual.arena_init_growing(&atlas_page.pol_arena)
	atlas_page.pol_arena_init = true
	pa := virtual.arena_allocator(&atlas_page.pol_arena)
	atlas_page.policies = make([dynamic]Atlas_Policy_Row, 0, 1, pa)
	append(&atlas_page.policies, Atlas_Policy_Row{id = strings.clone("pol1", pa), kind = strings.clone(core.POLICY_KIND_ERROR_STREAK, pa), enabled = true, threshold = 3})
	atlas_page.pol_loaded = true
	_ = virtual.arena_init_growing(&atlas_page.skills_arena)
	atlas_page.skills_arena_init = true
	sa := virtual.arena_allocator(&atlas_page.skills_arena)
	atlas_page.skills = make([dynamic]Atlas_Skill_Row, 0, 1, sa)
	append(&atlas_page.skills, Atlas_Skill_Row{name = strings.clone("sk1", sa), status = strings.clone("active", sa), assets_has_assets = true, assets_dirty = true})
	atlas_page.skills_loaded = true
	_ = virtual.arena_init_growing(&atlas_page.inst_arena)
	atlas_page.inst_arena_init = true
	ia := virtual.arena_allocator(&atlas_page.inst_arena)
	atlas_page.instructions.loaded = true
	atlas_page.instructions.harnesses[0] = Atlas_Harness_Inst{harness = "pi", mode = strings.clone("inherit", ia)}

	// --- 1. Policy_Toggle: Gap (a) in-flight async mutation + Gap (b) stale in-flight Policy_List ---
	atlas_page_click({what = .Policy_Toggle, idx = 0})
	first_ps_ids := test_read_cmd_ids_now(&sock_core, `"policy_set"`)
	testing.expect_value(t, len(first_ps_ids), 1)
	testing.expect(t, atlas_page.policies[0].mutating, "policy marked mutating while in flight")
	atlas_page_click({what = .Policy_Toggle, idx = 0})
	second_ps_ids := test_read_cmd_ids_now(&sock_core, `"policy_set"`)
	testing.expect_value(t, len(second_ps_ids), 0)

	// Complete the in-flight Policy_Toggle -> triggers follow-up policy_list; apply reply so row unlocks.
	if len(first_ps_ids) == 1 {
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"policy":{{"id":"pol1","enabled":false}}}}}}}}`, first_ps_ids[0]))
		client_io(50)
		_ = atlas_page_tick()
	}
	pol_req := strings.clone(atlas_page.pol_load.req_id, context.temp_allocator)
	testing.expect(t, pol_req != "", "policy_list follow-up in flight after Policy_Toggle completes")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"policies":[{{"id":"pol1","kind":"error_streak_redirect","enabled":false,"threshold":3}}]}}}}}}`, pol_req))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.policies[0].enabled && !atlas_page.policies[0].mutating, "policy updated to false & unlocked after refresh")

	// Start Policy_List (id_stale) before toggling enabled false -> true.
	atlas_policies_refresh()
	id_stale := strings.clone(atlas_page.pol_load.req_id, context.temp_allocator)
	testing.expect(t, id_stale != "", "stale policy_list in flight")
	// Drain buffered frames from sock_core so subsequent reads are clean.
	_ = test_read_cmd_ids_now(&sock_core, `"policy_list"`)

	next_ps_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"policy":{{"id":"pol1","enabled":true}}}}}}}}`, next_ps_id))
	atlas_page_click({what = .Policy_Toggle, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.policies[0].enabled, "policy updated in place to true")

	// Stale pre-mutation Policy_List (enabled=false) arrives: must NOT revert enabled to false!
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"policies":[{{"id":"pol1","kind":"error_streak_redirect","enabled":false,"threshold":3}}]}}}}}}`, id_stale))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.policies[0].enabled, "stale in-flight policy_list must not revert in-place toggle")

	id_fresh := strings.clone(atlas_page.pol_load.req_id, context.temp_allocator)
	testing.expect(t, id_fresh != "" && id_fresh != id_stale, "follow-up policy_list sent after stale reply")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"policies":[{{"id":"pol1","kind":"error_streak_redirect","enabled":true,"threshold":3}}]}}}}}}`, id_fresh))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.policies[0].enabled && !atlas_page.pol_load.loading, "follow-up applied and loading cleared")

	// --- 2. Skill_Trust_Assets: Gap (a) in-flight async + Gap (b) stale in-flight Skills_Inventory ---
	// Drain any skills_load (and coalesced follow-up) left over from Policy_Toggle's atlas_refresh_all().
	for atlas_page.skills_load.req_id != "" {
		sk_drain := strings.clone(atlas_page.skills_load.req_id, context.temp_allocator)
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[{{"name":"sk1","status":"active","assets":{{"has_assets":true,"dirty":true,"trusted":false}}}}],"native_skills":[]}}}}}}`, sk_drain))
		client_io(50)
		_ = atlas_page_tick()
	}
	_ = test_read_cmd_ids_now(&sock_core, `"skill_trust_assets"`)

	atlas_page_click({what = .Skill_Trust_Assets, idx = 0}) // in flight
	sk_mut_1 := test_read_cmd_ids_now(&sock_core, `"skill_trust_assets"`)
	testing.expect_value(t, len(sk_mut_1), 1)
	atlas_page_click({what = .Skill_Trust_Assets, idx = 0}) // must ignore while mutating
	sk_mut_2 := test_read_cmd_ids_now(&sock_core, `"skill_trust_assets"`)
	testing.expect_value(t, len(sk_mut_2), 0)

	// Finish the in-flight mutation and refresh so sk1 unlocks (with dirty=true) to test Gap (b).
	if len(sk_mut_1) == 1 {
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, sk_mut_1[0]))
		client_io(50)
		_ = atlas_page_tick()
	}
	for atlas_page.skills_load.req_id != "" {
		sk_req := strings.clone(atlas_page.skills_load.req_id, context.temp_allocator)
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[{{"name":"sk1","status":"active","assets":{{"has_assets":true,"dirty":true,"trusted":false}}}}],"native_skills":[]}}}}}}`, sk_req))
		client_io(50)
		_ = atlas_page_tick()
	}

	atlas_skills_refresh()
	sk_stale := strings.clone(atlas_page.skills_load.req_id, context.temp_allocator)
	next_sk_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, next_sk_id))
	atlas_page_click({what = .Skill_Trust_Assets, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills[0].assets_dirty && atlas_page.skills[0].assets_trusted, "skill assets updated in place")
	// Stale skills_inventory (dirty=true) arrives -> must NOT revert assets_dirty to true!
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[{{"name":"sk1","status":"active","assets":{{"has_assets":true,"dirty":true,"trusted":false}}}}],"native_skills":[]}}}}}}`, sk_stale))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.skills[0].assets_dirty, "stale skills_inventory must not revert assets_dirty")

	// --- 3. Inst_Set_Mode: Gap (a) in-flight async + Gap (b) stale in-flight Instructions_Get ---
	for atlas_page.inst_load.req_id != "" {
		in_drain := strings.clone(atlas_page.inst_load.req_id, context.temp_allocator)
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{"pi":{{"mode":"inherit"}}}}}}}}}}`, in_drain))
		client_io(50)
		_ = atlas_page_tick()
	}
	_ = test_read_cmd_ids_now(&sock_core, `"instructions_set"`)

	atlas_page_click({what = .Inst_Set_Mode, idx = 1}) // pi -> append (in flight)
	in_mut_1 := test_read_cmd_ids_now(&sock_core, `"instructions_set"`)
	testing.expect_value(t, len(in_mut_1), 1)
	atlas_page_click({what = .Inst_Set_Mode, idx = 1}) // must ignore while mutating
	in_mut_2 := test_read_cmd_ids_now(&sock_core, `"instructions_set"`)
	testing.expect_value(t, len(in_mut_2), 0)

	if len(in_mut_1) == 1 {
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, in_mut_1[0]))
		client_io(50)
		_ = atlas_page_tick()
	}
	for atlas_page.inst_load.req_id != "" {
		in_req := strings.clone(atlas_page.inst_load.req_id, context.temp_allocator)
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{"pi":{{"mode":"inherit"}}}}}}}}}}`, in_req))
		client_io(50)
		_ = atlas_page_tick()
	}

	atlas_instructions_refresh()
	in_stale := strings.clone(atlas_page.inst_load.req_id, context.temp_allocator)
	next_in_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, next_in_id))
	atlas_page_click({what = .Inst_Set_Mode, idx = 1}) // pi -> append
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.instructions.harnesses[0].mode, "append")
	// Stale instructions_get (mode=inherit) arrives -> must NOT revert mode to inherit!
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"global":{{}},"harnesses":{{"pi":{{"mode":"inherit"}}}}}}}}}}`, in_stale))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.instructions.harnesses[0].mode, "append")

	// --- 4. Inbox Proposal_Approve: in-place removal + stale Proposal_List does not resurrect ---
	atlas_page.tab = .Inbox
	_ = virtual.arena_init_growing(&atlas_page.prop_arena)
	atlas_page.prop_arena_init = true
	pra := virtual.arena_allocator(&atlas_page.prop_arena)
	atlas_page.proposals = make([dynamic]Atlas_Proposal_Row, 0, 2, pra)
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = strings.clone("p1", pra), kind = strings.clone("memory", pra), summary = strings.clone("One", pra)})
	append(&atlas_page.proposals, Atlas_Proposal_Row{id = strings.clone("p2", pra), kind = strings.clone("memory", pra), summary = strings.clone("Two", pra)})
	atlas_page.prop_loaded = true
	atlas_proposals_refresh()
	pr_stale := strings.clone(atlas_page.prop_load.req_id, context.temp_allocator)
	next_pr_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, next_pr_id))
	atlas_page_click({what = .Proposal_Approve, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.proposals), 1)
	if len(atlas_page.proposals) == 1 do testing.expect_value(t, atlas_page.proposals[0].id, "p2")
	// Stale proposal_list still containing p1 & p2 arrives -> must NOT resurrect p1!
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[{{"id":"p1","kind":"memory","summary":"One"}},{{"id":"p2","kind":"memory","summary":"Two"}}]}}}}}}`, pr_stale))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.proposals), 1)
	if len(atlas_page.proposals) == 1 do testing.expect_value(t, atlas_page.proposals[0].id, "p2")

	client.sock = nil
}

@(test)
atlas_memory_browse_preserve_pages_staging_and_errors :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Browse}
	defer test_atlas_page_cleanup()

	// Seed 3 items loaded over 2 pages (page 1 = m1,m2; load-more page 2 = m3) so mem_rows has 4 rows
	// (1 Header + 3 Entries); shrinking to 1 item + Load_More (3 rows) would clamp mem_scroll.
	atlas_memory_browse_refresh(reset = true)
	id_init1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":3,"has_more":true,"next_cursor":"c1","items":[{{"id":"m1","version":1,"tier":"loaded","kind":"fact","preview":"One v1","text":"One v1"}},{{"id":"m2","version":1,"tier":"loaded","kind":"fact","preview":"Two v1","text":"Two v1"}}]}}}}}}`, id_init1))
	client_io(50)
	_ = atlas_page_tick()
	atlas_memory_browse_refresh(reset = false)
	id_init2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":3,"has_more":false,"next_cursor":"","items":[{{"id":"m3","version":1,"tier":"loaded","kind":"fact","preview":"Three v1","text":"Three v1"}}]}}}}}}`, id_init2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 3)

	// Scroll to the bottom of the 4-row list so shrinking to 3 rows would clamp mem_scroll.
	atlas_page.mem_view_h = ATLAS_MEM_ROW_H * 2
	atlas_page.mem_scroll = ATLAS_MEM_ROW_H * 2
	_, _, clamped_before := core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	atlas_page.mem_scroll = clamped_before
	testing.expect_value(t, atlas_page.mem_scroll, ATLAS_MEM_ROW_H * 2)
	saved_scroll := atlas_page.mem_scroll

	// Start preserve_pages refresh, then issue a second non-forced preserve_pages refresh (coalesced dirty).
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	id_chain1_p1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_chain1_p1 != "", "first preserve page 1 dispatched")

	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	testing.expect(t, atlas_page.mem_browse_load.dirty, "second preserve refresh coalesced as dirty")

	// Reply page 1 of the first (now dirty) chain with 1 item + has_more=true.
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":3,"has_more":true,"next_cursor":"c1","items":[{{"id":"m1","version":2,"tier":"loaded","kind":"fact","preview":"One v2","text":"One v2"}}]}}}}}}`, id_chain1_p1))
	client_io(50)
	_ = atlas_page_tick()

	// Visible list and scroll must NOT shrink between page 1 and chain completion.
	testing.expect_value(t, len(atlas_page.mem_items), 3)
	_, _, sc_mid1 := core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	testing.expect_value(t, sc_mid1, saved_scroll)

	// Coalesced follow-up starts page 1 with preserved target_count=3; reply with 1 item + has_more=true.
	id_chain2_p1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_chain2_p1 != "" && id_chain2_p1 != id_chain1_p1, "follow-up preserve page 1 dispatched")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":3,"has_more":true,"next_cursor":"c2","items":[{{"id":"m1","version":3,"tier":"loaded","kind":"fact","preview":"One v3","text":"One v3"}}]}}}}}}`, id_chain2_p1))
	client_io(50)
	_ = atlas_page_tick()

	// Still mid-chain (page 1 staged, page 2 in flight): visible list still has 3 items and unchanged scroll.
	testing.expect_value(t, len(atlas_page.mem_items), 3)
	testing.expect_value(t, atlas_page.mem_items[0].version, 1)
	_, _, sc_mid2 := core.files_visible(len(atlas_page.mem_rows), atlas_page.mem_scroll, atlas_page.mem_view_h, ATLAS_MEM_ROW_H)
	testing.expect_value(t, sc_mid2, saved_scroll)

	// Expect page 2 request for the follow-up chain, then complete with 3 items (has_more=true so we also verify Load More after staged swap).
	id_chain2_p2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_chain2_p2 != "" && id_chain2_p2 != id_chain2_p1, "follow-up preserve page 2 dispatched")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":4,"has_more":true,"next_cursor":"c3","items":[{{"id":"m2","version":3,"tier":"loaded","kind":"fact","preview":"Two v3","text":"Two v3"}},{{"id":"m3","version":3,"tier":"loaded","kind":"fact","preview":"Three v3","text":"Three v3"}}]}}}}}}`, id_chain2_p2))
	client_io(50)
	_ = atlas_page_tick()

	testing.expect_value(t, len(atlas_page.mem_items), 3)
	if len(atlas_page.mem_items) == 3 {
		testing.expect_value(t, atlas_page.mem_items[0].id, "m1")
		testing.expect_value(t, atlas_page.mem_items[0].version, 3)
		testing.expect_value(t, atlas_page.mem_items[1].id, "m2")
		testing.expect_value(t, atlas_page.mem_items[1].version, 3)
		testing.expect_value(t, atlas_page.mem_items[2].id, "m3")
		testing.expect_value(t, atlas_page.mem_items[2].version, 3)
	}
	testing.expect_value(t, atlas_page.mem_scroll, saved_scroll)

	// Load More after staged swap must append cleanly using the swapped arena allocator.
	atlas_memory_browse_refresh(reset = false)
	id_after_swap_more := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_after_swap_more != "", "load-more dispatched after staged swap")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":4,"has_more":false,"next_cursor":"","items":[{{"id":"m4","version":3,"tier":"loaded","kind":"fact","preview":"Four v3","text":"Four v3"}}]}}}}}}`, id_after_swap_more))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 4)

	// Chain errors on page 2: visible list stays unchanged (4 items at v3) and error is surfaced.
	atlas_memory_browse_refresh(reset = true, reset_scroll = false, preserve_pages = true)
	id_err_p1 := test_read_cmd_id(&sock_core, `"memory_list"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"total":4,"has_more":true,"next_cursor":"ce1","items":[{{"id":"m1","version":4,"tier":"loaded","kind":"fact","preview":"One v4","text":"One v4"}}]}}}}}}`, id_err_p1))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, len(atlas_page.mem_items), 4)
	testing.expect_value(t, atlas_page.mem_items[0].version, 3)

	id_err_p2 := test_read_cmd_id(&sock_core, `"memory_list"`)
	testing.expect(t, id_err_p2 != "", "page 2 dispatched before error")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"page 2 boom"}}}}`, id_err_p2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_browse_load.err, "page 2 boom")
	testing.expect_value(t, len(atlas_page.mem_items), 4)
	if len(atlas_page.mem_items) == 4 {
		testing.expect_value(t, atlas_page.mem_items[0].version, 3)
		testing.expect_value(t, atlas_page.mem_items[1].version, 3)
		testing.expect_value(t, atlas_page.mem_items[2].version, 3)
		testing.expect_value(t, atlas_page.mem_items[3].version, 3)
	}

	client.sock = nil
}

@(test)
atlas_overview_error_does_not_block_sync :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fds: [2]posix.FD
	testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds) == .OK)
	heap := runtime.heap_allocator()

	saved_client := client
	saved_atlas := atlas_page
	saved_redraw := app.redraw
	saved_home := state.home_open
	saved_pending := state.atlas_pending
	defer {
		client = saved_client
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state.home_open = saved_home
		state.atlas_pending = saved_pending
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

	hs := core.Open_Session{id = 9002, home = true, cwd = "/tmp"}
	append(&hs.tabs, core.Tab{id = 9020, title = "Chat", kind = core.Pi_Tab{}, pinned = true, status = .Running})
	append(&hs.tabs, core.Tab{id = 9021, title = "Inbox", kind = core.Atlas_View_Tab{view = .Inbox}, pinned = true, status = .Running})
	hs.active_tab = 9021
	core.session_panes_init(&hs)
	append(&state.open_sessions, hs)
	state.home = 9002
	state.current_session = 9002
	state.home_open = true
	state.atlas_pending = 0
	atlas_page = {tab = .Inbox, inbox_expanded = -1}
	defer {
		test_atlas_page_cleanup()
		if len(state.open_sessions) > 0 {
			for &s in state.open_sessions {
				delete(s.tabs)
				delete(s.panes)
				delete(s.nodes)
				delete(s.pane_mru)
			}
			clear(&state.open_sessions)
		}
		state.home = 0
		state.current_session = 0
		state.home_open = false
	}

	// First sync dispatches overview + Inbox loaders.
	atlas_page_sync()
	ov_id1 := strings.clone(atlas_page.ov_load.req_id, context.temp_allocator)
	prop_id1 := strings.clone(atlas_page.prop_load.req_id, context.temp_allocator)
	rules_id1 := strings.clone(atlas_page.rules_load.req_id, context.temp_allocator)
	mods_id1 := strings.clone(atlas_page.mods_load.req_id, context.temp_allocator)
	testing.expect(t, ov_id1 != "" && prop_id1 != "", "initial overview and proposals dispatched")
	_ = test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)

	// Overview fails, proposals/rules/mods succeed.
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"overview failed"}}}}`, ov_id1))
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[]}}}}}}`, prop_id1))
	if rules_id1 != "" do test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"proposals":[],"rules":[]}}}}}}`, rules_id1))
	if mods_id1 != "" do test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"mods":[]}}}}}}`, mods_id1))
	client_io(100)
	for _ in 0 ..< 3 {
		atlas_page_sync()
	}
	testing.expect(t, !atlas_page.overview.loaded && atlas_page.ov_load.err == "overview failed", "overview error recorded without retry loop")
	testing.expect_value(t, len(test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)), 0)

	// Later atlas_pending change must still refresh the open Inbox tab AND retry overview once (not per frame).
	state.atlas_pending = 2
	for _ in 0 ..< 3 {
		atlas_page_sync()
	}
	testing.expect(t, atlas_page.ov_load.loading, "overview retried on atlas_pending change")
	testing.expect(t, atlas_page.prop_load.loading, "open tab refreshed on atlas_pending change despite prior overview error")
	ov_ids_after := test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)
	testing.expect_value(t, len(ov_ids_after), 1)
	testing.expect(t, !atlas_page.ov_load.dirty, "overview not re-requested per frame")

	// Even if that overview retry fails again, subsequent frames do not loop.
	if len(ov_ids_after) == 1 {
		test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"still failed"}}}}`, ov_ids_after[0]))
		client_io(100)
		for _ in 0 ..< 3 {
			atlas_page_sync()
		}
		testing.expect_value(t, len(test_read_cmd_ids_now(&sock_core, `"atlas_overview"`)), 0)
	}

	client.sock = nil
}

@(test)
atlas_failed_mutation_does_not_disable_row :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Inbox, inbox_expanded = -1}
	defer test_atlas_page_cleanup()

	// Seed 1 weekly_learned row (change_id path) and 1 mod row.
	_ = virtual.arena_init_growing(&atlas_page.ov_arena)
	atlas_page.ov_arena_init = true
	oa := virtual.arena_allocator(&atlas_page.ov_arena)
	wl := make([]Atlas_Weekly_Learned_Row, 1, oa)
	wl[0] = Atlas_Weekly_Learned_Row{text = strings.clone("Learned X", oa), change_id = 42}
	atlas_page.overview = Atlas_Overview_Data{loaded = true, weekly_learned = wl}

	_ = virtual.arena_init_growing(&atlas_page.mods_arena)
	atlas_page.mods_arena_init = true
	ma := virtual.arena_allocator(&atlas_page.mods_arena)
	atlas_page.mods = make([dynamic]Atlas_Mod_Row, 0, 1, ma)
	append(&atlas_page.mods, Atlas_Mod_Row{id = strings.clone("m1", ma), name = strings.clone("Mod 1", ma), status = strings.clone("pending_approval", ma), hash = strings.clone("h1", ma)})
	atlas_page.mods_loaded = true

	// Failed Weekly_Learned_Undo via change_id must NOT leave mutating=true.
	fail_undo_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"cannot undo"}}}}`, fail_undo_id))
	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.overview.weekly_learned[0].mutating, "failed weekly_learned undo must not disable row")
	_ = test_read_cmd_ids_now(&sock_core, `"ledger_undo"`)

	// Second click retries and succeeds -> now marks mutating until refresh lands.
	ok_undo_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{}}}}}}`, ok_undo_id))
	atlas_page_click({what = .Weekly_Learned_Undo, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	retry_undo_ids := test_read_cmd_ids_now(&sock_core, `"ledger_undo"`)
	testing.expect_value(t, len(retry_undo_ids), 1)
	testing.expect(t, atlas_page.overview.weekly_learned[0].mutating, "successful weekly_learned undo marks row mutating until refresh")

	// Failed Mod_Approve must NOT leave mutating=true.
	fail_mod_id := fmt.tprintf("w%d", client.next + 1)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"mod changed"}}}}`, fail_mod_id))
	atlas_page_click({what = .Mod_Approve, idx = 0})
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, !atlas_page.mods[0].mutating, "failed mod approve must not disable row")

	client.sock = nil
}

@(test)
atlas_memory_search_hides_stale_hits_on_new_query :: proc(t: ^testing.T) {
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

	atlas_page = {tab = .Memory, inbox_expanded = -1, mem_mode = .Search}
	defer test_atlas_page_cleanup()

	// Search query A and populate hits.
	tf_set(&atlas_page.mem_field, "query-a")
	atlas_memory_do_search()
	id_a := test_read_cmd_id(&sock_core, `"memory_search"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-a","title":"Result A"}}]}}}}}`, id_a))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_memory_search_hits_visible(), "query A hits visible after load")

	// Identical-query refresh keeps showing query A hits while loading and on error.
	atlas_memory_do_search(force = true)
	id_a2 := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, atlas_page.mem_search_load.loading && atlas_memory_search_hits_visible(), "identical-query refresh keeps A hits visible while loading")
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"temporary"}}}}`, id_a2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_page.mem_search_load.err == "temporary" && atlas_memory_search_hits_visible(), "identical-query error keeps A hits visible")

	// New query B: must hide A's hits while loading AND after B fails.
	tf_set(&atlas_page.mem_field, "query-b")
	atlas_memory_do_search()
	id_b := test_read_cmd_id(&sock_core, `"memory_search"`)
	testing.expect(t, atlas_page.mem_search_load.loading, "query B loading")
	testing.expect(t, !atlas_memory_search_hits_visible(), "old query A hits hidden while query B loads")

	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"search boom"}}}}`, id_b))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect_value(t, atlas_page.mem_search_load.err, "search boom")
	testing.expect(t, !atlas_memory_search_hits_visible(), "old query A hits stay hidden when query B fails")

	// Retrying query B succeeds -> B's hits become visible.
	atlas_memory_do_search(force = true)
	id_b2 := test_read_cmd_id(&sock_core, `"memory_search"`)
	test_send_reply(t, &sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"note":"","hits":[{{"id":"hit-b","title":"Result B"}}]}}}}}`, id_b2))
	client_io(50)
	_ = atlas_page_tick()
	testing.expect(t, atlas_memory_search_hits_visible() && len(atlas_page.mem_hits) == 1 && atlas_page.mem_hits[0].id == "hit-b", "query B hits shown once B succeeds")

	client.sock = nil
}
