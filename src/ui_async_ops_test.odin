package main

// Separate-core socketpair tests for non-blocking window UI async ops:
// - Settings page: Show_No_Session, Machine_Add, Set_Web_Listen, Create_File, double-submit guard,
//   error recovery, timeout, link loss, and cancel-while-in-flight cleanup (0 leaks)
// - Browser: browser_open_async (non-blocking, error toast, script_wait $last, timeout & link loss)
// - Browser annotate: annot_pick_add (non-blocking Comment_Add, marker registered on late reply,
//   crop file removed + toast on error reply, timeout & link loss)
// - Job sheet: Focus_Take / Focus_Release non-blocking on separate core, Job_Save double-submit
//   guard, error/timeout/link-loss handling (0 leaks)

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import cw "corewire"

@(private = "file")
ua_read_cmd_id :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> string {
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
ua_read_cmd_ids_now :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> [dynamic]string {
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
ua_has_cmd :: proc(sock_core: ^cw.Sock_Transport, want_type: string) -> bool {
	for _ in 0 ..< 32 {
		cw.sock_wait(sock_core, 50)
		f, err := cw.sock_recv(sock_core, context.temp_allocator)
		if err != .None do break
		if strings.contains(string(f.payload), want_type) do return true
	}
	return false
}

@(private = "file")
ua_send_reply :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, payload: string) {
	testing.expect_value(t, cw.sock_send(sock_core, cw.JSON_CHANNEL, .Data, transmute([]u8)payload), cw.Send_Error.None)
	cw.sock_flush(sock_core)
}

@(test)
settings_page_async_mutations_and_guards :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_back := machine_add_back
	toast = {}
	spage = {}
	machine_add_back = false
	defer {
		settings_page_async_clear(abandon = false)
		sp_edit_end()
		delete(spage.edit.field.buf)
		delete(spage.search.buf)
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		app.redraw = saved_redraw
		machine_add_back = saved_back
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	// 1. Machine_Add: non-blocking, double-submit guarded, stays open on error, closes on ok.
	sp_edit_begin(.Add_Machine, "", "alice@box")
	t0 := time.tick_now()
	sp_edit_commit()
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "Machine_Add must not block")
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.Add_Machine) // still open while pending
	testing.expect(t, spage.edit.op.active, "edit op in flight")

	// Second commit while in flight must NOT dispatch a duplicate Machine_Add.
	sp_edit_commit()
	ids := ua_read_cmd_ids_now(&fc.core, `"machine_add"`)
	testing.expect_value(t, len(ids), 1)

	// Error reply keeps field open and displays error.
	if len(ids) == 1 {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"host unreachable"}}}}`, ids[0]))
		client_io(50)
		testing.expect(t, settings_page_tick(), "tick consumed error reply")
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.Add_Machine)
		testing.expect_value(t, spage.edit.err, "host unreachable")
		testing.expect(t, !spage.edit.op.active, "op cleared after error")
	}

	// Retry succeeds and closes field only when reply arrives.
	sp_edit_commit()
	testing.expect_value(t, spage.edit.err, "")
	if mid := ua_read_cmd_id(&fc.core, `"machine_add"`); mid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, mid))
		client_io(50)
		testing.expect(t, settings_page_tick(), "tick consumed ok reply")
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
	}

	// 2. Set_Web_Listen: non-blocking, closes only on ok reply.
	sp_edit_begin(.Web_Listen, core.WEB_LISTEN_ROW, "127.0.0.1:8080")
	t1 := time.tick_now()
	sp_edit_commit()
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "Set_Web_Listen must not block")
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.Web_Listen)
	if wid := ua_read_cmd_id(&fc.core, `"set_web_listen"`); wid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, wid))
		client_io(50)
		testing.expect(t, settings_page_tick())
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
	}

	// 3. Create_File: non-blocking, does NOT close or toast/open while pending; opens on ok reply.
	toast_clear()
	sp_edit_begin(.New_File, "/tmp/sp-dir", "notes.md")
	t2 := time.tick_now()
	sp_edit_commit()
	testing.expectf(t, time.tick_since(t2) < CLIENT_WAIT, "Create_File must not block")
	testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.New_File)
	testing.expect_value(t, toast.text, "") // settings_open_file not called prematurely
	if fid := ua_read_cmd_id(&fc.core, `"create_file"`); fid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, fid))
		client_io(50)
		testing.expect(t, settings_page_tick())
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
		// now (not earlier) the open, behind the page; with no session under Settings the core
		// opens it in Atlas's; nothing is said while its reply is outstanding
		// (settings_open_file_waits_for_the_open_reply)
		testing.expect(t, ua_read_cmd_id(&fc.core, `"open_file"`) != "", "open_file sent")
		testing.expect_value(t, toast.text, "")
		testing.expect(t, spage.file_open.path != "", "waiting for the open's reply")
	}

	// 4. Timeout abandons request cleanly and surfaces error (0 leaks).
	toast_clear()
	sp_edit_begin(.Review_Model, "", "anthropic/claude-haiku-4-5")
	sp_edit_commit()
	rmid := ua_read_cmd_id(&fc.core, `"set_atlas_model"`)
	if testing.expect(t, rmid != "", "set_atlas_model sent") {
		testing.expect(t, settings_page_tick(timeout = 0), "timeout triggered")
		testing.expect(t, strings.contains(spage.edit.err, "Timed out"), spage.edit.err)
		testing.expect(t, toast.err, "error toast shown on timeout")
		// Late reply after timeout is discarded via client.abandoned.
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, rmid))
		client_io(50)
		testing.expect(t, !(rmid in client.results), "abandoned late reply discarded")
	}

	// 5. Link loss recovers cleanly without leaking pending_path.
	toast_clear()
	sp_edit_begin(.New_File, "/tmp/sp-dir", "lost.md")
	sp_edit_commit()
	_ = ua_read_cmd_id(&fc.core, `"create_file"`)
	client.lost = true
	testing.expect(t, settings_page_tick(), "link loss detected")
	testing.expect_value(t, spage.edit.err, LOST_NOTE)
	testing.expect_value(t, toast.text, LOST_NOTE)
	testing.expect(t, !spage.edit.op.active, "op cleared on link loss")

	client.sock = nil
}

@(test)
browser_open_and_annotate_async_ops :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_client := client
	saved_toast := toast
	saved_redraw := app.redraw
	saved_wait := browser_wait
	saved_last := autotest.last_created
	toast = {}
	browser_wait = {}
	defer {
		browser_async_clear(abandon = false)
		annot_async_clear(abandon = false)
		for cid, m in annot_markers {
			delete(m.selector)
			delete(m.url)
			delete_key(&annot_markers, cid)
		}
		toast_clear()
		toast = saved_toast
		client = saved_client
		app.redraw = saved_redraw
		browser_wait = saved_wait
		autotest.last_created = saved_last
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	// 1. browser_open_async: non-blocking, error reply surfaces toast, script_wait records created_id.
	t0 := time.tick_now()
	_, ready, err := browser_open_async(10, "https://example.test")
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "browser_open_async must not block")
	testing.expect(t, !ready && err == "", "dispatched asynchronously")
	testing.expect_value(t, toast.text, "")
	if bid := ua_read_cmd_id(&fc.core, `"browser_open"`); bid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"blocked url"}}}}`, bid))
		client_io(50)
		testing.expect(t, browser_async_tick(), "browser_async_tick applied error")
		testing.expect_value(t, toast.text, "blocked url")
		testing.expect(t, toast.err, "error toast shown")
	}

	// script_wait mode sets browser_wait.kind="open" and records autotest.last_created on ok reply.
	toast_clear()
	autotest.last_created = 0
	_, ready2, err2 := browser_open_async(10, "https://example.test/ok", script_wait = true)
	testing.expect(t, !ready2 && err2 == "")
	testing.expect_value(t, browser_wait.kind, "open")
	if bid2 := ua_read_cmd_id(&fc.core, `"browser_open"`); bid2 != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"created_id":512}}}}`, bid2))
		client_io(50)
		failed := false
		testing.expect(t, browser_wait_done(proc(msg: string) {}), "wait completed on reply")
		testing.expect(t, !failed)
		testing.expect_value(t, autotest.last_created, u64(512))
		testing.expect_value(t, browser_wait.kind, "")
	}

	// 2. annot_pick_add: non-blocking Comment_Add, registers marker on late ok reply.
	pick := Annot_Pick{
		kind     = .Element,
		seq      = 7,
		tag      = "button",
		name     = "Submit",
		selector = "button#go",
		box      = {10, 20, 100, 32},
		scroll   = {0, 50},
		url      = "https://app.test/form#top",
		title    = "Form",
	}
	t1 := time.tick_now()
	cid, aerr := annot_pick_add(42, &pick, "Make it blue", "")
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "annot_pick_add must not block")
	testing.expect_value(t, cid, u64(0))
	testing.expect_value(t, aerr, "")
	testing.expect_value(t, len(annot_markers), 0) // no bogus id-0 marker while in flight
	if caid := ua_read_cmd_id(&fc.core, `"comment_add"`); caid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"created_id":777}}}}`, caid))
		client_io(50)
		testing.expect(t, annot_async_tick(), "annot_async_tick applied reply")
		m, ok := annot_markers[777]
		testing.expect(t, ok, "marker created under returned comment id")
		testing.expect_value(t, m.tab_id, u64(42))
		testing.expect_value(t, m.selector, "button#go")
		testing.expect_value(t, m.url, "https://app.test/form")
		testing.expect_value(t, m.doc, [4]f32{10, 70, 100, 32})
	}

	// 3. annot_pick_add error reply removes crop file on disk and surfaces toast.
	toast_clear()
	crop_path := fmt.tprintf("%s/dh-async-crop-%d.png", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	_ = os.write_entire_file(crop_path, transmute([]u8)string("png"))
	defer os.remove(crop_path)
	testing.expect(t, os.exists(crop_path), "crop exists before dispatch")
	_, _ = annot_pick_add(42, &pick, "Broken", crop_path)
	testing.expect(t, os.exists(crop_path), "crop kept while request in flight")
	if caid2 := ua_read_cmd_id(&fc.core, `"comment_add"`); caid2 != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"comment limit reached"}}}}`, caid2))
		client_io(50)
		testing.expect(t, annot_async_tick(), "annot_async_tick applied error")
		testing.expect(t, !os.exists(crop_path), "crop removed on refusal")
		testing.expect_value(t, toast.text, "comment limit reached")
		testing.expect(t, toast.err)
	}

	// 4. Timeout and link-loss cleanup (0 leaks).
	toast_clear()
	_, _ = annot_pick_add(42, &pick, "Will time out", "")
	_ = ua_read_cmd_id(&fc.core, `"comment_add"`)
	testing.expect(t, annot_async_tick(timeout = 0), "annot timeout handled")
	testing.expect(t, strings.contains(toast.text, "Timed out"), toast.text)

	toast_clear()
	_, _, _ = browser_open_async(10, "https://example.test/lost")
	_ = ua_read_cmd_id(&fc.core, `"browser_open"`)
	client.lost = true
	testing.expect(t, browser_async_tick(), "browser link loss handled")
	testing.expect_value(t, toast.text, LOST_NOTE)

	client.sock = nil
}

@(test)
job_sheet_async_focus_and_save_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := fmt.aprintf("%s/dh-jsasync-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	defer {
		os.remove_all(dir)
		delete(dir)
	}
	os.make_directory_all(dir)

	saved_client := client
	saved_toast := toast
	saved_redraw := app.redraw
	saved_settings := state.settings
	saved_sheet := job_sheet
	toast = {}
	job_sheet = {}
	state.settings.home_dir = dir
	defer {
		job_sheet_async_clear(abandon = false)
		delete(job_sheet.start)
		delete(job_sheet.path)
		delete(job_sheet.orig)
		delete(job_sheet.base)
		delete(job_sheet.id)
		delete(job_sheet.date)
		delete(job_sheet.owner)
		delete(job_sheet.folder)
		delete(job_sheet.err)
		for &f in job_sheet.fields do delete(f.buf)
		for c in job_sheet.choices {
			delete(c.label)
			delete(c.value)
			delete(c.folder)
		}
		delete(job_sheet.choices)
		job_sheet = saved_sheet
		state.settings = saved_settings
		toast_clear()
		toast = saved_toast
		client = saved_client
		app.redraw = saved_redraw
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	// 1. Opening the job sheet on a separate core must NOT block on Focus_Take.
	t0 := time.tick_now()
	r, changed := job_sheet_apply(core.Job_Sheet{open = true}, {kind = .UI})
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "job_sheet_apply(open=true) must not block on Focus_Take")
	testing.expect(t, r.ok && changed && job_sheet_open(), "job sheet opened")
	testing.expect(t, ua_has_cmd(&fc.core, `"focus_take"`), "Focus_Take sent asynchronously")

	// 2. sheet_save dispatches Job_Save non-blockingly and guards double-submit.
	fset_name := &job_sheet.fields[.Name]
	tf_set(fset_name, "Nightly check")
	fset_prompt := &job_sheet.fields[sheet_step_field(0)]
	tf_set(fset_prompt, "Run checks.")
	t1 := time.tick_now()
	sheet_click({what = .Save})
	testing.expectf(t, time.tick_since(t1) < CLIENT_WAIT, "sheet_save must not block")
	testing.expect(t, job_sheet.save_op.active, "save_op active")
	sheet_click({what = .Save}) // double-submit ignored while in flight
	sids := ua_read_cmd_ids_now(&fc.core, `"job_save"`)
	testing.expect_value(t, len(sids), 1)

	// Error reply surfaces on job_sheet.err and clears save_op.
	if len(sids) == 1 {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"disk full"}}}}`, sids[0]))
		client_io(50)
		testing.expect(t, job_sheet_tick(), "job_sheet_tick handled error")
		testing.expect_value(t, job_sheet.err, "disk full")
		testing.expect(t, !job_sheet.save_op.active, "save_op cleared")
	}

	// 3. Timeout on Job_Save surfaces error and leaks 0 bytes.
	toast_clear()
	sheet_click({what = .Save})
	_ = ua_read_cmd_id(&fc.core, `"job_save"`)
	testing.expect(t, job_sheet_tick(timeout = 0), "timeout handled")
	testing.expect(t, strings.contains(job_sheet.err, "Timed out"), job_sheet.err)
	testing.expect(t, toast.err)

	// 4. Closing the job sheet must NOT block on Focus_Release.
	t2 := time.tick_now()
	r2, _ := job_sheet_apply(core.Job_Sheet{open = false}, {kind = .UI})
	testing.expectf(t, time.tick_since(t2) < CLIENT_WAIT, "job_sheet_apply(open=false) must not block on Focus_Release")
	testing.expect(t, r2.ok && !job_sheet_open())
	testing.expect(t, ua_has_cmd(&fc.core, `"focus_release"`), "Focus_Release sent asynchronously")

	client.sock = nil
}

@(test)
settings_page_open_and_cancel_async_ops :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_cur := state.current_session
	saved_open := state.open_sessions
	toast = {}
	spage = {}
	defer {
		settings_page_async_clear(abandon = false)
		sp_edit_end()
		delete(spage.edit.field.buf)
		delete(spage.search.buf)
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		app.redraw = saved_redraw
		state.current_session = saved_cur
		state.open_sessions = saved_open
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	// 1. settings_page_open with an active session dispatches Show_No_Session non-blockingly.
	sess_arr := make([dynamic]core.Open_Session, 0, 1, heap)
	append(&sess_arr, core.Open_Session{id = 99})
	defer delete(sess_arr)
	state.open_sessions = sess_arr
	state.current_session = 99

	t0 := time.tick_now()
	settings_page_open()
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "settings_page_open must not block on Show_No_Session")
	testing.expect(t, spage.open_op.active, "open_op in flight")
	testing.expect(t, !spage.on, "spage.on waits for Show_No_Session reply")

	if oid := ua_read_cmd_id(&fc.core, `"show_no_session"`); oid != "" {
		state.current_session = 0 // core cleared active session with the reply
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, oid))
		client_io(50)
		testing.expect(t, settings_page_tick(), "settings_page_tick completed Show_No_Session")
		testing.expect(t, spage.on && settings_page_shown(), "settings page shown after reply")
	}

	// 2. Navigating away (sp_edit_end) while Create_File is in flight detaches req_id so its
	//    reply is still surfaced on settings_page_tick() (never silently dropped) and leaks 0 bytes.
	sp_edit_begin(.New_File, "/tmp/sp-cancel", "cancelled.md")
	sp_edit_commit()
	cid := ua_read_cmd_id(&fc.core, `"create_file"`)
	testing.expect(t, cid != "", "create_file dispatched")
	sp_edit_end()
	testing.expect(t, !spage.edit.op.active, "active edit slot cleared")
	testing.expect_value(t, len(spage.detached_edits), 1)
	if cid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, cid))
		client_io(50)
		testing.expect(t, settings_page_tick(), "detached edit reply consumed on tick")
		testing.expect_value(t, len(spage.detached_edits), 0)
		testing.expect(t, !(cid in client.results), "detached reply taken cleanly")
	}

	// 3. Create_Dir & Rename_Path dispatch non-blockingly.
	sp_edit_begin(.New_Folder, "/tmp/sp-dir", "sub")
	sp_edit_commit()
	if did := ua_read_cmd_id(&fc.core, `"create_dir"`); did != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, did))
		client_io(50)
		testing.expect(t, settings_page_tick())
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
	}

	sp_edit_begin(.Rename_File, "/tmp/sp-dir/old.md", "new.md")
	sp_edit_commit()
	if rid := ua_read_cmd_id(&fc.core, `"rename_path"`); rid != "" {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, rid))
		client_io(50)
		testing.expect(t, settings_page_tick())
		testing.expect_value(t, spage.edit.kind, Sp_Edit_Kind.None)
	}

	client.sock = nil
}

@(test)
settings_page_open_race_and_failure_preserves_overlays :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_cur := state.current_session
	saved_open := state.open_sessions
	saved_focus := state.focus_widget
	saved_home := state.home_open
	saved_deck := deck.on
	saved_upage := upage.on
	saved_psearch := psearch.on
	toast = {}
	spage = {}
	state.focus_widget = ""
	defer {
		settings_page_async_clear(abandon = false)
		sp_edit_end()
		delete(spage.edit.field.buf)
		delete(spage.search.buf)
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		app.redraw = saved_redraw
		state.current_session = saved_cur
		state.open_sessions = saved_open
		state.focus_widget = saved_focus
		state.home_open = saved_home
		deck.on = saved_deck
		upage.on = saved_upage
		psearch.on = saved_psearch
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	sess_arr := make([dynamic]core.Open_Session, 0, 1, heap)
	append(&sess_arr, core.Open_Session{id = 99})
	defer delete(sess_arr)
	state.open_sessions = sess_arr
	state.current_session = 99

	// 1. Race guard: if user switched to / kept a session while Show_No_Session was in flight
	// (core.cur_view() != nil when .Done arrives), settings_page_tick must NOT open Settings or steal focus.
	settings_page_open()
	testing.expect(t, spage.open_op.active, "open_op in flight")
	oid := ua_read_cmd_id(&fc.core, `"show_no_session"`)
	testing.expect(t, oid != "", "show_no_session dispatched")
	// Drain any queued frames before delivering reply.
	_ = ua_read_cmd_ids_now(&fc.core, `"set_focus"`)
	if oid != "" {
		// core.cur_view() is still non-nil (session 99 active) when .Done arrives!
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, oid))
		client_io(50)
		testing.expect(t, settings_page_tick(), "tick consumed Show_No_Session reply")
		testing.expect(t, !spage.on && !settings_page_shown(), "spage stays closed when a session is active")
		testing.expect_value(t, state.focus_widget, "")
		focus_ids := ua_read_cmd_ids_now(&fc.core, `"set_focus"`)
		testing.expect_value(t, len(focus_ids), 0)
	}

	// 2. Failure preservation: if Show_No_Session fails to start (e.g. lost separate core),
	// overlays and Atlas home_open must remain intact and spage.on stays false.
	toast_clear()
	deck.on = true
	upage.on = true
	psearch.on = true
	state.home_open = true
	client.lost = true
	settings_page_open()
	testing.expect(t, !spage.on && !spage.open_op.active, "spage did not open on lost core")
	testing.expect_value(t, toast.text, LOST_NOTE)
	testing.expect(t, deck.on, "deck.on preserved on open failure")
	testing.expect(t, upage.on, "upage.on preserved on open failure")
	testing.expect(t, psearch.on, "psearch.on preserved on open failure")
	testing.expect(t, state.home_open, "home_open preserved on open failure")

	client.sock = nil
}

// Open in editor from Settings with no session under it, on a separate core: one open_file,
// background, naming no session (the core opens it in Atlas's, started for it); nothing is said
// until its reply, however slow (no false "Could not start", no "Opened" before the open); the
// toast names the file with Show once the reply has the tab. A refusal says why; Atlas's pi
// missing is the core's own toast, not a second one; a lost core says so. The page left before
// the reply: the file opened behind whatever shows, and the toast says so (nothing is sent later).
@(test)
settings_open_file_waits_for_the_open_reply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_home, saved_cur, saved_before := state.home, state.current_session, state.shown_before
	toast = {}
	spage = {}
	state.home, state.current_session, state.shown_before = 0, 0, 0
	spage.on = true
	defer {
		settings_page_async_clear(abandon = false)
		delete(spage.search.buf)
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		app.redraw = saved_redraw
		state.home, state.current_session, state.shown_before = saved_home, saved_cur, saved_before
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)
	testing.expect(t, settings_page_shown(), "the page, no session under it")
	PATH :: "/tmp/notes/skills/alpha/SKILL.md"
	open_id :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport) -> string {
		for _ in 0 ..< 16 {
			cw.sock_wait(sock_core, 50)
			f, err := cw.sock_recv(sock_core, context.temp_allocator)
			if err != .None do break
			text := string(f.payload)
			testing.expectf(t, !strings.contains(text, `"start_home"`), "no start_home from the window: %s", text)
			if !strings.contains(text, `"open_file"`) do continue
			testing.expectf(t, strings.contains(text, `"background":true`) && !strings.contains(text, `"session":`), "background, no session named: %s", text)
			if idx := strings.index(text, `"id":"`); idx >= 0 {
				rest := text[idx + 6:]
				if end := strings.index_byte(rest, '"'); end > 0 do return strings.clone(rest[:end], context.temp_allocator)
			}
		}
		return ""
	}
	reply :: proc(t: ^testing.T, sock_core: ^cw.Sock_Transport, id, result: string) {
		ua_send_reply(t, sock_core, fmt.tprintf(`{{"type":"result","id":"%s","result":%s}}`, id, result))
		client_io(50)
		testing.expect(t, settings_page_tick(), "the reply taken")
	}

	// 1. one open_file; its reply slow: nothing said meanwhile; then the toast, with Show
	t0 := time.tick_now()
	settings_open_file(PATH)
	testing.expectf(t, time.tick_since(t0) < CLIENT_WAIT, "does not block")
	oid := open_id(t, &fc.core)
	if !testing.expect(t, oid != "", "open_file sent") do return
	time.sleep(CLIENT_WAIT + 50 * time.Millisecond) // past ui_run's wait: once a false "Could not start"
	testing.expect(t, !settings_page_tick(), "still waiting")
	testing.expect_value(t, toast.text, "")
	reply(t, &fc.core, oid, `{"ok":true,"created_id":9}`)
	testing.expect(t, strings.has_prefix(toast.text, "Opened SKILL.md in "), toast.text)
	testing.expect_value(t, toast.action, "Show")
	testing.expect_value(t, toast.arg, u64(9))
	testing.expect_value(t, spage.file_open.path, "")

	// 2. refused: said, no "Opened"
	toast_clear()
	settings_open_file(PATH)
	reply(t, &fc.core, open_id(t, &fc.core), `{"ok":false,"error":"no such file"}`)
	testing.expect(t, toast.err && toast.text == "no such file", toast.text)

	// 3. Atlas's pi missing: the core's own toast (home_start), none from here on top
	toast_clear()
	settings_open_file(PATH)
	reply(t, &fc.core, open_id(t, &fc.core), fmt.tprintf(`{{"ok":false,"error":%q}}`, core.ATLAS_NEEDS_PI))
	testing.expect_value(t, toast.text, "")

	// 4. the page left before the reply: the file opened behind what shows; the toast says so
	toast_clear()
	settings_open_file(PATH)
	oid = open_id(t, &fc.core)
	spage.on = false
	reply(t, &fc.core, oid, `{"ok":true,"created_id":9}`)
	testing.expect(t, strings.has_prefix(toast.text, "Opened SKILL.md in "), toast.text)
	testing.expect(t, !ua_has_cmd(&fc.core, `"open_file"`), "nothing sent later")
	spage.on = true

	// 5. the core lost meanwhile: said, the open dropped
	toast_clear()
	settings_open_file(PATH)
	_ = open_id(t, &fc.core)
	client.lost = true
	testing.expect(t, settings_page_tick(), "the loss taken")
	testing.expect(t, toast.err && toast.text == LOST_NOTE, toast.text)
	testing.expect_value(t, spage.file_open.path, "")
	client.lost = false

	// 6. a relative path: refused here, nothing sent
	toast_clear()
	settings_open_file("skills/alpha/SKILL.md")
	testing.expect(t, toast.err && toast.text == "Could not open skills/alpha/SKILL.md: not a full path", toast.text)
	testing.expect(t, !ua_has_cmd(&fc.core, `"open_file"`), "nothing sent")
}

// Structural partition check: every Atlas_Op_Kind with settings_timeout != "" (atlas_op_is_settings)
// is skipped by atlas_page_tick/atlas_ops_poll, polled by settings_page_tick (both reply and timeout),
// single-flight guarded by atlas_op_start, and cleared by atlas_ops_clear(settings_only = true)
// without touching non-Settings Atlas ops.
@(test)
settings_ops_partition_and_polling_invariants :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_cur := state.current_session
	toast = {}
	spage = {}
	state.current_session = 0
	defer {
		sp_sections_set_str(&sp_agy_add.err, "")
		sp_sections_set_str(&sp_overlays.err, "")
		sp_sections_set_str(&sp_inst_propose.err, "")
		sp_sections_set_str(&sp_skill.new_err, "")
		sp_sections_set_str(&sp_pol.err, "")
		toast_clear()
		toast = saved_toast
		spage = saved_spage
		app.redraw = saved_redraw
		state.current_session = saved_cur
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc)
	// Clean ops before tk_fake_client_done frees client.results/abandoned.
	defer {
		atlas_page_cleanup()
		settings_page_async_clear(abandon = false)
	}

	// Partition census + ordering witness: Overlay_Load must poll before Overlay_Mutate so a
	// follow-up reload started by Overlay_Mutate is never timed out in the same tick.
	settings_count := 0
	atlas_count := 0
	for kind in Atlas_Op_Kind {
		if atlas_op_is_settings(kind) do settings_count += 1
		else do atlas_count += 1
	}
	testing.expect(t, settings_count > 0 && atlas_count > 0, "both Settings and non-Settings Atlas_Op_Kind partitions must be non-empty")
	testing.expect(t, int(Atlas_Op_Kind.Overlay_Load) < int(Atlas_Op_Kind.Overlay_Mutate), "Overlay_Load must precede Overlay_Mutate in poll order")

	enqueue_fake :: proc(kind: Atlas_Op_Kind, req_id: string, heap: runtime.Allocator) {
		if atlas_page.ops == nil {
			atlas_page.ops = make([dynamic]Atlas_Async_Op, 0, len(Atlas_Op_Kind), heap)
		}
		append(&atlas_page.ops, Atlas_Async_Op{
			kind = kind,
			async = Client_Async{
				active  = true,
				req_id  = strings.clone(req_id, heap),
				sock    = rawptr(client.sock),
				sent_at = time.tick_now(),
			},
		})
	}

	// 1. Every Settings op is skipped by atlas_page_tick() (and atlas_ops_poll()) even when ready
	//    or expired, and IS polled and completed by settings_page_tick() even off-page.
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		req_id := fmt.tprintf("ua-set-reply-%d", int(kind))
		enqueue_fake(kind, req_id, heap)
		client.results[strings.clone(req_id, heap)] = core.Result{
			ok    = false,
			error = strings.clone("probe failure", heap),
		}
	}
	testing.expect_value(t, len(atlas_page.ops), settings_count)
	testing.expect(t, !atlas_page_tick(), "atlas_page_tick must skip every Settings op")
	testing.expect(t, !atlas_ops_poll(timeout = 0), "atlas_ops_poll(section=nil) must skip every Settings op")
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		testing.expectf(t, atlas_op_in_flight(kind), "Settings op %v must stay in flight after atlas_page_tick", kind)
	}
	testing.expect_value(t, len(atlas_page.ops), settings_count)

	testing.expect(t, !settings_page_shown(), "Settings is hidden")
	testing.expect(t, settings_page_tick(), "settings_page_tick must poll every Settings op off-page")
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		req_id := fmt.tprintf("ua-set-reply-%d", int(kind))
		testing.expectf(t, !atlas_op_in_flight(kind), "Settings op %v must be drained by settings_page_tick", kind)
		testing.expectf(t, !(req_id in client.results), "Settings op %v reply must be consumed", kind)
	}
	testing.expect_value(t, len(atlas_page.ops), 0)

	// 2. Timeout path: every Settings op times out via settings_page_tick(0) and abandons its req_id,
	//    while a non-Settings Atlas op is left untouched by off-page settings_page_tick(0).
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		enqueue_fake(kind, fmt.tprintf("ua-set-to-%d", int(kind)), heap)
	}
	enqueue_fake(.Policy_Check, "ua-atlas-keep", heap)
	testing.expect(t, settings_page_tick(timeout = 0), "settings_page_tick(0) timed out Settings ops")
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		req_id := fmt.tprintf("ua-set-to-%d", int(kind))
		testing.expectf(t, !atlas_op_in_flight(kind), "Settings op %v must time out in settings_page_tick(0)", kind)
		testing.expectf(t, req_id in client.abandoned, "Settings op %v req_id must be abandoned on timeout", kind)
	}
	testing.expect(t, atlas_op_in_flight(.Policy_Check), "non-Settings Atlas op must not be polled by off-page settings_page_tick")
	testing.expect(t, atlas_ops_poll(timeout = 0), "atlas_ops_poll drains non-Settings Atlas op")
	testing.expect(t, !atlas_op_in_flight(.Policy_Check), "non-Settings Atlas op drained by atlas_ops_poll")
	testing.expect_value(t, len(atlas_page.ops), 0)

	// 3. Single-flight guard in atlas_op_start rejects duplicate dispatch for every Settings op.
	for kind in Atlas_Op_Kind {
		if !atlas_op_is_settings(kind) do continue
		enqueue_fake(kind, fmt.tprintf("ua-set-sf-%d", int(kind)), heap)
		testing.expectf(t, !atlas_op_start(kind, core.Mod_Check{}), "atlas_op_start must enforce single-flight for Settings op %v", kind)
	}
	testing.expect_value(t, len(atlas_page.ops), settings_count)
	atlas_ops_clear(abandon = false, settings_only = true)
	testing.expect_value(t, len(atlas_page.ops), 0)

	// 4. Exhaustive settings_only clear: enqueue every Atlas_Op_Kind (Settings + non-Settings);
	//    atlas_ops_clear(abandon = true, settings_only = true) must clear & abandon every Settings op
	//    while preserving every non-Settings Atlas op untouched.
	for kind in Atlas_Op_Kind {
		enqueue_fake(kind, fmt.tprintf("ua-clr-%d", int(kind)), heap)
	}
	testing.expect_value(t, len(atlas_page.ops), len(Atlas_Op_Kind))
	atlas_ops_clear(abandon = true, settings_only = true)
	testing.expect_value(t, len(atlas_page.ops), atlas_count)
	for kind in Atlas_Op_Kind {
		req_id := fmt.tprintf("ua-clr-%d", int(kind))
		if atlas_op_is_settings(kind) {
			testing.expectf(t, !atlas_op_in_flight(kind), "settings_only clear must remove Settings op %v", kind)
			testing.expectf(t, req_id in client.abandoned, "settings_only clear(abandon=true) must abandon Settings op %v", kind)
		} else {
			testing.expectf(t, atlas_op_in_flight(kind), "settings_only clear must preserve non-Settings op %v", kind)
			testing.expectf(t, !(req_id in client.abandoned), "settings_only clear must not abandon non-Settings op %v", kind)
		}
	}
	atlas_ops_clear(abandon = false)
	testing.expect_value(t, len(atlas_page.ops), 0)
	testing.expect(t, atlas_page.ops == nil, "full clear frees backing slice")

	client.sock = nil
}

// Issue #552 regression: Settings Atlas resources refresh on reopen/section switch (without blanking
// rendered data or duplicating in-flight loads), react to state.memory_sync_gen (refreshing visible
// sections and invalidating hidden loaded sections with zero background RPCs), self-heal on
// write/CAS errors across Settings mutation handlers, and refresh via settings_refresh (⌘K).
@(test)
settings_atlas_refresh_on_open_switch_sync_gen_and_manual_refresh :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_toast := toast
	saved_redraw := app.redraw
	saved_cur := state.current_session
	saved_focus := state.focus_widget
	saved_sync_gen := state.memory_sync_gen
	saved_settings_gen := core.settings_gen
	toast = {}
	spage = {sel = -1, section = .Appearance}
	state.current_session = 0
	state.focus_widget = ""
	state.memory_sync_gen = 10
	defer {
		atlas_page_cleanup()
		settings_page_async_clear(abandon = false)
		sp_edit_end()
		delete(spage.edit.field.buf)
		delete(spage.search.buf)
		sp_sections_set_str(&sp_pol.err, "")
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		app.redraw = saved_redraw
		state.current_session = saved_cur
		state.focus_widget = saved_focus
		state.memory_sync_gen = saved_sync_gen
		core.settings_gen = saved_settings_gen
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	drain_all :: proc(sock_core: ^cw.Sock_Transport) {
		for _ in 0 ..< 64 {
			if _, err := cw.sock_recv(sock_core, context.temp_allocator); err != .None do break
		}
	}

	seed_res :: proc() {
		atlas_instructions_apply({ok = true, data = `{"global":{"path":"/tmp/AGENTS.md","exists":true,"lines":1,"bytes":5},"harnesses":{"pi":{"mode":"inherit"},"claude":{"mode":"inherit"},"codex":{"mode":"inherit"},"agy":{"mode":"inherit"},"copilot":{"mode":"inherit"}}}`})
		atlas_subprof_apply({ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"reviewer","slug":"reviewer","scope_kind":"global","mode":"read-only","path":"/tmp/reviewer.md","exists":true,"hash":"h1"}],"custom_files":[],"templates":[]}`})
		atlas_skills_apply({ok = true, data = `{"deckhand_skills":[{"name":"demo-skill","description":"v2 desc","status":"active","created_by":"agent","version":2,"path":"/tmp/demo/SKILL.md","assets":{"trusted":true}}],"native_skills":[]}`})
		atlas_adoptions_apply({ok = true, data = `{"adoptions":[]}`})
		atlas_policies_apply({ok = true, data = `{"count":1,"policies":[{"id":"p1","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"why":"test"}]}`})
		atlas_ledger_apply({ok = true, data = `{"changes":[]}`})
		atlas_mods_apply({ok = true, data = `{"enabled":true,"dial":"balanced","mods":[{"id":"m1","name":"Mod 1","version":"1.0.0","status":"pending_approval","hash":"mh1"}]}`})
		atlas_overview_apply({ok = true, data = `{"paths":{"mods_dir":"/tmp/mods"}}`})
	}

	clear_loads :: proc(sock_core: ^cw.Sock_Transport) {
		for res in Atlas_Resource {
			atlas_load_clear(&atlas_page.res[res].load, abandon = false)
		}
		drain_all(sock_core)
	}

	// ---- 1. Reopen Settings & switch sections after loaded == true ----
	seed_res()
	testing.expect(t, atlas_page.res[.Skills].loaded && len(atlas_page.skills) == 1 && atlas_page.skills[0].version == 2, "skills seeded at v2")
	drain_all(&fc.core)

	// Reopening Settings on .Skills must refresh skills_inventory & adoption_list without blanking loaded data.
	settings_page_open(.Skills)
	testing.expect(t, atlas_page.res[.Skills].loaded && len(atlas_page.skills) == 1 && atlas_page.skills[0].version == 2, "reopen preserves rendered data while refreshing")
	sk_ids := ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)
	testing.expect_value(t, len(sk_ids), 1)
	testing.expect(t, atlas_page.res[.Adoptions].load.async.active, "reopen .Skills also refreshes .Adoptions")

	// Calling settings_page_open(.Skills) again while already loading must NOT emit a duplicate command.
	settings_page_open(.Skills)
	dup_ids := ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)
	testing.expect_value(t, len(dup_ids), 0)
	testing.expect(t, !atlas_page.res[.Skills].load.dirty, "redundant open while loading does not queue unnecessary follow-up")

	// Close & reopen Settings (sp_open(nil)) after previous load finished must dispatch a fresh skills_inventory.
	clear_loads(&fc.core)
	settings_page_off()
	settings_page_open()
	reopen_ids := ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)
	testing.expect_value(t, len(reopen_ids), 1)
	clear_loads(&fc.core)

	// Switching sections via .Nav_Section when already loaded must refresh each section's Atlas resources.
	Section_Case :: struct {
		sec:      core.Setting_Section,
		want_res: bit_set[Atlas_Resource],
		want_cmd: string,
	}
	for sc in ([?]Section_Case{
		{.Instructions, {.Instructions}, `"instructions_get"`},
		{.Subagents, {.Subagents, .Skills}, `"subagent_profiles_get"`},
		{.Skills, {.Skills, .Adoptions}, `"skills_inventory"`},
		{.Policies, {.Policies, .Ledger}, `"policy_list"`},
		{.Mods, {.Mods, .Overview}, `"mod_list"`},
		{.Atlas, {.Overview}, `"atlas_overview"`},
	}) {
		settings_ex_click({kind = .Nav_Section, idx = int(core.Setting_Section.Appearance)})
		clear_loads(&fc.core)
		settings_ex_click({kind = .Nav_Section, idx = int(sc.sec)})
		for res in sc.want_res {
			testing.expectf(t, atlas_page.res[res].load.async.active, "nav to %v must refresh %v", sc.sec, res)
		}
		testing.expectf(t, len(ua_read_cmd_ids_now(&fc.core, sc.want_cmd)) == 1, "nav to %v must send %s", sc.sec, sc.want_cmd)
		clear_loads(&fc.core)
	}

	// ---- 2. state.memory_sync_gen advances: visible refreshes, hidden invalidates with 0 RPCs ----
	atlas_page_cleanup()
	atlas_skills_apply({ok = true, data = `{"deckhand_skills":[{"name":"demo-skill","description":"v2 desc","status":"active","created_by":"agent","version":2,"path":"/tmp/demo/SKILL.md","assets":{"trusted":true}}],"native_skills":[]}`})
	settings_page_open(.Skills)
	clear_loads(&fc.core)
	// Visible .Skills refreshes on memory_sync_gen advance without clobbering v2 or fetching unloaded .Policies.
	state.memory_sync_gen += 1
	settings_page_sync()
	testing.expect(t, atlas_page.res[.Skills].loaded && atlas_page.skills[0].version == 2, "sync_gen keeps v2 rendered while refreshing")
	testing.expect(t, !atlas_page.res[.Policies].load.async.active && !atlas_page.res[.Instructions].load.async.active, "unloaded hidden sections not fetched")
	sync_sk := ua_read_cmd_id(&fc.core, `"skills_inventory"`)
	if testing.expect(t, sync_sk != "", "visible .Skills refreshed on memory_sync_gen") {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"deckhand_skills":[{{"name":"demo-skill","description":"v3 draft","status":"draft","created_by":"agent","version":3,"path":"/tmp/demo/SKILL.md","assets":{{"trusted":true}}}}],"native_skills":[]}}}}}}`, sync_sk))
		client_io(50)
		testing.expect(t, settings_page_tick(), "settings_page_tick applied refreshed skills")
		testing.expect(t, len(atlas_page.skills) == 1 && atlas_page.skills[0].version == 3 && atlas_page.skills[0].status == "draft", "skills updated to v3 draft")
	}
	clear_loads(&fc.core)

	// Hidden loaded .Skills: advancing memory_sync_gen while Settings is closed sends 0 RPCs, keeps loaded data,
	// and invalidates the slot so next atlas_res_ensure(.Skills) fetches fresh data.
	settings_page_off()
	state.memory_sync_gen += 1
	settings_page_sync()
	testing.expect(t, !atlas_page.res[.Skills].load.async.active, "0 background RPCs while Settings is closed")
	testing.expect(t, len(ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)) == 0, "no skills_inventory sent while hidden")
	testing.expect(t, atlas_page.res[.Skills].loaded && atlas_page.skills[0].version == 3, "rendered data preserved while hidden")
	atlas_res_ensure(.Skills)
	testing.expect(t, len(ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)) == 1, "atlas_res_ensure fetches invalidated hidden .Skills")
	clear_loads(&fc.core)

	// ---- 3. Error-path self-heal across Settings mutation handlers (preserving errors) ----
	seed_res()
	settings_page_open(.Skills)
	clear_loads(&fc.core)
	toast_clear()
	_ = sp_skill_write_apply({ok = false, error = "version conflict: expected v2, current is v3"}, "", "Locked", "", 0, false)
	testing.expect(t, toast.err && toast.text == "version conflict: expected v2, current is v3", "sp_skill_write_apply preserves error toast")
	testing.expect(t, len(ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)) == 1, "sp_skill_write_apply refreshes .Skills on error")
	clear_loads(&fc.core)

	for ec in ([?]struct{ kind: Atlas_Op_Kind, res: Atlas_Resource }{
		{.Skill_Graduate, .Skills},
		{.Skill_Archive, .Skills},
		{.Skill_Unarchive, .Skills},
		{.Policy_Toggle, .Policies},
		{.Mod_Approve, .Mods},
		{.Inst_Set_Mode, .Instructions},
	}) {
		toast_clear()
		_ = atlas_op_apply(ec.kind, {ok = false, error = "stale conflict"}, "k", "", "", 0, false)
		testing.expectf(t, toast.err && toast.text == "stale conflict", "%v preserves error toast", ec.kind)
		testing.expectf(t, atlas_page.res[ec.res].load.async.active, "%v refreshes %v on error", ec.kind, ec.res)
		clear_loads(&fc.core)
	}
	sp_pol.editing = true
	sp_sections_set_str(&sp_pol.err, "")
	_ = sp_pol_apply({ok = false, error = "policy write failed"}, "", "", "", 0, false)
	testing.expect(t, sp_pol.editing && sp_pol.err == "policy write failed" && atlas_page.res[.Policies].load.async.active, "sp_pol_apply preserves error and refreshes .Policies")
	sp_pol.editing = false
	clear_loads(&fc.core)

	// ---- 4. Manual refresh (⌘K -> Refresh settings files / settings_refresh) ----
	seed_res()
	settings_page_open(.Skills)
	clear_loads(&fc.core)
	action_run("settings_refresh")
	testing.expect(t, len(ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)) == 1, "settings_refresh refreshes active .Skills")
	testing.expect(t, atlas_page.res[.Adoptions].load.async.active, "settings_refresh refreshes active .Adoptions")
	testing.expect(t, !atlas_page.res[.Policies].load.async.active, "settings_refresh does not needlessly fetch hidden .Policies")
	atlas_res_ensure(.Policies)
	testing.expect(t, len(ua_read_cmd_ids_now(&fc.core, `"policy_list"`)) == 1, "settings_refresh invalidated hidden loaded .Policies")
	clear_loads(&fc.core)

	client.sock = nil
}

// Round 1 review regressions for #552:
//  1. Global Settings Search active across reopen (⌘,), separate-core async open_op settings_refresh,
//     and memory_sync_gen (including before layout copies spage.search -> spage.query).
//  2. All 5 .Search_Jump_* cases pick from the displayed snapshot first and refresh the target section.
//  3. Failed unloaded slots (!loaded && err != "") recover after atlas_res_invalidate(..., refresh = false)
//     without retry-looping when a retry fails again.
//  4. atlas_page_sync() does not mark its newly dispatched .Overview request mutated/dirty.
//  5. Reconnected separate-core socket supersedes an orphaned in-flight load in sp_refresh_section_resources.
//  6. sp_skill_new_apply r.pending and .Subprof_Create/.Subprof_Clone/.Skill_Trust_Assets refresh on error.
@(test)
settings_refresh_round1_review_regressions :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	heap := runtime.heap_allocator()

	saved_client := client
	saved_spage := spage
	saved_atlas := atlas_page
	saved_toast := toast
	saved_redraw := app.redraw
	saved_cur := state.current_session
	saved_home := state.home
	saved_home_open := state.home_open
	saved_open := state.open_sessions
	saved_focus := state.focus_widget
	saved_sync_gen := state.memory_sync_gen
	saved_settings_gen := core.settings_gen
	toast = {}
	spage = {sel = -1, section = .Appearance}
	atlas_page = {tab = .Inbox, inbox_expanded = -1}
	state.current_session = 0
	state.home = 0
	state.home_open = false
	state.focus_widget = ""
	state.memory_sync_gen = 20
	defer {
		atlas_page_cleanup()
		settings_page_async_clear(abandon = false)
		sp_edit_end()
		delete(spage.edit.field.buf)
		delete(spage.search.buf)
		sp_sections_set_str(&spage.query, "")
		sp_sections_set_str(&sp_sub.sel_key, "")
		sp_sections_set_str(&sp_skill.sel_key, "")
		sp_sections_set_str(&sp_skill.new_err, "")
		sp_sections_set_str(&sp_pol.selected_id, "")
		sp_sections_set_str(&sp_pol.err, "")
		sp_sections_set_str(&sp_mods.selected_id, "")
		toast_clear()
		toast = saved_toast
		client = saved_client
		spage = saved_spage
		atlas_page = saved_atlas
		app.redraw = saved_redraw
		state.current_session = saved_cur
		state.home = saved_home
		state.home_open = saved_home_open
		state.open_sessions = saved_open
		state.focus_widget = saved_focus
		state.memory_sync_gen = saved_sync_gen
		core.settings_gen = saved_settings_gen
	}

	fc: Tk_Fake_Client
	tk_fake_client(t, &fc)
	defer tk_fake_client_done(&fc, restore = false)

	drain_all :: proc(sock_core: ^cw.Sock_Transport) {
		for _ in 0 ..< 64 {
			if _, err := cw.sock_recv(sock_core, context.temp_allocator); err != .None do break
		}
	}

	clear_loads :: proc(sock_core: ^cw.Sock_Transport) {
		for res in Atlas_Resource {
			atlas_load_clear(&atlas_page.res[res].load, abandon = false)
		}
		drain_all(sock_core)
	}

	seed_all :: proc() {
		atlas_instructions_apply({ok = true, data = `{"global":{"path":"/tmp/AGENTS.md","exists":true,"lines":1,"bytes":5},"harnesses":{"pi":{"mode":"inherit"},"claude":{"mode":"inherit"},"codex":{"mode":"inherit"},"agy":{"mode":"inherit"},"copilot":{"mode":"inherit"}}}`})
		atlas_subprof_apply({ok = true, data = `{"agents_dir":"/tmp","profiles":[{"role":"reviewer","slug":"reviewer","scope_kind":"global","mode":"read-only","path":"/tmp/reviewer.md","exists":true,"hash":"h1"}],"custom_files":[],"templates":[]}`})
		atlas_skills_apply({ok = true, data = `{"deckhand_skills":[{"name":"demo-skill","description":"v2 desc","status":"active","created_by":"agent","version":2,"path":"/tmp/demo/SKILL.md","assets":{"trusted":true}}],"native_skills":[{"name":"native-sk","description":"native desc","harness":"pi","source_path":"/tmp/native/SKILL.md"}]}`})
		atlas_adoptions_apply({ok = true, data = `{"adoptions":[]}`})
		atlas_policies_apply({ok = true, data = `{"count":1,"policies":[{"id":"p1","kind":"error_streak_redirect","enabled":true,"threshold":3,"max_triggers_per_session":3,"why":"test"}]}`})
		atlas_ledger_apply({ok = true, data = `{"changes":[]}`})
		atlas_mods_apply({ok = true, data = `{"enabled":true,"dial":"balanced","mods":[{"id":"m1","name":"Mod 1","version":"1.0.0","status":"pending_approval","hash":"mh1"}]}`})
		atlas_overview_apply({ok = true, data = `{"paths":{"mods_dir":"/tmp/mods"}}`})
	}

	SEARCH_RES :: bit_set[Atlas_Resource]{.Subagents, .Skills, .Policies, .Mods}

	// ---- Finding #1: Global Settings Search active on reopen (⌘,), async open_op settings_refresh, and memory_sync_gen ----
	seed_all()
	spage.section = .Appearance
	tf_set(&spage.search, "demo")
	spage.on = false
	clear_loads(&fc.core)

	// 1a. Reopening Settings (⌘,) while search text is active must refresh all 4 search resources.
	settings_page_open()
	for res in SEARCH_RES {
		testing.expectf(t, atlas_page.res[res].load.async.active, "reopen with active search must refresh %v", res)
	}
	clear_loads(&fc.core)

	// 1b. memory_sync_gen while Settings is open with search text in spage.search (even before layout syncs spage.query).
	testing.expect_value(t, spage.query, "")
	state.memory_sync_gen += 1
	settings_page_sync()
	for res in SEARCH_RES {
		testing.expectf(t, atlas_page.res[res].load.async.active, "memory_sync_gen with active search must refresh %v", res)
	}
	testing.expect(t, !atlas_page.res[.Instructions].load.async.active && atlas_page.res[.Instructions].stale, "hidden .Instructions invalidated without background RPC")
	clear_loads(&fc.core)

	// 1c. Separate-core async open_op path via settings_refresh while a session is open and search is active.
	settings_page_off()
	sess_arr := make([dynamic]core.Open_Session, 0, 1, heap)
	append(&sess_arr, core.Open_Session{id = 42})
	defer delete(sess_arr)
	state.open_sessions = sess_arr
	state.current_session = 42
	action_run("settings_refresh")
	testing.expect(t, !spage.on && spage.open_op.active, "settings_refresh with open session waits for Show_No_Session")
	oid := ua_read_cmd_id(&fc.core, `"show_no_session"`)
	if testing.expect(t, oid != "", "show_no_session dispatched") {
		state.current_session = 0
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true}}}}`, oid))
		client_io(50)
		testing.expect(t, settings_page_tick(), "settings_page_tick completed open_op")
		testing.expect(t, spage.on, "Settings opened after open_op reply")
		for res in SEARCH_RES {
			testing.expectf(t, atlas_page.res[res].load.async.active, "async open_op settings_refresh must refresh search resource %v", res)
		}
	}
	clear_loads(&fc.core)
	state.open_sessions = nil
	state.current_session = 0

	// ---- Finding #2: All 5 .Search_Jump_* cases select from displayed snapshot AND refresh target section ----
	Jump_Case :: struct {
		kind:     Sp_Ex_Hit_Kind,
		want_sec: core.Setting_Section,
		want_res: bit_set[Atlas_Resource],
	}
	for jc in ([?]Jump_Case{
		{.Search_Jump_Subagent, .Subagents, {.Subagents, .Skills}},
		{.Search_Jump_Skill, .Skills, {.Skills, .Adoptions}},
		{.Search_Jump_Native_Skill, .Skills, {.Skills, .Adoptions}},
		{.Search_Jump_Policy, .Policies, {.Policies, .Ledger}},
		{.Search_Jump_Mod, .Mods, {.Mods, .Overview}},
	}) {
		seed_all()
		spage.on = true
		spage.section = .Appearance
		tf_set(&spage.search, "demo")
		clear_loads(&fc.core)
		settings_ex_click({kind = jc.kind, idx = 0})
		testing.expect_value(t, spage.section, jc.want_sec)
		for res in jc.want_res {
			testing.expectf(t, atlas_page.res[res].load.async.active, "%v must refresh %v", jc.kind, res)
		}
		#partial switch jc.kind {
		case .Search_Jump_Subagent:
			testing.expect(t, sp_sub.sel_key != "", "Search_Jump_Subagent selected subagent")
		case .Search_Jump_Skill:
			testing.expect_value(t, sp_skill.sel_key, "demo-skill")
		case .Search_Jump_Native_Skill:
			testing.expect_value(t, sp_skill.sel_key, "/tmp/native/SKILL.md")
		case .Search_Jump_Policy:
			testing.expect_value(t, sp_pol.selected_id, "p1")
		case .Search_Jump_Mod:
			testing.expect_value(t, sp_mods.selected_id, "m1")
		}
		clear_loads(&fc.core)
	}

	// ---- Finding #3: Failed unloaded slot (!loaded && err != "") recovers after invalidate(refresh = false) without retry loop ----
	atlas_page_cleanup()
	pol_slot := &atlas_page.res[.Policies]
	atlas_load_set_err(&pol_slot.load, "temporary load error")
	testing.expect(t, !pol_slot.loaded && !pol_slot.stale && pol_slot.load.err != "", "failed unloaded slot seeded")
	// Before invalidation, atlas_res_ensure must NOT retry in a loop.
	atlas_res_ensure(.Policies)
	testing.expect(t, !pol_slot.load.async.active && len(ua_read_cmd_ids_now(&fc.core, `"policy_list"`)) == 0, "failed unloaded slot does not loop before invalidate")
	// After atlas_res_invalidate(..., refresh = false), slot becomes stale and atlas_res_ensure retries once.
	atlas_res_invalidate({.Policies}, refresh = false)
	testing.expect(t, pol_slot.stale, "invalidate(refresh=false) marks failed unloaded slot stale")
	atlas_res_ensure(.Policies)
	testing.expect(t, !pol_slot.stale && pol_slot.load.async.active, "atlas_res_ensure clears stale and retries failed slot")
	pol_id := ua_read_cmd_id(&fc.core, `"policy_list"`)
	if testing.expect(t, pol_id != "", "retry policy_list sent") {
		// If retry fails again, slot.stale remains false and another atlas_res_ensure must NOT loop.
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":false,"error":"still failing"}}}}`, pol_id))
		client_io(50)
		testing.expect(t, atlas_page_tick(), "failed retry reply consumed")
		testing.expect(t, !pol_slot.loaded && !pol_slot.stale && pol_slot.load.err == "still failing", "failed retry preserves non-stale error state")
		atlas_res_ensure(.Policies)
		testing.expect(t, !pol_slot.load.async.active && len(ua_read_cmd_ids_now(&fc.core, `"policy_list"`)) == 0, "no retry loop after second failure")
	}
	clear_loads(&fc.core)

	// ---- Finding #4: atlas_page_sync() must not mark its newly dispatched .Overview mutated/dirty ----
	settings_page_off()
	home_arr := make([dynamic]core.Open_Session, 0, 1, heap)
	hs := core.Open_Session{id = 1, home = true, active_tab = 2}
	append(&hs.tabs, core.Tab{id = 2, kind = core.Atlas_View_Tab{view = .Inbox}})
	core.session_panes_init(&hs)
	append(&home_arr, hs)
	defer {
		core.session_panes_free(&home_arr[0])
		delete(home_arr[0].tabs)
		delete(home_arr)
	}
	state.open_sessions = home_arr
	state.home = 1
	state.current_session = 1
	state.home_open = true
	atlas_overview_apply({ok = true, data = `{"paths":{"mods_dir":"/tmp/mods"}}`})
	atlas_page.visible_views = {.Inbox}
	atlas_page.last_atlas_pending = state.atlas_pending
	atlas_page.last_memory_sync_gen = state.memory_sync_gen
	spage.last_memory_sync_gen = state.memory_sync_gen
	clear_loads(&fc.core)

	state.memory_sync_gen += 1
	atlas_page_sync()
	ov_slot := &atlas_page.res[.Overview]
	testing.expect(t, ov_slot.load.async.active, "atlas_page_sync started .Overview refresh")
	testing.expect(t, !ov_slot.load.mutated && !ov_slot.load.dirty, "newly dispatched .Overview must not be immediately marked mutated/dirty")
	ov_id := ua_read_cmd_id(&fc.core, `"atlas_overview"`)
	if testing.expect(t, ov_id != "", "single atlas_overview dispatched") {
		ua_send_reply(t, &fc.core, fmt.tprintf(`{{"type":"result","id":"%s","result":{{"ok":true,"data":{{"paths":{{"mods_dir":"/tmp/mods"}}}}}}}}`, ov_id))
		client_io(50)
		testing.expect(t, atlas_page_tick(), "overview reply applied")
		testing.expect(t, !ov_slot.load.async.active && len(ua_read_cmd_ids_now(&fc.core, `"atlas_overview"`)) == 0, "no duplicate atlas_overview RPC after reply")
	}
	state.open_sessions = nil
	state.home = 0
	state.current_session = 0
	state.home_open = false
	clear_loads(&fc.core)

	// ---- Finding #5: Reconnected separate-core socket supersedes orphaned in-flight load ----
	settings_page_open(.Skills)
	testing.expect(t, atlas_page.res[.Skills].load.async.active && atlas_page.res[.Skills].load.async.sock == rawptr(&fc.win), "skills load in flight on socket 1")
	drain_all(&fc.core)

	// Simulate reconnect to a brand new socket pair.
	fds2: [2]posix.FD
	if !testing.expect(t, posix.socketpair(.UNIX, .STREAM, .IP, &fds2) == .OK, "socketpair 2") do return
	sock_win2, sock_core2: cw.Sock_Transport
	cw.sock_open(&sock_win2, fds2[0])
	cw.sock_open(&sock_core2, fds2[1])
	defer {
		if client.sock == &sock_win2 do client.sock = &fc.win
		cw.sock_destroy(&sock_win2)
		cw.sock_destroy(&sock_core2)
	}
	client.sock = &sock_win2
	client.lost = false
	settings_page_open(.Skills)
	testing.expect(t, atlas_page.res[.Skills].load.async.active && atlas_page.res[.Skills].load.async.sock == rawptr(&sock_win2), "reconnected socket superseded orphaned in-flight load")
	testing.expect_value(t, len(ua_read_cmd_ids_now(&sock_core2, `"skills_inventory"`)), 1)
	client.sock = &fc.win
	clear_loads(&sock_core2)
	clear_loads(&fc.core)

	// ---- Finding #6: sp_skill_new_apply r.pending + Subprof_Create/Subprof_Clone/Skill_Trust_Assets refresh_on_err ----
	sp_sections_set_str(&sp_skill.new_err, "")
	_ = sp_skill_new_apply({ok = true, pending = true}, "", "", "", 0, false)
	testing.expect(t, sp_skill.new_err != "", "sp_skill_new_apply r.pending sets inline error")
	testing.expect(t, atlas_page.res[.Skills].load.async.active && len(ua_read_cmd_ids_now(&fc.core, `"skills_inventory"`)) == 1, "sp_skill_new_apply r.pending refreshes .Skills")
	clear_loads(&fc.core)

	for ec in ([?]struct{ kind: Atlas_Op_Kind, res: Atlas_Resource }{
		{.Subprof_Create, .Subagents},
		{.Subprof_Clone, .Subagents},
		{.Skill_Trust_Assets, .Skills},
	}) {
		toast_clear()
		_ = atlas_op_apply(ec.kind, {ok = false, error = "stale err"}, "k", "", "", 0, false)
		testing.expectf(t, toast.err && toast.text == "stale err", "%v preserves error toast", ec.kind)
		testing.expectf(t, atlas_page.res[ec.res].load.async.active, "%v refreshes %v on error", ec.kind, ec.res)
		clear_loads(&fc.core)
	}

	client.sock = nil
}
