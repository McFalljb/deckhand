package core

// The tab host's area of the command transcripts (tabhost_route.odin; transcript_test.odin,
// TR_AREAS). `fixture tab` adds a browser, app, editor or Markdown tab to a session; from the first
// one on, with `fixture window` attached, the window answers each tab_host.call as `set host` says (ok, refuse, silent,
// pending), written as `! host call TYPE tab=N req=N caller=KIND`; late answers, the core's
// clock for its waits and a page's reports are pokes.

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
			th = {}
		},
	}
}

// How the window answers a call, and the last call it took.
@(private = "file")
Th :: struct {
	mode:      enum {Ok, Refuse, Silent, Pending},
	end_first: bool, // ends the request (its finished) before it answers the call pending
	wait:      time.Duration, // with pending: the window's own wait
	data:      string, // the answer's data (heap)
	last_id:   string, // heap
	last_tab:  u64,
	last_req:  u64,
	saved_call: proc(text: string), // tw_host_call before the script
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
	fmt.sbprintf(&tr_cur.out, "  ! host call %s tab=%d req=%d caller=%s\n", command_type(c.cmd), c.tab_id, c.request_id, caller_kind_name(c.caller.kind))
	delete(th.last_id)
	th.last_id, th.last_tab, th.last_req = strings.clone(c.id), c.tab_id, c.request_id
	if th.mode == .Silent do return
	if th.end_first do tw_send(tab_host_msg_done(c.request_id, {ok = true, data = `{"early":true}`}))
	refuse := th.mode == .Refuse
	r := Result{ok = !refuse, error = refuse ? "the window says no" : "", created_id = c.tab_id, pending = th.mode == .Pending, data = th.data}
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
		tw_host_call = th_call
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
	}},
}

@(private = "file")
TH_SETS := [?]Tr_Verb {
	// host ok|refuse|silent|pending [wait=DURATION] [data=JSON] [end_first]: how the window answers
	// the next calls
	{"host", "wait data", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		modes := [?]string{"ok", "refuse", "silent", "pending"}
		found := false
		if len(args) >= 1 do for m, i in modes do if args[0] == m {
			th.mode = type_of(th.mode)(i)
			found = true
		}
		w, wok := th_duration(kv["wait"] or_else "0s")
		if !found || !wok || (len(args) == 2 && args[1] != "end_first") {
			tr_fail(tr, "set host ok|refuse|silent|pending [end_first] [wait=DURATION] [data=JSON]")
			return
		}
		th.wait, th.end_first = w, len(args) == 2
		delete(th.data)
		th.data = strings.clone(kv["data"] or_else "")
	}},
	// answer [data=JSON] [private] [pending]: the window answers the last call now (ok; a new tab
	// under the id the core gave it)
	{"answer", "data", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if th.last_id == "" {
			tr_fail(tr, "set answer: no call to answer")
			return
		}
		private, pending := th_flags(args)
		tw_send(tab_host_msg_finished(th.last_id, {ok = true, created_id = th.last_tab, pending = pending, data = kv["data"] or_else ""}, !pending, private = private))
		window_link_pump()
	}},
	// answer_id ID [data=JSON]: an answer to a call nobody runs
	{"answer_id", "data", 1, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if len(args) != 1 do tr_fail(tr, "set answer_id ID")
		else {
			tw_send(tab_host_msg_finished(args[0], {ok = true, data = kv["data"] or_else ""}, false))
			window_link_pump()
		}
	}},
	// done REQ|last [data=JSON] [private]: the window ends a request it answered pending (last: the
	// last call's)
	{"done", "data", 2, proc(tr: ^Tr, args: []string, kv: map[string]string) {
		if len(args) < 1 || (args[0] != "last" && !th_digits(args[0])) {
			tr_fail(tr, "set done REQ|last [private] [data=JSON]")
			return
		}
		req := args[0] == "last" ? th.last_req : tr_u64(args[0])
		private, _ := th_flags(args[1:])
		tw_send(tab_host_msg_done(req, {ok = true, data = kv["data"] or_else ""}, private = private))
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
	// report {"<type>": {...}}: a page's report (tab_host.event) the window sends, as it encodes it;
	// one it cannot encode (not a report) is written so
	{"report", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		cmd, ok := th_command(tr, "report", args[0] if len(args) == 1 else "")
		if !ok do return
		text, sent := tab_host_msg_event(cmd, "e1", now = true)
		if !sent {
			fmt.sbprintf(&tr.out, "  ! host cannot send %s\n", command_type(cmd))
			return
		}
		tw_send(text)
		window_link_pump()
	}},
	// as_host {"<type>": {...}}: the command run as the tab host (a page's or an app's caller); its reply
	// written. $token: the newest parked confirmation's token (never written)
	{"as_host", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		text := args[0] if len(args) == 1 else ""
		if n := len(state.pending_confirmations); n > 0 do text, _ = strings.replace_all(text, "$token", state.pending_confirmations[n - 1].token, context.temp_allocator)
		cmd, ok := th_command(tr, "as_host", text)
		if !ok do return
		tr.req += 1
		fmt.sbprintf(&tr.out, "  [tab_host] %s\n", result_json(run_command(cmd, {kind = .Tab_Host}, tr.req)))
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

@(private = "file")
th_flags :: proc(args: []string) -> (private, pending: bool) {
	for a in args {
		switch a {
		case "private": private = true
		case "pending": pending = true
		case:           tr_fail(tr_cur, fmt.tprintf("not a flag: %s (private, pending)", a))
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

// The host's pokes refuse what they cannot read; its answers to the window's calls come with
// `fixture tab` (a script with a window and none has none), and its stop puts the hook back.
@(test)
cmd_harness_tabhost :: proc(t: ^testing.T) {
	before := proc(_: string) {}
	tw_host_call = before
	defer tw_host_call = nil
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	tr_run(&tr, {"fixture tab 5 session=99 kind=browser", "fixture session id=1 title=a tabs=10"})
	untouched := tw_host_call == before
	tr_run(&tr, {"fixture tab 11 session=1 kind=browser"})
	answers := tw_host_call != before && tw_host_call != nil
	tr_run(&tr, {"set host maybe", "set host pending wait=soon", "set answer", "set done x", "set host_clock later", `set report {"nope":{}}`, "set views 12345"})
	out := strings.clone(strings.to_string(tr.out), context.temp_allocator)
	tr_stop(&tr)
	testing.expect(t, untouched && answers, "the host answers from fixture tab on")
	for want in ([]string{"FAILED: fixture tab ID session=S", "FAILED: set host ok|refuse", "FAILED: set answer: no call", "FAILED: set done REQ", "FAILED: set host_clock", "FAILED: set report, a command", "FAILED: set views TAB"}) {
		testing.expectf(t, strings.contains(out, want), "%s: %s", want, out)
	}
	testing.expect_value(t, tr.failures, 8)
	testing.expect(t, tw_host_call == before, "the hook as it was")
}

@(test)
cmd_tabhost :: proc(t: ^testing.T) {cmdlog(t, "tabhost")}
