package core

// The tab host's area of the command transcripts (tabhost_route.odin; transcript_test.odin,
// TR_AREAS). `fixture tab` adds a browser, app, editor or Markdown tab to a session; from the first
// one on, with `fixture window` attached, the window answers each tab_host.call as `set host` says
// (ok, refuse, silent, pending), written as `! host call TYPE tab=N req=N caller=KIND`; late
// answers, the core's clock for its waits and a page's reports are pokes. What the window sends
// needs it up (tw_send fails the line otherwise); every line is masked as the core's are.

import "core:encoding/json"
import "core:fmt"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core:time"

tr_area_tabhost :: proc() -> Tr_Area {
	return {
		tables = {fixtures = TH_FIXTURES[:], sets = TH_SETS[:], shows = TH_SHOWS[:]},
		begin = proc(_: ^Tr) {th = {saved_call = tw_host_call}},
		stop = proc(_: ^Tr) {
			tw_host_call = th.saved_call
			delete(th.last_id)
			delete(th.data)
			for c in th.calls do delete(c.id)
			delete(th.calls)
			th = {}
		},
	}
}

// How the window answers a call, and the last call it took.
@(private = "file")
Th :: struct {
	mode:      enum {Ok, Refuse, Silent, Pending},
	end_first: bool, // ends the request (its finished) before it answers the call pending
	public:    bool, // with end_first: that finished not private even with a page's content
	wait:      time.Duration, // with pending: the window's own wait
	data:      string, // the answer's data (heap)
	last_id:   string, // heap
	last_tab:  u64,
	last_req:  u64,
	calls:     [dynamic]Th_Call, // every call it took, in order (ids heap): set answer req=N
	saved_call: proc(text: string), // tw_host_call before the script
}

@(private = "file")
Th_Call :: struct {
	id:       string,
	tab, req: u64,
}

@(private = "file")
th: Th

@(private = "file")
th_call :: proc(text: string) {
	c, err := tab_host_call_parse(text)
	if err != "" {
		tr_fail(tr_cur, fmt.tprintf("tab_host.call: %s", err))
		return
	}
	tr_write(tr_cur, fmt.tprintf("! host call %s tab=%d req=%d caller=%s", command_type(c.cmd), c.tab_id, c.request_id, caller_kind_name(c.caller.kind)))
	// a cancel's call is not one `set answer` or `set cancel last` means: the call it cancels is
	_, cancel := c.cmd.(Request_Cancel)
	if !cancel {
		delete(th.last_id)
		th.last_id, th.last_tab, th.last_req = strings.clone(c.id), c.tab_id, c.request_id
	}
	append(&th.calls, Th_Call{strings.clone(c.id), c.tab_id, c.request_id})
	if th.mode == .Silent do return
	// a page's content (a read's, the console's, the network's) private, as a window marks it
	// (browser_agent.odin's op_step); public: a window that does not
	private := tab_host_data_private(c.cmd) && !th.public
	if th.end_first && !tw_send(tab_host_msg_done(c.request_id, {ok = true, data = `{"early":true}`}, private = private)) do return
	refuse := th.mode == .Refuse
	r := Result{ok = !refuse, error = refuse ? "the window says no" : "", pending = th.mode == .Pending, data = th.data}
	if !refuse do r.created_id = c.tab_id // a refused open made no tab
	tw_send(tab_host_msg_finished(c.id, r, !refuse, wait = th.wait))
}

@(private = "file")
TH_FIXTURES := [?]Tr_Verb {
	// tab ID session=S kind=browser|app|editor|markdown [url=U] [path=P]: a tab of that kind in
	// the session's focused pane, not shown (an app's program: /bin/true, not running)
	{"tab", "session kind url path", 1, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		s := find_session(tr_u64(tr_need(kv, "session")))
		if len(args) != 1 || s == nil {
			tr_fail(tr, "fixture tab ID session=S kind=K: a session first")
			return
		}
		t := Tab{id = tr_u64(args[0]), title = fmt.aprintf("tab %s", args[0]), status = .Running}
		switch tr_need(kv, "kind") {
		case "browser":  t.kind = Browser_Tab{url = strings.clone(kv["url"] or_else "https://a.example/")}
		case "app":
			argv := make([]string, 1)
			argv[0] = strings.clone("/bin/true")
			t.kind = App_Tab{argv = argv, cwd = strings.clone("/tmp"), exit_code = -1}
		case "editor":   t.kind = Editor_Tab{path = strings.clone(kv["path"] or_else "/tmp/x.txt")}
		case "markdown": t.kind = Markdown_Tab{path = strings.clone(kv["path"] or_else "/tmp/x.md")}
		case:
			tr_fail(tr, "fixture tab: kind=browser|app|editor|markdown")
			return
		}
		pane_add_tab(s, t)
		tw_host_call = th_call
	}},
}

@(private = "file")
TH_SETS := [?]Tr_Verb {
	// host ok|refuse|silent|pending [end_first [public]] [wait=DURATION] [data=JSON]: how the window
	// answers the next calls (end_first: it ends the request first, a page's content private
	// unless public)
	{"host", "wait data", 3, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		modes := [?]string{"ok", "refuse", "silent", "pending"}
		found := false
		if len(args) >= 1 do for m, i in modes do if args[0] == m {
			th.mode = type_of(th.mode)(i)
			found = true
		}
		w, wok := th_duration(kv["wait"] or_else "0s")
		if !found || !wok || (len(args) >= 2 && args[1] != "end_first") || (len(args) == 3 && args[2] != "public") {
			tr_fail(tr, "set host ok|refuse|silent|pending [end_first [public]] [wait=DURATION] [data=JSON]")
			return
		}
		th.wait, th.end_first, th.public = w, len(args) >= 2, len(args) == 3
		delete(th.data)
		th.data = strings.clone(kv["data"] or_else "")
	}},
	// answer [req=N] [data=JSON] [private] [pending]: the window answers the last call now (req=N:
	// the last one made for request N) (ok; a new tab under the id the core gave it)
	{"answer", "data req", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		id, tab := th.last_id, th.last_tab
		if r, has := kv["req"]; has {
			id = ""
			for c in th.calls do if c.req == tr_u64(r) do id, tab = c.id, c.tab
		}
		if id == "" {
			tr_fail(tr, "set answer: no call to answer")
			return
		}
		private, pending, ok := th_flags(args)
		if !ok || !tw_send(tab_host_msg_finished(id, {ok = true, created_id = tab, pending = pending, data = kv["data"] or_else ""}, !pending, private = private)) do return
		window_link_pump()
	}},
	// answer_id ID [data=JSON]: an answer to a call nobody runs
	{"answer_id", "data", 1, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if len(args) != 1 do tr_fail(tr, "set answer_id ID")
		else if tw_send(tab_host_msg_finished(args[0], {ok = true, data = kv["data"] or_else ""}, false)) do window_link_pump()
	}},
	// done REQ|last [data=JSON] [private]: the window ends a request it answered pending (last: the
	// last call's)
	{"done", "data", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if len(args) < 1 || (args[0] != "last" && !th_digits(args[0])) {
			tr_fail(tr, "set done REQ|last [private] [data=JSON]")
			return
		}
		req := args[0] == "last" ? th.last_req : tr_u64(args[0])
		private, pending, ok := th_flags(args[1:])
		if pending do tr_fail(tr, "set done: not pending (a done ends the request)")
		if !ok || pending || !tw_send(tab_host_msg_done(req, {ok = true, data = kv["data"] or_else ""}, private = private)) do return
		window_link_pump()
	}},
	// host_clock tick | expire | DURATION: the core's waits checked now; at their deadline; older
	{"host_clock", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		a := args[0] if len(args) == 1 else ""
		switch a {
		case "tick":   tab_host_tick()
		case "expire": tab_host_expire_for_test(); tab_host_tick()
		case:
			d, ok := th_duration(a)
			if !ok do tr_fail(tr, "set host_clock tick|expire|DURATION")
			else do tab_host_age_for_test(d)
		}
	}},
	// cancel REQ|last [closed]: the requester of request REQ (last: the last call's) cancels it (the
	// socket's cancel line; closed: its connection closed), run as the socket runs it (internal);
	// its reply written
	{"cancel", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		if len(args) < 1 || (args[0] != "last" && !th_digits(args[0])) || (len(args) == 2 && args[1] != "closed") {
			tr_fail(tr, "set cancel REQ|last [closed]")
			return
		}
		req := args[0] == "last" ? th.last_req : tr_u64(args[0])
		tr.req += 1
		r := run_command(Request_Cancel{request_id = req, closed = len(args) == 2}, {kind = .Internal}, tr.req)
		inbox_drain()
		tr_reply(tr, "internal", r)
	}},
	// report {"<type>": {...}}: a page's report (tab_host.event) the window sends, as it encodes it;
	// one it cannot encode (not a report) is written so
	{"report", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		cmd, ok := th_command(tr, "report", args[0] if len(args) == 1 else "")
		if !ok do return
		text, sent := tab_host_msg_event(cmd, "e1", now = true)
		if !sent {
			tr_write(tr, fmt.tprintf("! host cannot send %s", command_type(cmd)))
			return
		}
		if tw_send(text) do window_link_pump()
	}},
	// as_host {"<type>": {...}}: the command run as the tab host (a page's or an app's caller); its reply
	// written as any reply is. $token: the newest parked confirmation's token (whoever's), written
	// under the line as <token#N>; with none parked the line fails
	{"as_host", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		text := args[0] if len(args) == 1 else ""
		if strings.contains(text, "$token") {
			n := len(state.pending_confirmations)
			if n == 0 {
				tr_fail(tr, "set as_host: $token with no confirmation parked")
				return
			}
			tok := state.pending_confirmations[n - 1].token
			text, _ = strings.replace_all(text, "$token", tok, context.temp_allocator)
			tr_write(tr, fmt.tprintf("$token = %q", tok))
		}
		cmd, ok := th_command(tr, "as_host", text)
		if !ok do return
		tr.req += 1
		r := run_command(cmd, {kind = .Tab_Host}, tr.req)
		inbox_drain()
		tr_reply(tr, "tab_host", r)
	}},
	// views TAB: the core asks the window to show, move and drop a view of the tab
	{"views", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		_, tab, _ := find_tab(tr_u64(args[0] if len(args) == 1 else ""))
		if tab == nil {
			tr_fail(tr, "set views TAB")
			return
		}
		window_view_open(tab.id, tab.kind)
		window_view_goto(tab.id, 3, "")
		window_view_moved(tab.id, "/tmp/y.txt")
		window_view_drop(tab.id)
		window_link_pump()
	}},
}

@(private = "file")
TH_SHOWS := [?]Tr_Verb {
	// host: requests the core waits on, answers it keeps for calls still running
	{"host", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		fmt.sbprintf(&tr.out, "  waiting=%d answers=%d\n", tab_host_waiting(), tab_host_answers_for_test())
	}},
}

// A command as the window's messages carry it: {"<type>": {...}} (reports and popups do not parse
// from the wire).
@(private = "file")
th_command :: proc(tr: ^Tr, verb, text: string) -> (Command, bool) {
	v, jerr := json.parse_string(text, .JSON, true, context.temp_allocator)
	cmd, err := command_variant_read(v, nil)
	if jerr != nil || err != "" {
		tr_fail(tr, fmt.tprintf("set %s, a command as the window carries it: %s", verb, err != "" ? err : "not JSON"))
		return nil, false
	}
	return cmd, true
}

// ok false: a word is not one (the line fails).
@(private = "file")
th_flags :: proc(args: []string) -> (private, pending, ok: bool) {
	ok = true
	for a in args {
		switch a {
		case "private": private = true
		case "pending": pending = true
		case:
			tr_fail(tr_cur, fmt.tprintf("not a flag: %s (private, pending)", a))
			ok = false
		}
	}
	return
}

@(private = "file")
th_digits :: proc(s: string) -> bool {
	_, ok := strconv.parse_u64(s, 10)
	return ok && s != ""
}

// N and ms, s or m.
@(private = "file")
th_duration :: proc(s: string) -> (time.Duration, bool) {
	units := [?]struct {name: string, d: time.Duration}{{"ms", time.Millisecond}, {"s", time.Second}, {"m", time.Minute}}
	for u in units do if strings.has_suffix(s, u.name) {
		n, ok := strconv.parse_u64(s[:len(s) - len(u.name)], 10)
		return time.Duration(n) * u.d, ok
	}
	return 0, false
}

// The host's pokes and its fixture refuse what they cannot read, and what would send with no window
// up (none yet, its link closed, it gone) fails the line; its answers to the window's calls come
// with `fixture tab` (a valid one), each kind as `set host` says (a refused one names no tab); a
// call it cannot read fails; $token is written <token#N>, and fails with none parked; its stop puts
// the hook back.
@(test)
cmd_harness_tabhost :: proc(t: ^testing.T) {
	before := proc(_: string) {}
	tw_host_call = before
	defer tw_host_call = nil
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	tr_run(&tr, {"fixture tab 5 session=99 kind=browser", "fixture session id=1 title=a tabs=10:pi.idle,12", "fixture tab 11 session=1 kind=bogus"})
	untouched := tw_host_call == before
	tr_run(&tr, {"fixture tab 11 session=1 kind=browser"})
	answers := tw_host_call != before && tw_host_call != nil
	tr_run(&tr, {
		"set host maybe", "set host pending wait=soon", "set host ok bogus", "set answer", "set answer req=4", "set cancel", "set cancel 4 now", "set done x", "set host_clock later",
		`set report {"nope":{}}`, "set views 12345", "set answer_id", "show host",
		"set answer_id h1", "set done 7", `set report {"browser_update":{"tab_id":11,"what":["title"],"title":"t"}}`,
		`set as_host {"close_tab":{"tab_id":12,"confirm":"$token"}}`, "set as_host {nope",
		"fixture window",
		`> {"type":"browser_open","session":1,"url":"https://x.example/"}`,
		"set host refuse", `> {"type":"browser_open","session":1,"url":"https://x.example/"}`,
		"set host silent", `> {"type":"browser_open","session":1,"url":"https://x.example/"}`, "set answer bogus", "set host ok", `> {"type":"browser_reload","tab_id":11}`, "set answer req=99", "set answer req=3",
		"set host pending", `> {"type":"browser_read","tab_id":11}`, "set done last pending", "set done last",
		"set host pending end_first", `> {"type":"browser_read","tab_id":11}`, "set host pending end_first public", `> {"type":"browser_read","tab_id":11}`, "set host pending end_first private",
		`> {"type":"set_close_confirm","tab_kind":"shell","rule":"always"}`, `> {"type":"close_tab","tab_id":12}`,
		`set as_host {"close_tab":{"tab_id":12,"confirm":"$token"}}`,
	})
	tw_host_call("not json")
	tr_run(&tr, {"set window close", "set answer", "set window detach", "set done last", "show host"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, untouched && answers, "the host answers from a valid fixture tab on")
	for want in ([]string{
		"fixture tab 5 session=99 kind=browser\n  FAILED: fixture tab ID session=S",
		"fixture tab 11 session=1 kind=bogus\n  FAILED: fixture tab: kind=browser|app|editor|markdown",
		"set host maybe\n  FAILED: set host ok|refuse", "set host pending wait=soon\n  FAILED: set host ok|refuse", "set host ok bogus\n  FAILED: set host ok|refuse",
		"set answer\n  FAILED: set answer: no call", "set answer req=4\n  FAILED: set answer: no call", "set cancel\n  FAILED: set cancel REQ|last [closed]", "set cancel 4 now\n  FAILED: set cancel REQ|last [closed]", "set done x\n  FAILED: set done REQ", "set host_clock later\n  FAILED: set host_clock",
		"FAILED: set report, a command", "set views 12345\n  FAILED: set views TAB", "set answer_id\n  FAILED: set answer_id ID",
		"show host\n  waiting=0 answers=0\n",
		"set answer_id h1\n  FAILED: no window to send it", "set done 7\n  FAILED: no window to send it", `"title":"t"}}` + "\n  FAILED: no window to send it",
		`"confirm":"$token"}}` + "\n  FAILED: set as_host: $token with no confirmation parked", "set as_host {nope\n  FAILED: set as_host, a command",
		"  ! host call browser_open tab=2 req=1 caller=ui\n  [ui] {\"ok\":true,\"created_id\":2}",
		"  ! host call browser_open tab=3 req=2 caller=ui\n  [ui] {\"ok\":false,\"error\":\"the window says no\"}\n",
		"  ! host call browser_open tab=4 req=3 caller=ui\n  [ui] {\"ok\":true,\"pending\":true}\n",
		"set answer bogus\n  FAILED: not a flag: bogus", "set answer req=99\n  FAILED: set answer: no call", "set answer req=3\n  ! finished req=3 {\"ok\":true,\"created_id\":4}",
		"set done last pending\n  FAILED: set done: not pending", "set done last\n  ! finished req=5 private {\"ok\":true}",
		`  ! finished req=6 private {"ok":true,"data":{"early":true}}`, `  ! finished req=7 private {"ok":true,"data":{"early":true}}`, // public: the core forces a read private itself
		"set host pending end_first private\n  FAILED: set host ok|refuse",
		"  $token = \"<token#1>\"\n  [tab_host] {\"ok\":false,\"error\":\"not allowed for this caller\"}",
		"FAILED: tab_host.call: ",
		"set window close\nset answer\n  FAILED: no window to send it", "set window detach\n", "set done last\n  FAILED: no window to send it",
	}) {
		testing.expectf(t, strings.contains(out, want), "%q in\n%s", want, out)
	}
	testing.expectf(t, tr.failures == 26, "failures %d:\n%s", tr.failures, out)
	testing.expect(t, tw_host_call == before, "the hook as it was")
}

// macOS only: elsewhere a browser command answers browser_not_here whether or not a window is
// attached (tab_host_absent; tabhost_route_test.odin's tab_host_absent_off_macos holds that).
@(test)
cmd_tabhost :: proc(t: ^testing.T) {
	when ODIN_OS == .Darwin do cmdlog(t, "tabhost")
}
