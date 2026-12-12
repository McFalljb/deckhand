package main

// Control socket tests (`./build.sh test`). The test thread plays the main
// thread: test clients pump the inbox while they wait for lines. Processes
// are harmless (/bin/sh, `sleep`); the socket lives in a temp dir.

import "base:runtime"
import "core:encoding/hex"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:testing"
import "core:thread"
import "core:time"
import "core"

@(private = "file")
Tc :: struct {
	fd:     core.Sock_Fd,
	buf:    [dynamic]u8,
	closed: bool,
	events: [dynamic]string, // lines read while looking for a reply
}

@(private = "file")
sk_ui :: core.Caller{kind = .UI}

@(private = "file")
sk_start :: proc(t: ^testing.T) -> string {
	context.allocator = tk_window_reset()
	core.events_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	dir := fmt.aprintf("%s/pd-sock-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.set_env("DECKHAND_RUNTIME_DIR", dir)
	rdir, ok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, ok, "runtime dir")
	testing.expect(t, core.socket_start(rdir), "socket_start")
	sk_pin = pi_integration_for_test(t) // pi tabs load the integration, so they get DECKHAND_*
	return dir
}

@(private = "file")
sk_pin: string

@(private = "file")
sk_stop :: proc() {
	core.socket_stop(proc() {core.inbox_drain()})
	core.events_reset()
	core.socket_line_max = 1 << 20
	core.socket_out_cap = 4 << 20
	core.socket_hello_ms = 5000
	core.socket_max_conns = 64
	if sk_pin != "" do pi_integration_test_done(sk_pin)
	sk_pin = ""
}

@(private = "file")
tc_connect :: proc() -> ^Tc {
	fd, ok := core.sock_connect(core.socket_path())
	if !ok do return nil
	c := new(Tc)
	c.fd = fd
	return c
}

@(private = "file")
tc_close :: proc(c: ^Tc) {
	core.sock_close(c.fd)
	delete(c.buf)
	delete(c.events)
	free(c)
}

@(private = "file")
tc_send :: proc(c: ^Tc, line: string) {
	core.sock_write_all(c.fd, transmute([]u8)strings.concatenate({line, "\n"}, context.temp_allocator))
}

// Next line from the socket, pumping the inbox while waiting. "" on
// timeout or close.
@(private = "file")
tc_recv :: proc(c: ^Tc, ms := 3000) -> string {
	start := time.tick_now()
	for {
		if i := strings.index_byte(string(c.buf[:]), '\n'); i >= 0 {
			line := strings.clone(string(c.buf[:i]))
			remove_range(&c.buf, 0, i + 1)
			return line
		}
		if c.closed || time.tick_since(start) > time.Duration(ms) * time.Millisecond do return ""
		core.inbox_drain()
		if core.sock_wait_readable(c.fd, 5) {
			chunk: [16 * 1024]u8
			n := core.sock_read(c.fd, chunk[:])
			if n <= 0 do c.closed = true
			else do append(&c.buf, ..chunk[:n])
		}
	}
}

// Sends a request and returns the line answering `id`; other lines are
// kept in c.events.
@(private = "file")
tc_req :: proc(c: ^Tc, id, line: string) -> string {
	tc_send(c, line)
	for {
		l := tc_recv(c)
		if l == "" do return ""
		if core.json_path(l, "id") == id do return l
		append(&c.events, l)
	}
}

@(private = "file")
tc_cmd :: proc(c: ^Tc, cmd: string) -> string {
	return tc_req(c, "q", fmt.tprintf(`{{"id":"q","v":1,"type":"command","command":%s}}`, cmd))
}

// Next event: one kept by tc_req, else from the socket.
@(private = "file")
tc_event :: proc(c: ^Tc, ms := 3000) -> string {
	if len(c.events) > 0 do return pop_front(&c.events)
	return tc_recv(c, ms)
}

@(private = "file")
tc_hello :: proc(token: string) -> (^Tc, string) {
	c := tc_connect()
	if c == nil do return nil, ""
	return c, tc_req(c, "h", fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"}}`, token))
}

// The connection was closed by deckhand.
@(private = "file")
tc_closed :: proc(c: ^Tc) -> bool {
	for !c.closed {
		if tc_recv(c, 2000) == "" do break
	}
	return c.closed
}

@(test)
socket_handshake :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()

	st, err := os.stat(dir, context.temp_allocator)
	testing.expect(t, err == nil && transmute(u32)st.mode & 0o077 == 0, "socket dir is 0700")
	testing.expect(t, strings.has_prefix(core.socket_path(), dir))

	tok := core.socket_mint_token({kind = .Script})
	c, r := tc_hello(tok)
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r, "result.data.caller"), "script")
	testing.expect_value(t, core.json_path(r, "result.data.v"), "1")
	testing.expect_value(t, core.json_path(r, "result.data.capabilities.0"), "commands")
	// malformed lines after hello: an error, the connection stays
	testing.expect_value(t, core.json_path(tc_req(c, "", "not json"), "result.error"), "invalid JSON")
	testing.expect_value(t, core.json_path(tc_req(c, "x", `{"id":"x","v":1,"type":"nope"}`), "result.error"), "unknown request type")
	testing.expect_value(t, core.json_path(tc_req(c, "x", `{"id":"x","v":1,"type":"command","command":{"type":"close_tab"}}`), "result.error"), "missing field tab_id")
	testing.expect_value(t, core.json_path(tc_req(c, "h", `{"id":"h","v":1,"type":"hello","token":"x"}`), "result.error"), "already said hello")
	g := tc_cmd(c, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g, "result.data.version"), "0")
	testing.expect(t, !strings.contains(g, tok), "no token in replies")
	tc_close(c)

	// bad version, unknown token, no hello first: an error, then closed
	bad := [?][2]string {
		{fmt.tprintf(`{{"id":"h","v":2,"type":"hello","token":"%s"}}`, tok), "unsupported protocol version 2 (Deckhand speaks 1)"},
		{`{"id":"h","v":1,"type":"hello","token":"nope"}`, "unknown token"},
		{`{"id":"h","v":1,"type":"hello"}`, "missing field token"},
		{`{"id":"h","v":1,"type":"command","command":{"type":"get_state"}}`, "the first message must be hello"},
		{`garbage`, "invalid JSON"},
	}
	for b in bad {
		c2 := tc_connect()
		l := tc_req(c2, b[0][:1] == "{" ? "h" : "", b[0])
		testing.expectf(t, core.json_path(l, "result.error") == b[1], "%s: got %s", b[0], l)
		testing.expect(t, tc_closed(c2), "closed after a failed hello")
		tc_close(c2)
	}

	// an overlong line closes the connection
	core.socket_line_max = 1000
	c3, _ := tc_hello(tok)
	tc_send(c3, strings.repeat("x", 3000, context.temp_allocator))
	testing.expect_value(t, core.json_path(tc_recv(c3), "result.error"), "line too long")
	testing.expect(t, tc_closed(c3))
	tc_close(c3)
}

// The pi tab's token reaches the child; a bridge reports status with it.
@(test)
socket_bridge_and_capabilities :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	tokfile := fmt.tprintf("%s/tab-token", dir)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`printf %%s "$DECKHAND_TOKEN" > %s; exec sleep 30`, tokfile))
	core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	pitab := core.find_session(sess).tabs[0].id
	tab_tok: string
	for i in 0 ..< 200 {
		data, err := os.read_entire_file(tokfile, context.temp_allocator)
		if err == nil && len(data) == 64 {
			tab_tok = string(data)
			break
		}
		time.sleep(20 * time.Millisecond)
	}
	testing.expect_value(t, len(tab_tok), 64)
	testing.expect(t, !strings.contains(core.state_json(), tab_tok), "tokens stay out of State")

	bridge, r := tc_hello(tab_tok)
	re_tok := strings.clone(core.json_path(r, "result.data.reconnect_token"))
	// "panels": the bridge publishes its sections here and hides its terminal sidebar
	testing.expect_value(t, core.json_path(r, "result.data.capabilities.#"), "4")
	testing.expect_value(t, core.json_path(r, "result.data.capabilities.1"), "panels")
	testing.expect_value(t, core.json_path(r, "result.data.caller"), "panel")
	testing.expect_value(t, core.json_path(r, "result.data.tab_id"), fmt.tprint(pitab))
	// panel capability: no control commands, own tab only
	testing.expect_value(t, core.json_path(tc_cmd(bridge, `{"type":"add_project","cwd":"/"}`), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(tc_cmd(bridge, fmt.tprintf(`{{"type":"pi.status","tab_id":%d,"agent":"idle","waiting":false}}`, pitab + 100)), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(tc_cmd(bridge, `{"type":"get_state"}`), "result.ok"), "true")
	// panels: top-level requests for the bridge's own tab
	testing.expect_value(t, core.json_path(tc_req(bridge, "p", `{"id":"p","v":1,"type":"panel.set","panel":"todos","title":"Todos","rows":[{"text":"Todos 0/1","head":true},{"text":"○ a"}]}`), "result.ok"), "true")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.0.rows.1.text"), "○ a")
	testing.expect_value(t, core.json_path(tc_req(bridge, "p", fmt.tprintf(`{{"id":"p","v":1,"type":"panel.set","tab_id":%d,"panel":"x","rows":[]}}`, pitab + 100)), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(tc_req(bridge, "p", `{"id":"p","v":1,"type":"panel.set","panel":"x"}`), "result.error"), "missing field rows")
	testing.expect_value(t, core.json_path(tc_req(bridge, "p", `{"id":"p","v":1,"type":"panel.remove","panel":"todos"}`), "result.ok"), "true")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#"), "0")
	tc_req(bridge, "p", `{"id":"p","v":1,"type":"panel.set","panel":"todos","rows":[{"text":"kept"}]}`)

	// pi.session and pi.status land in State
	_, pt, _ := core.find_tab(pitab)
	testing.expect(t, core.close_needs_confirm(pt^), "unknown status: asks")
	l := tc_req(bridge, "s", `{"id":"s","v":1,"type":"pi.session","pi_session_id":"abc-1","session_file":"/x/abc-1.jsonl","cwd":"/tmp"}`)
	testing.expect_value(t, core.json_path(l, "result.ok"), "true")
	l = tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":false,"blockers":["CI red"]}`)
	testing.expect_value(t, core.json_path(l, "result.ok"), "true")
	s := core.state_json()
	testing.expect_value(t, core.json_path(s, "open_sessions.0.pi_session_id"), "abc-1")
	testing.expect_value(t, core.json_path(s, "open_sessions.0.session_file"), "/x/abc-1.jsonl")
	testing.expect_value(t, core.json_path(s, "open_sessions.0.tabs.0.agent"), "working")
	testing.expect_value(t, core.json_path(s, "open_sessions.0.tabs.0.blockers.0"), "CI red")
	_, pt, _ = core.find_tab(pitab)
	testing.expect(t, core.close_needs_confirm(pt^), "working: asks")
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":[]}`)
	_, pt, _ = core.find_tab(pitab)
	testing.expect(t, !core.close_needs_confirm(pt^), "idle: closes without asking")
	testing.expect_value(t, core.json_path(tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"busy","waiting":false}`), "result.error"), "unknown agent busy")

	// control drives the pi tab through the bridge
	ctl, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	testing.expect_value(t, core.json_path(tc_req(ctl, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false}`), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(tc_cmd(ctl, fmt.tprintf(`{{"type":"panel.set","tab_id":%d,"panel":"x","rows":[]}}`, pitab)), "result.error"), "not allowed for this caller")
	tc_send(ctl, fmt.tprintf(`{{"id":"p1","v":1,"type":"command","command":{{"type":"pi_prompt","tab_id":%d,"text":"hello pi"}}}}`, pitab))
	req := tc_recv(bridge)
	testing.expect_value(t, core.json_path(req, "type"), "pi.prompt")
	testing.expect_value(t, core.json_path(req, "text"), "hello pi")
	bid := core.json_path(req, "id")
	reply := tc_recv(ctl)
	testing.expect_value(t, core.json_path(reply, "result.pending"), "true")
	rid := core.json_path(reply, "request_id")
	tc_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}`, bid))
	fin := tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "event"), "finished")
	testing.expect_value(t, core.json_path(fin, "request_id"), rid)
	testing.expect_value(t, core.json_path(fin, "result.ok"), "true")
	// refused while pi waits for the user
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":true,"blockers":[]}`)
	testing.expect_value(t, core.json_path(tc_cmd(ctl, fmt.tprintf(`{{"type":"pi_prompt","tab_id":%d,"text":"x"}}`, pitab)), "result.error"), "pi is waiting for the user")
	// pi_reload: session_restart confirmation (ask: only the user)
	testing.expect_value(t, core.json_path(tc_cmd(ctl, fmt.tprintf(`{{"type":"pi_reload","tab_id":%d}}`, pitab)), "result.needs_confirmation.by"), "user")
	// a bridge that goes away fails what it owed
	tc_send(ctl, fmt.tprintf(`{{"id":"w","v":1,"type":"command","command":{{"type":"pi_wait_idle","tab_id":%d,"timeout_ms":5000}}}}`, pitab))
	testing.expect_value(t, core.json_path(tc_recv(bridge), "type"), "pi.wait_idle")
	testing.expect_value(t, core.json_path(tc_recv(ctl), "result.pending"), "true")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#"), "1")
	tc_close(bridge)
	fin = tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "result.error"), "the pi tab's bridge disconnected")
	testing.expect(t, sk_agent_is("unknown"), "no bridge: unknown")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#"), "0") // the bridge re-sends on reconnect
	testing.expect_value(t, core.json_path(tc_cmd(ctl, fmt.tprintf(`{{"type":"pi_wait_idle","tab_id":%d}}`, pitab)), "result.error"), "no bridge connected for this tab")

	// the tab's process exits: its token is revoked
	b2, _ := tc_hello(re_tok)
	core.run_command(core.Tab_Exited{tab_id = pitab})
	testing.expect(t, tc_closed(b2), "bridge hung up")
	tc_close(b2)
	b3, r3 := tc_hello(re_tok)
	testing.expect_value(t, core.json_path(r3, "result.error"), "unknown token")
	tc_close(b3)
	tc_close(ctl)
}

@(test)
socket_confirmation_modes :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	state.settings.confirm_close[.Shell] = .Always
	c, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	tab := core.json_path(tc_cmd(c, fmt.tprintf(`{{"type":"new_shell_tab","session":%d}}`, sess)), "result.created_id")
	close := fmt.tprintf(`{{"type":"close_tab","tab_id":%s}}`, tab)

	// ask: no token for the caller; a self-made token is refused
	r := tc_cmd(c, close)
	testing.expect_value(t, core.json_path(r, "result.error"), "needs_confirmation")
	testing.expect_value(t, core.json_path(r, "result.needs_confirmation.by"), "user")
	testing.expect_value(t, core.json_path(r, "result.needs_confirmation.token"), "<missing>")
	user_token := strings.clone(state.pending_confirmations[0].token)
	r = tc_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, user_token))
	testing.expect_value(t, core.json_path(r, "result.error"), "only the user can confirm this, in Deckhand")
	// the socket cannot raise its own mode
	r = tc_cmd(c, `{"type":"set_confirm_policy","caller":"control","class":"tab_close","mode":"auto"}`)
	testing.expect_value(t, core.json_path(r, "result.error"), "not allowed for this caller")
	core.run_command(core.Cancel_Confirmation{token = user_token}, sk_ui)

	// trusted (set by the user): the caller confirms its own token
	core.run_command(core.Set_Confirm_Policy{caller = .Control, class = .Tab_Close, mode = .Trusted}, sk_ui)
	r = tc_cmd(c, close)
	testing.expect_value(t, core.json_path(r, "result.needs_confirmation.by"), "caller")
	tok := core.json_path(r, "result.needs_confirmation.token")
	testing.expect(t, len(tok) > 10)
	// a different caller (another token) cannot use it
	other, _ := tc_hello(core.socket_mint_token({kind = .Script}))
	core.run_command(core.Set_Confirm_Policy{caller = .Script, class = .Tab_Close, mode = .Trusted}, sk_ui)
	r = tc_cmd(other, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, tok))
	testing.expect_value(t, core.json_path(r, "result.error"), "only the user can confirm this, in Deckhand")
	r = tc_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, tok))
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")

	// auto: no confirmation
	core.run_command(core.Set_Confirm_Policy{caller = .Control, class = .Tab_Close, mode = .Auto}, sk_ui)
	tab = core.json_path(tc_cmd(c, fmt.tprintf(`{{"type":"new_shell_tab","session":%d}}`, sess)), "result.created_id")
	r = tc_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s}}`, tab))
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	testing.expect_value(t, len(state.pending_confirmations), 0)
	tc_close(c)
	tc_close(other)
}

@(test)
socket_events_and_filters :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	s1 := core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	s2 := core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	tab1 := core.find_session(s1).tabs[0].id
	tab2 := core.find_session(s2).tabs[0].id

	a_tok := core.socket_mint_token({kind = .Control})
	a, _ := tc_hello(a_tok)
	a2, _ := tc_hello(a_tok) // same caller, second connection
	b, _ := tc_hello(core.socket_mint_token({kind = .Script}))
	by_tab, _ := tc_hello(core.socket_mint_token({kind = .Script}))
	by_sess, _ := tc_hello(core.socket_mint_token({kind = .Script}))
	for c in ([]^Tc{a, a2, b}) do testing.expect_value(t, core.json_path(tc_req(c, "s", `{"id":"s","v":1,"type":"subscribe"}`), "result.ok"), "true")
	tc_req(by_tab, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe","tab_id":%d}}`, tab2))
	tc_req(by_sess, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe","session":%d}}`, s1))

	// a's command: b sees it (redacted), a and a2 do not
	tc_cmd(a, fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"secret-pw"}}`, tab1))
	ev := tc_event(b)
	testing.expect_value(t, core.json_path(ev, "event"), "command")
	testing.expect_value(t, core.json_path(ev, "caller"), "control")
	testing.expect_value(t, core.json_path(ev, "command.text"), "<redacted 9 bytes>")
	testing.expect(t, !strings.contains(ev, "secret-pw"))
	// session filter: s1's tab
	testing.expect_value(t, core.json_path(tc_event(by_sess), "command.tab_id"), fmt.tprint(tab1))
	// tab filter: tab1 is skipped, tab2 arrives first
	tc_cmd(b, fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, tab2))
	ev = tc_event(by_tab)
	testing.expect_value(t, core.json_path(ev, "command.type"), "focus_tab")
	testing.expect_value(t, core.json_path(ev, "command.tab_id"), fmt.tprint(tab2))
	testing.expect_value(t, core.json_path(tc_event(a), "caller"), "script") // a sees b's
	// user events reach everyone subscribed
	core.run_command(core.Set_Layout{left_width = 200}, sk_ui)
	testing.expect_value(t, core.json_path(tc_event(a), "command.type"), "set_layout")
	testing.expect_value(t, core.json_path(tc_event(a2), "command.type"), "focus_tab") // a2: b's, then the ui's
	testing.expect_value(t, core.json_path(tc_event(a2), "command.type"), "set_layout")
	// filtered subscribers get only events tied to their session/tab
	testing.expect_value(t, core.json_path(tc_req(by_sess, "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "type"), "result")
	testing.expect_value(t, len(by_sess.events), 0)
	// nothing of a's own ever arrived at a or a2: the next lines are replies
	testing.expect_value(t, len(a.events), 0)
	testing.expect_value(t, core.json_path(tc_cmd(a, `{"type":"get_state"}`), "type"), "result")
	testing.expect_value(t, len(a.events), 0)
	testing.expect_value(t, core.json_path(tc_req(a2, "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "type"), "result")
	testing.expect_value(t, len(a2.events), 0)
	// after unsubscribe: no more events
	core.run_command(core.Set_Layout{left_width = 210}, sk_ui)
	testing.expect_value(t, core.json_path(tc_req(a2, "u2", `{"id":"u2","v":1,"type":"unsubscribe"}`), "type"), "result")
	testing.expect_value(t, len(a2.events), 0)
	for c in ([]^Tc{a, a2, b, by_tab, by_sess}) do tc_close(c)
}

@(test)
socket_slow_subscriber_is_dropped :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	core.socket_out_cap = 16 * 1024
	slow, _ := tc_hello(core.socket_mint_token({kind = .Script}))
	tc_req(slow, "s", `{"id":"s","v":1,"type":"subscribe"}`)
	// the main thread keeps going while nobody reads: ~2 MB of events
	name := strings.repeat("p", 400, context.temp_allocator)
	start := time.tick_now()
	for i in 0 ..< 5000 do core.run_command(core.Set_Panel{panel = name, open = i % 2 == 0}, sk_ui)
	testing.expectf(t, time.tick_since(start) < 5 * time.Second, "main thread blocked: %v", time.tick_since(start))
	// the subscriber eventually reads a `dropped` event, and the connection still works
	dropped := false
	for i in 0 ..< 10000 {
		l := tc_recv(slow, 2000)
		if l == "" do break
		if core.json_path(l, "event") == "dropped" {
			dropped = true
			break
		}
	}
	testing.expect(t, dropped, "dropped event")
	testing.expect_value(t, core.json_path(tc_cmd(slow, `{"type":"get_state"}`), "result.ok"), "true")
	tc_close(slow)
}

@(test)
socket_concurrent_connections :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	pid := core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui).created_id
	N :: 8
	Worker :: struct {
		token: string,
		pid:   u64,
		oks:   int,
		done:  bool,
	}
	workers: [N]Worker
	threads: [N]^thread.Thread
	for i in 0 ..< N {
		workers[i] = {token = core.socket_mint_token({kind = .Script}), pid = pid}
		threads[i] = thread.create_and_start_with_poly_data(&workers[i], proc(w: ^Worker) {
			fd, ok := core.sock_connect(core.socket_path())
			if !ok do return
			defer core.sock_close(fd)
			buf: [dynamic]u8
			defer delete(buf)
			next :: proc(fd: core.Sock_Fd, buf: ^[dynamic]u8) -> string {
				for {
					if i := strings.index_byte(string(buf[:]), '\n'); i >= 0 {
						l := strings.clone(string(buf[:i]), context.temp_allocator)
						remove_range(buf, 0, i + 1)
						return l
					}
					chunk: [4096]u8
					n := core.sock_read(fd, chunk[:])
					if n <= 0 do return ""
					append(buf, ..chunk[:n])
				}
			}
			send :: proc(fd: core.Sock_Fd, s: string) {core.sock_write_all(fd, transmute([]u8)strings.concatenate({s, "\n"}, context.temp_allocator))}
			send(fd, fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"}}`, w.token))
			if core.json_path(next(fd, &buf), "result.ok") != "true" do return
			for j in 0 ..< 25 {
				send(fd, fmt.tprintf(`{{"id":"%d","v":1,"type":"command","command":{{"type":"rename_project","project_id":%d,"name":"w%d"}}}}`, j, w.pid, j))
				l := next(fd, &buf)
				if core.json_path(l, "id") == fmt.tprint(j) && core.json_path(l, "result.ok") == "true" do w.oks += 1
			}
			sync.atomic_store(&w.done, true)
		})
	}
	start := time.tick_now()
	for time.tick_since(start) < 10 * time.Second {
		all := true
		for &w in workers do if !sync.atomic_load(&w.done) do all = false
		if all do break
		core.inbox_drain()
		time.sleep(time.Millisecond)
	}
	for th in threads {
		thread.join(th)
		thread.destroy(th)
	}
	for w, i in workers do testing.expectf(t, w.oks == 25, "worker %d: %d of 25", i, w.oks)
}

// Hostile lines get an error reply, never a crash (deep nesting used to
// overflow the reader thread's stack inside the JSON parser).
@(test)
socket_hostile_lines :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	tok := core.socket_mint_token({kind = .Script})
	// before hello: deep nesting and an oversized line
	pre := tc_connect()
	tc_send(pre, strings.repeat("[", 3000, context.temp_allocator))
	testing.expect_value(t, core.json_path(tc_recv(pre), "result.ok"), "false")
	testing.expect(t, tc_closed(pre))
	tc_close(pre)
	pre = tc_connect()
	tc_send(pre, fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s","pad":"%s"}}`, tok, strings.repeat("x", 8000, context.temp_allocator)))
	testing.expect_value(t, core.json_path(tc_recv(pre), "result.error"), "line too long")
	testing.expect(t, tc_closed(pre))
	tc_close(pre)

	c, _ := tc_hello(tok)
	hostile := [?]string {
		strings.repeat("[", 200000, context.temp_allocator),
		strings.concatenate({`{"id":"d","v":1,"type":"command","command":`, strings.repeat(`{"a":`, 100000, context.temp_allocator), "1", strings.repeat("}", 100000, context.temp_allocator), "}"}, context.temp_allocator),
		`{"id":"u","v":1,"type":"command","command":{"type":"add_project","cwd":"` + "\xff\xfe\xc3" + `"}}`,
		`{"id":"n","v":1,"type":"command","command":{"type":"add_project","cwd":"a` + "\x00" + `b"}}`,
		`{"id":"g","v":1,"type":"command","command":{"type":"close_tab","tab_id":99999999999999999999999999}}`,
		`{"id":"g","v":1,"type":"command","command":{"type":"close_tab","tab_id":1e999999}}`,
		`{"id":"g","v":1e400,"type":"subscribe"}`,
		"\x00\x00\x00",
		`{"id":"s","v":1,"type":"command","command":{"type":"add_project","cwd":"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[["}}`,
	}
	for h in hostile {
		tc_send(c, h)
		l := tc_recv(c)
		testing.expectf(t, core.json_path(l, "type") == "result", "%.60s: got %.200s", h, l)
	}
	// still alive and answering
	testing.expect_value(t, core.json_path(tc_cmd(c, `{"type":"get_state"}`), "result.ok"), "true")
	tc_close(c)
}

// A new pi tab (fake pi that saves its env token); returns the session, the
// pi tab and the token Deckhand passed in DECKHAND_TOKEN.
@(private = "file")
sk_pi_tab :: proc(t: ^testing.T, dir: string) -> (sess, pitab: u64, env_tok: string) {
	tokfile := fmt.tprintf("%s/tab-token-%d", dir, time.now()._nsec)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`printf %%s "$DECKHAND_TOKEN" > %s; exec sleep 30`, tokfile))
	if state.selected_project == 0 do core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	sess = core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	pitab = core.find_session(sess).tabs[0].id
	for _ in 0 ..< 200 {
		data, err := os.read_entire_file(tokfile, context.temp_allocator)
		if err == nil && len(data) == 64 do return sess, pitab, strings.clone(string(data))
		time.sleep(20 * time.Millisecond)
	}
	testing.fail_now(t, "no token from the pi tab")
}

// The env token works once: its hello revokes it and hands back a
// reconnect token (same tab), usable for any number of later connections.
@(test)
socket_env_token_single_use :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	_, pitab, env_tok := sk_pi_tab(t, dir)
	b1, r := tc_hello(env_tok)
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	re := core.json_path(r, "result.data.reconnect_token")
	testing.expect_value(t, len(re), 64)
	testing.expect(t, re != env_tok)
	b2, r2 := tc_hello(env_tok)
	testing.expect_value(t, core.json_path(r2, "result.error"), "unknown token")
	tc_close(b2)
	// reconnect token: several connections at once, same tab, no new token
	c1, r3 := tc_hello(re)
	c2, r4 := tc_hello(re)
	for x in ([]string{r3, r4}) {
		testing.expect_value(t, core.json_path(x, "result.data.caller"), "panel")
		testing.expect_value(t, core.json_path(x, "result.data.tab_id"), fmt.tprint(pitab))
		testing.expect_value(t, core.json_path(x, "result.data.reconnect_token"), "<missing>")
	}
	// tokens minted for scripts stay reusable
	st := core.socket_mint_token({kind = .Script})
	s1, q1 := tc_hello(st)
	s2, q2 := tc_hello(st)
	testing.expect(t, core.json_path(q1, "result.ok") == "true" && core.json_path(q2, "result.ok") == "true")
	testing.expect_value(t, core.json_path(q1, "result.data.reconnect_token"), "<missing>")
	// the reconnect token dies with the tab
	core.run_command(core.Tab_Exited{tab_id = pitab})
	c3, r5 := tc_hello(re)
	testing.expect_value(t, core.json_path(r5, "result.error"), "unknown token")
	for c in ([]^Tc{b1, c1, c2, c3, s1, s2}) do tc_close(c)
}

// question (pi's last answer ended with a question) is shown, but only
// waiting (a pi dialog is open) blocks prompts.
@(test)
socket_question_does_not_block :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	_, pitab, env_tok := sk_pi_tab(t, dir)
	bridge, _ := tc_hello(env_tok)
	l := tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"question":true,"blockers":[]}`)
	testing.expect_value(t, core.json_path(l, "result.ok"), "true")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.question"), "true")
	_, pt, _ := core.find_tab(pitab)
	testing.expect(t, !core.close_needs_confirm(pt^), "idle with a question: no confirmation")
	ctl, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	tc_send(ctl, fmt.tprintf(`{{"id":"p","v":1,"type":"command","command":{{"type":"pi_prompt","tab_id":%d,"text":"yes"}}}}`, pitab))
	testing.expect_value(t, core.json_path(tc_recv(bridge), "type"), "pi.prompt")
	testing.expect_value(t, core.json_path(tc_recv(ctl), "result.pending"), "true")
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":true,"question":false,"blockers":[]}`)
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.question"), "false")
	testing.expect_value(t, core.json_path(tc_cmd(ctl, fmt.tprintf(`{{"type":"pi_prompt","tab_id":%d,"text":"x"}}`, pitab)), "result.error"), "pi is waiting for the user")
	tc_close(bridge)
	tc_close(ctl)
}

// A pi tab's get_state shows only its own session (and that session's project).
@(test)
socket_panel_snapshot_is_own_session :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	s1, _, tok1 := sk_pi_tab(t, dir)
	core.run_command(core.Add_Project{cwd = "/"}, sk_ui)
	s2, _, _ := sk_pi_tab(t, dir)
	core.run_command(core.Quit{}, sk_ui) // parks a confirmation (processes run)
	testing.expect_value(t, len(state.pending_confirmations), 1)
	b, _ := tc_hello(tok1)
	d := tc_cmd(b, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(d, "result.data.open_sessions.#"), "1")
	testing.expect_value(t, core.json_path(d, "result.data.open_sessions.0.id"), fmt.tprint(s1))
	testing.expect_value(t, core.json_path(d, "result.data.projects.#"), "1")
	testing.expect_value(t, core.json_path(d, "result.data.projects.0.cwd"), resolved("/tmp"))
	testing.expect_value(t, core.json_path(d, "result.data.sessions.#"), "0")
	testing.expect_value(t, core.json_path(d, "result.data.pending_confirmations.#"), "0")
	full, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	f := tc_cmd(full, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(f, "result.data.open_sessions.#"), "2")
	testing.expect_value(t, core.json_path(f, "result.data.open_sessions.1.id"), fmt.tprint(s2))
	tc_close(b)
	tc_close(full)
}

// A silent connection is dropped after the hello deadline; past the
// connection cap new connections get an error and are closed.
@(test)
socket_hello_deadline_and_conn_cap :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	core.socket_hello_ms = 300
	silent := tc_connect()
	start := time.tick_now()
	testing.expect_value(t, core.json_path(tc_recv(silent, 4000), "result.error"), "no hello in time")
	testing.expect(t, tc_closed(silent))
	testing.expect(t, time.tick_since(start) < 4 * time.Second)
	tc_close(silent)

	core.socket_hello_ms = 5000
	core.socket_max_conns = 3
	tok := core.socket_mint_token({kind = .Script})
	a, _ := tc_hello(tok)
	b, _ := tc_hello(tok)
	c, _ := tc_hello(tok)
	extra := tc_connect()
	testing.expect_value(t, core.json_path(tc_recv(extra), "result.error"), "too many connections")
	testing.expect(t, tc_closed(extra))
	tc_close(extra)
	tc_close(a)
	// a slot frees once Deckhand has seen the close
	ok := false
	for _ in 0 ..< 50 {
		d, r := tc_hello(tok)
		ok = core.json_path(r, "result.ok") == "true"
		tc_close(d)
		if ok do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expect(t, ok, "a new connection after one closed")
	tc_close(b)
	tc_close(c)
}

// Wait (pumping the inbox) until the pi tab's agent reads `want`.
@(private = "file")
sk_agent_is :: proc(want: string) -> bool {
	for _ in 0 ..< 200 {
		core.inbox_drain()
		if core.json_path(core.state_json(), "open_sessions.0.tabs.0.agent") == want do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(test)
socket_bridge_lifecycle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	_, pitab, env_tok := sk_pi_tab(t, dir)
	core.run_command(core.Add_Project{cwd = "/"}, sk_ui)
	s2, _, _ := sk_pi_tab(t, dir)
	other_id := strings.clone(core.find_session(s2).pi_session_id)

	old, r := tc_hello(env_tok)
	re := strings.clone(core.json_path(r, "result.data.reconnect_token"))
	tc_req(old, "b", `{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":false,"blockers":[]}`)
	tc_req(old, "p", `{"id":"p","v":1,"type":"panel.set","panel":"shells","rows":[{"text":"sh1 running"}]}`)
	// a pi.session naming another open tab's session is refused
	l := tc_req(old, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"pi.session","pi_session_id":"%s","session_file":"","cwd":"/"}}`, other_id))
	testing.expect_value(t, core.json_path(l, "result.error"), "this pi session is open in another tab")
	testing.expect_value(t, core.json_path(tc_req(old, "s", `{"id":"s","v":1,"type":"pi.session","pi_session_id":"mine-1","session_file":"/a","cwd":"/"}`), "result.ok"), "true")
	testing.expect_value(t, core.json_path(tc_req(old, "s", `{"id":"s","v":1,"type":"pi.session","pi_session_id":"mine-2","session_file":"/b","cwd":"/"}`), "result.ok"), "true")

	// a request on the old connection; the runtime reconnects, then the old
	// connection goes: the request fails at once as "reconnecting"
	ctl, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	tc_send(ctl, fmt.tprintf(`{{"id":"w","v":1,"type":"command","command":{{"type":"pi_wait_idle","tab_id":%d}}}}`, pitab))
	testing.expect_value(t, core.json_path(tc_recv(old), "type"), "pi.wait_idle")
	testing.expect_value(t, core.json_path(tc_recv(ctl), "result.pending"), "true")
	new, _ := tc_hello(re)
	tc_close(old)
	fin := tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "result.error"), "the pi tab's bridge is reconnecting")
	// status stays while a bridge connection remains, and is unknown once none does:
	// an unsubscribe round-trip acquires srv.mu after old's conn_finish released it, so any
	// Pi_Status_Update(.Unknown) old could have queued is in the inbox before inbox_drain().
	tc_req(ctl, "sync", `{"id":"sync","v":1,"type":"unsubscribe"}`)
	core.inbox_drain()
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.agent"), "working")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#"), "1") // kept while reconnecting
	tc_close(new)
	testing.expect(t, sk_agent_is("unknown"), "unknown after the last bridge connection closed")
	testing.expect_value(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#"), "0")
	_, pt, _ := core.find_tab(pitab)
	testing.expect(t, core.close_needs_confirm(pt^), "unknown: asks again")
	tc_close(ctl)
}

// A pi session (a pi tab, Atlas) learns where app screenshots go in
// DECKHAND_SHOTS_DIR (the pi integration checks app_screenshot files are directly in it);
// app tabs do not. DECKHAND_DATA_DIR is never passed on, nor inherited: it
// would point a test-mode Deckhand an agent starts at the user's real data dir.
@(test)
socket_child_env_has_the_shots_dir :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	old := core.home_root
	core.home_root = "/tmp/pd-data-dir-test"
	defer core.home_root = old
	defer core.socket_forget_tab(4242)
	has :: proc(env: []string, want: string) -> bool {
		for e in env do if e == want do return true
		return false
	}
	count :: proc(env: []string, prefix: string) -> (n: int) {
		for e in env do if strings.has_prefix(e, prefix) do n += 1
		return
	}
	want := "DECKHAND_SHOTS_DIR=/tmp/pd-data-dir-test/apps/shots"
	core.tk_env(t, "DECKHAND_DATA_DIR", "/inherited")
	core.tk_env(t, "DECKHAND_SHOTS_DIR", "/inherited/apps/shots")
	pi_tab := core.child_env(core.socket_pi_env({kind = .Panel, tab_id = 4242}))
	testing.expect(t, has(pi_tab, want), "a session's pi tab")
	testing.expect_value(t, count(pi_tab, "DECKHAND_SHOTS_DIR="), 1)
	testing.expect_value(t, count(pi_tab, "DECKHAND_DATA_DIR="), 0)
	atlas := core.child_env(core.agent_env(4242))
	testing.expect(t, has(atlas, want), "Atlas")
	testing.expect_value(t, count(atlas, "DECKHAND_SHOTS_DIR="), 1)
	testing.expect_value(t, count(atlas, "DECKHAND_DATA_DIR="), 0)
	app := core.socket_child_env({kind = .App, tab_id = 4242})
	testing.expect_value(t, count(app, "DECKHAND_SHOTS_DIR=") + count(app, "DECKHAND_SHOTS_DIR="), 0)
	testing.expect_value(t, count(app, "DECKHAND_DATA_DIR="), 0)
	shell := core.child_env()
	testing.expect_value(t, count(shell, "DECKHAND_SHOTS_DIR="), 0)
	testing.expect_value(t, count(shell, "DECKHAND_DATA_DIR="), 0)
	// test mode without a data dir: still absolute, where the shots are written
	core.home_root = ""
	seen := false
	for e in core.socket_pi_env({kind = .Panel, tab_id = 4242}) do if strings.has_prefix(e, "DECKHAND_SHOTS_DIR=") {
		v := e[len("DECKHAND_SHOTS_DIR="):]
		seen = true
		testing.expectf(t, strings.has_prefix(v, "/") && strings.has_suffix(v, "/build/test-data/apps/shots"), "%s", v)
	}
	testing.expect(t, seen, "set in test mode too")
}

// A requester cancels its own long-running request (the cancel line): that action ends; another
// connection cannot cancel it; a connection that closes ends every request it still has running.
@(test)
socket_request_cancel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	browser_act_reset()
	browser_agent_reset()
	defer {
		browser_act_reset()
		browser_agent_reset()
		for id, _ in browsers do browser_drop(id)
	}
	s := core.Open_Session{id = core.new_id(), pi_session_id = strings.clone("pi-s"), cwd = strings.clone("/tmp/s")}
	append(&s.tabs, core.Tab{id = core.new_id(), kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Running, agent = .Idle})
	s.active_tab = s.tabs[0].id
	append(&state.open_sessions, s)
	state.current_session = s.id
	pt := s.tabs[0].id
	bt := core.run_command(core.Browser_Open{session = s.id, url = "https://a.example"}, {kind = .UI}).created_id
	tok := core.socket_mint_token({kind = .Panel, tab_id = pt})
	c, _ := tc_hello(tok)
	other, _ := tc_hello(tok)
	click := fmt.tprintf(`{{"type":"browser_click","tab_id":%d,"selector":"#a"}}`, bt)
	r := tc_cmd(c, click)
	testing.expect_value(t, core.json_path(r, "result.pending"), "true")
	rid := core.json_path(r, "request_id")
	testing.expect(t, rid != "", "a request id")
	testing.expect_value(t, len(act_ops), 1)
	// another connection (even the same pi tab's): refused
	x := tc_req(other, "k", fmt.tprintf(`{{"id":"k","v":1,"type":"cancel","request_id":%s}}`, rid))
	testing.expect_value(t, core.json_path(x, "result.ok"), "false")
	testing.expect_value(t, len(act_ops), 1)
	// its own: the action ends, its Finished event says cancelled
	x = tc_req(c, "k", fmt.tprintf(`{{"id":"k","v":1,"type":"cancel","request_id":%s}}`, rid))
	testing.expectf(t, core.json_path(x, "result.ok") == "true", "%s", x)
	core.inbox_drain()
	testing.expect_value(t, len(act_ops), 0)
	fin := ""
	for _ in 0 ..< 5 {
		e := tc_event(c, 500)
		if e == "" do break
		if strings.contains(e, `"cancelled"`) {
			fin = e
			break
		}
	}
	testing.expectf(t, fin != "", "a Finished event with cancelled")
	// a connection closing ends what it still runs
	r = tc_cmd(other, click)
	testing.expect_value(t, core.json_path(r, "result.pending"), "true")
	testing.expect_value(t, len(act_ops), 1)
	tc_close(other)
	deadline := time.tick_now()
	for len(act_ops) > 0 && time.tick_since(deadline) < 3 * time.Second {
		core.inbox_drain()
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, len(act_ops), 0)
	tc_close(c)
}

// A Claude tab's token (claude.odin, socket_claude_env): minted at its start, multi-use, valid only
// from the tab's own processes, scoped like its session's pi tab (minus the bridge's reports, plus
// its own claude.* reports), and dead once the tab closes.
@(test)
socket_claude_token_scope :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	sess, pitab, pi_tok := sk_pi_tab(t, dir)
	core.run_command(core.Add_Project{cwd = "/"}, sk_ui)
	other, _, _ := sk_pi_tab(t, dir)
	core.run_command(core.Focus_Session{session = sess}, sk_ui)
	tokfile := fmt.tprintf("%s/claude-token-%d", dir, time.now()._nsec)
	envfile := fmt.tprintf("%s.env", tokfile)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf %%s "$DECKHAND_GUARDS_FILE|$DECKHAND_PROJECT_ROOT" > %s; printf %%s "$DECKHAND_CLAUDE_TOKEN" > %s; exec sleep 30`, envfile, tokfile))
	core.harness_found[.Claude] = .Yes // the stand-in for claude (claude.odin: claude_installed)
	r := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, sk_ui)
	testing.expect(t, r.ok, r.error)
	ctab := r.created_id
	tok := ""
	for _ in 0 ..< 200 {
		data, err := os.read_entire_file(tokfile, context.temp_allocator)
		if err == nil && len(data) == 64 {
			tok = strings.clone(string(data))
			break
		}
		time.sleep(20 * time.Millisecond)
	}
	testing.expect_value(t, len(tok), 64)
	// the guard snapshot's path and the session's project, for the hooks (guards.odin)
	genv, _ := os.read_entire_file(envfile, context.temp_allocator)
	gparts := strings.split(string(genv), "|", context.temp_allocator)
	want_root := core.scope_resolve_caller({kind = .Panel, tab_id = ctab, claude = true}, 0, "", "").project_root // "" for a chat
	if want_root != "" do want_root = core.scope_canonical_repo_root(want_root)
	testing.expectf(t, len(gparts) == 2 && gparts[0] == core.guards_snapshot_path() && gparts[1] == want_root, "DECKHAND_GUARDS_FILE|DECKHAND_PROJECT_ROOT: %q", string(genv))
	// a process outside the tab (this test) holding the token: refused
	x, rx := tc_hello(tok)
	testing.expect_value(t, core.json_path(rx, "result.error"), "this token works only from its Claude tab's own processes")
	tc_close(x)
	// as if this test were the tab's process: accepted, and again (multi-use)
	core.socket_claude_pid(ctab, i32(os.get_pid()))
	c, rc := tc_hello(tok)
	testing.expect_value(t, core.json_path(rc, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rc, "result.data.caller"), "claude")
	testing.expect_value(t, core.json_path(rc, "result.data.tab_id"), fmt.tprint(ctab))
	testing.expect(t, len(core.json_path(rc, "result.data.reconnect_token")) != 64, "no reconnect token: the env token is the one")
	c2, rc2 := tc_hello(tok)
	testing.expect_value(t, core.json_path(rc2, "result.ok"), "true")
	tc_close(c2)
	sid := "11111111-2222-3333-4444-555555555555"
	// its own reports: the tab id is its own
	d := tc_cmd(c, fmt.tprintf(`{{"type":"claude.session","session_id":"%s","source":"startup"}}`, sid))
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	_, _, ct := core.claude_tab_of(ctab)
	testing.expect_value(t, ct.session_id, sid)
	d = tc_cmd(c, fmt.tprintf(`{{"type":"claude.session","tab_id":%d,"session_id":"%s"}}`, pitab, sid))
	testing.expect_value(t, core.json_path(d, "result.ok"), "false")
	d = tc_cmd(c, `{"type":"claude.turn","state":"idle"}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	// no pi bridge, no control set, no reaching another session
	for cmd in ([]string {
		`{"type":"pi.status","agent":"idle","waiting":false}`,
		`{"type":"panel.set","panel":"x","rows":[]}`,
		`{"type":"pi.attached","attachment_id":1}`,
		fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"x"}}`, pitab),
		fmt.tprintf(`{{"type":"pi_prompt","tab_id":%d,"text":"x"}}`, pitab),
		fmt.tprintf(`{{"type":"close_tab","tab_id":%d}}`, pitab),
		fmt.tprintf(`{{"type":"new_claude_tab","session":%d}}`, sess),
		fmt.tprintf(`{{"type":"claude_prompt","tab_id":%d,"text":"x"}}`, ctab),
		fmt.tprintf(`{{"type":"claude_held","tab_id":%d,"op":"drop"}}`, ctab),
		`{"type":"set_home","open":true}`,
		fmt.tprintf(`{{"type":"browser_tabs","session":%d}}`, other),
		fmt.tprintf(`{{"type":"browser_comments","session":%d}}`, other),
	}) {
		d = tc_cmd(c, cmd)
		e := core.json_path(d, "result.error")
		testing.expectf(t, core.json_path(d, "result.ok") == "false" && (e == "not allowed for this caller" || strings.contains(e, "own session")), "refused: %s -> %s", cmd, d)
	}
	// its snapshot: its own session, and no Claude history
	d = tc_cmd(c, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(d, "result.data.open_sessions.#"), "1")
	testing.expect_value(t, core.json_path(d, "result.data.open_sessions.0.id"), fmt.tprint(sess))
	testing.expect(t, !strings.contains(d, `"claude_sessions":[{`), "the history is the user's")
	testing.expect(t, strings.contains(core.state_json(), `"claude_sessions":[{`), "the full snapshot has it")
	// a pi tab never reports for a Claude tab
	p, rp := tc_hello(pi_tok)
	testing.expect_value(t, core.json_path(rp, "result.data.caller"), "panel")
	d = tc_cmd(p, fmt.tprintf(`{{"type":"claude.session","tab_id":%d,"session_id":"%s"}}`, ctab, sid))
	testing.expect_value(t, core.json_path(d, "result.ok"), "false")
	tc_close(p)
	// closed: the token dies with the tab, and its connections with it
	core.run_command(core.Close_Tab{tab_id = ctab}, sk_ui)
	testing.expect(t, tc_closed(c), "its open connections are shut")
	tc_close(c)
	c3, rc3 := tc_hello(tok)
	testing.expect_value(t, core.json_path(rc3, "result.error"), "unknown token")
	tc_close(c3)
}

// The process check with real processes: a grandchild of the tab's process (sh -c 'sh -c client')
// is accepted; the same client re-parented to launchd (double fork) is refused.
@(test)
socket_claude_token_process_tree :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	os.make_directory_all(dir)
	client := fmt.tprintf("%s/client.py", dir)
	src := `import json, os, socket, sys, time
ready, ok_out, orphan_out = sys.argv[1], sys.argv[2], sys.argv[3]
deadline = time.monotonic() + 10.0
while not os.path.exists(ready) and time.monotonic() < deadline:
    time.sleep(0.005)
def probe(out):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(os.environ["DECKHAND_SOCKET"])
    s.sendall((json.dumps({"id": "h", "v": 1, "type": "hello", "token": os.environ["DECKHAND_CLAUDE_TOKEN"]}) + "\n").encode())
    line = s.makefile().readline()
    s.close()
    with open(out + ".tmp", "w") as f:
        f.write(json.dumps({"ppid": os.getppid(), "reply": json.loads(line)}))
    os.rename(out + ".tmp", out)
probe(ok_out)
pid = os.fork()
if pid == 0:
    if os.fork() != 0:
        os._exit(0)
    for _ in range(400):
        if os.getppid() == 1:
            break
        time.sleep(0.005)
    probe(orphan_out)
    os._exit(0)
os.waitpid(pid, 0)
`
	_ = os.write_entire_file(client, transmute([]u8)src)
	ready, ok_out, orphan_out := fmt.tprintf("%s/ready", dir), fmt.tprintf("%s/grandchild.json", dir), fmt.tprintf("%s/orphan.json", dir)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`sh -c "sh -c 'python3 -I %s %s %s %s'"; exec sleep 30`, client, ready, ok_out, orphan_out))
	sess, _, _ := sk_pi_tab(t, dir)
	core.harness_found[.Claude] = .Yes // the stand-in for claude (claude.odin: claude_installed)
	r := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, sk_ui)
	testing.expect(t, r.ok, r.error)
	_ = os.write_entire_file(ready, transmute([]u8)string("1"))
	read :: proc(path: string) -> string {
		for _ in 0 ..< 1200 {
			core.inbox_drain()
			if data, err := os.read_entire_file(path, context.temp_allocator); err == nil do return string(data)
			time.sleep(5 * time.Millisecond)
		}
		return ""
	}
	g := read(ok_out)
	testing.expectf(t, core.json_path(g, "reply.result.ok") == "true" && core.json_path(g, "reply.result.data.caller") == "claude", "grandchild: %s", g)
	o := read(orphan_out)
	testing.expect_value(t, core.json_path(o, "ppid"), "1")
	testing.expect_value(t, core.json_path(o, "reply.result.error"), "this token works only from its Claude tab's own processes")
	core.run_command(core.Close_Tab{tab_id = r.created_id}, sk_ui)
}

// A panel caller whose tab Deckhand does not know (yet: before it is in its session) sees no events.
@(test)
socket_panel_events_fail_closed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	c, _ := tc_hello(core.socket_mint_token({kind = .Panel, tab_id = 987654}))
	testing.expect_value(t, core.json_path(tc_req(c, "s", `{"id":"s","v":1,"type":"subscribe"}`), "result.ok"), "true")
	core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	testing.expect_value(t, core.json_path(tc_req(c, "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "result.ok"), "true")
	testing.expect_value(t, len(c.events), 0)
	tc_close(c)
}

// An app hears nothing before its hello reply (docs/TAB-PROTOCOL.md §3): Deckhand's main thread
// sends tab.visible or an agent's app_call as soon as the connection counts as the app's, so that
// must not happen before the reply is queued. A thread sends to the tab without pause while the
// app says hello; the first line the app reads is the reply, every time.
@(test)
socket_app_hears_nothing_before_its_hello_reply :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	Spam :: struct {
		tab:  u64,
		stop: bool,
	}
	TAB :: 777001
	early, sent := 0, 0
	for i in 0 ..< 40 {
		sp := Spam{tab = TAB}
		th := thread.create_and_start_with_poly_data(&sp, proc(sp: ^Spam) {
			for !sync.atomic_load(&sp.stop) {
				core.socket_app_send(sp.tab, `{"id":"a0","v":1,"type":"tab.visible","visible":true}`)
			}
		})
		c := tc_connect()
		tc_send(c, fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"}}`, core.socket_mint_token({kind = .App, tab_id = TAB}, context.temp_allocator)))
		first := tc_recv(c)
		sync.atomic_store(&sp.stop, true)
		thread.join(th)
		thread.destroy(th)
		if core.json_path(first, "id") != "h" do early += 1
		testing.expectf(t, first != "", "round %d: no line at all", i)
		// the thread's lines do arrive, right after the reply
		if tc_recv(c, 1000) != "" do sent += 1
		tc_close(c)
		// the connection is gone before the next round (the newest open one gets the lines)
		for _ in 0 ..< 200 {
			if !core.socket_app_connected(TAB) do break
			time.sleep(time.Millisecond)
		}
	}
	testing.expectf(t, early == 0, "%d of 40 apps read a request before their hello reply", early)
	testing.expectf(t, sent > 0, "the sending thread never reached an app (%d)", sent)
}

// An app tab's process is gone (Restart of a hung app, its exit): its connection no longer counts as
// the tab's at once, not only once its reader thread has seen the end. Otherwise the frame loop saw
// the old connection still open right after a Restart, then gone before the new process connected,
// and stopped the new process ("the app closed its connection"): app-tab's Restart once ended
// "exited" under load.
@(test)
socket_forget_tab_ends_the_connection_at_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	still := 0
	for i in 0 ..< 20 {
		tab, c := sk_app_tab(t)
		testing.expectf(t, core.socket_app_connected(tab), "round %d: connected after its hello", i)
		core.socket_forget_tab(tab)
		if core.socket_app_connected(tab) do still += 1
		tc_close(c)
	}
	testing.expectf(t, still == 0, "%d of 20 forgotten tabs still had an open connection", still)
}

// ---- test-script mode and a fast app (docs/DEVELOPING.md "Test mode") ----

@(private = "file")
fast_app: ^Tc
@(private = "file")
fast_tab: u64

// A session with an app tab whose program is the test: its hello is said, it answers nothing yet.
@(private = "file")
sk_app_tab :: proc(t: ^testing.T) -> (tab: u64, c: ^Tc) {
	core.run_command(core.Add_Project{cwd = "/tmp"}, sk_ui)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, sk_ui).created_id
	s := core.find_session(sess)
	testing.expect(t, s != nil, "a session")
	tab = core.new_id()
	core.pane_add_tab(s, core.Tab{id = tab, kind = core.App_Tab{exit_code = -1}, title = strings.clone("app"), status = .Running}) // in its pane (panes.odin)
	r: string
	c, r = tc_hello(core.socket_mint_token({kind = .App, tab_id = tab}))
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	return
}

// A script's app_call whose reply comes while Deckhand is still draining the inbox (a fast app; the
// script runs the command and drains in one step) finishes the call: the finished result is kept,
// never lost with the script then waiting for it forever.
@(test)
script_keeps_a_reply_that_comes_inside_the_drain :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	fast_tab, fast_app = sk_app_tab(t)
	defer tc_close(fast_app)
	script_drain = proc() {
		core.inbox_drain() // app_call sends its line
		req := tc_recv(fast_app)
		tc_send(fast_app, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true,"data":{{"x":7}}}}}}`, core.json_path(req, "id")))
		// the reply is read and run before this drain returns
		for _ in 0 ..< 1000 {
			core.inbox_drain()
			left := false
			for _, p in pending do if p.tab_id == fast_tab do left = true
			if !left do break
			time.sleep(time.Millisecond)
		}
	}
	defer script_drain = core.inbox_drain
	// only what this test changes (last_finished: the finished result it gets)
	was_finished := autotest.last_finished
	autotest.last_finished = ""
	defer {
		delete(autotest.last_finished)
		autotest.last_finished = was_finished
	}
	_, r, finished := script_command(core.App_Call{tab_id = fast_tab, method = strings.clone("game.get")}, {kind = .Script})
	testing.expect(t, r.ok && r.pending, "app_call is long-running")
	testing.expect(t, finished, "its finished result already came")
	testing.expect_value(t, core.json_path(autotest.last_finished, "data.x"), "7")
	core.result_free(r)
}

// A script waiting for a long-running command's finished result gives up with a TIMEOUT failure
// after script_finish_timeout, or after the command's own timeout_ms + 10 s when that is longer:
// a scene ends, it never hangs, and never gives up before the command's own timeout could fire.
@(test)
script_wait_for_a_finished_result_times_out :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	tab, c := sk_app_tab(t)
	defer tc_close(c)
	// only what this test changes
	was_active, was_started, was_next, was_failures, was_lines := core.autotest_active, autotest.started, autotest.next, autotest.failures, autotest.lines
	was_wait, was_until, was_deadline := autotest.wait_request, autotest.wait_until, autotest.wait_request_deadline
	was_timeout := script_finish_timeout
	defer {
		core.autotest_active, autotest.started, autotest.next, autotest.failures, autotest.lines = was_active, was_started, was_next, was_failures, was_lines
		autotest.wait_request, autotest.wait_until, autotest.wait_request_deadline = was_wait, was_until, was_deadline
		script_finish_timeout = was_timeout
	}
	script_finish_timeout = 50 * time.Millisecond
	run :: proc(lines: []string, ms: time.Duration) {
		core.autotest_active, autotest.started, autotest.next, autotest.failures = true, true, 0, 0
		autotest.wait_request, autotest.wait_until = 0, {}
		autotest.lines = lines
		autotest_step()
		start := time.tick_now()
		for autotest.failures == 0 && time.tick_since(start) < ms {
			core.inbox_drain()
			autotest_step()
			time.sleep(5 * time.Millisecond)
		}
	}
	// no timeout_ms of its own (app_call's default is 10 s): the script's ceiling
	run({fmt.tprintf(`command {{"type":"app_call","tab_id":%d,"method":"game.never"}}`, tab)}, 3 * time.Second)
	testing.expect_value(t, autotest.failures, 1)
	testing.expect_value(t, autotest.wait_request, 0)
	app_fail_pending(tab, "the test ended", "tab_gone")
	core.inbox_drain()
	// timeout_ms 600 s: the script still waits past its own 50 ms ceiling (until 610 s)
	run({fmt.tprintf(`command {{"type":"app_call","tab_id":%d,"method":"game.never","timeout_ms":600000}}`, tab)}, 150 * time.Millisecond)
	testing.expect_value(t, autotest.failures, 0)
	testing.expect(t, autotest.wait_request != 0, "still waiting for the call")
	d := time.tick_diff(time.tick_now(), autotest.wait_request_deadline)
	testing.expectf(t, d > 600 * time.Second && d <= 610 * time.Second, "deadline in %v", d)
	app_fail_pending(tab, "the test ended", "tab_gone")
	core.inbox_drain()
	testing.expect_value(t, autotest.wait_request, 0)
}

// ---- tokens.json (keep_sessions): tokens of processes kept by the holder survive a relaunch ----

@(private = "file")
sk_key :: proc(b: u8) -> (k: [32]u8) {
	for i in 0 ..< 32 do k[i] = b ~ u8(i * 7)
	return
}

// Quit and reopen as far as the control socket goes: every token in memory is gone.
@(private = "file")
sk_relaunch :: proc(t: ^testing.T) {
	rdir, _ := core.sock_runtime_dir(context.temp_allocator)
	core.socket_stop(proc() {core.inbox_drain()})
	testing.expect(t, core.socket_start(rdir), "socket_start again")
}

@(private = "file")
sk_file :: proc(path: string) -> string {
	data, err := os.read_entire_file(path, context.temp_allocator)
	return err == nil ? string(data) : ""
}

@(private = "file")
sk_hex :: proc(tok: string) -> string {
	h := core.token_hash(tok)
	return string(hex.encode(h[:], context.temp_allocator))
}

// keep_sessions off: binding and minting never write a file.
@(test)
socket_tokens_off_writes_nothing :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	tok := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator, single_use = true)
	core.socket_tokens_bind(101, 7, {kind = .Pi})
	c, r := tc_hello(tok)
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	tc_close(c)
	testing.expect(t, !os.exists(path), "no tokens.json while keep_sessions is off")
}

// A pi tab in the holder: its reconnect token works after a relaunch, for the adopted tab's new id.
// The file holds hashes only; a used env token stays used; the tab's end revokes everything.
@(test)
socket_tokens_pi_reconnect_across_relaunch :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	key := sk_key(3)
	loaded, why := core.socket_tokens_enable(path, key[:])
	testing.expect(t, !loaded && why == "missing", why)
	env := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator, single_use = true)
	ctl := core.socket_mint_token({kind = .Control, tab_id = 101}, context.temp_allocator, single_use = true) // Home's
	other := core.socket_mint_token({kind = .Panel, tab_id = 102}, context.temp_allocator, single_use = true) // not in the holder
	script := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	core.socket_tokens_bind(101, 7, {kind = .Pi})
	b, r := tc_hello(env)
	re := core.json_path(r, "result.data.reconnect_token")
	testing.expect_value(t, len(re), 64)
	tc_close(b)
	raw := sk_file(path)
	testing.expect(t, strings.has_prefix(raw, "deckhand-mac 1 tokens "), raw)
	for tok in ([]string{env, ctl, re, other, script}) do testing.expect(t, !strings.contains(raw, tok), "a token on disk")
	testing.expect(t, strings.contains(raw, sk_hex(re)) && strings.contains(raw, sk_hex(ctl)), raw)
	testing.expect(t, !strings.contains(raw, sk_hex(env)), "a used env token is not listed")
	testing.expect(t, !strings.contains(raw, sk_hex(other)) && !strings.contains(raw, sk_hex(script)), "only tabs in the holder")
	testing.expect(t, strings.contains(raw, `"term":7`), raw)

	sk_relaunch(t)
	x, rx := tc_hello(re)
	testing.expect_value(t, core.json_path(rx, "result.error"), "unknown token")
	tc_close(x)
	loaded, why = core.socket_tokens_enable(path, key[:])
	testing.expect(t, loaded, why)
	x, rx = tc_hello(re)
	testing.expect_value(t, core.json_path(rx, "result.error"), "unknown token") // not before its terminal is adopted
	tc_close(x)
	testing.expect(t, core.socket_tokens_adopt(7, 202), "adopted with saved state")
	testing.expect(t, !core.socket_tokens_adopt(8, 203), "nothing saved for term 8")
	c1, r1 := tc_hello(re)
	testing.expect_value(t, core.json_path(r1, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r1, "result.data.caller"), "panel")
	testing.expect_value(t, core.json_path(r1, "result.data.tab_id"), "202")
	testing.expect_value(t, core.json_path(r1, "result.data.reconnect_token"), "<missing>")
	c2, r2 := tc_hello(re) // still multi-use
	testing.expect_value(t, core.json_path(r2, "result.ok"), "true")
	u, ru := tc_hello(env)
	testing.expect_value(t, core.json_path(ru, "result.error"), "unknown token")
	tc_close(u)
	// Home's control token: still single-use, swapped on its first hello
	h1, rh := tc_hello(ctl)
	testing.expect_value(t, core.json_path(rh, "result.data.caller"), "control")
	testing.expect_value(t, core.json_path(rh, "result.data.tab_id"), "202")
	testing.expect_value(t, len(core.json_path(rh, "result.data.reconnect_token")), 64)
	h2, rh2 := tc_hello(ctl)
	testing.expect_value(t, core.json_path(rh2, "result.error"), "unknown token")
	for c in ([]^Tc{c1, c2, h1, h2}) do tc_close(c)
	// a second relaunch still knows it (the adopted entries were written under the same term)
	sk_relaunch(t)
	loaded, why = core.socket_tokens_enable(path, key[:])
	testing.expect(t, loaded, why)
	core.socket_tokens_adopt(7, 303)
	c3, r3 := tc_hello(re)
	testing.expect_value(t, core.json_path(r3, "result.data.tab_id"), "303")
	tc_close(c3)
	// the tab ends: revoked, and gone from the file
	core.socket_forget_tab(303)
	c4, r4 := tc_hello(re)
	testing.expect_value(t, core.json_path(r4, "result.error"), "unknown token")
	tc_close(c4)
	testing.expect(t, !strings.contains(sk_file(path), `"term":7`), sk_file(path))
	core.socket_tokens_disable(true)
	testing.expect(t, !os.exists(path), "disable(remove) deletes the file")
}

// A file that does not verify (edited, another holder's key, the wrong kind, out of shape) loads
// nothing: the old tokens are unknown, and the file is rewritten.
@(test)
socket_tokens_fail_closed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	key, other := sk_key(3), sk_key(4)
	setup :: proc(t: ^testing.T, path: string, key: []u8) -> string {
		core.socket_tokens_enable(path, key)
		re := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator)
		core.socket_tokens_bind(101, 7, {kind = .Claude})
		return re
	}
	expect_refused :: proc(t: ^testing.T, path: string, key: []u8, tok: string, want: string, loc := #caller_location) {
		// a relaunch, for tab 101's token (cheaper than restarting the socket: keeps this < 1 s)
		core.socket_tokens_disable(false)
		core.socket_forget_tab(101)
		loaded, why := core.socket_tokens_enable(path, key)
		testing.expectf(t, !loaded && strings.contains(why, want), "loaded %v: %s", loaded, why, loc = loc)
		testing.expect(t, !core.socket_tokens_adopt(7, 202), "nothing to adopt", loc = loc)
		c, r := tc_hello(tok)
		testing.expect_value(t, core.json_path(r, "result.error"), "unknown token", loc = loc)
		tc_close(c)
		core.socket_forget_tab(202)
		if want != "too large" {
			_, rok, _ := core.macfile_read(path, core.TOKENS_KIND, key, context.temp_allocator)
			testing.expect(t, rok, "rewritten with the new key", loc = loc)
		}
	}
	// one byte of the body changed
	tok := setup(t, path, key[:])
	raw := sk_file(path)
	i := strings.index(raw, `"caller":"panel"`)
	_ = os.write_entire_file(path, transmute([]u8)strings.concatenate({raw[:i], `"caller":"pane1"`, raw[i + len(`"caller":"panel"`):]}, context.temp_allocator))
	expect_refused(t, path, key[:], tok, "bad MAC")
	// another holder (it restarted: a new key)
	tok = setup(t, path, key[:])
	expect_refused(t, path, other[:], tok, "bad MAC")
	// a handover file put in its place
	tok = setup(t, path, key[:])
	body, _, _ := core.macfile_read(path, core.TOKENS_KIND, key[:], context.temp_allocator)
	core.macfile_write(path, "handover", body, key[:])
	expect_refused(t, path, key[:], tok, "not tokens")
	// MAC'd but out of shape: too deep, a zero term, pid 1, an unknown caller, unknown version
	for bad in ([]string {
		strings.concatenate({`{"v":1,"terms":`, strings.repeat("[", core.JSON_MAX_DEPTH + 2, context.temp_allocator), strings.repeat("]", core.JSON_MAX_DEPTH + 2, context.temp_allocator), "}"}, context.temp_allocator),
		`{"v":1,"terms":[{"term":0,"kind":"shell","tokens":[]}]}`,
		`{"v":1,"terms":[{"term":4294967296,"kind":"shell","tokens":[]}]}`,
		`{"v":1,"terms":[{"term":7,"kind":"claude","claude_root":1,"tokens":[]}]}`,
		fmt.tprintf(`{{"v":1,"terms":[{{"term":7,"kind":"pi","tokens":[{{"sha256":"%s","caller":"ui","claude":false,"single_use":false}}]}}]}}`, sk_hex(tok)),
		`{"v":1,"terms":[{"term":7,"kind":"app","tokens":[]}]}`, // an unknown kind
		`{"v":2,"terms":[]}`,
		"{\"v\":1,\"terms\":[],\"x\":\"\xff\xfe\"}", // invalid UTF-8: json.parse would trap
	}) {
		tok = setup(t, path, key[:])
		core.macfile_write(path, core.TOKENS_KIND, bad, key[:])
		expect_refused(t, path, key[:], tok, "")
	}
	// too large
	tok = setup(t, path, key[:])
	was := core.macfile_max
	core.macfile_max = 16
	expect_refused(t, path, key[:], tok, "too large")
	core.macfile_max = was
}

// A Claude token kept across a relaunch keeps its rule: hellos only from the tab's own processes
// (its saved root pid, now the adopted tab's).
@(test)
socket_tokens_claude_keeps_ancestry :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	key := sk_key(5)
	core.socket_tokens_enable(path, key[:])
	tok := core.socket_mint_token({kind = .Panel, tab_id = 301, claude = true}, context.temp_allocator)
	core.socket_claude_pid(301, i32(os.get_pid()))
	core.socket_tokens_bind(301, 9, {kind = .Claude})
	other := core.socket_mint_token({kind = .Panel, tab_id = 302, claude = true}, context.temp_allocator)
	core.socket_claude_pid(302, 99_999_999) // nothing of ours
	core.socket_tokens_bind(302, 10, {kind = .Claude})
	sk_relaunch(t)
	loaded, why := core.socket_tokens_enable(path, key[:])
	testing.expect(t, loaded, why)
	core.socket_tokens_adopt(9, 401)
	core.socket_tokens_adopt(10, 402)
	c, r := tc_hello(tok)
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r, "result.data.caller"), "claude")
	testing.expect_value(t, core.json_path(r, "result.data.tab_id"), "401")
	c2, r2 := tc_hello(tok) // multi-use, as before
	testing.expect_value(t, core.json_path(r2, "result.ok"), "true")
	x, rx := tc_hello(other)
	testing.expect_value(t, core.json_path(rx, "result.error"), "this token works only from its Claude tab's own processes")
	for k in ([]^Tc{c, c2, x}) do tc_close(k)
	raw := sk_file(path)
	testing.expect(t, strings.contains(raw, fmt.tprintf(`"claude_root":%d`, os.get_pid())), raw)
}

// What each held terminal was started as (the tab kind, its optional pi extensions) is kept in
// the MAC'd tokens.json, so an adopt can refuse a workspace.json that maps a terminal to another
// kind of tab.
@(test)
socket_tokens_start_kept :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	key := sk_key(6)
	core.socket_tokens_enable(path, key[:])
	core.socket_tokens_bind(101, 7, {kind = .Pi, extras = 5, integration = 0xfedcba9876543210})
	core.socket_tokens_bind(102, 8, {kind = .Shell})
	core.socket_tokens_bind(103, 9, {kind = .Claude})
	sk_relaunch(t)
	loaded, why := core.socket_tokens_enable(path, key[:])
	testing.expect(t, loaded, why)
	s7, f7 := core.socket_tokens_start_of(7)
	testing.expect(t, f7 && s7 == core.Held_Start{kind = .Pi, extras = 5, integration = 0xfedcba9876543210}, fmt.tprint(s7))
	s8, _ := core.socket_tokens_start_of(8)
	testing.expect_value(t, s8.kind, core.Held_Kind.Shell)
	s9, _ := core.socket_tokens_start_of(9)
	testing.expect_value(t, s9.kind, core.Held_Kind.Claude)
	_, f10 := core.socket_tokens_start_of(10)
	testing.expect(t, !f10, "nothing for term 10")
	core.socket_tokens_adopt(7, 202)
	s7, f7 = core.socket_tokens_start_of(7)
	testing.expect(t, f7 && s7.kind == .Pi && s7.extras == 5 && s7.integration == 0xfedcba9876543210, "kept once adopted")
	// a term listed without a kind is out of shape: the whole file is refused
	core.macfile_write(path, core.TOKENS_KIND, `{"v":1,"terms":[{"term":7,"tokens":[]}]}`, key[:])
	core.socket_tokens_disable(false)
	loaded, why = core.socket_tokens_enable(path, key[:])
	testing.expect(t, !loaded, "no kind: refused")
}

// At adopt, entries for terminals the holder no longer lists are dropped (a later terminal with
// the same id must not get them).
@(test)
socket_tokens_prune_gone :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	path := fmt.tprintf("%s/tokens.json", dir)
	key := sk_key(7)
	core.socket_tokens_enable(path, key[:])
	gone := core.socket_mint_token({kind = .Panel, tab_id = 102}, context.temp_allocator)
	core.socket_tokens_bind(101, 7, {kind = .Shell})
	core.socket_tokens_bind(102, 8, {kind = .Pi})
	sk_relaunch(t)
	core.socket_tokens_enable(path, key[:])
	core.socket_tokens_prune({7})
	_, f8 := core.socket_tokens_start_of(8)
	testing.expect(t, !f8, "term 8 is gone")
	testing.expect(t, !core.socket_tokens_adopt(8, 300), "nothing left for a new term 8")
	c, r := tc_hello(gone)
	testing.expect_value(t, core.json_path(r, "result.error"), "unknown token")
	tc_close(c)
	testing.expect(t, !strings.contains(sk_file(path), `"term":8`), sk_file(path))
	_, f7 := core.socket_tokens_start_of(7)
	testing.expect(t, f7, "term 7 is kept")
}

// tokens.json is written (fsync'd) without holding srv.mu: a slow disk must not stall every
// thread that needs the socket's state (the main thread included) on each mint or hello.
@(test)
socket_tokens_write_unlocked :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	@(static) calls, locked: int
	calls, locked = 0, 0
	core.tokens_write_probe = proc() {
		calls += 1
		if !core.socket_mu_free() do locked += 1
	}
	defer core.tokens_write_probe = nil
	key := sk_key(8)
	core.socket_tokens_enable(fmt.tprintf("%s/tokens.json", dir), key[:])
	env := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator, single_use = true)
	core.socket_tokens_bind(101, 7, {kind = .Pi})
	c, r := tc_hello(env) // swaps it for a reconnect token: a write from the connection's thread
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	tc_close(c)
	core.socket_claude_pid(101, 4242)
	core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator)
	core.socket_forget_tab(101)
	testing.expect(t, calls >= 5, fmt.tprint(calls))
	testing.expect_value(t, locked, 0)
}

// Settings › Copy a control token (the one way a release build mints one, test_hooks.odin): this
// Mac's user's only (a hub's, queued and run once this window is back, puts nothing on its
// clipboard); the exports land on the clipboard, the token in no result; it says hello as control.
@(test)
socket_copy_control_token :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	sk_start(t)
	defer sk_stop()
	@(static) clip: string
	clip = ""
	win_os.set_clipboard = proc(s: string) {clip = strings.clone(s, runtime.heap_allocator())}
	for k in ([]core.Caller_Kind{.Control, .Script, .Panel}) {
		r := core.run_command(core.Copy_Control_Token{}, {kind = k})
		testing.expectf(t, !r.ok, "%v may not mint a control token", k)
	}
	for c in ([]core.Caller{{kind = .UI, hub = true}, {kind = .UI, web = true}}) {
		r := core.run_command(core.Copy_Control_Token{}, c)
		testing.expectf(t, !r.ok && r.error == "not allowed for this caller", "%v: %v", c, r)
	}
	testing.expect_value(t, clip, "")
	r := core.run_command(core.Copy_Control_Token{}, sk_ui)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, r.data, "")
	testing.expect(t, strings.has_prefix(clip, fmt.tprintf("export DECKHAND_SOCKET='%s' DECKHAND_TOKEN='", core.socket_path())), clip)
	_, _, rest := strings.partition(clip, "DECKHAND_TOKEN='")
	tok, _, _ := strings.partition(rest, "'")
	testing.expect_value(t, len(tok), 64)
	testing.expect(t, !strings.contains(core.command_json(core.Copy_Control_Token{}), tok), "never in the log")
	c, hr := tc_hello(tok)
	testing.expect_value(t, core.json_path(hr, "result.data.caller"), "control")
	tc_close(c)
	// with the app's pasteboard: marked concealed and transient (clipboard managers skip it), and
	// cleared after CONTROL_TOKEN_CLIP_TTL if it still holds the token (its change count)
	@(static) secret: string
	@(static) cleared: [dynamic]int
	secret = ""
	clear(&cleared)
	win_os.set_clipboard_secret = proc(s: string) -> int {secret = strings.clone(s, runtime.heap_allocator()); return 41}
	win_os.clear_clipboard_if = proc(count: int) {append(&cleared, count)}
	defer win_os.set_clipboard_secret, win_os.clear_clipboard_if = nil, nil
	clip = ""
	testing.expect(t, core.run_command(core.Copy_Control_Token{}, sk_ui).ok)
	testing.expect(t, strings.contains(secret, "DECKHAND_TOKEN='"), secret)
	testing.expect_value(t, clip, "") // not through the plain copy
	core.control_token_clip_tick()
	testing.expect_value(t, len(cleared), 0) // not before the deadline
	core.control_token_clip.deadline = time.tick_now()
	core.control_token_clip_tick()
	core.control_token_clip_tick()
	testing.expect(t, len(cleared) == 1 && cleared[0] == 41, fmt.tprint(cleared[:]))
}

// Rename a pi session (pi_rename): Deckhand never writes pi's session file; it asks the running
// pi, through the tab's bridge (pi.name), to name it (pi's own setSessionName, as /name does). Only
// an open session of this Mac whose pi runs and reported; the name is one line, at most 80.
@(test)
socket_bridge_pi_rename :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	_, pitab, env_tok := sk_pi_tab(t, dir)
	testing.expect(t, !core.pi_rename_offered("abc-2"), "no bridge yet: not offered")
	bridge, _ := tc_hello(env_tok)
	tc_req(bridge, "s", `{"id":"s","v":1,"type":"pi.session","pi_session_id":"abc-2","session_file":"/x/abc-2.jsonl","cwd":"/tmp"}`)
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":[]}`)
	testing.expect(t, core.pi_rename_offered("abc-2"), "offered once its bridge reported")
	testing.expect(t, !core.pi_rename_offered("nope"), "not another session")
	// the row's menu has the button (Rename…: its field, Enter sends pi_rename)
	rename_item :: proc() -> bool {
		menu.target = Menu_Session{pi_session_id = "abc-2", project_id = state.selected_project}
		defer menu.target = nil
		for it in menu_items() do if it.rename do return true
		return false
	}
	testing.expect(t, rename_item(), "the row's menu offers Rename…")
	ctl, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	tc_send(ctl, `{"id":"r1","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-2","name":"  Fix the build  "}}`)
	req := tc_recv(bridge)
	testing.expect_value(t, core.json_path(req, "type"), "pi.name")
	testing.expect_value(t, core.json_path(req, "name"), "Fix the build")
	reply := tc_recv(ctl)
	testing.expect_value(t, core.json_path(reply, "result.pending"), "true")
	tc_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}`, core.json_path(req, "id")))
	fin := tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "event"), "finished")
	testing.expect_value(t, core.json_path(fin, "result.ok"), "true")
	// pi's refusal reaches the caller
	tc_send(ctl, `{"id":"r2","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-2","name":"x"}}`)
	req = tc_recv(bridge)
	tc_recv(ctl)
	tc_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":false,"error":"pi is busy"}}}}`, core.json_path(req, "id")))
	testing.expect_value(t, core.json_path(tc_recv(ctl), "result.error"), "pi is busy")
	// refused before anything goes to pi
	refused :: proc(t: ^testing.T, ctl: ^Tc, cmd, want: string) {
		testing.expect_value(t, core.json_path(tc_cmd(ctl, cmd), "result.error"), want)
	}
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":false,"blockers":[]}`)
	refused(t, ctl, `{"type":"pi_rename","pi_session_id":"abc-2","name":"x"}`, "pi is busy: rename it once it is idle")
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":["shell sh1"]}`)
	refused(t, ctl, `{"type":"pi_rename","pi_session_id":"abc-2","name":"x"}`, "pi is busy: rename it once it is idle")
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":[]}`)
	refused(t, ctl, `{"type":"pi_rename","pi_session_id":"abc-2","name":"a\nb"}`, "the name must be one line, without control characters")
	refused(t, ctl, fmt.tprintf(`{{"type":"pi_rename","pi_session_id":"abc-2","name":"%s"}}`, strings.repeat("n", 81, context.temp_allocator)), "the name is too long (at most 80 characters)")
	refused(t, ctl, `{"type":"pi_rename","pi_session_id":"other","name":"x"}`, "this pi session is not open in a running pi tab here: open it, then rename it (or type /name in pi)")
	_, pt, _ := core.find_tab(pitab)
	testing.expect(t, pt != nil)
	// its process gone: not offered, refused
	core.run_command(core.Tab_Exited{tab_id = pitab})
	testing.expect(t, !core.pi_rename_offered("abc-2"), "not while pi is not running")
	testing.expect(t, !rename_item(), "nor its menu")
	refused(t, ctl, `{"type":"pi_rename","pi_session_id":"abc-2","name":"x"}`, "this pi session is not open in a running pi tab here: open it, then rename it (or type /name in pi)")
	tc_close(bridge)
	tc_close(ctl)
}

// Issue #321: renaming a pi session immediately updates the displayed title in state
// (listed sessions, open session, title cache, and session-titles.tsv) on Bridge_Done
// without waiting for a background rescan or blocking the main thread on large .jsonl files.
@(test)
socket_bridge_pi_rename_updates_title_immediately :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	old_home := os.get_env("HOME", runtime.heap_allocator())
	defer {
		os.set_env("HOME", old_home)
		delete(old_home, runtime.heap_allocator())
	}
	os.set_env("HOME", dir)
	core.titles_clear()
	defer core.titles_clear()
	core.titles_load(dir)

	// Create a large (> TITLE_INLINE = 1 MiB) .jsonl session file with an initial name.
	sess_path := fmt.tprintf("%s/2026-10-30T10-00-00-000Z_abc-big.jsonl", dir)
	{
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"abc-big","cwd":"%s"}}` + "\n", dir)
		pad := strings.repeat("x", 1000, context.temp_allocator)
		for _ in 0 ..< 1100 {
			fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":"%s"}}}}` + "\n", pad)
		}
		strings.write_string(&b, `{"type":"session_info","id":"s1","name":"Old title"}` + "\n")
		_ = os.write_entire_file(sess_path, transmute([]u8)strings.to_string(b))
	}

	// Prime the title cache (simulating a previously scanned large session).
	fi, fi_err := os.stat(sess_path, context.temp_allocator)
	testing.expect(t, fi_err == nil, "stat session file")
	_ = core.title_of(sess_path, fi.size, fi.modification_time, allocator = context.temp_allocator)
	for core.titles_busy() do time.sleep(time.Millisecond)
	core.titles_tick()
	testing.expect_value(t, core.title_cached(sess_path, context.temp_allocator), "Old title")

	sess_id, _, env_tok := sk_pi_tab(t, dir)
	bridge, _ := tc_hello(env_tok)
	defer tc_close(bridge)
	tc_req(bridge, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"pi.session","pi_session_id":"abc-big","session_file":"%s","cwd":"%s"}}`, sess_path, dir))
	tc_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":[]}`)
	for core.titles_busy() do time.sleep(time.Millisecond)
	core.titles_tick()

	// Verify state.sessions (left-hand tree view) has our session with the old title.
	testing.expect_value(t, len(state.sessions), 1)
	testing.expect_value(t, state.sessions[0].id, "abc-big")
	testing.expect_value(t, state.sessions[0].title, "Old title")
	os_sess := core.find_session(sess_id)
	testing.expect(t, os_sess != nil, "open session exists")
	testing.expect_value(t, core.open_session_title(os_sess), "Old title")

	ctl, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(ctl)

	ver_before := state.version
	bytes_before := core.title_bytes_read

	// Rename the session through pi_rename.
	tc_send(ctl, `{"id":"r1","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-big","name":"  New shiny title  "}}`)
	req := tc_recv(bridge)
	testing.expect_value(t, core.json_path(req, "type"), "pi.name")
	testing.expect_value(t, core.json_path(req, "name"), "New shiny title")
	reply := tc_recv(ctl)
	testing.expect_value(t, core.json_path(reply, "result.pending"), "true")

	// Simulate pi's setSessionName appending the session_info entry to the .jsonl file, then answering ok.
	if f, oerr := os.open(sess_path, {.Write, .Append}); oerr == nil {
		os.write_string(f, `{"type":"session_info","id":"s2","name":"New shiny title"}` + "\n")
		os.close(f)
	}
	tc_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}`, core.json_path(req, "id")))
	fin := tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "event"), "finished")
	testing.expect_value(t, core.json_path(fin, "result.ok"), "true")

	// Immediately after Bridge_Done (no Rescan, no background refresh):
	testing.expect_value(t, state.sessions[0].title, "New shiny title")
	testing.expect_value(t, core.open_session_title(os_sess), "New shiny title")
	testing.expect_value(t, core.title_cached(sess_path, context.temp_allocator), "New shiny title")
	testing.expect(t, state.version > ver_before, "state.version bumped for UI/web delta")
	testing.expect_value(t, core.title_bytes_read, bytes_before) // 0 bytes read on main thread

	// session-titles.tsv on disk is updated immediately too.
	tsv, tsv_err := os.read_entire_file(fmt.tprintf("%s/session-titles.tsv", dir), context.temp_allocator)
	testing.expect(t, tsv_err == nil, "session-titles.tsv written")
	testing.expect(t, strings.contains(string(tsv), "New shiny title"), "session-titles.tsv has new title")

	// A failed rename must NOT overwrite the displayed or cached title.
	tc_send(ctl, `{"id":"r2","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-big","name":"Should not apply"}}`)
	req = tc_recv(bridge)
	_ = tc_recv(ctl)
	tc_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":false,"error":"pi is busy"}}}}`, core.json_path(req, "id")))
	fin = tc_recv(ctl)
	testing.expect_value(t, core.json_path(fin, "result.ok"), "false")
	testing.expect_value(t, state.sessions[0].title, "New shiny title")
	testing.expect_value(t, core.open_session_title(os_sess), "New shiny title")
	testing.expect_value(t, core.title_cached(sess_path, context.temp_allocator), "New shiny title")
}

@(test)
socket_subscribe_since_replay_and_missed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_ = sk_start(t)
	defer sk_stop()

	// Emit 5 events before any subscriber connects.
	for i in 1 ..= 5 {
		core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working", reason = fmt.tprintf("r%d", i)})
	}
	testing.expect_value(t, core.event_current_seq(), u64(5))

	// 1. Exact catch-up: subscribe with since=2 replays seq 3, 4, 5, then live seq 6 with no gap/dup.
	c1, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c1)
	rep1 := tc_req(c1, "s1", `{"id":"s1","v":1,"type":"subscribe","since":2}`)
	testing.expect_value(t, core.json_path(rep1, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rep1, "result.data.seq"), "5")

	for want in 3 ..= 5 {
		ev := tc_recv(c1)
		testing.expect_value(t, core.json_path(ev, "event"), "tab.status_changed")
		testing.expect_value(t, core.json_path(ev, "seq"), fmt.tprintf("%d", want))
	}
	// Live emit after replay: seq 6 arrives next, no gap or duplicate.
	core.emit_event(core.Turn_Finished_Event{session_id = 10, tab_id = 11, harness = "pi", status = "idle"})
	live6 := tc_recv(c1)
	testing.expect_value(t, core.json_path(live6, "event"), "turn.finished")
	testing.expect_value(t, core.json_path(live6, "seq"), "6")

	// 2. since == current_seq (6): replays nothing, receives only live seq 7.
	c2, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c2)
	rep2 := tc_req(c2, "s2", `{"id":"s2","v":1,"type":"subscribe","since":6}`)
	testing.expect_value(t, core.json_path(rep2, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rep2, "result.data.seq"), "6")
	testing.expect_value(t, tc_recv(c2, 60), "") // nothing replayed
	core.emit_event(core.Prompt_Submitted_Event{session_id = 10, tab_id = 11, harness = "pi", title = "hello"})
	live7 := tc_recv(c2)
	testing.expect_value(t, core.json_path(live7, "event"), "prompt.submitted")
	testing.expect_value(t, core.json_path(live7, "seq"), "7")

	// 3. Ring wrap-around: cap = 4, emit 10 fresh events -> ring holds 7..10, since=2 gets missed{3..6} + 7..10 + live 11.
	core.events_reset()
	core.event_ring_cap = 4
	for i in 1 ..= 10 {
		core.emit_event(core.Tab_Status_Event{session_id = 20, tab_id = 21, harness = "claude", from = "idle", to = "working", reason = fmt.tprintf("w%d", i)})
	}
	c3, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c3)
	rep3 := tc_req(c3, "s3", `{"id":"s3","v":1,"type":"subscribe","since":2}`)
	testing.expect_value(t, core.json_path(rep3, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rep3, "result.data.seq"), "10")

	missed := tc_recv(c3)
	testing.expect_value(t, core.json_path(missed, "event"), "missed")
	testing.expect_value(t, core.json_path(missed, "from"), "3")
	testing.expect_value(t, core.json_path(missed, "to"), "6")
	for want in 7 ..= 10 {
		ev := tc_recv(c3)
		testing.expect_value(t, core.json_path(ev, "event"), "tab.status_changed")
		testing.expect_value(t, core.json_path(ev, "seq"), fmt.tprintf("%d", want))
	}
	core.emit_event(core.Session_Opened_Event{session_id = 20, project_id = 1, harness = "claude", is_chat = false})
	live11 := tc_recv(c3)
	testing.expect_value(t, core.json_path(live11, "event"), "session.opened")
	testing.expect_value(t, core.json_path(live11, "seq"), "11")
}

@(test)
socket_subscribe_since_visibility_filters_and_privacy :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_ = sk_start(t)
	defer sk_stop()

	// Set up two open sessions in State so tab->session mappings are known.
	s1 := core.Open_Session{id = 100}
	append(&s1.tabs, core.Tab{id = 101, kind = core.Pi_Tab{}}, core.Tab{id = 102, kind = core.Shell_Tab{}})
	s2 := core.Open_Session{id = 200}
	append(&s2.tabs, core.Tab{id = 201, kind = core.Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, s1, s2)

	// Emit events across S1, S2, and a private Finished_Event.
	// seq 1: S1 tab 101
	core.emit_event(core.Tab_Status_Event{session_id = 100, tab_id = 101, harness = "pi", from = "idle", to = "working"})
	// seq 2: S1 tab 102 (sibling tab in S1)
	core.emit_event(core.Tab_Exited_Event{session_id = 100, tab_id = 102, kind = "shell", has_exit_code = true, exit_code = 0})
	// seq 3: private Finished_Event with secret page content
	core.emit_event(core.Finished_Event{request_id = 999, result = {ok = true, data = `{"text":"SUPER_SECRET_PAGE_CONTENT"}`}, private = true})
	// seq 4: S2 tab 201
	core.emit_event(core.Turn_Finished_Event{session_id = 200, tab_id = 201, harness = "claude", status = "idle", question = true})
	// seq 5: S2 session closed
	core.emit_event(core.Session_Closed_Event{session_id = 200, project_id = 1, harness = "claude", is_chat = false, reason = "user"})

	// 1. Tab-bound caller (tab 101 in S1) subscribing with since=1 (and live):
	//    MUST NOT see S1's events (seq 2) or private Finished_Event (seq 3); MUST see S2's (seq 4, 5).
	bound, _ := tc_hello(core.socket_mint_token({kind = .Control, tab_id = 101}))
	defer tc_close(bound)
	testing.expect_value(t, core.json_path(tc_req(bound, "sb", `{"id":"sb","v":1,"type":"subscribe","since":1}`), "result.ok"), "true")
	e4 := tc_recv(bound)
	testing.expect_value(t, core.json_path(e4, "seq"), "4")
	testing.expect_value(t, core.json_path(e4, "event"), "turn.finished")
	e5 := tc_recv(bound)
	testing.expect_value(t, core.json_path(e5, "seq"), "5")
	testing.expect_value(t, core.json_path(e5, "event"), "session.closed")
	testing.expect_value(t, tc_recv(bound, 60), "")

	// Live: S1 event is still blocked for bound, S2 event arrives.
	core.emit_event(core.Prompt_Submitted_Event{session_id = 100, tab_id = 101, harness = "pi", title = "own prompt"})
	core.emit_event(core.Prompt_Submitted_Event{session_id = 200, tab_id = 201, harness = "claude", title = "other prompt"})
	live_other := tc_recv(bound)
	testing.expect_value(t, core.json_path(live_other, "seq"), "7")
	testing.expect_value(t, core.json_path(live_other, "tab_id"), "201")

	// 2. Unbound caller subscribing with since=1 must NEVER see private Finished_Event's page content.
	unb, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(unb)
	testing.expect_value(t, core.json_path(tc_req(unb, "su", `{"id":"su","v":1,"type":"subscribe","since":1}`), "result.ok"), "true")
	got_seqs := make([dynamic]string, context.temp_allocator)
	for _ in 0 ..< 5 {
		l := tc_recv(unb, 200)
		if l == "" do break
		testing.expect(t, !strings.contains(l, "SUPER_SECRET_PAGE_CONTENT"), "private page content must never leak via replay")
		append(&got_seqs, core.json_path(l, "seq"))
	}
	// seq 2, 4, 5, 6, 7 (seq 3 was private and skipped).
	testing.expect_value(t, len(got_seqs), 5)
	if len(got_seqs) == 5 {
		testing.expect_value(t, got_seqs[0], "2")
		testing.expect_value(t, got_seqs[1], "4")
		testing.expect_value(t, got_seqs[2], "5")
		testing.expect_value(t, got_seqs[3], "6")
		testing.expect_value(t, got_seqs[4], "7")
	}

	// 3. Session filter & tab_id filter on subscribe with since=1.
	by_tab, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(by_tab)
	testing.expect_value(t, core.json_path(tc_req(by_tab, "st", `{"id":"st","v":1,"type":"subscribe","tab_id":201,"since":1}`), "result.ok"), "true")
	// Only tab 201 events: seq 4 and seq 7 (not seq 5 which has tab_id 0).
	testing.expect_value(t, core.json_path(tc_recv(by_tab), "seq"), "4")
	testing.expect_value(t, core.json_path(tc_recv(by_tab), "seq"), "7")
	testing.expect_value(t, tc_recv(by_tab, 60), "")

	by_sess, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(by_sess)
	testing.expect_value(t, core.json_path(tc_req(by_sess, "ss", `{"id":"ss","v":1,"type":"subscribe","session":200,"since":1}`), "result.ok"), "true")
	// All S2 events: seq 4, 5, 7.
	testing.expect_value(t, core.json_path(tc_recv(by_sess), "seq"), "4")
	testing.expect_value(t, core.json_path(tc_recv(by_sess), "seq"), "5")
	testing.expect_value(t, core.json_path(tc_recv(by_sess), "seq"), "7")
	testing.expect_value(t, tc_recv(by_sess, 60), "")
}

@(test)
socket_subscribe_since_zero_restart_and_byte_cap :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_ = sk_start(t)
	defer sk_stop()

	// 1. since > cur when cur == 0 (fresh core after restart, no events yet): emits missed{1..1}.
	c_empty, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c_empty)
	rep0 := tc_req(c_empty, "r0", `{"id":"r0","v":1,"type":"subscribe","since":500}`)
	testing.expect_value(t, core.json_path(rep0, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rep0, "result.data.seq"), "0")
	m0 := tc_recv(c_empty)
	testing.expect_value(t, core.json_path(m0, "event"), "missed")
	testing.expect_value(t, core.json_path(m0, "from"), "1")
	testing.expect_value(t, core.json_path(m0, "to"), "1")

	// Emit 3 events (seq 1, 2, 3).
	for i in 1 ..= 3 {
		core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working", reason = fmt.tprintf("z%d", i)})
	}

	// 2. Omitted since: live-only (replays nothing).
	c_live, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c_live)
	testing.expect_value(t, core.json_path(tc_req(c_live, "sl", `{"id":"sl","v":1,"type":"subscribe"}`), "result.ok"), "true")
	testing.expect_value(t, tc_recv(c_live, 60), "")

	// 3. Explicit since: 0 replays from seq 1 (including seq 1!).
	c_zero, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c_zero)
	testing.expect_value(t, core.json_path(tc_req(c_zero, "sz", `{"id":"sz","v":1,"type":"subscribe","since":0}`), "result.ok"), "true")
	for want in 1 ..= 3 {
		ev := tc_recv(c_zero)
		testing.expect_value(t, core.json_path(ev, "event"), "tab.status_changed")
		testing.expect_value(t, core.json_path(ev, "seq"), fmt.tprintf("%d", want))
	}
	testing.expect_value(t, tc_recv(c_zero, 60), "")

	// 4. since > cur when cur == 3 (core restarted): emits missed{1..3} then replays 1, 2, 3!
	c_restart, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c_restart)
	rep_r := tc_req(c_restart, "sr", `{"id":"sr","v":1,"type":"subscribe","since":500}`)
	testing.expect_value(t, core.json_path(rep_r, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rep_r, "result.data.seq"), "3")
	mr := tc_recv(c_restart)
	testing.expect_value(t, core.json_path(mr, "event"), "missed")
	testing.expect_value(t, core.json_path(mr, "from"), "1")
	testing.expect_value(t, core.json_path(mr, "to"), "3")
	for want in 1 ..= 3 {
		ev := tc_recv(c_restart)
		testing.expect_value(t, core.json_path(ev, "event"), "tab.status_changed")
		testing.expect_value(t, core.json_path(ev, "seq"), fmt.tprintf("%d", want))
	}

	// 5. Byte-cap eviction: lower event_ring_max_bytes so only ~2 events fit, emit 5 events,
	//    subscribe with since: 0 -> gets missed{1..oldest-1} + newest events!
	core.events_reset()
	core.event_ring_cap = 1024
	core.event_ring_max_bytes = 380 // each Tab_Status_Event JSON line is ~150 bytes -> keeps at most 2
	for i in 1 ..= 5 {
		core.emit_event(core.Tab_Status_Event{session_id = 30, tab_id = 31, harness = "pi", from = "idle", to = "working", reason = fmt.tprintf("b%d", i)})
	}
	c_bytes, _ := tc_hello(core.socket_mint_token({kind = .Control}))
	defer tc_close(c_bytes)
	testing.expect_value(t, core.json_path(tc_req(c_bytes, "sb", `{"id":"sb","v":1,"type":"subscribe","since":0}`), "result.ok"), "true")
	mb := tc_recv(c_bytes)
	testing.expect_value(t, core.json_path(mb, "event"), "missed")
	testing.expect_value(t, core.json_path(mb, "from"), "1")
	// At least seq 1..3 evicted by byte cap; remaining events arrive in order through seq 5.
	testing.expect(t, core.json_path(mb, "to") != "0", "byte cap evicted oldest entries")
	last_seq := ""
	for _ in 0 ..< 5 {
		l := tc_recv(c_bytes, 100)
		if l == "" do break
		last_seq = core.json_path(l, "seq")
	}
	testing.expect_value(t, last_seq, "5")

	// 6. socket_stop preserves event_current_seq (does not reset seq back to 1 within the same run).
	seq_before_stop := core.event_current_seq()
	testing.expect(t, seq_before_stop == 5, "seq is 5 before socket_stop")
	core.socket_stop(proc() {core.inbox_drain()})
	testing.expect_value(t, core.event_current_seq(), seq_before_stop)
	core.emit_event(core.Tab_Status_Event{session_id = 30, tab_id = 31, harness = "pi", from = "working", to = "idle"})
	testing.expect_value(t, core.event_current_seq(), seq_before_stop + 1)
}

// Per-mod token scope, dynamic cap updates, hard ceiling, and immediate revocation (#191 item 3).
@(test)
socket_mod_token_scope :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()
	sess, pitab, _ := sk_pi_tab(t, dir)
	_ = sess

	// Invalid mod_id is refused at mint time
	bad_tok, bad_ok := core.socket_mint_mod_token("Bad.Mod/Id", {.Read_State}, context.temp_allocator)
	testing.expect(t, !bad_ok && bad_tok == "")

	// Mint .Mod token with ONLY .Read_State
	tok, ok := core.socket_mint_mod_token("reader-mod", {.Read_State}, context.temp_allocator)
	testing.expect(t, ok && len(tok) == 64)

	c, rc := tc_hello(tok)
	defer tc_close(c)
	testing.expect_value(t, core.json_path(rc, "result.ok"), "true")
	testing.expect_value(t, core.json_path(rc, "result.data.caller"), "mod")
	testing.expect_value(t, core.json_path(rc, "result.data.mod_id"), "reader-mod")
	testing.expect(t, strings.contains(rc, `"read_state"`), "welcome capabilities include read_state")

	// Allowed with .Read_State: get_state, list_commands, describe("get_state")
	d := tc_cmd(c, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	d = tc_cmd(c, `{"type":"list_commands"}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	testing.expect(t, strings.contains(d, `"get_state"`) && !strings.contains(d, `"focus_tab"`) && !strings.contains(d, `"set_web_access"`), "list_commands scoped to Read_State")
	d = tc_cmd(c, `{"type":"describe","command":"get_state"}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	d = tc_cmd(c, `{"type":"describe","command":"focus_tab"}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "false")

	// Refused without caps or by hard ceiling
	for cmd in ([]string{
		fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, pitab),
		fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"hi"}}`, pitab),
		fmt.tprintf(`{{"type":"close_tab","tab_id":%d}}`, pitab),
		`{"type":"set_web_access","on":true}`,
		`{"type":"machine_add","target":"box"}`,
		`{"type":"copy_control_token"}`,
		`{"type":"mod.reader-mod.ping","args":{"secret":"nope"}}`,
	}) {
		d = tc_cmd(c, cmd)
		testing.expectf(t, core.json_path(d, "result.ok") == "false" && core.json_path(d, "result.error") == "not allowed for this caller", "expected refused for %s -> %s", cmd, d)
	}

	// Update caps live to ALL Mod_Caps: focus_tab and mod.reader-mod.ping work,
	// but hard-ceiling commands STILL fail!
	testing.expect(t, core.socket_update_mod_caps("reader-mod", core.MOD_CAPS_ALL))
	d = tc_cmd(c, fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, pitab))
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	d = tc_cmd(c, `{"type":"mod.reader-mod.ping","args":{"secret":"TOP_SECRET_VALUE"}}`)
	testing.expect_value(t, core.json_path(d, "result.ok"), "true")
	testing.expect(t, !strings.contains(d, "TOP_SECRET_VALUE"), "mod command reply never echoes secret args")
	for hard in ([]string{
		`{"type":"set_web_access","on":true}`,
		`{"type":"web_pair"}`,
		`{"type":"copy_control_token"}`,
		`{"type":"machine_add","target":"box"}`,
		`{"type":"panel.set","panel":"p","rows":[]}`,
		`{"type":"claude.session","session_id":"s"}`,
	}) {
		d = tc_cmd(c, hard)
		testing.expectf(t, core.json_path(d, "result.ok") == "false" && core.json_path(d, "result.error") == "not allowed for this caller", "hard ceiling failed for %s -> %s", hard, d)
	}

	// Revocation immediately closes active connection and rejects reuse
	core.socket_revoke_mod_token("reader-mod")
	// Active connection must see EOF / no reply
	got_after_revoke := tc_cmd(c, `{"type":"get_state"}`)
	testing.expect_value(t, got_after_revoke, "")
	// New hello with revoked token is refused
	c2, rc2 := tc_hello(tok)
	defer tc_close(c2)
	testing.expect_value(t, core.json_path(rc2, "result.ok"), "false")
	testing.expect_value(t, core.json_path(rc2, "result.error"), "unknown token")
}

// Fix 2: subscribe (including since replay) is gated on .Read_State for .Mod callers,
// and downgrading caps via socket_update_mod_caps immediately unsubscribes live connections.
@(test)
socket_mod_subscribe_gated :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_ = sk_start(t)
	defer sk_stop()
	core.events_reset()
	core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working", reason = "pre"})

	// 1. Display-only mod is refused subscribe (plain and with since: 0)
	disp_tok, ok1 := core.socket_mint_mod_token("disp-mod", {.Display}, context.temp_allocator)
	testing.expect(t, ok1)
	cd, _ := tc_hello(disp_tok)
	defer tc_close(cd)
	r1 := tc_req(cd, "s1", `{"id":"s1","v":1,"type":"subscribe"}`)
	testing.expect_value(t, core.json_path(r1, "result.ok"), "false")
	testing.expect_value(t, core.json_path(r1, "result.error"), "mod lacks read_state capability")
	r2 := tc_req(cd, "s2", `{"id":"s2","v":1,"type":"subscribe","since":0}`)
	testing.expect_value(t, core.json_path(r2, "result.ok"), "false")
	testing.expect_value(t, tc_recv(cd, 60), "") // no replayed events

	// 2. Read_State mod succeeds on subscribe with since: 0 and receives replay + live events
	rd_tok, ok2 := core.socket_mint_mod_token("sub-mod", {.Read_State, .Display}, context.temp_allocator)
	testing.expect(t, ok2)
	cr, _ := tc_hello(rd_tok)
	defer tc_close(cr)
	r3 := tc_req(cr, "s3", `{"id":"s3","v":1,"type":"subscribe","since":0}`)
	testing.expect_value(t, core.json_path(r3, "result.ok"), "true")
	ev_rep := tc_recv(cr)
	testing.expect_value(t, core.json_path(ev_rep, "event"), "tab.status_changed")

	// 3. Downgrading caps to {.Display} immediately unsubscribes the live connection
	testing.expect(t, core.socket_update_mod_caps("sub-mod", {.Display}))
	core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "working", to = "idle", reason = "after_downgrade"})
	testing.expect_value(t, tc_recv(cr, 80), "") // must NOT receive event after losing .Read_State
}

// Wave 3 (#191 item 4): hello `as_mod: true` monotonic downgrade for .Script/.Control/.Mod,
// and strict refusal for .Panel (so a tab token can never escape its own session into a tab_id==0 .Mod).
@(test)
socket_hello_as_mod_downgrade :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	dir := sk_start(t)
	defer sk_stop()

	// 1. .Script token with as_mod: true (default caps: display, read_state, focus)
	script_tok := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	c1 := tc_connect()
	defer tc_close(c1)
	r1 := tc_req(c1, "h1", fmt.tprintf(`{{"id":"h1","v":1,"type":"hello","token":"%s","as_mod":true}}`, script_tok))
	testing.expect_value(t, core.json_path(r1, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r1, "result.data.caller"), "mod")
	// Allowed under Read_State
	g1 := tc_cmd(c1, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g1, "result.ok"), "true")
	// Refused: .Run_Process not in default caps
	g2 := tc_cmd(c1, `{"type":"close_tab","tab_id":1}`)
	testing.expect_value(t, core.json_path(g2, "result.ok"), "false")
	testing.expect_value(t, core.json_path(g2, "result.error"), "not allowed for this caller")
	// Refused: hard ceiling (.User) even for .Script downgraded to .Mod
	g3 := tc_cmd(c1, `{"type":"set_web_access","on":true}`)
	testing.expect_value(t, core.json_path(g3, "result.ok"), "false")
	testing.expect_value(t, core.json_path(g3, "result.error"), "not allowed for this caller")

	// 2. .Control token with as_mod: true + explicit caps: ["display"]
	ctrl_tok := core.socket_mint_token({kind = .Control}, context.temp_allocator)
	c2 := tc_connect()
	defer tc_close(c2)
	r2 := tc_req(c2, "h2", fmt.tprintf(`{{"id":"h2","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["display"]}}`, ctrl_tok))
	testing.expect_value(t, core.json_path(r2, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r2, "result.data.caller"), "mod")
	// Refused: lacks read_state
	g4 := tc_cmd(c2, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g4, "result.ok"), "false")

	// 3. Unknown capability name is refused
	c3 := tc_connect()
	defer tc_close(c3)
	r3 := tc_req(c3, "h3", fmt.tprintf(`{{"id":"h3","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["bogus_cap"]}}`, script_tok))
	testing.expect_value(t, core.json_path(r3, "result.ok"), "false")
	testing.expect(t, strings.contains(core.json_path(r3, "result.error"), "unknown mod capability"), r3)

	// 4. .Panel token with as_mod: true is REFUSED
	panel_tok := core.socket_mint_token({kind = .Panel, tab_id = 42}, context.temp_allocator)
	c4 := tc_connect()
	defer tc_close(c4)
	r4 := tc_req(c4, "h4", fmt.tprintf(`{{"id":"h4","v":1,"type":"hello","token":"%s","as_mod":true}}`, panel_tok))
	testing.expect_value(t, core.json_path(r4, "result.ok"), "false")
	testing.expect_value(t, core.json_path(r4, "result.error"), "this token cannot downgrade to a mod caller")

	// 5. .Mod token with as_mod: true + caps can ONLY narrow (never widen) its caps
	mod_tok, mok := core.socket_mint_mod_token("narrow-mod", {.Read_State, .Display}, context.temp_allocator)
	testing.expect(t, mok)
	c5 := tc_connect()
	defer tc_close(c5)
	// Request display + run_process: intersection with {read_state, display} must yield ONLY {display}
	r5 := tc_req(c5, "h5", fmt.tprintf(`{{"id":"h5","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["display","run_process"]}}`, mod_tok))
	testing.expect_value(t, core.json_path(r5, "result.ok"), "true")
	// Neither get_state (read_state narrowed away) nor close_tab (run_process never held) is allowed!
	g5 := tc_cmd(c5, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g5, "result.ok"), "false")
	g6 := tc_cmd(c5, `{"type":"close_tab","tab_id":1}`)
	testing.expect_value(t, core.json_path(g6, "result.ok"), "false")
	// mod.narrow-mod.ping (Display) IS still allowed
	g7 := tc_cmd(c5, `{"type":"mod.narrow-mod.ping"}`)
	testing.expect_value(t, core.json_path(g7, "result.ok"), "true")

	// 6. Welcome carries mod_caps, and socket_update_mod_caps cannot widen past negotiated ceiling (Fixes 6 & 8a)
	testing.expect(t, strings.contains(r5, `"mod_caps":["display"]`), r5)
	testing.expect(t, core.socket_update_mod_caps("narrow-mod", core.MOD_CAPS_ALL))
	// Even after widening narrow-mod token to ALL, c5's negotiated ceiling was {display} -> get_state STILL fails!
	g8 := tc_cmd(c5, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g8, "result.ok"), "false")
	// And socket_update_mod_caps("do", MOD_CAPS_ALL) must NOT widen c2 (as_mod-derived control connection)
	_ = core.socket_update_mod_caps("do", core.MOD_CAPS_ALL)
	g9 := tc_cmd(c2, `{"type":"get_state"}`)
	testing.expect_value(t, core.json_path(g9, "result.ok"), "false")

	// 7. Control token with tab_id != 0 preserves tab_id and is disconnected by socket_forget_tab (Fix 7)
	tab_ctrl_tok := core.socket_mint_token({kind = .Control, tab_id = 777}, context.temp_allocator)
	c6 := tc_connect()
	defer tc_close(c6)
	r6 := tc_req(c6, "h6", fmt.tprintf(`{{"id":"h6","v":1,"type":"hello","token":"%s","as_mod":true}}`, tab_ctrl_tok))
	testing.expect_value(t, core.json_path(r6, "result.ok"), "true")
	testing.expect_value(t, core.json_path(r6, "result.data.caller"), "mod")
	testing.expect_value(t, core.json_path(r6, "result.data.tab_id"), "777")
	core.socket_forget_tab(777)
	testing.expect_value(t, tc_cmd(c6, `{"type":"get_state"}`), "")

	// 8. Parked confirmation from an as_mod-derived connection is rejected after connection closes (Fix 8b & R2 Fix 4/5)
	// Use close_session with ask: true so confirm_gate is always reached deterministically.
	sess_id, _, _ := sk_pi_tab(t, dir)
	c7 := tc_connect()
	r7 := tc_req(c7, "h7", fmt.tprintf(`{{"id":"h7","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["run_process"]}}`, ctrl_tok))
	testing.expect_value(t, core.json_path(r7, "result.ok"), "true")
	// Trigger close_session via c7 -> parked confirmation in state.pending_confirmations
	g_park := tc_cmd(c7, fmt.tprintf(`{{"type":"close_session","session":%d,"ask":true}}`, sess_id))
	testing.expect_value(t, core.json_path(g_park, "result.ok"), "false")
	testing.expect_value(t, core.json_path(g_park, "result.error"), "needs_confirmation")
	testing.expect(t, len(state.pending_confirmations) > 0, "confirmation must be parked")
	parked_tok := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)
	testing.expect(t, parked_tok != "", "parked confirmation token present")
	// Close c7 and wait for conn_finish to remove its conn_mod_live entry
	tc_close(c7)
	time.sleep(50 * time.Millisecond)
	core.inbox_drain()
	// UI confirming the stale parked token must now be refused
	cr := core.run_command(core.Close_Session{session = sess_id, confirm = parked_tok}, sk_ui)
	testing.expect(t, !cr.ok, "parked confirmation from closed as_mod connection must be refused")

	// R2 Fix 4: A fresh `do` connection can park a new confirmation (dead entry pruned, not poisoning dedupe/quota)
	c7b := tc_connect()
	defer tc_close(c7b)
	r7b := tc_req(c7b, "h7b", fmt.tprintf(`{{"id":"h7b","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["run_process"]}}`, ctrl_tok))
	testing.expect_value(t, core.json_path(r7b, "result.ok"), "true")
	g_park2 := tc_cmd(c7b, fmt.tprintf(`{{"type":"close_session","session":%d,"ask":true}}`, sess_id))
	testing.expect_value(t, core.json_path(g_park2, "result.ok"), "false")
	testing.expect_value(t, core.json_path(g_park2, "result.error"), "needs_confirmation")
	testing.expect(t, len(state.pending_confirmations) > 0, "fresh do run parked new confirmation")
	parked_tok2 := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)
	testing.expect(t, parked_tok2 != parked_tok, "fresh confirmation has a new token (not dead dedupe)")

	// 9. framed: true + as_mod: true is refused BEFORE framed window attach (Fix 9)
	c8 := tc_connect()
	defer tc_close(c8)
	r8 := tc_req(c8, "h8", fmt.tprintf(`{{"id":"h8","v":1,"type":"hello","token":"%s","framed":true,"as_mod":true}}`, script_tok))
	testing.expect_value(t, core.json_path(r8, "result.ok"), "false")
	testing.expect_value(t, core.json_path(r8, "result.error"), "framed window connections cannot use as_mod")
}

// mod.exec.done (mod_exec.odin): only the connection of the mod token that ran the exec hears it,
// subscribed or not (a mod without read_state, which may not subscribe); other mods (even
// subscribed, even holding exec), controls and replays never do. A script or control token's
// as_mod downgrade never carries exec.
@(test)
socket_mod_exec_done_only_to_its_token :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	_ = sk_start(t)
	defer sk_stop()
	core.events_reset()

	// the exec mod: exec only (no read_state), its token id chosen here
	exec_tok := core.socket_mint_token({kind = .Mod, mod_id = "exec-mod", mod_caps = {.Exec}, mod_token_id = 7001}, context.temp_allocator)
	ce, he := tc_hello(exec_tok)
	defer tc_close(ce)
	testing.expect_value(t, core.json_path(he, "result.ok"), "true")
	rs := tc_req(ce, "s0", `{"id":"s0","v":1,"type":"subscribe"}`)
	testing.expect_value(t, core.json_path(rs, "result.error"), "mod lacks read_state capability")
	// another mod with every capability (exec too), subscribed
	spy_tok := core.socket_mint_token({kind = .Mod, mod_id = "spy-mod", mod_caps = core.MOD_CAPS_ALL, mod_token_id = 7002}, context.temp_allocator)
	cs, _ := tc_hello(spy_tok)
	defer tc_close(cs)
	testing.expect_value(t, core.json_path(tc_req(cs, "s1", `{"id":"s1","v":1,"type":"subscribe"}`), "result.ok"), "true")
	// a control, subscribed
	ctl_tok := core.socket_mint_token({kind = .Control}, context.temp_allocator)
	cc, _ := tc_hello(ctl_tok)
	defer tc_close(cc)
	testing.expect_value(t, core.json_path(tc_req(cc, "s2", `{"id":"s2","v":1,"type":"subscribe"}`), "result.ok"), "true")

	// an ordinary event: the subscribers hear it, the exec-only mod does not
	core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working"})
	testing.expect_value(t, core.json_path(tc_event(cs), "event"), "tab.status_changed")
	testing.expect_value(t, core.json_path(tc_event(cc), "event"), "tab.status_changed")
	testing.expect_value(t, tc_recv(ce, 80), "")

	// its exec's end: the exec mod only, with the output
	core.emit_event(core.Mod_Exec_Done_Event{exec_id = 5, mod_id = "exec-mod", mod_token_id = 7001, command = "git status", cwd = "/tmp", code = 0, stdout = "SECRET-OUT", duration_ms = 3})
	got := tc_recv(ce)
	testing.expect_value(t, core.json_path(got, "event"), "mod.exec.done")
	testing.expect_value(t, core.json_path(got, "exec_id"), "5")
	testing.expect_value(t, core.json_path(got, "stdout"), "SECRET-OUT")
	testing.expect_value(t, tc_recv(cs, 80), "")
	testing.expect_value(t, tc_recv(cc, 80), "")
	// nor does a replay carry it
	c2, _ := tc_hello(ctl_tok)
	defer tc_close(c2)
	tc_req(c2, "s3", `{"id":"s3","v":1,"type":"subscribe","since":0}`)
	for {
		l := tc_recv(c2, 150)
		if l == "" do break
		testing.expectf(t, !strings.contains(l, "mod.exec.done") && !strings.contains(l, "SECRET-OUT"), "replayed: %s", l)
	}
	// the same mod's other token (another host process) does not hear it either
	other_tok := core.socket_mint_token({kind = .Mod, mod_id = "exec-mod", mod_caps = {.Exec, .Read_State}, mod_token_id = 7003}, context.temp_allocator)
	co, _ := tc_hello(other_tok)
	defer tc_close(co)
	tc_req(co, "s4", `{"id":"s4","v":1,"type":"subscribe"}`)
	core.emit_event(core.Mod_Exec_Done_Event{exec_id = 6, mod_id = "exec-mod", mod_token_id = 7001, stdout = "AGAIN"})
	testing.expect_value(t, core.json_path(tc_recv(ce), "exec_id"), "6")
	testing.expect_value(t, tc_recv(co, 80), "")

	// as_mod never grants exec: a script asking for it gets a mod caller without it
	script_tok := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	cx := tc_connect()
	defer tc_close(cx)
	rx := tc_req(cx, "hx", fmt.tprintf(`{{"id":"hx","v":1,"type":"hello","token":"%s","as_mod":true,"caps":["display","exec"]}}`, script_tok))
	testing.expect_value(t, core.json_path(rx, "result.ok"), "true")
	gx := tc_cmd(cx, `{"type":"mod_exec_status","exec_id":1}`)
	testing.expect_value(t, core.json_path(gx, "result.error"), "not allowed for this caller")
}
