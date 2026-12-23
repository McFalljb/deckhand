package core

// The window's messages (window_hooks.odin, window_link.odin; design §10.3, M3-F2): every
// window.request op round-trips to a fake window and back; with no window each answers as if none,
// at once; a parked confirmation reaches the window; the window's facts are what the core reads;
// a window message over its decode budget is refused; a burst of window commands runs over
// several pumps; a zero Caller is refused by every rule.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import cw "../corewire"

// A fake window on the link: it keeps the requests it got and answers those that want a reply.
Fake_Window :: struct {
	end:    cw.Mem_End,
	ops:    [dynamic]Window_Op, // temp
	last:   Window_Request, // temp
	parked: int,
	holds_quit: bool, // what it answers job_sheet_holds_quit
	flood: int, // commands it sends before a reply (past the per-pump cap)
	within: Command, // one it runs before its next reply, once
}

fw: Fake_Window

fw_attach :: proc() -> bool {
	fw = {ops = make([dynamic]Window_Op, context.temp_allocator)}
	end, ok := core_attach_window(fw_on_frames)
	fw.end = end
	return ok
}

@(private = "file")
fw_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(fw.end, context.temp_allocator)
		if err != .None do return
		if f.channel != cw.JSON_CHANNEL do continue
		text := string(f.payload)
		m, _ := window_msg_parse(text)
		#partial switch m.kind {
		case .Confirmation_Parked:
			fw.parked += 1
		case .Window_Request:
			id, r, perr := window_request_parse(text)
			if perr != "" do panic(perr)
			append(&fw.ops, r.op)
			fw.last = r
			if id == "" do continue
			if cmd := fw.within; cmd != nil {
				fw.within = nil
				fw_send(window_msg_command(cmd, "", now = true))
			}
			for i in 0 ..< fw.flood do fw_send(window_msg_command(Set_Files_Filter{text = fmt.tprintf("f%d", i)}, ""))
			rep := Window_Reply{ok = r.op != .Job_Sheet_Holds_Quit || fw.holds_quit, count = 41, cols = 100, rows = 30, cell = {8, 16}, changed = true, result = {ok = true, data = `{"sheet":"open"}`}}
			fw_send(window_msg_reply(id, &rep))
		}
	}
}

fw_send :: proc(text: string) {
	assert(cw.mem_send(fw.end, cw.JSON_CHANNEL, .Data, transmute([]u8)text) == .None)
}

// The window reports its facts (the core reads them at the pump).
fw_facts :: proc(f: Window_Facts) {
	x := f
	fw_send(window_msg_facts(&x))
	window_link_pump()
}

// Deckhand's own file commands tell the window which paths changed (path_changed), so a separate
// core's window lists them again at once rather than behind its watcher's backlog.
@(test)
window_hears_our_file_changes :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	dir := tk_dir(t, "dhx-wpc")
	dir = fs_real(dir)
	UI :: Caller{kind = .UI}
	testing.expect(t, run_command(Add_Project{cwd = dir}, UI).ok)
	r := run_command(Create_File{path = fmt.tprintf("%s/n.md", dir)}, UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, fw.last.op, Window_Op.Path_Changed)
	testing.expect_value(t, fw.last.path, fmt.tprintf("%s/n.md", dir))
	r = run_command(Rename_Path{from = fmt.tprintf("%s/n.md", dir), to = fmt.tprintf("%s/m.md", dir)}, UI)
	testing.expect(t, r.ok, r.error)
	n := 0
	for op in fw.ops do if op == .Path_Changed do n += 1
	testing.expect_value(t, n, 3) // the new file, then the rename's two names
	r = run_command(Create_Dir{path = fmt.tprintf("%s/sub", dir)}, UI)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, fw.last.path, fmt.tprintf("%s/sub", dir))
}

// A Changes action that ended (stage, unstage, discard, commit) tells the window to read its own
// list of that checkout again now: a separate core's window otherwise waited for its watcher, and
// with fseventsd behind (a busy Mac) its Unstage stayed off ("nothing staged") after a Stage (#160).
@(test)
window_hears_changes_actions :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	run_command(Changes_Op_Done{root = "/tmp/dh-not-a-checkout", what = "stage"}, {kind = .Internal}) // its worker's end
	n := 0
	for op in fw.ops do if op == .Path_Changed do n += 1
	testing.expect_value(t, n, 1)
	testing.expect_value(t, fw.last.op, Window_Op.Path_Changed)
	testing.expect_value(t, fw.last.path, "/tmp/dh-not-a-checkout")
	testing.expect_value(t, fw.last.count, 1) // read at once, not a file command's path
}

@(test)
window_request_round_trips :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()

	window_clipboard_set("copied")
	testing.expect_value(t, fw.last.op, Window_Op.Clipboard_Set)
	testing.expect_value(t, fw.last.text, "copied")
	count, marked := window_clipboard_secret("export X=1")
	testing.expect(t, marked && count == 41, "the secret's change count comes back")
	window_clipboard_clear_if(41)
	testing.expect_value(t, fw.last.count, 41)
	testing.expect(t, window_open_url("https://example.invalid/"), "opened")
	testing.expect_value(t, fw.last.text, "https://example.invalid/")
	window_reveal("/tmp/x")
	testing.expect_value(t, fw.last.path, "/tmp/x")
	settings_defaults()
	testing.expect_value(t, fw.last.op, Window_Op.Appearance)
	testing.expect_value(t, fw.last.mode, Appearance.Dark)
	testing.expect(t, window_copy_selection(5), "a selection")
	term: Term
	term_init(&term, 80, 24)
	defer term_free(&term)
	window_term_fit(&term, 5)
	testing.expect(t, term.cols == 100 && term.rows == 30, "the pane's grid")
	window_view_open(6, Editor_Tab{path = "/tmp/a.txt"}, 3, "")
	et, is := fw.last.kind.(Editor_Tab)
	testing.expect(t, is && et.path == "/tmp/a.txt" && fw.last.line == 3, "the record's kind goes with it")
	window_view_drop(6)
	window_view_moved(6, "/tmp/b.txt")
	window_files_deleted("/tmp")
	window_path_changed("/tmp/n.md")
	testing.expect_value(t, fw.last.path, "/tmp/n.md")
	window_changes_diff(6, "/r/a", "diff", "")
	testing.expect_value(t, fw.last.text, "diff")
	window_changes_rewind(6)
	window_commit_message_clear()
	window_watch_folder("/r")
	window_watch_sync()
	window_setup_sheet(.Failed, "why")
	testing.expect(t, fw.last.setup == .Failed && fw.last.text == "why")
	r, changed := window_job_sheet({open = true, job = "j1"}, {kind = .UI})
	testing.expect(t, r.ok && changed && r.data == `{"sheet":"open"}`, "the sheet's result")
	testing.expect(t, fw.last.job_sheet.job == "j1" && fw.last.caller.kind == .UI)
	testing.expect(t, window_job_sheet_saved("/j/a.md", ""), "the sheet closed")
	fw.holds_quit = true
	testing.expect(t, window_job_sheet_holds_quit())
	window_notify("Deckhand", "done")
	testing.expect(t, fw.last.text == "Deckhand" && fw.last.message == "done", "the banner's title and body")
	window_quit("Deckhand's background core quit")
	testing.expect_value(t, fw.last.text, "Deckhand's background core quit")
	window_app_boxes(7, `{"boxes":[]}`)
	testing.expect(t, fw.last.tab_id == 7 && fw.last.text == `{"boxes":[]}`, "the app's boxes")
	window_viewed_from("nuc")
	testing.expect_value(t, fw.last.text, "nuc")
	window_sound("Tink")
	testing.expect_value(t, fw.last.text, "Tink")
	want := []Window_Op{.Clipboard_Set, .Clipboard_Secret, .Clipboard_Clear_If, .Open_Url, .Reveal, .Appearance, .Copy_Selection, .Term_Fit, .View_Open, .View_Drop, .View_Moved, .Files_Deleted, .Path_Changed, .Changes_Diff, .Changes_Rewind, .Commit_Message_Clear, .Watch_Folder, .Watch_Sync, .Setup_Sheet, .Job_Sheet, .Job_Sheet_Saved, .Job_Sheet_Holds_Quit, .Notify, .Quit, .App_Boxes, .Viewed_From, .Sound}
	testing.expectf(t, slice_eq(fw.ops[:], want), "%v", fw.ops)
	// every op but None and View_Goto (it needs a tab record: show_file's tests) is covered
	testing.expect_value(t, len(want), len(Window_Op) - 2)

	// facts: what the window reported is what the core reads
	_, known := window_unsaved_files()
	testing.expect(t, !known, "nothing reported yet: not known")
	testing.expect(t, run_command(Set_Focus{widget = "jobs:new"}, {kind = .UI}).ok)
	fw_facts({active = false, dpi = 2, unsaved = []string{"/r/a.txt", "", "/s/b.txt"}, job_sheet_open = true})
	n, k := window_unsaved_files()
	testing.expect(t, k && n == 3, "all unsaved buffers")
	n, _ = window_unsaved_files("/r")
	testing.expect_value(t, n, 1)
	testing.expect(t, !window_is_active() && window_dpi() == 2 && window_job_sheet_open())
	testing.expect(t, !run_command(Set_Focus{widget = "palette"}, {kind = .UI}).ok, "local sheet holds Mac focus")
	testing.expect(t, run_command(Set_Focus{widget = ""}, {kind = .UI}).ok && state.focus_widget == "", "the sheet releases jobs:new on Save or Cancel")
	for widget in ([]string{"palette", ""}) do testing.expect(t, run_command(Set_Focus{widget = widget}, {kind = .UI, web = true}).ok, "browser keeps its own focus")
	tf := Tab_Facts{dirty = true}
	fw_send(window_msg_tab_facts(9, &tf))
	window_link_pump()
	dirty, dk := window_tab_dirty(9)
	testing.expect(t, dirty && dk, "a dirty buffer, reported")
}

@(private = "file")
slice_eq :: proc(a, b: []Window_Op) -> bool {
	if len(a) != len(b) do return false
	for x, i in a do if x != b[i] do return false
	return true
}

// F's missing test: with no window every request answers as if none, at once.
@(test)
window_request_no_window :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	testing.expect(t, !window_attached())
	window_clipboard_set("x")
	_, marked := window_clipboard_secret("x")
	testing.expect(t, !marked, "nothing to clear")
	testing.expect(t, !window_open_url("https://example.invalid/"))
	testing.expect(t, !window_copy_selection(1))
	r, changed := window_job_sheet({open = true}, {kind = .UI})
	testing.expect(t, !r.ok && !changed)
	testing.expect(t, !window_job_sheet_saved("/x", ""))
	testing.expect(t, !window_job_sheet_holds_quit())
	term: Term
	term_init(&term, 80, 24)
	defer term_free(&term)
	window_term_fit(&term, 1)
	testing.expect(t, term.cols == 80 && term.rows == 24, "keeps its own grid")
	_, known := window_unsaved_files()
	testing.expect(t, !known)
	_, known = window_tab_dirty(1)
	testing.expect(t, !known)
	testing.expect(t, window_is_active(), "no window: as before (M4-D decides)")
	// a ⌘-click with no window: no_window, nothing opened
	state = State{}
	s := Open_Session{id = new_id()}
	append(&s.tabs, Tab{id = new_id(), kind = Shell_Tab{}, status = .Running})
	append(&state.open_sessions, s)
	defer state = State{}
	lr := run_command(Terminal_Link{tab_id = s.tabs[0].id, url = "https://example.invalid/"}, {kind = .UI})
	testing.expect_value(t, json_path(lr.data, "code"), "no_window")
}

// A secret (a control token's exports) never goes to a hub: it would leave this Mac. The gate
// refuses copy_control_token there first (authority_matrix); this is behind it.
@(test)
window_secret_never_to_a_hub :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	when TEST_HOOKS { // the link's hub flag set through a test hook (a release-hooks build has none)
		l := window_link_swap_for_test(nil)
		window_link_swap_for_test(l)
		l.hub = true
		_, marked := window_clipboard_secret("export X=1")
		l.hub = false
		testing.expect(t, !marked, "not on a hub's clipboard")
		testing.expectf(t, len(fw.ops) == 0, "nothing asked of the hub: %v", fw.ops)
		_, marked = window_clipboard_secret("export X=1")
		testing.expect(t, marked, "this Mac's window: on its clipboard")
	}
}

// While a hub (another machine's core) is this core's link, its ui caller may not send a pi tab's
// reports, and this Mac's own still go: the tab's bridge, and Deckhand's unknown when the bridge
// went (caller_may).
@(test)
pi_reports_while_a_hub_is_attached :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	append(&state.projects, Project{id = 1, cwd = strings.clone("/tmp/proj"), label = strings.clone("proj")})
	tr_session(5, "five", "101:pi.idle", project = 1)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	when TEST_HOOKS {
		l := window_link_swap_for_test(nil)
		window_link_swap_for_test(l)
		l.hub = true
		defer l.hub = false
		_, tab := pi_tab(101)
		PANEL :: Caller{kind = .Panel, tab_id = 101}
		r := run_command(Pi_Status_Update{tab_id = 101, agent = .Working}, {kind = .UI})
		testing.expect(t, !r.ok && tab.agent == .Idle, "the hub's status: refused")
		r = run_command(Pi_Session_Update{tab_id = 101, pi_session_id = "hub"}, {kind = .UI})
		testing.expect(t, !r.ok, "the hub's session: refused")
		r = run_command(Pi_Status_Update{tab_id = 101, agent = .Working}, PANEL)
		testing.expect(t, r.ok && tab.agent == .Working, r.error)
		r = run_command(Pi_Session_Update{tab_id = 101, pi_session_id = "s5b"}, PANEL)
		testing.expect(t, r.ok, r.error)
		r = run_command(Pi_Status_Update{tab_id = 101, agent = .Unknown}, {kind = .Internal})
		testing.expect(t, r.ok && tab.agent == .Unknown, r.error)
	}
}

// A browser's command stays a browser's: in test mode a script line's "as" picks its kind, never
// that a browser sent it (link_command_caller); a browser never sends a pi tab's status.
@(test)
window_as_keeps_a_browser :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	append(&state.projects, Project{id = 1, cwd = strings.clone("/tmp/proj"), label = strings.clone("proj")})
	tr_session(5, "five", "101:pi.idle", project = 1)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	saved := autotest_active
	autotest_active = true
	defer autotest_active = saved
	_, tab := pi_tab(101)
	line := window_msg_command(Pi_Status_Update{tab_id = 101, agent = .Working}, "", as = {kind = .Script})
	window_link_for_test().web = true
	fw_send(line)
	inbox_drain()
	window_link_for_test().web = false
	testing.expect(t, tab.agent == .Idle, "a browser's, as a script: refused")
	fw_send(line)
	inbox_drain()
	testing.expect(t, tab.agent == .Working, "this Mac's script line: runs")
}

@(test)
confirmation_parked_reaches_the_window :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	defer {
		for &p in state.pending_confirmations {
			delete(p.token)
			delete(p.summary)
			command_free(p.command, context.allocator)
		}
		delete(state.pending_confirmations)
		state = State{}
	}
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	// a window that has not said what is unsaved: the quit asks (window_unsaved_test.odin)
	r := run_command(Quit{}, {kind = .UI})
	testing.expect_value(t, r.error, "needs_confirmation")
	testing.expect_value(t, fw.parked, 1)
}

// A window message whose decoded size passes its budget (8x, not state's 64x) is refused.
@(test)
window_message_over_budget_refused :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	// 20k empty markers: ~60 KB of JSON, each a whole Browser_Marker_Fact once decoded (~1.5 MB)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"type":"window.tab_facts","tab_id":4,"facts":{"browser":{"markers":[`)
	for i in 0 ..< 20_000 {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, "{}")
	}
	strings.write_string(&b, `]}}}`)
	fw_send(strings.to_string(b))
	window_link_pump()
	testing.expect(t, window_tab_facts(4) == nil, "refused")
	// a state message's budget would have taken it
	testing.expect(t, READ_BUDGET_PER_BYTE * len(strings.to_string(b)) > 20_000 * size_of(Browser_Marker_Fact), "state's budget is far larger")
}

// A burst of 10k window commands runs over several pumps (WINDOW_COMMANDS_PER_PUMP each), not one.
@(test)
window_commands_capped_per_pump :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	N :: 10_000
	for i in 0 ..< N do fw_send(window_msg_command(Set_Files_Filter{text = fmt.tprintf("f%d", i)}, ""))
	inbox_drain()
	testing.expectf(t, state.files.filter != fmt.tprintf("f%d", N - 1), "not all in one drain")
	drains := 1
	for state.files.filter != fmt.tprintf("f%d", N - 1) && drains < 100 {
		inbox_drain()
		drains += 1
	}
	testing.expect_value(t, state.files.filter, fmt.tprintf("f%d", N - 1))
	testing.expectf(t, drains >= N / WINDOW_COMMANDS_PER_PUMP, "%d drains", drains)
}

// The zero Caller (Caller_Kind.None) is nobody's: every command refuses it (tests/authority/matrix.golden, none);
// it confirms nothing, owns no tab and has no policy.
@(test)
zero_caller_refused :: proc(t: ^testing.T) {
	testing.expect_value(t, confirm_mode({}, .Tab_Close), Confirm_Mode.Ask)
	testing.expect(t, !owns_tab({}, 1))
	r := run_command(Set_Confirm_Policy{caller = .None, class = .Tab_Close, mode = .Auto}, {kind = .UI})
	testing.expect(t, !r.ok, "no policy for nobody")
}

// #50 review: a reply behind more than a pump's cap of commands still reaches its request.
@(test)
window_reply_behind_the_cap :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()
	fw.flood = 2 * WINDOW_COMMANDS_PER_PUMP
	count, marked := window_clipboard_secret("export X=1")
	testing.expect(t, marked && count == 41, "the reply came")
}

// .Notify carries optional rich Notify_Meta round-trip and stays backward-compatible with
// legacy .Notify frames that omit notify_meta.
@(test)
window_notify_meta_round_trip :: proc(t: ^testing.T) {
	context.allocator = tk_state(t)
	if !testing.expect(t, fw_attach()) do return
	defer core_detach_window()

	window_notify("proj · sess", "Waiting for you: Deploy?", front = true, meta = {
		session_id      = 42,
		tab_id          = 99,
		kind            = "waiting",
		action_item_id  = "ai-1",
		action_item_rev = 7,
	})
	testing.expect_value(t, fw.last.op, Window_Op.Notify)
	testing.expect_value(t, fw.last.text, "proj · sess")
	testing.expect_value(t, fw.last.message, "Waiting for you: Deploy?")
	testing.expect_value(t, fw.last.count, 1)
	testing.expect_value(t, fw.last.notify_meta.front, true)
	testing.expect_value(t, fw.last.notify_meta.session_id, u64(42))
	testing.expect_value(t, fw.last.notify_meta.tab_id, u64(99))
	testing.expect_value(t, fw.last.notify_meta.kind, "waiting")
	testing.expect_value(t, fw.last.notify_meta.action_item_id, "ai-1")
	testing.expect_value(t, fw.last.notify_meta.action_item_rev, u64(7))

	window_notify("Nightly", "Job needs you", meta = {kind = "job", job_id = "nightly-1"})
	testing.expect_value(t, fw.last.op, Window_Op.Notify)
	testing.expect_value(t, fw.last.count, 0)
	testing.expect_value(t, fw.last.notify_meta.kind, "job")
	testing.expect_value(t, fw.last.notify_meta.job_id, "nightly-1")

	// Legacy .Notify JSON (no notify_meta field) decodes cleanly with zeroed notify_meta.
	id, q, err := window_request_parse(`{"v":1,"type":"window.request","id":"","request":{"op":"notify","text":"Legacy","message":"Body","count":1}}`)
	testing.expect_value(t, err, "")
	testing.expect_value(t, id, "")
	testing.expect_value(t, q.op, Window_Op.Notify)
	testing.expect_value(t, q.text, "Legacy")
	testing.expect_value(t, q.message, "Body")
	testing.expect_value(t, q.count, 1)
	testing.expect_value(t, q.notify_meta.session_id, u64(0))
	testing.expect_value(t, q.notify_meta.action_item_rev, u64(0))
	testing.expect_value(t, q.notify_meta.kind, "")
}
