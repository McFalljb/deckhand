package core

// Tab host routing (tabhost_route.odin; design §10.2, M3-G) by hand: what tests/cmd/tabhost.cmd
// cannot show. A call's message round trip (the window's side), the tab host's caller with no
// token, open_file's Atlas fallback, which starts a stand-in pi, and the answer with no window
// off macOS (the script runs on macOS only).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import cw "../corewire"
import jg "../jsonguard"

@(private = "file")
Fake_Host :: struct {
	end:      cw.Mem_End,
	calls:    [dynamic]string, // the calls' command types, in order
	silent:   bool, // answers nothing (M4: the answer comes later, or never)
	refuse:   bool, // answers ok false
	pending:  bool, // answers pending (an agent's read)
	wait:     time.Duration, // with pending: the window's own wait (wait_ms)
	data:     string, // the answer's data
	end_first: bool, // ends the request (its finished) before it answers the call pending
	last_id:  string, // the last call's id (heap)
	last_rid: u64,
	last_tab: u64,
	events:   [dynamic]Finished_Event, // the finished events the core emitted (results heap)
	opened:   [dynamic]string, // the links it was asked to open (window.request open_url; temp)
	requests: int, // window.requests of any op
}

@(private = "file")
fh: Fake_Host

@(private = "file")
fh_on_frames :: proc() {
	heap := runtime.heap_allocator()
	for {
		f, err := cw.mem_recv(fh.end, context.temp_allocator)
		if err != .None do return
		text := string(f.payload)
		if json_path(text, "type") == "window.request" {
			fh.requests += 1
			id, q, _ := window_request_parse(text)
			if q.op != .Open_Url do continue
			append(&fh.opened, strings.clone(q.text, context.temp_allocator))
			rep := Window_Reply{ok = true}
			if id != "" do fh_send(window_msg_reply(id, &rep))
			continue
		}
		if json_path(text, "type") != "tab_host.call" do continue
		c, perr := tab_host_call_parse(text)
		if perr != "" do panic(perr)
		append(&fh.calls, strings.clone(command_type(c.cmd), heap))
		delete(fh.last_id, heap)
		fh.last_id, fh.last_rid, fh.last_tab = strings.clone(c.id, heap), c.request_id, c.tab_id
		if fh.silent do continue
		if fh.end_first do fh_send(tab_host_msg_done(c.request_id, {ok = true, data = `{"early":true}`}))
		r := Result{ok = !fh.refuse, error = fh.refuse ? "the window says no" : "", created_id = c.tab_id, pending = fh.pending && !fh.refuse, data = fh.data}
		fh_send(tab_host_msg_finished(c.id, r, !fh.refuse, wait = fh.wait))
	}
}

@(private = "file")
fh_send :: proc(text: string) {
	assert(cw.mem_send(fh.end, cw.JSON_CHANNEL, .Data, transmute([]u8)text) == .None)
}

// Two sessions: alpha (a pi tab, a browser tab, an app tab, an editor and a Markdown tab), on
// screen, and beta (a pi tab, a browser tab).
@(private = "file")
fh_begin :: proc(attach := true) -> (a, b, pa, ta, app, ed, md, pb, tb: u64) {
	state = State{}
	heap := runtime.heap_allocator()
	fh = {calls = make([dynamic]string, heap), events = make([dynamic]Finished_Event, heap), opened = make([dynamic]string, context.temp_allocator)}
	window.test_event = proc(ev: Event) {
		if f, is := ev.(Finished_Event); is {
			x := f
			x.result = result_clone(f.result, runtime.heap_allocator())
			append(&fh.events, x)
		}
	}
	mk :: proc(name: string) -> ^Open_Session {
		s := Open_Session{id = new_id(), pi_session_id = strings.clone(name), cwd = strings.clone("/tmp")}
		append(&s.tabs, Tab{id = new_id(), kind = Pi_Tab{}, title = strings.clone("pi"), status = .Running})
		s.active_tab = s.tabs[0].id
		append(&state.open_sessions, s)
		return &state.open_sessions[len(state.open_sessions) - 1]
	}
	add :: proc(s: ^Open_Session, kind: Tab_Kind) -> u64 {
		id := new_id()
		append(&s.tabs, Tab{id = id, kind = kind, title = strings.clone("t"), status = .Running})
		return id
	}
	sa := mk("alpha")
	a, pa = sa.id, sa.tabs[0].id
	ta = add(sa, Browser_Tab{url = strings.clone("https://a.example/")})
	app = add(sa, App_Tab{argv = []string{strings.clone("/bin/true")}, cwd = strings.clone("/tmp"), exit_code = -1})
	ed = add(sa, Editor_Tab{path = strings.clone("/tmp/x.txt")})
	md = add(sa, Markdown_Tab{path = strings.clone("/tmp/x.md")})
	sb := mk("beta")
	b, pb = sb.id, sb.tabs[0].id
	tb = add(sb, Browser_Tab{url = strings.clone("https://b.example/")})
	state.current_session = a
	// files no tab shows yet (open_file and markdown_open resolve them in the core)
	fh_dir = fmt.aprintf("%s/deckhand-th-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec, allocator = heap)
	os.make_directory_all(fh_dir)
	_ = os.write_entire_file(fmt.tprintf("%s/new.txt", fh_dir), transmute([]u8)string("x\n"))
	_ = os.write_entire_file(fmt.tprintf("%s/new.md", fh_dir), transmute([]u8)string("# x\n"))
	if attach do fh.end, _ = core_attach_window(fh_on_frames)
	return
}

@(private = "file")
fh_dir: string

@(private = "file")
fh_done :: proc() {
	heap := runtime.heap_allocator()
	core_detach_window()
	window.test_event = nil
	for c in fh.calls do delete(c, heap)
	delete(fh.calls)
	for e in fh.events do result_free(e.result)
	delete(fh.events)
	delete(fh.last_id, heap)
	fh = {}
	inbox_drain()
	state = State{}
	os.remove_all(fh_dir)
	delete(fh_dir, heap)
	fh_dir = ""
}

// No window: a routed command answers at once, nothing changes. Off macOS a browser command
// answers browser_not_here (no window ever runs a browser there), the rest no_window; on macOS
// both no_window. (tests/cmd/tabhost.cmd runs on macOS only: this is the other half.)
@(test)
tab_host_absent_off_macos :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, _, _, ta, _, ed, _, _, _ := fh_begin(attach = false)
	defer fh_done()
	browser := "no_window"
	when ODIN_OS != .Darwin do browser = "browser_not_here"
	for c in ([]struct {cmd: Command, want: string}{{Browser_Reload{tab_id = ta}, browser}, {Browser_Open{session = a, url = "https://x.example/"}, browser}, {Reload_File{tab_id = ed}, "no_window"}}) {
		before, v := len(find_session(a).tabs), state.version
		r := run_command(c.cmd, {kind = .UI}, 77)
		testing.expectf(t, !r.ok && !r.pending && json_path(r.data, "code") == c.want, "%s: %v, want %s", command_type(c.cmd), r, c.want)
		testing.expectf(t, len(find_session(a).tabs) == before && state.version == v, "%s: nothing changed", command_type(c.cmd))
	}
	testing.expect_value(t, tab_host_waiting(), 0)
}

// The tab host's caller has no socket token, and its confirmations are never automatic (no
// command it may send asks: tests/cmd/tabhost.cmd's reports).
@(test)
tab_host_caller_has_no_token_or_policy :: proc(t: ^testing.T) {
	testing.expect(t, !token_caller_ok({kind = .Tab_Host}), "no socket token stands for it")
	testing.expect_value(t, confirm_mode({kind = .Tab_Host}, .Tab_Close), Confirm_Mode.Ask)
}

// A call's message round trip: the window reads the command and the caller the core sent.
@(test)
tab_host_call_message_round_trip :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	cmd := Command(Browser_Click{tab_id = 9, target = {selector = "ref=e3"}, button = .Right, double = true})
	text := tab_host_msg_call("h1", cmd, {kind = .Panel, tab_id = 4, claude = true}, 12, 0)
	c, err := tab_host_call_parse(text)
	testing.expect_value(t, err, "")
	testing.expect_value(t, c.id, "h1")
	testing.expect_value(t, c.request_id, 12)
	testing.expect_value(t, c.caller, Caller{kind = .Panel, tab_id = 4, claude = true})
	got, is := c.cmd.(Browser_Click)
	testing.expect(t, is && got.tab_id == 9 && got.target.selector == "ref=e3" && got.button == .Right && got.double, "the command")
	// a finished's result, data as written
	ft := tab_host_msg_finished("h1", {ok = true, created_id = 5, data = `{"a":[1,2]}`}, true)
	v, _ := jg.parse_string(ft, .JSON, true, context.temp_allocator)
	r, rerr := tab_host_result_read_for_test(v.(json.Object), ft)
	testing.expect_value(t, rerr, "")
	testing.expect(t, r.ok && r.created_id == 5 && r.data == `{"a":[1,2]}`)
	_ = time.Second
}

// open_file background with no session, from the user (the window's Settings page over no
// session): Atlas's session, started for it (start_home's way: no focus moves), and the tab in
// it, behind; its pi need not be running. An agent's open keeps its own default. pi missing:
// refused as start_home is, nothing made.
@(test)
tab_host_open_file_background_home_fallback :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_, _, _, _, _, _, _, _, _ = fh_begin()
	defer fh_done()
	saved_root, saved_probe := home_root, harness_installed_probe[.Pi]
	saved_cmd := strings.clone(os.get_env("DECKHAND_CMD", context.temp_allocator))
	saved_shell := strings.clone(os.get_env("SHELL", context.temp_allocator))
	defer {
		home_root, harness_installed_probe[.Pi] = saved_root, saved_probe
		if saved_cmd != "" do os.set_env("DECKHAND_CMD", saved_cmd)
		else do os.unset_env("DECKHAND_CMD")
		os.set_env("SHELL", saved_shell)
	}
	os.set_env("SHELL", "/bin/sh") // the stand-in pi's shell (the unit tests' spawn guard allows it)
	home_root = fmt.tprintf("%s/data", fh_dir)
	os.make_directory_all(home_root)
	path := fmt.tprintf("%s/new.txt", fh_dir)
	state.shown_before, state.current_session = 0, 0 // the Settings page over no session

	// no pi: refused, no Atlas made
	harness_installed_probe[.Pi] = proc() -> bool {return false}
	r0 := run_command(Open_File{path = path, background = true}, {kind = .UI})
	testing.expectf(t, !r0.ok && r0.error == ATLAS_NEEDS_PI, "%v", r0)
	testing.expect_value(t, state.home, 0)

	harness_installed_probe[.Pi] = nil
	os.set_env("DECKHAND_CMD", "true") // stands in for pi: installed (never a real pi; exits at once)
	r := run_command(Open_File{path = path, background = true}, {kind = .UI})
	testing.expectf(t, r.ok && r.created_id != 0, "%v", r)
	testing.expect(t, state.home != 0, "Atlas's session made")
	hs := find_session(state.home)
	if !testing.expect(t, hs != nil, "Atlas's session") do return
	in_home := false
	for tab in hs.tabs do if tab.id == r.created_id do in_home = true
	testing.expect(t, in_home, "the tab is in Atlas's session")
	testing.expect_value(t, session_focused_id(hs), r.created_id)
	testing.expect_value(t, state.current_session, 0) // behind: nothing focused
	testing.expect_value(t, state.shown_before, 0)
	// again: the same tab, the same session
	home := state.home
	r2 := run_command(Open_File{path = path, background = true}, {kind = .UI})
	testing.expectf(t, r2.ok && r2.created_id == r.created_id && state.home == home, "%v", r2)
}

// Notes open in an existing Home even if pi is unavailable. Both the initial
// focus and a late tab-host answer must leave its lazy pi alone.
@(test)
workspace_home_without_start :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tk_env(t, "SHELL", "/bin/sh")
	tk_env(t, "DECKHAND_CMD", "true") // explicit Set_Home uses a stand-in, never real pi
	tk_home_keep(t)
	probe := harness_installed_probe[.Pi]
	defer harness_installed_probe[.Pi] = probe
	me := Caller{kind = .UI}
	for late in ([]bool{false, true}) {
		a, b, _, _, _, _, _, pi, _ := fh_begin()
		defer fh_done()
		defer drop_term(pi)
		home_root = fmt.tprintf("%s/data", fh_dir)
		assert(os.make_directory_all(home_root) == nil)
		state.settings.folders[.Sessions] = fmt.tprintf("%s/sessions", fh_dir)
		find_session(a).cwd = strings.clone("/other-project")
		state.home = b
		hs := home_session()
		hs.cwd, hs.home, hs.restored = home_dir(), true, true
		hs.tabs[0].status = .Not_Started
		hs.tabs[1].status = .Not_Started
		harness_installed_probe[.Pi] = proc() -> bool {return false}
		testing.expect_value(t, run_command(Set_Home{open = true}, me).error, ATLAS_NEEDS_PI)
		// The synchronous command has pi available. For a late answer,
		// it becomes available only after the open is pending.
		if !late do harness_installed_probe[.Pi] = nil
		path := fmt.tprintf("%s/new.md", fh_dir)
		fh.silent = late
		r := run_command(Open_Workspace{path = path}, me, 42)
		if !testing.expect(t, r.ok && r.pending == late, r.error) do continue
		// Atlas has no IDE: its page shows the document, in its own strip
		testing.expect(t, state.current_session == b && state.home_open && state.layout.left_tab == .Sessions && len(hs.ide.panes) == 0)
		testing.expect(t, hs.tabs[0].status == .Not_Started && hs.tabs[1].status == .Running)
		harness_installed_probe[.Pi] = nil
		if late {
			fh.silent = false
			fh_send(tab_host_msg_finished(fh.last_id, {ok = true, created_id = fh.last_tab}, true))
			window_link_pump()
		}
		testing.expect(t, !quiet_home_focus && hs.active_tab == fh.last_tab && hs.tabs[0].status == .Not_Started && term_of(pi) == nil)
		// An already-open file and a fresh focus while pi is available are quiet too.
		testing.expect(t, run_command(Focus_Session{session = a}, me).ok)
		testing.expect(t, run_command(Open_Workspace{path = path}, me).ok)
		testing.expect(t, state.current_session == b && hs.tabs[0].status == .Not_Started && term_of(pi) == nil)
		testing.expect(t, run_command(Set_Home{open = true}, me).ok && hs.tabs[0].status == .Running && term_of(pi) != nil)
	}
}

// Where a file tab lands (panes.odin, ide_tab): an editor or Changes tab goes to the IDE of a
// session that has one; a Markdown preview goes to its session's own strip unless the user opened
// it while in the IDE (Markdown_Tab.ide; then it stays there, and a Session preview of that file
// comes into the IDE: markdown_to_ide; an agent never moves it back); a Files session is all IDE; Atlas
// (Home) has no IDE view, so everything opened in it stays in its own strip. Every sequence of
// three steps over Atlas, a project session and a Files session (an agent's show_file, the user's
// markdown_open from either mode, open_file, either mode, a close): after each, the panes keep
// their invariants (workspace_panes_check), every tab's "set" (what the UI's strips read) is a
// reference twin's (the set each preview was opened in), and a tab the user opened is on screen
// in the mode that shows it.
@(test)
file_tabs_stay_in_visible_strips :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tk_env(t, "SHELL", "/bin/sh")
	Op :: enum {Show_Md, Md_Open, Ide_Md_Open, Open_File, Close, Files_Mode, Sessions_Mode, Files_Md}
	Step :: struct {op: Op, atlas: bool}
	steps := make([dynamic]Step, context.temp_allocator)
	for op in Op do for atlas in ([]bool{false, true}) {
		if atlas && op >= .Files_Mode do continue // the device's mode, the Files session: no project/Atlas choice
		append(&steps, Step{op, atlas})
	}
	Hits :: struct {atlas_file, session_md, ide_md, files_md, ide_editor, opened_atlas, refused_ide_atlas, closed, rehomed, kept_ide: int}
	hits: Hits
	run :: proc(t: ^testing.T, seq: []Step, h: ^Hits) -> bool {
		a, b, _, _, _, _, _, pb, _ := fh_begin()
		defer fh_done()
		md, txt := fmt.tprintf("%s/new.md", fh_dir), fmt.tprintf("%s/new.txt", fh_dir)
		fs := Open_Session{id = new_id(), agent = .Files, cwd = strings.clone(fh_dir)} // a project's files, no agent
		append(&fs.tabs, Tab{id = new_id(), kind = Editor_Tab{path = strings.clone(txt)}, title = strings.clone("new.txt"), status = .Running})
		fs.active_tab = fs.tabs[0].id
		append(&state.open_sessions, fs)
		files := fs.id
		state.home = b
		hs := home_session()
		hs.home, hs.cwd = true, strings.clone(fh_dir)
		state.settings.confirm_close[.Editor] = .Never // no window says whether a buffer is dirty
		for id in ([]u64{a, b, files}) do session_panes_init(find_session(id)) // as an opened or restored session has them
		atlas := Caller{kind = .Control, tab_id = pb} // Atlas's own token: it names the session
		ui := Caller{kind = .UI}
		twin := make(map[u64]string, context.temp_allocator) // each preview's set, from how it was opened
		for step, i in seq {
			target := step.op == .Files_Md ? files : step.atlas ? b : a
			s := find_session(target)
			from_ide := state.layout.left_tab == .Files
			r: Result
			opened := false
			switch step.op {
			case .Show_Md:       r = run_command(Show_File{path = md, session = s.id}, atlas)
			case .Md_Open:       r, opened = run_command(Markdown_Open{path = md, session = s.id}, ui), true
			case .Ide_Md_Open:
				r = run_command(Set_Left_Tab{tab = .Files}, ui)
				if !testing.expectf(t, r.ok, "%v step %d: %s", seq, i, r.error) do return false
				from_ide = true
				r, opened = run_command(Markdown_Open{path = md, session = s.id}, ui), true
			case .Open_File:     r, opened = run_command(Open_File{path = txt, session = s.id}, ui), true
			case .Files_Mode:    r = run_command(Set_Left_Tab{tab = .Files}, ui)
			case .Sessions_Mode: r = run_command(Set_Left_Tab{tab = .Sessions}, ui)
			case .Files_Md:      r, opened = run_command(Markdown_Open{path = md, session = s.id}, ui), true
			case .Close:
				if len(s.tabs) < 3 do continue // only the file tabs the steps opened
				r = run_command(Close_Tab{tab_id = s.tabs[len(s.tabs) - 1].id}, ui)
				if r.ok do h.closed += 1
			}
			if !testing.expectf(t, r.ok, "%v step %d: %s", seq, i, r.error) do return false
			// the twin: a preview opened now is in the set it was opened from; one already open that the
			// user opens from the IDE comes into the IDE; any other open of it leaves it where it is
			user := step.op != .Show_Md && step.op != .Close && step.op != .Open_File
			if _, tab, _ := find_tab(r.created_id); tab != nil {
				if _, is := tab.kind.(Markdown_Tab); is {
					was, known := twin[r.created_id]
					switch {
					case target == files:                   twin[r.created_id] = "ide"
					case user && from_ide && target == a:   twin[r.created_id] = "ide"
					case !known:                            twin[r.created_id] = "session"
					}
					if known && was == "session" && twin[r.created_id] == "ide" do h.rehomed += 1
					if known && was == "ide" && step.op == .Show_Md do h.kept_ide += 1
					if user && from_ide && target == b do h.refused_ide_atlas += 1
				}
				// the user's preview from the IDE: the device stays in the IDE
				if user && from_ide && target == a && !testing.expectf(t, state.layout.left_tab == .Files, "%v step %d: left the IDE", seq, i) do return false
			}
			if why := workspace_panes_check(); !testing.expectf(t, why == "", "%v step %d: %s", seq, i, why) do return false
			view, _ := ui_view_json(&state, "tabs", {})
			parsed, err := json.parse_string(view, parse_integers = true, allocator = context.temp_allocator)
			if !testing.expect(t, err == nil, "tabs view parses") do return false
			items, _ := parsed.(json.Object)["items"].(json.Array)
			for v in items {
				item := v.(json.Object)
				id, session := u64(item["id"].(json.Integer)), u64(item["session"].(json.Integer))
				kind, set := string(item["kind"].(json.String)), string(item["set"].(json.String))
				if session == b && (kind == "editor" || kind == "markdown") do h.atlas_file += 1
				if session == a && kind == "editor" && set == "ide" do h.ide_editor += 1
				if kind == "markdown" {
					switch {
					case session == files: h.files_md += 1
					case set == "ide":     h.ide_md += 1
					case:                  h.session_md += 1
					}
				}
				// Atlas shows no IDE; an editor or Changes tab is the IDE's elsewhere
				if !testing.expectf(t, session != b || set == "session", "%v step %d: Atlas tab %d %s in the IDE", seq, i, id, kind) do return false
				if !testing.expectf(t, session == b || kind != "editor" || set == "ide", "%v step %d: an editor left the IDE", seq, i) do return false
				if kind == "markdown" {
					want := twin[id] or_else "session" // the fixture's own preview: an agent's
					if !testing.expectf(t, set == want, "%v step %d: preview %d in the %s set, not %s", seq, i, id, set, want) do return false
				}
			}
			if !opened do continue
			// the user's open: on screen, in the mode that shows its strip
			_, tab, _ := find_tab(r.created_id)
			if !testing.expectf(t, tab != nil && state.current_session == s.id && session_focused_id(s) == tab.id, "%v step %d: the opened tab is focused", seq, i) do return false
			ide := ide_tab(s, tab.kind)
			if !testing.expectf(t, (state.layout.left_tab == .Files) == ide || target == files, "%v step %d: left_tab %v for a tab in the %s set", seq, i, state.layout.left_tab, ide ? "ide" : "session") do return false
			if step.atlas {
				h.opened_atlas += 1
				testing.expect(t, state.home_open, "Atlas stays on screen")
			}
		}
		return true
	}
	seq: [3]Step
	for x in steps {
		seq[0] = x
		if !run(t, seq[:1], &hits) do return
		for y in steps {
			seq[1] = y
			if !run(t, seq[:2], &hits) do return
			for z in steps {
				seq[2] = z
				if !run(t, seq[:3], &hits) do return
			}
		}
	}
	// the branches that matter ran
	testing.expectf(t, hits.atlas_file > 0 && hits.session_md > 0 && hits.ide_md > 0 && hits.files_md > 0 && hits.ide_editor > 0 && hits.opened_atlas > 0 && hits.refused_ide_atlas > 0 && hits.closed > 0 && hits.rehomed > 0 && hits.kept_ide > 0, "%v", hits)
}

// A preview takes the place of the session's clean preview tab, in the pane and set that showed
// it: in Atlas that is its Session set (it has no IDE), and nothing is left pointing at the old tab.
// A pin only: it passes with the old IDE-only loop too, since session_show_tab repairs the pane's
// shown tab right after the replacement.
@(test)
atlas_preview_replaces_in_its_own_set :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tk_env(t, "SHELL", "/bin/sh")
	_, b, _, _, _, _, _, _, _ := fh_begin()
	defer fh_done()
	state.home = b
	hs := home_session()
	hs.home, hs.cwd = true, strings.clone(fh_dir)
	session_panes_init(hs)
	facts := Window_Facts{}
	fh_send(window_msg_facts(&facts)) // the window answers whether a buffer is dirty: none is
	window_link_pump()
	_ = os.write_entire_file(fmt.tprintf("%s/second.txt", fh_dir), transmute([]u8)string("y\n"))
	ui := Caller{kind = .UI}
	r1 := run_command(Open_File{path = fmt.tprintf("%s/new.txt", fh_dir), session = b, preview = true}, ui)
	if !testing.expect(t, r1.ok, r1.error) do return
	n := len(hs.tabs)
	r2 := run_command(Open_File{path = fmt.tprintf("%s/second.txt", fh_dir), session = b, preview = true}, ui)
	if !testing.expect(t, r2.ok, r2.error) do return
	testing.expectf(t, len(hs.tabs) == n && r2.created_id != r1.created_id, "the preview was replaced: %d tabs, was %d", len(hs.tabs), n)
	_, gone, _ := find_tab(r1.created_id)
	testing.expect(t, gone == nil, "the old preview is gone")
	for p in hs.session_tree.panes do testing.expect(t, p.active != r1.created_id, "no pane shows the old preview")
	testing.expect(t, len(hs.ide.panes) == 0 && session_focused_id(hs) == r2.created_id)
	testing.expect_value(t, workspace_panes_check(), "")
}

// Where the user's Markdown open from the IDE lands is decided when they ask (opened_in_ide, read
// in the apply phase and carried with the request), not when the window answers: a late answer
// after the device went back to Session still puts the preview in the IDE.
@(test)
ide_open_is_decided_at_the_request :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tk_env(t, "SHELL", "/bin/sh")
	a, _, _, _, _, _, _, _, _ := fh_begin()
	defer fh_done()
	s := find_session(a)
	session_panes_init(s)
	ui := Caller{kind = .UI}
	md := fmt.tprintf("%s/late.md", fh_dir)
	_ = os.write_entire_file(md, transmute([]u8)string("# late\n"))
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, ui).ok)
	fh.silent = true
	r := run_command(Markdown_Open{path = md, session = a}, ui, 42)
	if !testing.expect(t, r.ok && r.pending, r.error) do return
	testing.expect(t, run_command(Set_Left_Tab{tab = .Sessions}, ui).ok) // the device changes mode meanwhile
	fh.silent = false
	fh_send(tab_host_msg_finished(fh.last_id, {ok = true, created_id = fh.last_tab}, true))
	window_link_pump()
	_, tab, _ := find_tab(fh.last_tab)
	if !testing.expect(t, tab != nil, "the preview opened") do return
	testing.expect(t, ide_tab(s, tab.kind) && tree_pane(&s.ide, tab.pane) != nil, "in the IDE it was asked from")
	testing.expect_value(t, workspace_panes_check(), "")
}

// The user's show_file from the IDE (a script) of a file an agent showed in the Session set: the
// same tab comes into the IDE and the device stays there; the agent showing it again leaves it.
@(test)
ide_show_file_brings_the_preview_in :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tk_env(t, "SHELL", "/bin/sh")
	a, _, pa, _, _, _, _, _, _ := fh_begin()
	defer fh_done()
	s := find_session(a)
	session_panes_init(s)
	md := fmt.tprintf("%s/shown.md", fh_dir)
	_ = os.write_entire_file(md, transmute([]u8)string("# shown\n"))
	agent := Caller{kind = .Control, tab_id = pa}
	r := run_command(Show_File{path = md, session = a}, agent)
	if !testing.expect(t, r.ok, r.error) do return
	_, tab, _ := find_tab(r.created_id)
	testing.expect(t, tab != nil && !ide_tab(s, tab.kind), "the agent's preview: in the Session set")
	testing.expect(t, run_command(Set_Left_Tab{tab = .Files}, Caller{kind = .UI}).ok)
	r2 := run_command(Show_File{path = md, session = a}, Caller{kind = .Script})
	if !testing.expect(t, r2.ok, r2.error) do return
	_, tab, _ = find_tab(r2.created_id)
	testing.expect(t, r2.created_id == r.created_id && tab != nil && ide_tab(s, tab.kind) && tree_pane(&s.ide, tab.pane) != nil, "the same tab, now in the IDE")
	testing.expect(t, state.layout.left_tab == .Files && session_focused_id(s) == r.created_id, "on screen in the IDE")
	r3 := run_command(Show_File{path = md, session = a}, agent)
	_, tab, _ = find_tab(r.created_id)
	testing.expect(t, r3.ok && tab != nil && ide_tab(s, tab.kind), "an agent never moves it back")
	testing.expect_value(t, workspace_panes_check(), "")
}

// A mod's card that opens a page (mod_open.odin; docs/plans/mods-and-services.md §3.4–3.5): the
// user's click at this Mac opens one browser tab labelled with the mod's name, a label no redirect
// to another host and no navigation removes, that the saved workspace keeps and a restored tab
// carries; a second click while it loads shows that tab; from a browser or a hub nothing opens and
// nothing changes.
@(test)
mod_open_url_tab_keeps_its_label :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	a, _, _, _, _, _, _, _, _ := fh_begin()
	defer fh_done()
	fh_dash_mod()
	defer mod_host_reset()
	browsers :: proc() -> (n: int) {
		for &s in state.open_sessions do for &x in s.tabs do if _, is := x.kind.(Browser_Tab); is do n += 1
		return
	}
	before := browsers()
	state.layout.left_tab = .Mods // the click comes from the Mods page
	for c in ([]Caller{{kind = .UI, web = true}, {kind = .UI, hub = true}}) {
		v, calls := state.version, len(fh.calls)
		r := run_command(Mod_Open{mod_id = "pr-dash"}, c, 5)
		testing.expectf(t, !r.ok && strings.contains(r.error, "at your Mac"), "web %v hub %v: refused (%v)", c.web, c.hub, r)
		testing.expectf(t, browsers() == before && len(fh.calls) == calls && state.version == v, "web %v hub %v: nothing changed", c.web, c.hub)
	}
	r := run_command(Mod_Open{mod_id = "pr-dash"}, {kind = .UI}, 6)
	if !testing.expectf(t, r.ok && r.created_id != 0, "the click opens the page: %v", r) do return
	testing.expect_value(t, state.layout.left_tab, Left_Tab.Sessions) // the page's session comes to the front
	testing.expect_value(t, browsers(), before + 1)
	testing.expect_value(t, len(mod_open_pending), 0)
	label :: proc(id: u64) -> (string, string) {
		_, tab, _ := find_tab(id)
		if tab == nil do return "", ""
		bt, _ := tab.kind.(Browser_Tab)
		return bt.opened_by_mod, bt.opened_by_name
	}
	id := r.created_id
	m, n := label(id)
	testing.expect(t, m == "pr-dash" && n == "PR Dashboard", "the tab says which mod opened it")
	// the page redirects to another host, then the user goes elsewhere: the label stays
	testing.expect(t, run_command(Browser_Update{tab_id = id, what = {.Url, .Title}, url = "https://login.example/next", title = "Sign in"}, {kind = .Tab_Host}).ok)
	testing.expect(t, run_command(Browser_Navigate{tab_id = id, url = "https://example.org/"}, {kind = .UI}, 7).ok)
	_, tab, _ := find_tab(id)
	testing.expect_value(t, tab.kind.(Browser_Tab).url, "https://example.org/")
	m, n = label(id)
	testing.expect(t, m == "pr-dash" && n == "PR Dashboard", "a redirect and a navigation keep the label")
	find_session(a).restored = true // saved: a restored session (no pi session file here)
	testing.expect(t, strings.contains(workspace_json(), `"opened_by_mod":"pr-dash"`), "the saved workspace keeps the label")
	// one tab per click: while it loads, a click shows it again
	testing.expect(t, run_command(Browser_Update{tab_id = id, what = {.Nav}, loading = true}, {kind = .Tab_Host}).ok)
	calls := len(fh.calls)
	again := run_command(Mod_Open{mod_id = "pr-dash"}, {kind = .UI}, 8)
	testing.expectf(t, again.ok && strings.contains(again.data, `"again":true`) && browsers() == before + 1 && len(fh.calls) == calls, "a second click while it loads: %v", again)
	// restored from the saved workspace: the label is still there (one that is not a mod's id is not)
	append(&state.open_sessions, Open_Session{id = new_id(), pi_session_id = strings.clone("gamma"), cwd = strings.clone("/tmp")})
	g := &state.open_sessions[len(state.open_sessions) - 1]
	restore_tabs(g, []Restore_Tab{{kind = .Browser, cwd = "http://127.0.0.1:8787/prs", origin_mod = "pr-dash", origin_name = "PR Dashboard"},
		{kind = .Browser, cwd = "http://127.0.0.1:8787/", origin_mod = "../x", origin_name = "x"}})
	got := make([dynamic]string, context.temp_allocator)
	for &x in g.tabs do if bt, is := x.kind.(Browser_Tab); is do append(&got, bt.opened_by_name)
	testing.expectf(t, len(got) == 2 && got[0] == "PR Dashboard" && got[1] == "", "restored labels: %v", got)
}

// pr-dash, approved, running, whose card opens a page on this Mac (mod_open.odin).
@(private = "file")
fh_dash_mod :: proc() {
	mod_host_reset(fh_dir, no_spawn = true)
	mod_host_ensure_init()
	state.settings.mods_enabled = true
	rec := new(Mod_Record)
	rec.id, rec.has_approved = strings.clone("pr-dash"), true
	rec.approved.hash = strings.repeat("a", 64)
	rec.approved.manifest = {id = strings.clone("pr-dash"), version = strings.clone("1"), api = 1, name = strings.clone("PR Dashboard"),
		created_by = strings.clone("user"), enabled = true, baseline_metric = -1, open = strings.clone("url:http://127.0.0.1:8787/prs")}
	rec.baseline_metric, rec.current_metric = -1, -1
	mod_host.mods[strings.clone("pr-dash")] = rec
}

// A card's page the window never opens: it answers later that it failed, its answer never comes
// (the deadline passes), or it goes away. The next click asks the window again, never "again" for
// a tab that will not come; while the window still owes an answer, a click is "again".
@(test)
mod_open_url_never_opened_clicks_again :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	fh_begin()
	defer fh_done()
	fh_dash_mod()
	defer mod_host_reset()
	click :: proc() -> Result {return run_command(Mod_Open{mod_id = "pr-dash"}, {kind = .UI}, 9)}
	Ending :: enum {Late_Failure, Deadline, Window_Gone}
	reached: bit_set[Ending] // sometimes: every ending ran
	for ending in Ending {
		fh.silent = true
		calls := len(fh.calls)
		r := click()
		if !testing.expectf(t, r.ok && r.pending && len(fh.calls) == calls + 1, "%v: the window owes the answer: %v", ending, r) do return
		again := click()
		testing.expectf(t, again.ok && strings.contains(again.data, `"again":true`) && len(fh.calls) == calls + 1, "%v: while it is owed, a click is again: %v", ending, again)
		switch ending {
		case .Late_Failure:
			fh_send(tab_host_msg_finished(fh.last_id, Result{error = "no browser here"}, false))
			window_link_pump()
		case .Deadline:
			tab_host_expire_for_test()
			tab_host_tick()
		case .Window_Gone:
			core_detach_window()
			fh.end, _ = core_attach_window(fh_on_frames)
		}
		testing.expectf(t, tab_host_waiting() == 0, "%v: nothing owed now", ending)
		fh.silent = false
		next := click()
		testing.expectf(t, next.ok && !strings.contains(next.data, `"again"`) && next.created_id != 0 && len(fh.calls) == calls + 2, "%v: the next click opens the page: %v", ending, next)
		reached += {ending}
	}
	testing.expect_value(t, reached, bit_set[Ending]{.Late_Failure, .Deadline, .Window_Gone})
	testing.expect_value(t, len(mod_open_pending), 0)
}
