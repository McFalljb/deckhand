package core

// The window the core's tests talk to: tk_window attaches a stand-in for the app's window over the
// in-process link (window_link.odin) until the test ends. It is in front (tk_win.active), answers
// what the core asks of a window (window.request, tab_host.call) as one whose every tab opens but
// whose apps never start, whose pages never answer (tk_win.ops waits until cancelled) and which has
// no browser for a terminal's link, and keeps
// what the core told it: the last toast, each tab's view, the last diff, the last call's caller. `win_os` stands in
// for macOS (the clipboard, Finder, the default browser): a test sets the entries it watches.
// What it reports (window.facts) goes to the core before every command, as the app's does.
// While it is attached every command is followed by the panes' invariants (workspace_panes_check).

import "base:runtime"
import "core:log"
import "core:mem"
import "core:reflect"
import "core:strings"
import "core:testing"
import cw "../corewire"
import gh "../ghostty"

// The window's OS layer; nil entries do nothing.
Tk_Win_OS :: struct {
	set_clipboard:        proc(text: string),
	set_clipboard_secret: proc(text: string) -> int, // nil: set_clipboard, not marked concealed
	clear_clipboard_if:   proc(count: int),
	open_url:             proc(url: string) -> bool,
	reveal:               proc(path: string),
	set_appearance:       proc(mode: Appearance),
}
win_os: Tk_Win_OS

// The last toast (heap; "" = none since toast_clear).
Tk_Toast :: struct {
	text: string,
	err:  bool,
}
toast: Tk_Toast

toast_clear :: proc() {
	delete(toast.text, runtime.heap_allocator())
	toast = {}
}

// What the core asked of a tab's view (window.request view_open, view_goto).
Tk_View :: struct {
	line:   int, // the last line asked for (0 = none)
	anchor: string, // the last heading asked for (heap)
}

Tk_Win :: struct {
	end:       cw.Mem_End,
	on:        bool,
	active:    bool, // it has the keyboard
	dirty:     map[u64]string, // editor tabs with unsaved changes: the file's path (heap)
	views:     map[u64]Tk_View,
	diff:      struct {tab_id: u64, text, message: string}, // the last changes_diff (heap)
	called:    string, // the last tab_host.call's command type (static)
	caller:    Caller, // and who sent it
	ops:       [dynamic]u64, // page actions and reads not answered yet, by request id (heap)
	sent:      string, // window.facts as last sent (heap)
	job_sheet: bool, // it was asked to open its job sheet (and not to close it since)
	saved_check: proc(cmd: Command),
}
tk_win: Tk_Win

// Attached until t ends, then everything here is as before.
tk_window :: proc(t: ^testing.T, loc := #caller_location) {
	heap := runtime.heap_allocator()
	tk_win = {active = true, saved_check = after_command_check}
	tk_win.dirty = make(map[u64]string, heap)
	tk_win.views = make(map[u64]Tk_View, heap)
	tk_win.ops = make([dynamic]u64, heap)
	after_command_check = tk_panes_check
	tk_window_on()
	testing.expect(t, tk_win.on, "a window is attached already", loc = loc)
	testing.cleanup(t, proc(_: rawptr) {
		tk_window_off()
		heap := runtime.heap_allocator()
		after_command_check = tk_win.saved_check
		for _, p in tk_win.dirty do delete(p, heap)
		delete(tk_win.dirty)
		for _, v in tk_win.views do delete(v.anchor, heap)
		delete(tk_win.views)
		delete(tk_win.ops)
		tk_diff_set(0, "", "")
		delete(tk_win.sent, heap)
		tk_win, win_os = {}, {}
		toast_clear()
	}, nil)
}

// The window goes (what the core does with none), and comes back.
tk_window_off :: proc() {
	if !tk_win.on do return
	core_detach_window()
	tk_win.on = false
	window.test_facts = nil
}
tk_window_on :: proc() {
	tk_win.end, tk_win.on = core_attach_window(tk_on_frames)
	delete(tk_win.sent, runtime.heap_allocator())
	tk_win.sent = "" // a new link: the core has none of its facts
	if tk_win.on do window.test_facts = tk_window_facts
}

// An editor tab's buffer has unsaved changes (path: its file's), or none any more.
tk_window_dirty :: proc(tab_id: u64, path: string, on := true) {
	heap := runtime.heap_allocator()
	if old, had := tk_win.dirty[tab_id]; had {
		delete(old, heap)
		delete_key(&tk_win.dirty, tab_id)
	}
	if on do tk_win.dirty[tab_id] = strings.clone(path, heap)
	f := Tab_Facts{dirty = on}
	tk_window_send(window_msg_tab_facts(tab_id, &f))
	tk_window_facts()
}

// The window's facts, sent if they changed, and read by the core now.
tk_window_facts :: proc() {
	if !tk_win.on do return
	unsaved := make([dynamic]string, context.temp_allocator)
	for _, p in tk_win.dirty do append(&unsaved, p)
	f := Window_Facts{active = tk_win.active, dpi = 1, unsaved = unsaved[:]}
	text := window_msg_facts(&f)
	if text == tk_win.sent do return
	delete(tk_win.sent, runtime.heap_allocator())
	tk_win.sent = strings.clone(text, runtime.heap_allocator())
	tk_window_send(text)
	window_link_pump()
}

// The user's Confirm on a waiting confirmation (a second click finds nothing): its command again,
// with its token, queued as the window's bar sends it.
tk_confirm :: proc(token: string) {
	for p in state.pending_confirmations do if p.token == token {
		cmd, ok := command_with_confirm(p.command, token, context.temp_allocator)
		assert(ok, "a parked command takes no token")
		inbox_submit(cmd, {kind = .UI})
		return
	}
}

@(private = "file")
tk_window_send :: proc(text: string) {
	assert(cw.mem_send(tk_win.end, cw.JSON_CHANNEL, .Data, transmute([]u8)text) == .None)
}

@(private = "file")
tk_view_set :: proc(tab_id: u64, line: int, anchor: string) {
	heap := runtime.heap_allocator()
	v := tk_win.views[tab_id]
	if line > 0 do v.line = line
	if anchor != "" {
		delete(v.anchor, heap)
		v.anchor = strings.clone(anchor, heap)
	}
	tk_win.views[tab_id] = v
}

@(private = "file")
tk_diff_set :: proc(tab_id: u64, text, message: string) {
	heap := runtime.heap_allocator()
	delete(tk_win.diff.text, heap)
	delete(tk_win.diff.message, heap)
	tk_win.diff = {tab_id, strings.clone(text, heap), strings.clone(message, heap)}
	if tab_id == 0 {
		delete(tk_win.diff.text, heap)
		delete(tk_win.diff.message, heap)
		tk_win.diff = {}
	}
}

@(private = "file")
tk_on_frames :: proc() {
	for {
		f, err := cw.mem_recv(tk_win.end, context.temp_allocator)
		if err != .None do return
		if f.channel != cw.JSON_CHANNEL do continue
		text := string(f.payload)
		m, perr := window_msg_parse(text)
		assert(perr == "", perr)
		#partial switch m.kind {
		case .Toast:
			toast_clear()
			toast = {strings.clone(m.text, runtime.heap_allocator()), m.err}
		case .Tab_Host_Call:
			c, cerr := tab_host_call_parse(text)
			assert(cerr == "", cerr)
			tk_window_send(tab_host_msg_finished(c.id, tk_window_call(c), true))
		case .Window_Request:
			id, q, qerr := window_request_parse(text)
			assert(qerr == "", qerr)
			r := tk_window_answer(q)
			if id != "" do tk_window_send(window_msg_reply(id, &r))
		}
	}
}

@(private = "file")
tk_window_call :: proc(c: Tab_Host_Call) -> Result {
	tk_win.called, tk_win.caller = command_type(c.cmd), c.caller
	#partial switch x in c.cmd {
	case App_Restart:
		return fail("could not start the app")
	case Markdown_Open:
		r := run_command(Doc_Open{path = x.path, tab_id = c.tab_id, attach = true, interactive = true}, {kind = .UI}) // its view reads the document
		delete(r.data)
	case Markdown_Follow:
		// what the link is (its documents hold no links to other files)
		if !strings.has_prefix(x.url, "#") do return {ok = true, data = `{"follow":"external"}`}
	case Terminal_Link:
		return {error = "no browser here", data = `{"code":"no_browser"}`}
	case Open_File:
		tk_view_set(c.tab_id, x.line, "")
	case Goto_Line:
		tk_view_set(c.tab_id != 0 ? c.tab_id : x.tab_id, x.line, "")
	case Browser_Read, Browser_Screenshot, Browser_Page_Wait, Browser_Click, Browser_Type, Browser_Press, Browser_Scroll, Browser_Select, Browser_Hover, Browser_Upload:
		append(&tk_win.ops, c.request_id)
		return {ok = true, pending = true}
	case Request_Cancel:
		for id, i in tk_win.ops do if id == x.request_id {
			ordered_remove(&tk_win.ops, i)
			tk_window_send(tab_host_msg_done(id, {error = "cancelled", data = `{"code":"cancelled"}`}))
			return {ok = true}
		}
		return fail("no running request with that id")
	}
	return {ok = true, created_id = c.tab_id}
}

@(private = "file")
tk_window_answer :: proc(q: Window_Request) -> (r: Window_Reply) {
	heap := runtime.heap_allocator()
	#partial switch q.op {
	case .Clipboard_Set:
		if win_os.set_clipboard != nil do win_os.set_clipboard(q.text)
	case .Clipboard_Secret:
		if win_os.set_clipboard_secret != nil do r.count, r.ok = win_os.set_clipboard_secret(q.text), true
		else if win_os.set_clipboard != nil do win_os.set_clipboard(q.text)
	case .Clipboard_Clear_If:
		if win_os.clear_clipboard_if != nil do win_os.clear_clipboard_if(q.count)
	case .Open_Url:
		r.ok = win_os.open_url != nil && win_os.open_url(q.text)
	case .Reveal:
		if win_os.reveal != nil do win_os.reveal(q.path)
	case .Appearance:
		if win_os.set_appearance != nil do win_os.set_appearance(q.mode)
	case .View_Open, .View_Goto:
		tk_view_set(q.tab_id, q.line, q.anchor)
	case .View_Drop:
		if v, had := tk_win.views[q.tab_id]; had {
			delete(v.anchor, heap)
			delete_key(&tk_win.views, q.tab_id)
		}
		if p, had := tk_win.dirty[q.tab_id]; had {
			delete(p, heap)
			delete_key(&tk_win.dirty, q.tab_id)
		}
	case .Job_Sheet:
		tk_win.job_sheet = q.job_sheet.open
		r.result, r.changed = {ok = true}, true
	case .Changes_Diff:
		tk_diff_set(q.tab_id, q.text, q.message)
	}
	return
}

// Every command a test runs leaves every session's panes whole, and ran on the heap: State keeps
// what a command allocates, and the runner frees a test's own allocator when the test ends.
@(private = "file")
tk_panes_check :: proc(cmd: Command) {
	if !tk_on_heap(context.allocator) do log.errorf("%v ran on the test runner's allocator (freed when the test ends): set context.allocator = runtime.heap_allocator() first", reflect.union_variant_typeid(cmd))
	if why := workspace_panes_check(); why != "" do log.errorf("panes broken after %v: %s", reflect.union_variant_typeid(cmd), why)
}

@(private = "file")
tk_on_heap :: proc(a: runtime.Allocator) -> bool {
	a := a
	for a.procedure == mem.tracking_allocator_proc do a = (^mem.Tracking_Allocator)(a.data).backing
	return a.procedure == runtime.heap_allocator_proc
}

// The text on a terminal's screen, a line per row (temp).
tk_screen_text :: proc(gt: gh.Terminal) -> string {
	if gt == nil do return ""
	rs: gh.Render_State
	it: gh.Row_Iterator
	cells: gh.Row_Cells
	gh.render_state_new(nil, &rs)
	gh.render_state_row_iterator_new(nil, &it)
	gh.render_state_row_cells_new(nil, &cells)
	defer {
		gh.render_state_row_cells_free(cells)
		gh.render_state_row_iterator_free(it)
		gh.render_state_free(rs)
	}
	gh.render_state_update(rs, gt)
	b := strings.builder_make(context.temp_allocator)
	gh.render_state_get(rs, .Row_Iterator, &it)
	for gh.render_state_row_iterator_next(it) {
		gh.render_state_row_get(it, .Cells, &cells)
		for gh.render_state_row_cells_next(cells) {
			raw: gh.Cell
			gh.render_state_row_cells_get(cells, .Raw, &raw)
			wide: gh.Cell_Wide
			gh.cell_get(raw, .Wide, &wide)
			if wide == .Spacer_Tail do continue
			n: u32
			gh.render_state_row_cells_get(cells, .Graphemes_Len, &n)
			if n == 0 || n > 16 {
				strings.write_byte(&b, ' ')
				continue
			}
			buf: [16]u32
			gh.render_state_row_cells_get(cells, .Graphemes_Buf, &buf[0])
			for i in 0 ..< n do strings.write_rune(&b, rune(buf[i]))
		}
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

// A palette or menu action of the user's window (ui_palette.odin), and run as a click on it does.
tk_action :: proc(id: string) -> (Command, bool) {return ui_window_action(id, &state)}
tk_action_run :: proc(id: string) {
	cmd, ok := tk_action(id)
	assert(ok, id)
	inbox_submit(cmd, {kind = .UI})
	inbox_drain()
}

// What a page of the window's reports (tab_host.event), read by the core now.
tk_window_event :: proc(cmd: Command) {
	text, ok := tab_host_msg_event(cmd, "e1")
	assert(ok, "not a tab host's report")
	tk_window_send(text)
	window_link_pump()
	inbox_drain()
}
