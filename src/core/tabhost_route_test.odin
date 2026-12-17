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
		testing.expect(t, state.current_session == b && state.home_open && state.layout.left_tab == .Files)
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
