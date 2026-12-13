package main

// Control socket verification (`./build.sh test`): protocol framing/hostile-input/limits matrix,
// small-scope exhaustive replay BFS model, visibility/privacy/ring properties, declarative
// caller-auth & mod-downgrade matrix, tokens.json persistence & fail-closed matrix, pi/Claude
// bridge & scope contracts, confirmation/control-token/cancel contracts, and concurrency races.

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

// ---- File-private LIFO fixture & client helpers ----

@(private = "file")
SKT_UI :: core.Caller{kind = .UI}

@(private = "file")
Skt_Conn :: struct {
	fd:     core.Sock_Fd,
	buf:    [dynamic]u8,
	closed: bool,
	events: [dynamic]string,
}

@(private = "file")
Skt_Env :: struct {
	dir, pin:    string,
	conns:       [dynamic]^Skt_Conn,
	macfile_max: int,
}

@(private = "file")
skt_fast_app: ^Skt_Conn
@(private = "file")
skt_fast_tab: u64

// LIFO cleanup: 1) close tracked FDs -> stop socket -> reset globals/pi pin;
// 2) restore env vars & remove isolated temp dir; 3) free_all(context.temp_allocator) LAST.
@(private = "file")
skt_begin :: proc(t: ^testing.T, with_pi := false) -> ^Skt_Env {
	testing.cleanup(t, proc(_: rawptr) { free_all(context.temp_allocator) }, nil)
	_ = tk_window_reset()
	core.events_reset()
	root := core.tk_dir(t, "sk")
	dir := fmt.tprintf("%s/rt", root)
	core.tk_env(t, "SHELL", "/bin/sh")
	core.tk_env(t, "DECKHAND_CMD", "sleep 30")
	core.tk_env(t, "DECKHAND_RUNTIME_DIR", dir)
	core.tk_env_keep(t, "HOME", "DECKHAND_DATA_DIR", "DECKHAND_SHOTS_DIR", "DECKHAND_CLAUDE_PLUGIN", "DECKHAND_CLAUDE_CMD")
	rdir, ok := core.sock_runtime_dir(context.temp_allocator)
	testing.expect(t, ok && core.socket_start(rdir), "socket_start")

	heap := runtime.heap_allocator()
	env := new(Skt_Env, heap)
	env.dir = strings.clone(dir, heap)
	env.conns = make([dynamic]^Skt_Conn, 0, 8, heap)
	env.macfile_max = core.macfile_max
	if with_pi do env.pin = pi_integration_for_test(t)

	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator()
		env := (^Skt_Env)(p)
		for c in env.conns { skt_close(c); free(c, runtime.heap_allocator()) }
		delete(env.conns)
		core.socket_stop(proc() { core.inbox_drain() })
		core.events_reset()
		core.socket_line_max, core.socket_out_cap, core.socket_hello_ms, core.socket_max_conns = 1 << 20, 4 << 20, 5000, 64
		core.event_ring_cap, core.event_ring_max_bytes = core.EVENT_RING_CAP, core.EVENT_RING_MAX_BYTES
		core.tokens_write_probe = nil
		core.macfile_max = env.macfile_max
		if env.pin != "" do pi_integration_test_done(env.pin)
		delete(env.dir, runtime.heap_allocator())
		free(env, runtime.heap_allocator())
	}, env)
	return env
}

@(private = "file")
skt_check :: proc(t: ^testing.T, loc := #caller_location) { testing.expect_value(t, core.socket_state_check(), "", loc = loc) }

@(private = "file")
skt_connect :: proc(env: ^Skt_Env) -> ^Skt_Conn {
	fd, ok := core.sock_connect(core.socket_path())
	if !ok do return nil
	heap := runtime.heap_allocator()
	c := new(Skt_Conn, heap)
	c.fd, c.buf, c.events = fd, make([dynamic]u8, 0, 256, heap), make([dynamic]string, 0, 4, heap)
	append(&env.conns, c)
	return c
}

@(private = "file")
skt_close :: proc(c: ^Skt_Conn) {
	if c == nil do return
	heap := runtime.heap_allocator()
	if c.fd >= 0 { core.sock_close(c.fd); c.fd = -1 }
	c.closed = true
	delete(c.buf); c.buf = nil
	for ev in c.events do delete(ev, heap)
	delete(c.events); c.events = nil
}

@(private = "file")
skt_send :: proc(c: ^Skt_Conn, line: string) { core.sock_write_all(c.fd, transmute([]u8)strings.concatenate({line, "\n"}, context.temp_allocator)) }

@(private = "file")
skt_recv :: proc(c: ^Skt_Conn, ms := 3000) -> string {
	start := time.tick_now()
	for {
		if i := strings.index_byte(string(c.buf[:]), '\n'); i >= 0 {
			line := strings.clone(string(c.buf[:i]), context.temp_allocator)
			remove_range(&c.buf, 0, i + 1)
			return line
		}
		if c.closed || c.fd < 0 || time.tick_since(start) > time.Duration(ms) * time.Millisecond do return ""
		core.inbox_drain()
		if core.sock_wait_readable(c.fd, 5) {
			chunk: [16 * 1024]u8
			n := core.sock_read(c.fd, chunk[:])
			if n <= 0 do c.closed = true
			else do append(&c.buf, ..chunk[:n])
		}
	}
}

@(private = "file")
skt_req :: proc(c: ^Skt_Conn, id, line: string) -> string {
	skt_send(c, line)
	for {
		l := skt_recv(c)
		if l == "" do return ""
		if core.json_path(l, "id") == id do return l
		append(&c.events, strings.clone(l, runtime.heap_allocator()))
	}
}

@(private = "file")
skt_cmd :: proc(c: ^Skt_Conn, cmd: string) -> string { return skt_req(c, "q", fmt.tprintf(`{{"id":"q","v":1,"type":"command","command":%s}}`, cmd)) }

@(private = "file")
skt_event :: proc(c: ^Skt_Conn, ms := 3000) -> string {
	if len(c.events) > 0 {
		raw := pop_front(&c.events)
		out := strings.clone(raw, context.temp_allocator)
		delete(raw, runtime.heap_allocator())
		return out
	}
	return skt_recv(c, ms)
}

@(private = "file")
skt_hello :: proc(env: ^Skt_Env, token: string, extra := "") -> (^Skt_Conn, string) {
	c := skt_connect(env)
	if c == nil do return nil, ""
	return c, skt_req(c, "h", fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"%s}}`, token, extra))
}

@(private = "file")
skt_closed :: proc(c: ^Skt_Conn) -> bool {
	for !c.closed do if skt_recv(c, 2000) == "" do break
	return c.closed
}

@(private = "file")
skt_wait64 :: proc(t: ^testing.T, path: string) -> string {
	for _ in 0 ..< 200 {
		if data, err := os.read_entire_file(path, context.temp_allocator); err == nil && len(data) == 64 {
			return strings.clone(string(data), context.temp_allocator)
		}
		time.sleep(20 * time.Millisecond)
	}
	testing.fail_now(t, fmt.tprintf("timed out waiting for token file %s", path))
}

@(private = "file")
skt_pi_tab :: proc(t: ^testing.T, env: ^Skt_Env) -> (sess, pitab: u64, env_tok: string) {
	tokfile := fmt.tprintf("%s/tab-token-%d", env.dir, time.now()._nsec)
	os.set_env("DECKHAND_CMD", fmt.tprintf(`printf %%s "$DECKHAND_TOKEN" > %s; exec sleep 30`, tokfile))
	if state.selected_project == 0 do core.run_command(core.Add_Project{cwd = "/tmp"}, SKT_UI)
	sess = core.run_command(core.New_Chat{project_id = state.selected_project}, SKT_UI).created_id
	pitab = core.find_session(sess).tabs[0].id
	return sess, pitab, skt_wait64(t, tokfile)
}

@(private = "file")
skt_app_tab :: proc(t: ^testing.T, env: ^Skt_Env) -> (tab: u64, c: ^Skt_Conn) {
	if state.selected_project == 0 do core.run_command(core.Add_Project{cwd = "/tmp"}, SKT_UI)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, SKT_UI).created_id
	s := core.find_session(sess); testing.expect(t, s != nil)
	tab = core.new_id()
	core.pane_add_tab(s, core.Tab{id = tab, kind = core.App_Tab{exit_code = -1}, title = strings.clone("app"), status = .Running})
	r: string
	c, r = skt_hello(env, core.socket_mint_token({kind = .App, tab_id = tab}, context.temp_allocator))
	testing.expect_value(t, core.json_path(r, "result.ok"), "true")
	return
}

@(private = "file")
skt_agent_is :: proc(want: string) -> bool {
	for _ in 0 ..< 200 {
		core.inbox_drain()
		if core.json_path(core.state_json(), "open_sessions.0.tabs.0.agent") == want do return true
		time.sleep(10 * time.Millisecond)
	}
	return false
}

@(private = "file")
skt_key :: proc(b: u8) -> (k: [32]u8) { for i in 0 ..< 32 do k[i] = b ~ u8(i * 7); return }

@(private = "file")
skt_file :: proc(path: string) -> string { data, err := os.read_entire_file(path, context.temp_allocator); return err == nil ? string(data) : "" }

@(private = "file")
skt_hex :: proc(tok: string) -> string { h := core.token_hash(tok); return string(hex.encode(h[:], context.temp_allocator)) }

@(private = "file")
skt_relaunch :: proc(t: ^testing.T, env: ^Skt_Env) {
	for c in env.conns do skt_close(c)
	rdir, _ := core.sock_runtime_dir(context.temp_allocator)
	core.socket_stop(proc() { core.inbox_drain() })
	skt_check(t)
	testing.expect(t, core.socket_start(rdir))
	skt_check(t)
}

@(private = "file")
skt_replay :: proc(t: ^testing.T, env: ^Skt_Env, options: string, current: int, missed := [2]int{}, tab: u64 = 0) -> ^Skt_Conn {
	c, _ := skt_hello(env, core.socket_mint_token({kind = .Control, tab_id = tab}, context.temp_allocator))
	rep := skt_req(c, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe"%s}}`, options))
	testing.expectf(t, len(c.events) == 0 && core.json_path(rep, "result.ok") == "true" &&
		core.json_path(rep, "result.data.seq") == fmt.tprintf("%d", current), "%s: want seq %d, got %s", options, current, rep)
	if missed[0] > 0 {
		m := skt_recv(c)
		testing.expectf(t, core.json_path(m, "event") == "missed" && core.json_path(m, "from") == fmt.tprintf("%d", missed[0]) &&
			core.json_path(m, "to") == fmt.tprintf("%d", missed[1]), "%s: want missed %v, got %s", options, missed, m)
	}
	return c
}

@(private = "file")
skt_expect_seq :: proc(t: ^testing.T, c: ^Skt_Conn, seq: int, event: string, loc := #caller_location) {
	l := skt_recv(c)
	testing.expectf(t, core.json_path(l, "event") == event && core.json_path(l, "seq") == fmt.tprintf("%d", seq),
		"want %s@%d, got %s@%s", event, seq, core.json_path(l, "event"), core.json_path(l, "seq"), loc = loc)
}

// ---- 1. Protocol framing, hostile input, hello deadline, connection cap, and slow-subscriber drop ----

@(test)
socket_protocol_framing_and_limits_matrix :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t)
	Witness :: enum { Post_Refused_Alive, Hostile_Survived, Pre_Closed, Overlong_Closed, Deadline_Closed, Cap_Recovered, Slow_Dropped }
	hits: bit_set[Witness]

	st, err := os.stat(env.dir, context.temp_allocator)
	testing.expect(t, err == nil && transmute(u32)st.mode & 0o077 == 0 && strings.has_prefix(core.socket_path(), env.dir))

	tok := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	c, r := skt_hello(env, tok)
	testing.expect(t, core.json_path(r, "result.ok") == "true" && core.json_path(r, "result.data.caller") == "script" && core.json_path(r, "result.data.v") == "1" && core.json_path(r, "result.data.capabilities.0") == "commands")
	for b in ([]struct { id, line, want: string }{
		{"", "not json", "invalid JSON"},
		{"x", `{"id":"x","v":1,"type":"nope"}`, "unknown request type"},
		{"x", `{"id":"x","v":1,"type":"command","command":{"type":"close_tab"}}`, "missing field tab_id"},
		{"h", `{"id":"h","v":1,"type":"hello","token":"x"}`, "already said hello"},
	}) {
		testing.expect_value(t, core.json_path(skt_req(c, b.id, b.line), "result.error"), b.want)
	}
	// Refusal preserves state (version 0) and never leaks token.
	g0 := skt_cmd(c, `{"type":"get_state"}`)
	testing.expect(t, core.json_path(g0, "result.data.version") == "0" && !strings.contains(g0, tok))
	hits += {.Post_Refused_Alive}

	for h in ([]string{
		strings.repeat("[", 200000, context.temp_allocator),
		strings.concatenate({`{"id":"d","v":1,"type":"command","command":`, strings.repeat(`{"a":`, 100000, context.temp_allocator), "1", strings.repeat("}", 100000, context.temp_allocator), "}"}, context.temp_allocator),
		`{"id":"u","v":1,"type":"command","command":{"type":"add_project","cwd":"` + "\xff\xfe\xc3" + `"}}`,
		`{"id":"n","v":1,"type":"command","command":{"type":"add_project","cwd":"a` + "\x00" + `b"}}`,
		`{"id":"g","v":1,"type":"command","command":{"type":"close_tab","tab_id":99999999999999999999999999}}`,
		`{"id":"g","v":1,"type":"command","command":{"type":"close_tab","tab_id":1e999999}}`,
		`{"id":"g","v":1e400,"type":"subscribe"}`, "\x00\x00\x00",
		`{"id":"s","v":1,"type":"command","command":{"type":"add_project","cwd":"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[["}}`,
	}) {
		skt_send(c, h)
		testing.expect_value(t, core.json_path(skt_recv(c), "type"), "result")
	}
	testing.expect_value(t, core.json_path(skt_cmd(c, `{"type":"get_state"}`), "result.ok"), "true")
	skt_close(c)
	hits += {.Hostile_Survived}

	for b in ([]struct { line, want: string }{
		{fmt.tprintf(`{{"id":"h","v":2,"type":"hello","token":"%s"}}`, tok), "unsupported protocol version 2 (Deckhand speaks 1)"},
		{`{"id":"h","v":1,"type":"hello","token":"nope"}`, "unknown token"},
		{`{"id":"h","v":1,"type":"hello"}`, "missing field token"},
		{`{"id":"h","v":1,"type":"command","command":{"type":"get_state"}}`, "the first message must be hello"},
		{"garbage", "invalid JSON"},
		{strings.repeat("[", 3000, context.temp_allocator), ""},
		{fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s","pad":"%s"}}`, tok, strings.repeat("x", 8000, context.temp_allocator)), "line too long"},
	}) {
		c2 := skt_connect(env); skt_send(c2, b.line); l := skt_recv(c2)
		if b.want != "" do testing.expect_value(t, core.json_path(l, "result.error"), b.want)
		else do testing.expect_value(t, core.json_path(l, "result.ok"), "false")
		testing.expect(t, skt_closed(c2)); skt_close(c2)
	}
	hits += {.Pre_Closed}

	core.socket_line_max = 1000
	c3, _ := skt_hello(env, tok); skt_send(c3, strings.repeat("x", 3000, context.temp_allocator))
	testing.expect(t, core.json_path(skt_recv(c3), "result.error") == "line too long" && skt_closed(c3)); skt_close(c3)
	core.socket_line_max = 1 << 20
	hits += {.Overlong_Closed}

	core.socket_hello_ms = 250
	silent := skt_connect(env); t0 := time.tick_now()
	testing.expect(t, core.json_path(skt_recv(silent, 4000), "result.error") == "no hello in time" && skt_closed(silent) && time.tick_since(t0) < 4 * time.Second)
	skt_close(silent); core.socket_hello_ms = 5000
	hits += {.Deadline_Closed}

	core.socket_max_conns = 3
	ca, _ := skt_hello(env, tok); cb, _ := skt_hello(env, tok); cc, _ := skt_hello(env, tok)
	extra := skt_connect(env)
	testing.expect(t, core.json_path(skt_recv(extra), "result.error") == "too many connections" && skt_closed(extra))
	skt_close(extra); skt_close(ca)
	reopened := false
	for _ in 0 ..< 50 {
		d, rd := skt_hello(env, tok); reopened = core.json_path(rd, "result.ok") == "true"; skt_close(d)
		if reopened do break
		time.sleep(20 * time.Millisecond)
	}
	testing.expect(t, reopened); skt_close(cb); skt_close(cc); core.socket_max_conns = 64
	hits += {.Cap_Recovered}

	core.socket_out_cap = 16 * 1024
	slow, _ := skt_hello(env, tok)
	testing.expect_value(t, core.json_path(skt_req(slow, "s", `{"id":"s","v":1,"type":"subscribe"}`), "result.ok"), "true")
	name := strings.repeat("p", 400, context.temp_allocator)
	ts := time.tick_now()
	for i in 0 ..< 5000 do core.run_command(core.Set_Panel{panel = name, open = i % 2 == 0}, SKT_UI)
	testing.expect(t, time.tick_since(ts) < 5 * time.Second)
	dropped := false
	for _ in 0 ..< 10000 {
		l := skt_recv(slow, 2000)
		if l == "" do break
		if core.json_path(l, "event") == "dropped" { dropped = true; break }
	}
	testing.expect(t, dropped && core.json_path(skt_cmd(slow, `{"type":"get_state"}`), "result.ok") == "true")
	skt_close(slow); hits += {.Slow_Dropped}
	skt_check(t)
	for w in Witness do testing.expectf(t, w in hits, "witness %v missed", w)
}

// ---- 2. Small-scope exhaustive BFS replay history model (Wave 2 #568 + socket_state_check) ----

@(test)
socket_replay_histories :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t)
	clients: [2]^Skt_Conn
	for &c in clients { c, _ = skt_hello(env, core.socket_mint_token({kind = .Control}, context.temp_allocator)); if !testing.expect(t, c != nil) do return }
	core.event_ring_cap = 1
	Op :: enum { A, B, Private, Query, All, Only_A, Stop_All, Stop_A }
	missed, handoffs, private, queries := 0, 0, 0, 0

	for depth in 1 ..= 3 do for a in Op do for b in Op do for d in Op {
		if depth < 3 && d != .A || depth < 2 && b != .A do continue
		free_all(context.temp_allocator)
		steps := [3]Op{a, b, d}; path := steps[:depth]
		core.events_reset()
		active, replayed: [2]bool; want: [2]string; last: Op; seq := 0
		for op, i in path {
			switch op {
			case .A, .B, .Private:
				last = op; seq += 1
				if op == .Private {
					core.emit_event(core.Finished_Event{request_id = 999, private = true, result = {ok = true, data = `"private"`}})
					if active[0] do private += 1
				} else {
					id: u64 = op == .A ? 10 : 20
					core.emit_event(core.Tab_Status_Event{session_id = id, tab_id = id + 1, harness = "pi", from = "idle", to = "working"})
					for on, j in active {
						if !on || (j == 1 && op != .A) do continue
						want[j] = fmt.tprintf("%s %d:%d", want[j], seq, id)
						if replayed[j] do handoffs += 1
					}
				}
			case .Query:
				r := core.run_command(core.Get_State{}, SKT_UI)
				if !testing.expect(t, r.ok && r.data != "") do return
				if active[0] do queries += 1
			case .All, .Only_A, .Stop_All, .Stop_A:
				j := op == .All || op == .Stop_All ? 0 : 1
				active[j] = op == .All || op == .Only_A; replayed[j] = false
				if active[j] {
					rep := skt_req(clients[j], "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe","since":0%s}}`, j == 0 ? "" : `,"session":10`))
					if !testing.expect(t, core.json_path(rep, "result.ok") == "true" && core.json_path(rep, "result.data.seq") == fmt.tprintf("%d", seq)) do return
					if seq > 1 do want[j] = fmt.tprintf("%s missed:1-%d", want[j], seq - 1)
					if seq > 0 && (last == .A || last == .B && j == 0) {
						want[j] = fmt.tprintf("%s %d:%d", want[j], seq, last == .A ? 10 : 20); replayed[j] = true
					}
				} else {
					if !testing.expect_value(t, core.json_path(skt_req(clients[j], "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "result.ok"), "true") do return
				}
			}
			if !testing.expect_value(t, core.event_current_seq(), u64(seq)) do return
			if inv := core.socket_state_check(); inv != "" do testing.fail_now(t, fmt.tprintf("%v: %s", path[:i + 1], inv))
		}
		for c, j in clients {
			if !testing.expect_value(t, core.json_path(skt_req(c, "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "result.ok"), "true") do return
			got := ""
			for line in c.events {
				switch core.json_path(line, "event") {
				case "missed": got = fmt.tprintf("%s missed:%s-%s", got, core.json_path(line, "from"), core.json_path(line, "to")); missed += 1
				case "tab.status_changed": got = fmt.tprintf("%s %s:%s", got, core.json_path(line, "seq"), core.json_path(line, "session_id"))
				case: got = fmt.tprintf("%s unexpected", got)
				}
				delete(line, runtime.heap_allocator())
			}
			clear(&c.events)
			if !testing.expectf(t, got == want[j], "%v c%d: want %q got %q", path, j, want[j], got) do return
		}
	}
	testing.expect(t, missed > 0 && handoffs > 0 && private > 0 && queries > 0)
}

// ---- 3. Event visibility, privacy, replay restart/byte-cap, redaction & self-suppression ----

@(test)
socket_event_visibility_privacy_and_ring_properties :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t)

	// since replay/eviction/restart/byte-cap matrix on clean ring.
	for i in 1 ..= 5 do core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working", reason = fmt.tprintf("r%d", i)})
	for row in ([]struct { since, cur: int, missed: [2]int, live: core.Event, name: string }{
		{2, 5, {}, core.Turn_Finished_Event{session_id = 10, tab_id = 11, harness = "pi", status = "idle"}, "turn.finished"},
		{6, 6, {}, core.Prompt_Submitted_Event{session_id = 10, tab_id = 11, harness = "pi", title = "hello"}, "prompt.submitted"},
		{2, 10, {3, 6}, core.Session_Opened_Event{session_id = 20, project_id = 1, harness = "claude"}, "session.opened"},
	}) {
		if row.missed[0] > 0 {
			core.events_reset(); core.event_ring_cap = 4
			for i in 1 ..= 10 do core.emit_event(core.Tab_Status_Event{session_id = 20, tab_id = 21, harness = "claude", from = "idle", to = "working"})
		}
		c := skt_replay(t, env, fmt.tprintf(`,"since":%d`, row.since), row.cur, row.missed)
		for seq in max(row.since, row.missed[1]) + 1 ..= row.cur do skt_expect_seq(t, c, seq, "tab.status_changed")
		if row.since == row.cur do testing.expect_value(t, skt_recv(c, 60), "")
		core.emit_event(row.live); skt_expect_seq(t, c, row.cur + 1, row.name); skt_close(c)
	}
	core.event_ring_cap = core.EVENT_RING_CAP

	// Tab-bound vs unbound privacy & tab_id vs session filter boundaries.
	core.events_reset()
	os1, os2 := core.Open_Session{id = 100}, core.Open_Session{id = 200}
	append(&os1.tabs, core.Tab{id = 101, kind = core.Pi_Tab{}}, core.Tab{id = 102, kind = core.Shell_Tab{}})
	append(&os2.tabs, core.Tab{id = 201, kind = core.Claude_Tab{harness = .Claude}})
	append(&state.open_sessions, os1, os2)
	core.emit_event(core.Tab_Status_Event{session_id = 100, tab_id = 101, harness = "pi", from = "idle", to = "working"})
	core.emit_event(core.Tab_Exited_Event{session_id = 100, tab_id = 102, kind = "shell", has_exit_code = true})
	core.emit_event(core.Finished_Event{request_id = 999, result = {ok = true, data = `{"text":"SUPER_SECRET_PAGE_CONTENT"}`}, private = true})
	core.emit_event(core.Turn_Finished_Event{session_id = 200, tab_id = 201, harness = "claude", status = "idle", question = true})
	core.emit_event(core.Session_Closed_Event{session_id = 200, project_id = 1, harness = "claude", reason = "user"})
	bound := skt_replay(t, env, `,"since":1`, 5, tab = 101)
	skt_expect_seq(t, bound, 4, "turn.finished"); skt_expect_seq(t, bound, 5, "session.closed"); testing.expect_value(t, skt_recv(bound, 60), "")
	core.emit_event(core.Prompt_Submitted_Event{session_id = 100, tab_id = 101, harness = "pi", title = "own"})
	core.emit_event(core.Prompt_Submitted_Event{session_id = 200, tab_id = 201, harness = "claude", title = "other"})
	live := skt_recv(bound)
	testing.expect(t, core.json_path(live, "seq") == "7" && core.json_path(live, "tab_id") == "201"); skt_close(bound)
	unb := skt_replay(t, env, `,"since":1`, 7)
	for seq in ([]int{2, 4, 5, 6, 7}) {
		l := skt_recv(unb, 200)
		testing.expect(t, !strings.contains(l, "SUPER_SECRET_PAGE_CONTENT") && core.json_path(l, "seq") == fmt.tprintf("%d", seq))
	}
	skt_close(unb)
	for row in ([]struct { opts: string, seqs: []int }{ {`,"tab_id":201,"since":1`, {4, 7}}, {`,"session":200,"since":1`, {4, 5, 7}} }) {
		c := skt_replay(t, env, row.opts, 7)
		for seq in row.seqs do testing.expect_value(t, core.json_path(skt_recv(c), "seq"), fmt.tprintf("%d", seq))
		testing.expect_value(t, skt_recv(c, 60), ""); skt_close(c)
	}
	clear(&state.open_sessions)

	// since>cur restart, omitted vs explicit since:0, and byte-cap eviction.
	core.events_reset()
	skt_close(skt_replay(t, env, `,"since":500`, 0, {1, 1}))
	for _ in 1 ..= 3 do core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working"})
	for row in ([]struct { opts: string, missed: [2]int }{ {"", {}}, {`,"since":0`, {}}, {`,"since":500`, {1, 3}} }) {
		c := skt_replay(t, env, row.opts, 3, row.missed)
		if row.opts != "" do for seq in 1 ..= 3 do skt_expect_seq(t, c, seq, "tab.status_changed")
		testing.expect_value(t, skt_recv(c, 60), ""); skt_close(c)
	}
	core.events_reset(); core.event_ring_cap = 1024; core.event_ring_max_bytes = 380
	for i in 1 ..= 5 do core.emit_event(core.Tab_Status_Event{session_id = 30, tab_id = 31, harness = "pi", from = "idle", to = "working", reason = fmt.tprintf("b%d", i)})
	skt_check(t)
	cb := skt_replay(t, env, `,"since":0`, 5)
	mb := skt_recv(cb)
	testing.expect(t, core.json_path(mb, "event") == "missed" && core.json_path(mb, "from") == "1" && core.json_path(mb, "to") != "0")
	last_s := ""
	for _ in 0 ..< 5 { l := skt_recv(cb, 100); if l == "" do break; last_s = core.json_path(l, "seq") }
	testing.expect_value(t, last_s, "5"); skt_close(cb); core.event_ring_max_bytes = core.EVENT_RING_MAX_BYTES

	// socket_stop preserves event_current_seq (does not reset seq within the same run).
	seq_before := core.event_current_seq()
	testing.expect_value(t, seq_before, u64(5))
	rdir, _ := core.sock_runtime_dir(context.temp_allocator)
	core.socket_stop(proc() { core.inbox_drain() }); skt_check(t)
	testing.expect_value(t, core.event_current_seq(), seq_before)
	core.emit_event(core.Tab_Status_Event{session_id = 30, tab_id = 31, harness = "pi", from = "working", to = "idle"})
	testing.expect_value(t, core.event_current_seq(), seq_before + 1)
	testing.expect(t, core.socket_start(rdir))

	// Live command redaction, same-token self-suppression, filters, unsubscribe, and unknown-tab panel fail-closed.
	core.run_command(core.Add_Project{cwd = "/tmp"}, SKT_UI)
	s1 := core.run_command(core.New_Chat{project_id = state.selected_project}, SKT_UI).created_id
	s2 := core.run_command(core.New_Chat{project_id = state.selected_project}, SKT_UI).created_id
	tab1, tab2 := core.find_session(s1).tabs[0].id, core.find_session(s2).tabs[0].id
	a_tok := core.socket_mint_token({kind = .Control}, context.temp_allocator)
	a, _ := skt_hello(env, a_tok); a2, _ := skt_hello(env, a_tok)
	b, _ := skt_hello(env, core.socket_mint_token({kind = .Script}, context.temp_allocator))
	by_tab, _ := skt_hello(env, core.socket_mint_token({kind = .Script}, context.temp_allocator))
	by_sess, _ := skt_hello(env, core.socket_mint_token({kind = .Script}, context.temp_allocator))
	ghost, _ := skt_hello(env, core.socket_mint_token({kind = .Panel, tab_id = 987654}, context.temp_allocator))
	for c in ([]^Skt_Conn{a, a2, b, ghost}) do testing.expect_value(t, core.json_path(skt_req(c, "s", `{"id":"s","v":1,"type":"subscribe"}`), "result.ok"), "true")
	skt_req(by_tab, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe","tab_id":%d}}`, tab2))
	skt_req(by_sess, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"subscribe","session":%d}}`, s1))

	skt_cmd(a, fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"secret-pw"}}`, tab1))
	ev := skt_event(b)
	testing.expect(t, core.json_path(ev, "command.text") == "<redacted 9 bytes>" && !strings.contains(ev, "secret-pw"))
	testing.expect_value(t, core.json_path(skt_event(by_sess), "command.tab_id"), fmt.tprint(tab1))
	skt_cmd(b, fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, tab2))
	testing.expect_value(t, core.json_path(skt_event(by_tab), "command.tab_id"), fmt.tprint(tab2))
	testing.expect_value(t, core.json_path(skt_event(a), "caller"), "script")
	core.run_command(core.Set_Layout{left_width = 200}, SKT_UI)
	testing.expect(t, core.json_path(skt_event(a), "command.type") == "set_layout" && core.json_path(skt_event(a2), "command.type") == "focus_tab" && core.json_path(skt_event(a2), "command.type") == "set_layout")
	testing.expect(t, len(a.events) == 0 && core.json_path(skt_cmd(a, `{"type":"get_state"}`), "type") == "result" && len(a.events) == 0)
	for c in ([]^Skt_Conn{by_sess, a2, ghost}) do testing.expect(t, core.json_path(skt_req(c, "u", `{"id":"u","v":1,"type":"unsubscribe"}`), "type") == "result" && len(c.events) == 0)
	core.run_command(core.Set_Layout{left_width = 210}, SKT_UI)
	testing.expect(t, core.json_path(skt_req(a2, "u2", `{"id":"u2","v":1,"type":"unsubscribe"}`), "type") == "result" && len(a2.events) == 0)
	for c in ([]^Skt_Conn{a, a2, b, by_tab, by_sess, ghost}) do skt_close(c)
	skt_check(t)
}

// ---- 4. Declarative Mod scope, hard ceiling, live cap updates, as_mod monotonic downgrade & private mod events ----

@(test)
socket_caller_auth_and_mod_downgrade_matrix :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t, with_pi = true)
	sess_id, pitab, _ := skt_pi_tab(t, env)
	Witness :: enum { Bad_Mod_Id, Hard_Ceiling, Live_Upgrade, Live_Downgrade_Unsub, Revoked, Exec_Done_Private, As_Mod_Refused, Ceiling_Immutable, Tab_Forget_As_Mod, Parked_Confirm_Invalidated }
	hits: bit_set[Witness]

	// 1. Mod minting, Read_State scope, live upgrade to ALL vs hard ceiling, and revocation.
	bad_tok, bad_ok := core.socket_mint_mod_token("Bad.Mod/Id", {.Read_State}, context.temp_allocator)
	testing.expect(t, !bad_ok && bad_tok == ""); hits += {.Bad_Mod_Id}
	tok, ok := core.socket_mint_mod_token("reader-mod", {.Read_State}, context.temp_allocator); testing.expect(t, ok && len(tok) == 64)
	c, rc := skt_hello(env, tok)
	testing.expect(t, core.json_path(rc, "result.ok") == "true" && core.json_path(rc, "result.data.caller") == "mod" && core.json_path(rc, "result.data.mod_id") == "reader-mod" && strings.contains(rc, `"read_state"`))
	lc := skt_cmd(c, `{"type":"list_commands"}`)
	testing.expect(t, strings.contains(lc, `"get_state"`) && !strings.contains(lc, `"focus_tab"`) && !strings.contains(lc, `"set_web_access"`))
	testing.expect(t, core.json_path(skt_cmd(c, `{"type":"describe","command":"get_state"}`), "result.ok") == "true" && core.json_path(skt_cmd(c, `{"type":"describe","command":"focus_tab"}`), "result.ok") == "false")
	hard_cmds := []string{`{"type":"set_web_access","on":true}`, `{"type":"web_pair"}`, `{"type":"copy_control_token"}`, `{"type":"machine_add","target":"box"}`, `{"type":"panel.set","panel":"p","rows":[]}`, `{"type":"claude.session","session_id":"s"}`}
	for cmd in ([]string{fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, pitab), fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"hi"}}`, pitab), fmt.tprintf(`{{"type":"close_tab","tab_id":%d}}`, pitab), `{"type":"mod.reader-mod.ping"}`}) {
		testing.expect_value(t, core.json_path(skt_cmd(c, cmd), "result.error"), "not allowed for this caller")
	}
	testing.expect(t, core.socket_update_mod_caps("reader-mod", core.MOD_CAPS_ALL))
	dp := skt_cmd(c, `{"type":"mod.reader-mod.ping","args":{"secret":"TOP_SECRET_VALUE"}}`)
	testing.expect(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"focus_tab","tab_id":%d}}`, pitab)), "result.ok") == "true" && core.json_path(dp, "result.ok") == "true" && !strings.contains(dp, "TOP_SECRET_VALUE"))
	hits += {.Live_Upgrade}
	for cmd in hard_cmds do testing.expect_value(t, core.json_path(skt_cmd(c, cmd), "result.error"), "not allowed for this caller")
	hits += {.Hard_Ceiling}
	skt_check(t)
	core.socket_revoke_mod_token("reader-mod")
	testing.expect_value(t, skt_cmd(c, `{"type":"get_state"}`), "")
	c_rev, r_rev := skt_hello(env, tok)
	testing.expect_value(t, core.json_path(r_rev, "result.error"), "unknown token")
	skt_close(c); skt_close(c_rev); hits += {.Revoked}

	// 2. Subscribe cap gate + live downgrade unsubscribe + mod.exec.done strict token privacy.
	core.events_reset()
	core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "idle", to = "working"})
	disp_tok, _ := core.socket_mint_mod_token("disp-mod", {.Display}, context.temp_allocator)
	cd, _ := skt_hello(env, disp_tok)
	testing.expect(t, core.json_path(skt_req(cd, "s1", `{"id":"s1","v":1,"type":"subscribe"}`), "result.error") == "mod lacks read_state capability" && core.json_path(skt_req(cd, "s2", `{"id":"s2","v":1,"type":"subscribe","since":0}`), "result.ok") == "false" && skt_recv(cd, 60) == "")
	rd_tok, _ := core.socket_mint_mod_token("sub-mod", {.Read_State, .Display}, context.temp_allocator)
	cr, _ := skt_hello(env, rd_tok)
	testing.expect(t, core.json_path(skt_req(cr, "s3", `{"id":"s3","v":1,"type":"subscribe","since":0}`), "result.ok") == "true" && core.json_path(skt_recv(cr), "event") == "tab.status_changed")
	testing.expect(t, core.socket_update_mod_caps("sub-mod", {.Display})); skt_check(t)
	core.emit_event(core.Tab_Status_Event{session_id = 10, tab_id = 11, harness = "pi", from = "working", to = "idle"})
	testing.expect_value(t, skt_recv(cr, 80), ""); hits += {.Live_Downgrade_Unsub}

	core.events_reset()
	ce, _ := skt_hello(env, core.socket_mint_token({kind = .Mod, mod_id = "exec-mod", mod_caps = {.Exec}, mod_token_id = 7001}, context.temp_allocator))
	cs, _ := skt_hello(env, core.socket_mint_token({kind = .Mod, mod_id = "spy-mod", mod_caps = core.MOD_CAPS_ALL, mod_token_id = 7002}, context.temp_allocator))
	co, _ := skt_hello(env, core.socket_mint_token({kind = .Mod, mod_id = "exec-mod", mod_caps = {.Exec, .Read_State}, mod_token_id = 7003}, context.temp_allocator))
	ctl_tok := core.socket_mint_token({kind = .Control}, context.temp_allocator)
	cc, _ := skt_hello(env, ctl_tok)
	for sub in ([]^Skt_Conn{cs, co, cc}) do testing.expect_value(t, core.json_path(skt_req(sub, "s", `{"id":"s","v":1,"type":"subscribe"}`), "result.ok"), "true")
	core.emit_event(core.Mod_Exec_Done_Event{exec_id = 5, mod_id = "exec-mod", mod_token_id = 7001, stdout = "SECRET-OUT"})
	got := skt_recv(ce)
	testing.expect(t, core.json_path(got, "event") == "mod.exec.done" && core.json_path(got, "stdout") == "SECRET-OUT" && skt_recv(cs, 80) == "" && skt_recv(co, 80) == "" && skt_recv(cc, 80) == "")
	crep, _ := skt_hello(env, ctl_tok); skt_req(crep, "s", `{"id":"s","v":1,"type":"subscribe","since":0}`)
	for { l := skt_recv(crep, 100); if l == "" do break; testing.expect(t, !strings.contains(l, "SECRET-OUT")) }
	hits += {.Exec_Done_Private}

	// 3. hello `as_mod: true` monotonic downgrade, ceiling immutability, tab_id forget, and parked confirmation invalidation.
	script_tok := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	panel_tok := core.socket_mint_token({kind = .Panel, tab_id = 42}, context.temp_allocator)
	mod_tok, _ := core.socket_mint_mod_token("narrow-mod", {.Read_State, .Display}, context.temp_allocator)
	for rh in ([]struct { tok, extra, want: string }{
		{script_tok, `,"as_mod":true,"caps":["bogus_cap"]`, "unknown mod capability"},
		{panel_tok, `,"as_mod":true`, "this token cannot downgrade to a mod caller"},
		{script_tok, `,"framed":true,"as_mod":true`, "framed window connections cannot use as_mod"},
	}) {
		cx, rx := skt_hello(env, rh.tok, rh.extra)
		testing.expect(t, core.json_path(rx, "result.ok") == "false" && strings.contains(core.json_path(rx, "result.error"), rh.want))
		skt_close(cx)
	}
	hits += {.As_Mod_Refused}

	c1, r1 := skt_hello(env, script_tok, `,"as_mod":true`)
	testing.expect(t, core.json_path(r1, "result.data.caller") == "mod" && core.json_path(skt_cmd(c1, `{"type":"get_state"}`), "result.ok") == "true" && core.json_path(skt_cmd(c1, `{"type":"close_tab","tab_id":1}`), "result.error") == "not allowed for this caller")
	cx, _ := skt_hello(env, script_tok, `,"as_mod":true,"caps":["display","exec"]`)
	testing.expect_value(t, core.json_path(skt_cmd(cx, `{"type":"mod_exec_status","exec_id":1}`), "result.error"), "not allowed for this caller")
	c2, _ := skt_hello(env, ctl_tok, `,"as_mod":true,"caps":["display"]`)
	_ = core.socket_update_mod_caps("do", core.MOD_CAPS_ALL)
	testing.expect_value(t, core.json_path(skt_cmd(c2, `{"type":"get_state"}`), "result.ok"), "false")
	c5, r5 := skt_hello(env, mod_tok, `,"as_mod":true,"caps":["display","run_process"]`)
	testing.expect(t, strings.contains(r5, `"mod_caps":["display"]`) && core.json_path(skt_cmd(c5, `{"type":"mod.narrow-mod.ping"}`), "result.ok") == "true" && core.json_path(skt_cmd(c5, `{"type":"get_state"}`), "result.ok") == "false")
	testing.expect(t, core.socket_update_mod_caps("narrow-mod", core.MOD_CAPS_ALL) && core.json_path(skt_cmd(c5, `{"type":"get_state"}`), "result.ok") == "false")
	skt_check(t); hits += {.Ceiling_Immutable}

	c6, r6 := skt_hello(env, core.socket_mint_token({kind = .Control, tab_id = 777}, context.temp_allocator), `,"as_mod":true`)
	testing.expect_value(t, core.json_path(r6, "result.data.tab_id"), "777")
	core.socket_forget_tab(777); testing.expect_value(t, skt_cmd(c6, `{"type":"get_state"}`), ""); hits += {.Tab_Forget_As_Mod}

	c7, _ := skt_hello(env, ctl_tok, `,"as_mod":true,"caps":["run_process"]`)
	testing.expect_value(t, core.json_path(skt_cmd(c7, fmt.tprintf(`{{"type":"close_session","session":%d,"ask":true}}`, sess_id)), "result.error"), "needs_confirmation")
	p1 := strings.clone(state.pending_confirmations[len(state.pending_confirmations) - 1].token, context.temp_allocator)
	skt_close(c7); time.sleep(50 * time.Millisecond); core.inbox_drain()
	testing.expect(t, !core.run_command(core.Close_Session{session = sess_id, confirm = p1}, SKT_UI).ok)
	c7b, _ := skt_hello(env, ctl_tok, `,"as_mod":true,"caps":["run_process"]`)
	testing.expect_value(t, core.json_path(skt_cmd(c7b, fmt.tprintf(`{{"type":"close_session","session":%d,"ask":true}}`, sess_id)), "result.error"), "needs_confirmation")
	testing.expect(t, state.pending_confirmations[len(state.pending_confirmations) - 1].token != p1)
	hits += {.Parked_Confirm_Invalidated}
	skt_check(t)
	for w in Witness do testing.expectf(t, w in hits, "witness %v missed", w)
}

// ---- 5. tokens.json persistence round-trip & fail-closed corruption matrix ----

@(test)
socket_tokens_persistence_state_machine :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t)
	path := fmt.tprintf("%s/tokens.json", env.dir)
	key, other := skt_key(3), skt_key(4)

	// Off writes nothing.
	off := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator, single_use = true)
	core.socket_tokens_bind(101, 7, {kind = .Pi})
	co, _ := skt_hello(env, off); skt_close(co); testing.expect(t, !os.exists(path)); core.socket_forget_tab(101)

	// Enabled: unlocked writes, hashes-only, Held_Start + Claude ancestry + prune across 2 relaunches.
	@(static) p_calls, p_locked: int
	p_calls, p_locked = 0, 0
	core.tokens_write_probe = proc() { p_calls += 1; if !core.socket_mu_free() do p_locked += 1 }
	loaded, why := core.socket_tokens_enable(path, key[:])
	testing.expect(t, !loaded && why == "missing")
	env_pi := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator, single_use = true)
	ctl_home := core.socket_mint_token({kind = .Control, tab_id = 101}, context.temp_allocator, single_use = true)
	unbound := core.socket_mint_token({kind = .Panel, tab_id = 199}, context.temp_allocator, single_use = true)
	script := core.socket_mint_token({kind = .Script}, context.temp_allocator)
	core.socket_tokens_bind(101, 7, {kind = .Pi, extras = 5, integration = 0xfedcba9876543210})
	core.socket_tokens_bind(102, 8, {kind = .Shell})
	cl_ok := core.socket_mint_token({kind = .Panel, tab_id = 301, claude = true}, context.temp_allocator)
	core.socket_claude_pid(301, i32(os.get_pid())); core.socket_tokens_bind(301, 9, {kind = .Claude})
	cl_bad := core.socket_mint_token({kind = .Panel, tab_id = 302, claude = true}, context.temp_allocator)
	core.socket_claude_pid(302, 99_999_999); core.socket_tokens_bind(302, 10, {kind = .Claude})
	gone := core.socket_mint_token({kind = .Panel, tab_id = 303}, context.temp_allocator)
	core.socket_tokens_bind(303, 11, {kind = .Pi})
	b, rb := skt_hello(env, env_pi); re := strings.clone(core.json_path(rb, "result.data.reconnect_token"), context.temp_allocator); skt_close(b)
	raw := skt_file(path)
	testing.expect(t, strings.has_prefix(raw, "deckhand-mac 1 tokens ") && p_calls >= 5 && p_locked == 0)
	for tok in ([]string{env_pi, ctl_home, re, unbound, script, cl_ok, cl_bad, gone}) do testing.expect(t, !strings.contains(raw, tok))
	testing.expect(t, strings.contains(raw, skt_hex(re)) && strings.contains(raw, skt_hex(ctl_home)) && !strings.contains(raw, skt_hex(env_pi)) && !strings.contains(raw, skt_hex(unbound)) && !strings.contains(raw, skt_hex(script)))
	core.tokens_write_probe = nil

	skt_relaunch(t, env)
	x, rx := skt_hello(env, re); testing.expect_value(t, core.json_path(rx, "result.error"), "unknown token"); skt_close(x)
	loaded, why = core.socket_tokens_enable(path, key[:]); testing.expect(t, loaded, why)
	x, rx = skt_hello(env, re); testing.expect_value(t, core.json_path(rx, "result.error"), "unknown token"); skt_close(x)
	core.socket_tokens_prune({7, 8, 9, 10})
	_, f11 := core.socket_tokens_start_of(11)
	testing.expect(t, !f11 && !core.socket_tokens_adopt(11, 399) && !strings.contains(skt_file(path), `"term":11`))
	s7, f7 := core.socket_tokens_start_of(7); s8, f8 := core.socket_tokens_start_of(8); s9, f9 := core.socket_tokens_start_of(9); _, f99 := core.socket_tokens_start_of(99)
	testing.expect(t, f7 && s7 == core.Held_Start{kind = .Pi, extras = 5, integration = 0xfedcba9876543210} && f8 && s8.kind == .Shell && f9 && s9.kind == .Claude && !f99)
	testing.expect(t, core.socket_tokens_adopt(7, 202) && !core.socket_tokens_adopt(99, 203) && core.socket_tokens_adopt(9, 401) && core.socket_tokens_adopt(10, 402))
	c1, r1 := skt_hello(env, re); c2, r2 := skt_hello(env, re); u, ru := skt_hello(env, env_pi)
	h1, rh1 := skt_hello(env, ctl_home); h2, rh2 := skt_hello(env, ctl_home)
	cl1, rcl1 := skt_hello(env, cl_ok); clx, rclx := skt_hello(env, cl_bad)
	testing.expect(t, core.json_path(r1, "result.data.tab_id") == "202" && core.json_path(r2, "result.ok") == "true" && core.json_path(ru, "result.error") == "unknown token")
	testing.expect(t, core.json_path(rh1, "result.data.caller") == "control" && len(core.json_path(rh1, "result.data.reconnect_token")) == 64 && core.json_path(rh2, "result.error") == "unknown token")
	testing.expect(t, core.json_path(rcl1, "result.data.caller") == "claude" && core.json_path(rcl1, "result.data.tab_id") == "401" && core.json_path(rclx, "result.error") == "this token works only from its Claude tab's own processes")
	for k in ([]^Skt_Conn{c1, c2, u, h1, h2, cl1, clx}) do skt_close(k)

	skt_relaunch(t, env); loaded, _ = core.socket_tokens_enable(path, key[:]); testing.expect(t, loaded && core.socket_tokens_adopt(7, 303))
	c3, r3 := skt_hello(env, re); testing.expect_value(t, core.json_path(r3, "result.data.tab_id"), "303"); skt_close(c3)
	core.socket_forget_tab(303)
	c4, r4 := skt_hello(env, re); testing.expect_value(t, core.json_path(r4, "result.error"), "unknown token"); skt_close(c4)
	testing.expect(t, !strings.contains(skt_file(path), `"term":7`))
	core.socket_tokens_disable(true); testing.expect(t, !os.exists(path))

	// Fail-closed corruption & malformed payload matrix (13 cases).
	setup :: proc(path: string, key: []u8) -> string {
		core.socket_tokens_enable(path, key)
		re := core.socket_mint_token({kind = .Panel, tab_id = 101}, context.temp_allocator)
		core.socket_tokens_bind(101, 7, {kind = .Claude})
		return re
	}
	check_refused :: proc(t: ^testing.T, env: ^Skt_Env, path: string, key: []u8, tok, want: string, loc := #caller_location) {
		core.socket_tokens_disable(false); core.socket_forget_tab(101)
		ok, why := core.socket_tokens_enable(path, key)
		testing.expectf(t, !ok && strings.contains(why, want), "ok=%v why=%q want=%q", ok, why, want, loc = loc)
		testing.expect(t, !core.socket_tokens_adopt(7, 202), loc = loc)
		c, r := skt_hello(env, tok); testing.expect_value(t, core.json_path(r, "result.error"), "unknown token", loc = loc); skt_close(c)
		if want != "too large" { _, rok, _ := core.macfile_read(path, core.TOKENS_KIND, key, context.temp_allocator); testing.expect(t, rok, loc = loc) }
		skt_check(t, loc = loc)
	}
	tok := setup(path, key[:]); raw = skt_file(path); idx := strings.index(raw, `"caller":"panel"`)
	_ = os.write_entire_file(path, transmute([]u8)strings.concatenate({raw[:idx], `"caller":"pane1"`, raw[idx + len(`"caller":"panel"`):]}, context.temp_allocator))
	check_refused(t, env, path, key[:], tok, "bad MAC")
	tok = setup(path, key[:]); check_refused(t, env, path, other[:], tok, "bad MAC")
	tok = setup(path, key[:]); body, _, _ := core.macfile_read(path, core.TOKENS_KIND, key[:], context.temp_allocator)
	core.macfile_write(path, "handover", body, key[:]); check_refused(t, env, path, key[:], tok, "not tokens")
	for bad in ([]string{
		strings.concatenate({`{"v":1,"terms":`, strings.repeat("[", core.JSON_MAX_DEPTH + 2, context.temp_allocator), strings.repeat("]", core.JSON_MAX_DEPTH + 2, context.temp_allocator), "}"}, context.temp_allocator),
		`{"v":1,"terms":[{"term":0,"kind":"shell","tokens":[]}]}`,
		`{"v":1,"terms":[{"term":4294967296,"kind":"shell","tokens":[]}]}`,
		`{"v":1,"terms":[{"term":7,"kind":"claude","claude_root":1,"tokens":[]}]}`,
		fmt.tprintf(`{{"v":1,"terms":[{{"term":7,"kind":"pi","tokens":[{{"sha256":"%s","caller":"ui","claude":false,"single_use":false}}]}}]}}`, skt_hex(tok)),
		`{"v":1,"terms":[{"term":7,"kind":"app","tokens":[]}]}`,
		`{"v":1,"terms":[{"term":7,"tokens":[]}]}`, `{"v":2,"terms":[]}`, "{\"v\":1,\"terms\":[],\"x\":\"\xff\xfe\"}",
	}) {
		tok = setup(path, key[:]); core.macfile_write(path, core.TOKENS_KIND, bad, key[:]); check_refused(t, env, path, key[:], tok, "")
	}
	tok = setup(path, key[:]); core.macfile_max = 16; check_refused(t, env, path, key[:], tok, "too large"); core.macfile_max = env.macfile_max
}

// ---- 6. Pi bridge lifecycle, token swap, snapshot isolation, and Issue #321 pi_rename contract ----

@(test)
socket_pi_bridge_lifecycle_and_rename :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t, with_pi = true)
	core.tk_env(t, "HOME", env.dir)
	core.titles_clear()
	testing.cleanup(t, proc(_: rawptr) { context.allocator = runtime.heap_allocator(); core.titles_clear(); menu.target = nil }, nil)
	core.titles_load(env.dir)

	// Prime >1 MiB .jsonl session file for Issue #321 immediate zero-read rename check.
	sess_path := fmt.tprintf("%s/2026-10-30T10-00-00-000Z_abc-big.jsonl", env.dir)
	{
		b := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&b, `{{"type":"session","version":3,"id":"abc-big","cwd":"%s"}}` + "\n", env.dir)
		pad := strings.repeat("x", 1000, context.temp_allocator)
		for _ in 0 ..< 1100 do fmt.sbprintf(&b, `{{"type":"message","message":{{"role":"assistant","content":"%s"}}}}` + "\n", pad)
		strings.write_string(&b, `{"type":"session_info","id":"s1","name":"Old title"}` + "\n")
		testing.expect_value(t, os.write_entire_file(sess_path, transmute([]u8)strings.to_string(b)), nil)
	}
	fi, fi_err := os.stat(sess_path, context.temp_allocator); testing.expect(t, fi_err == nil)
	_ = core.title_of(sess_path, fi.size, fi.modification_time, allocator = context.temp_allocator)
	for core.titles_busy() do time.sleep(time.Millisecond); core.titles_tick()
	testing.expect_value(t, core.title_cached(sess_path, context.temp_allocator), "Old title")

	s1, pitab, env_tok := skt_pi_tab(t, env)
	proj1 := state.selected_project
	core.run_command(core.Add_Project{cwd = "/"}, SKT_UI)
	s2, _, _ := skt_pi_tab(t, env)
	core.run_command(core.Select_Project{project_id = proj1}, SKT_UI)
	other_id := strings.clone(core.find_session(s2).pi_session_id, context.temp_allocator)
	testing.expect(t, !strings.contains(core.state_json(), env_tok) && !core.pi_rename_offered("abc-big"))

	// Single-use env token -> multi-use reconnect token (vs reusable script token); panel snapshot isolation.
	bridge, r := skt_hello(env, env_tok)
	re_tok := strings.clone(core.json_path(r, "result.data.reconnect_token"), context.temp_allocator)
	testing.expect(t, len(re_tok) == 64 && re_tok != env_tok && core.json_path(r, "result.data.capabilities.#") == "4" && core.json_path(r, "result.data.capabilities.1") == "panels" && core.json_path(r, "result.data.tab_id") == fmt.tprint(pitab))
	ea, ra := skt_hello(env, env_tok); testing.expect_value(t, core.json_path(ra, "result.error"), "unknown token"); skt_close(ea)
	re1, rr1 := skt_hello(env, re_tok); testing.expect(t, core.json_path(rr1, "result.data.tab_id") == fmt.tprint(pitab) && core.json_path(rr1, "result.data.reconnect_token") == "<missing>"); skt_close(re1)
	core.run_command(core.Quit{}, SKT_UI); testing.expect_value(t, len(state.pending_confirmations), 1)
	snap := skt_cmd(bridge, `{"type":"get_state"}`)
	testing.expect(t, core.json_path(snap, "result.data.open_sessions.#") == "1" && core.json_path(snap, "result.data.open_sessions.0.id") == fmt.tprint(s1) && core.json_path(snap, "result.data.projects.#") == "1" && core.json_path(snap, "result.data.projects.0.cwd") == resolved("/tmp") && core.json_path(snap, "result.data.sessions.#") == "0" && core.json_path(snap, "result.data.pending_confirmations.#") == "0")
	ctl, _ := skt_hello(env, core.socket_mint_token({kind = .Control}, context.temp_allocator))
	testing.expect_value(t, core.json_path(skt_cmd(ctl, `{"type":"get_state"}`), "result.data.open_sessions.#"), "2")
	core.run_command(core.Cancel_Confirmation{token = state.pending_confirmations[0].token}, SKT_UI)

	// Panel commands, pi.session duplicate refusal, pi.status/question/waiting, and control pi_prompt/pi_reload.
	testing.expect_value(t, core.json_path(skt_cmd(bridge, `{"type":"add_project","cwd":"/"}`), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(skt_req(bridge, "p", fmt.tprintf(`{{"id":"p","v":1,"type":"panel.set","tab_id":%d,"panel":"x","rows":[]}}`, pitab + 100)), "result.error"), "not allowed for this caller")
	testing.expect_value(t, core.json_path(skt_req(bridge, "p", `{"id":"p","v":1,"type":"panel.set","panel":"x"}`), "result.error"), "missing field rows")
	testing.expect_value(t, core.json_path(skt_req(bridge, "p", `{"id":"p","v":1,"type":"panel.set","panel":"todos","rows":[{"text":"kept"}]}`), "result.ok"), "true")
	testing.expect_value(t, core.json_path(skt_req(bridge, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"pi.session","pi_session_id":"%s","session_file":"","cwd":"/"}}`, other_id)), "result.error"), "this pi session is open in another tab")
	testing.expect_value(t, core.json_path(skt_req(bridge, "s", fmt.tprintf(`{{"id":"s","v":1,"type":"pi.session","pi_session_id":"abc-big","session_file":"%s","cwd":"%s"}}`, sess_path, env.dir)), "result.ok"), "true")
	testing.expect_value(t, core.json_path(skt_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"question":true,"blockers":[]}`), "result.ok"), "true")
	for core.titles_busy() do time.sleep(time.Millisecond); core.titles_tick()
	_, pt, _ := core.find_tab(pitab)
	testing.expect(t, !core.close_needs_confirm(pt^) && core.json_path(core.state_json(), "open_sessions.0.tabs.0.question") == "true")
	testing.expect_value(t, core.json_path(skt_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"busy","waiting":false}`), "result.error"), "unknown agent busy")
	skt_send(ctl, fmt.tprintf(`{{"id":"p1","v":1,"type":"command","command":{{"type":"pi_prompt","tab_id":%d,"text":"hello pi"}}}}`, pitab))
	req := skt_recv(bridge); rep := skt_recv(ctl)
	testing.expect(t, core.json_path(req, "type") == "pi.prompt" && core.json_path(rep, "result.pending") == "true")
	skt_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}`, core.json_path(req, "id")))
	testing.expect_value(t, core.json_path(skt_recv(ctl), "result.ok"), "true")

	// Issue #321 pi_rename: menu offer, immediate title/cache/TSV update with 0 bytes read, failed rename & refusal table.
	rename_item :: proc() -> bool { menu.target = Menu_Session{pi_session_id = "abc-big", project_id = state.selected_project}; defer menu.target = nil; for it in menu_items() do if it.rename do return true; return false }
	testing.expect(t, core.pi_rename_offered("abc-big") && rename_item() && len(state.sessions) == 1 && state.sessions[0].title == "Old title")
	ver_before, bytes_before := state.version, core.title_bytes_read
	skt_send(ctl, `{"id":"r1","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-big","name":"  New shiny title  "}}`)
	req = skt_recv(bridge); _ = skt_recv(ctl)
	testing.expect(t, core.json_path(req, "type") == "pi.name" && core.json_path(req, "name") == "New shiny title")
	f, oerr := os.open(sess_path, {.Write, .Append}); testing.expect_value(t, oerr, nil)
	if oerr == nil { os.write_string(f, `{"type":"session_info","id":"s2","name":"New shiny title"}` + "\n"); os.close(f) }
	skt_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true}}}}`, core.json_path(req, "id")))
	testing.expect_value(t, core.json_path(skt_recv(ctl), "result.ok"), "true")
	os_sess := core.find_session(s1)
	testing.expect(t, state.sessions[0].title == "New shiny title" && core.open_session_title(os_sess) == "New shiny title" && core.title_cached(sess_path, context.temp_allocator) == "New shiny title" && state.version > ver_before && core.title_bytes_read == bytes_before && strings.contains(skt_file(fmt.tprintf("%s/session-titles.tsv", env.dir)), "New shiny title"))
	skt_send(ctl, `{"id":"r2","v":1,"type":"command","command":{"type":"pi_rename","pi_session_id":"abc-big","name":"Nope"}}`)
	req = skt_recv(bridge); _ = skt_recv(ctl)
	skt_send(bridge, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":false,"error":"pi is busy"}}}}`, core.json_path(req, "id")))
	testing.expect(t, core.json_path(skt_recv(ctl), "result.error") == "pi is busy" && state.sessions[0].title == "New shiny title")
	for rc in ([]struct { st, cmd, want: string }{
		{`{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":true,"blockers":[]}`, fmt.tprintf(`{{"type":"pi_prompt","tab_id":%d,"text":"x"}}`, pitab), "pi is waiting for the user"},
		{"", `{"type":"pi_rename","pi_session_id":"abc-big","name":"x"}`, "pi is busy: rename it once it is idle"},
		{`{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":["sh1"]}`, `{"type":"pi_rename","pi_session_id":"abc-big","name":"x"}`, "pi is busy: rename it once it is idle"},
		{`{"id":"b","v":1,"type":"pi.status","agent":"idle","waiting":false,"blockers":[]}`, `{"type":"pi_rename","pi_session_id":"abc-big","name":"a\nb"}`, "the name must be one line, without control characters"},
		{"", fmt.tprintf(`{{"type":"pi_rename","pi_session_id":"abc-big","name":"%s"}}`, strings.repeat("n", 81, context.temp_allocator)), "the name is too long (at most 80 characters)"},
		{"", `{"type":"pi_rename","pi_session_id":"other","name":"x"}`, "this pi session is not open in a running pi tab here: open it, then rename it (or type /name in pi)"},
	}) {
		if rc.st != "" do skt_req(bridge, "b", rc.st)
		testing.expect_value(t, core.json_path(skt_cmd(ctl, rc.cmd), "result.error"), rc.want)
	}
	testing.expect_value(t, core.json_path(skt_cmd(ctl, fmt.tprintf(`{{"type":"pi_reload","tab_id":%d}}`, pitab)), "result.needs_confirmation.by"), "user")

	// Overlapping reconnect preserves status+panels ("reconnecting"); last disconnect clears them ("disconnected"); Tab_Exited revokes.
	skt_req(bridge, "b", `{"id":"b","v":1,"type":"pi.status","agent":"working","waiting":false,"blockers":[]}`)
	skt_send(ctl, fmt.tprintf(`{{"id":"w1","v":1,"type":"command","command":{{"type":"pi_wait_idle","tab_id":%d,"timeout_ms":5000}}}}`, pitab))
	_ = skt_recv(bridge); _ = skt_recv(ctl)
	new_b, _ := skt_hello(env, re_tok); skt_close(bridge)
	testing.expect_value(t, core.json_path(skt_recv(ctl), "result.error"), "the pi tab's bridge is reconnecting")
	skt_req(ctl, "sync", `{"id":"sync","v":1,"type":"unsubscribe"}`); core.inbox_drain()
	testing.expect(t, core.json_path(core.state_json(), "open_sessions.0.tabs.0.agent") == "working" && core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#") == "1")
	skt_send(ctl, fmt.tprintf(`{{"id":"w2","v":1,"type":"command","command":{{"type":"pi_wait_idle","tab_id":%d,"timeout_ms":5000}}}}`, pitab))
	_ = skt_recv(new_b); _ = skt_recv(ctl); skt_close(new_b)
	testing.expect(t, core.json_path(skt_recv(ctl), "result.error") == "the pi tab's bridge disconnected" && skt_agent_is("unknown") && core.json_path(core.state_json(), "open_sessions.0.tabs.0.panels.#") == "0")
	testing.expect_value(t, core.json_path(skt_cmd(ctl, fmt.tprintf(`{{"type":"pi_wait_idle","tab_id":%d}}`, pitab)), "result.error"), "no bridge connected for this tab")
	b_end, _ := skt_hello(env, re_tok)
	core.run_command(core.Tab_Exited{tab_id = pitab})
	testing.expect(t, skt_closed(b_end) && !core.pi_rename_offered("abc-big") && !rename_item()); skt_close(b_end)
	b_dead, r_dead := skt_hello(env, re_tok); testing.expect_value(t, core.json_path(r_dead, "result.error"), "unknown token"); skt_close(b_dead)
	skt_check(t)
}

// ---- 7. Claude token scope, process-tree ancestry, and revocation (docs/CLAUDE-TABS.md:838) ----

@(test)
socket_claude_token_scope :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t, with_pi = true)
	wd, _ := os.get_working_directory(context.temp_allocator)
	os.set_env("DECKHAND_CLAUDE_PLUGIN", fmt.tprintf("%s/integrations/claude-code", wd))
	sess, pitab, pi_tok := skt_pi_tab(t, env)
	core.run_command(core.Add_Project{cwd = "/"}, SKT_UI)
	other, _, _ := skt_pi_tab(t, env)
	core.run_command(core.Focus_Session{session = sess}, SKT_UI)

	tokfile := fmt.tprintf("%s/claude-token-%d", env.dir, time.now()._nsec)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`printf %%s "$DECKHAND_CLAUDE_TOKEN" > %s; exec sleep 30`, tokfile))
	core.harness_found[.Claude] = .Yes
	r := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, SKT_UI); testing.expect(t, r.ok, r.error)
	ctab := r.created_id; tok := skt_wait64(t, tokfile)

	x, rx := skt_hello(env, tok); testing.expect_value(t, core.json_path(rx, "result.error"), "this token works only from its Claude tab's own processes"); skt_close(x)
	core.socket_claude_pid(ctab, i32(os.get_pid()))
	c, rc := skt_hello(env, tok); c2, rc2 := skt_hello(env, tok); skt_close(c2)
	testing.expect(t, core.json_path(rc, "result.ok") == "true" && core.json_path(rc, "result.data.caller") == "claude" && core.json_path(rc, "result.data.tab_id") == fmt.tprint(ctab) && len(core.json_path(rc, "result.data.reconnect_token")) != 64 && core.json_path(rc2, "result.ok") == "true")

	sid := "11111111-2222-3333-4444-555555555555"
	testing.expect_value(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"claude.session","session_id":"%s","source":"startup"}}`, sid)), "result.ok"), "true")
	_, _, ct := core.claude_tab_of(ctab); testing.expect_value(t, ct.session_id, sid)
	testing.expect(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"claude.session","tab_id":%d,"session_id":"%s"}}`, pitab, sid)), "result.ok") == "false" && core.json_path(skt_cmd(c, `{"type":"claude.turn","state":"idle"}`), "result.ok") == "true")

	for cmd in ([]string{
		`{"type":"pi.status","agent":"idle","waiting":false}`, `{"type":"panel.set","panel":"x","rows":[]}`, `{"type":"pi.attached","attachment_id":1}`,
		fmt.tprintf(`{{"type":"send_text","tab_id":%d,"text":"x"}}`, pitab), fmt.tprintf(`{{"type":"pi_prompt","tab_id":%d,"text":"x"}}`, pitab),
		fmt.tprintf(`{{"type":"close_tab","tab_id":%d}}`, pitab), fmt.tprintf(`{{"type":"new_claude_tab","session":%d}}`, sess),
		fmt.tprintf(`{{"type":"claude_prompt","tab_id":%d,"text":"x"}}`, ctab), fmt.tprintf(`{{"type":"claude_held","tab_id":%d,"op":"drop"}}`, ctab),
		`{"type":"set_home","open":true}`, fmt.tprintf(`{{"type":"browser_tabs","session":%d}}`, other), fmt.tprintf(`{{"type":"browser_comments","session":%d}}`, other),
	}) {
		d := skt_cmd(c, cmd); e := core.json_path(d, "result.error")
		testing.expectf(t, core.json_path(d, "result.ok") == "false" && (e == "not allowed for this caller" || strings.contains(e, "own session")), "%s -> %s", cmd, d)
	}
	d := skt_cmd(c, `{"type":"get_state"}`)
	testing.expect(t, core.json_path(d, "result.data.open_sessions.#") == "1" && core.json_path(d, "result.data.open_sessions.0.id") == fmt.tprint(sess) && !strings.contains(d, `"claude_sessions":[{`) && strings.contains(core.state_json(), `"claude_sessions":[{`))
	p, _ := skt_hello(env, pi_tok); testing.expect_value(t, core.json_path(skt_cmd(p, fmt.tprintf(`{{"type":"claude.session","tab_id":%d,"session_id":"%s"}}`, ctab, sid)), "result.ok"), "false"); skt_close(p)
	core.run_command(core.Close_Tab{tab_id = ctab}, SKT_UI); testing.expect(t, skt_closed(c)); skt_close(c)
	c3, rc3 := skt_hello(env, tok); testing.expect_value(t, core.json_path(rc3, "result.error"), "unknown token"); skt_close(c3)

	// Real process-tree ancestry: grandchild accepted, double-forked orphan (ppid=1) refused.
	client := fmt.tprintf("%s/client.py", env.dir)
	src := `import json, os, socket, sys, time
ready, ok_out, orphan_out = sys.argv[1], sys.argv[2], sys.argv[3]
deadline = time.monotonic() + 10.0
while not os.path.exists(ready) and time.monotonic() < deadline: time.sleep(0.005)
def probe(out):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM); s.connect(os.environ["DECKHAND_SOCKET"])
    s.sendall((json.dumps({"id":"h","v":1,"type":"hello","token":os.environ["DECKHAND_CLAUDE_TOKEN"]})+"\n").encode())
    line = s.makefile().readline(); s.close()
    open(out+".tmp","w").write(json.dumps({"ppid":os.getppid(),"reply":json.loads(line)})); os.rename(out+".tmp", out)
probe(ok_out)
pid = os.fork()
if pid == 0:
    if os.fork() != 0: os._exit(0)
    for _ in range(400):
        if os.getppid() == 1: break
        time.sleep(0.005)
    probe(orphan_out); os._exit(0)
os.waitpid(pid, 0)
`
	testing.expect_value(t, os.write_entire_file(client, transmute([]u8)src), nil)
	ready, ok_out, orphan_out := fmt.tprintf("%s/ready", env.dir), fmt.tprintf("%s/grandchild.json", env.dir), fmt.tprintf("%s/orphan.json", env.dir)
	os.set_env("DECKHAND_CLAUDE_CMD", fmt.tprintf(`sh -c "sh -c 'python3 -I %s %s %s %s'"; exec sleep 30`, client, ready, ok_out, orphan_out))
	r2 := core.run_command(core.New_Claude_Tab{session = sess, harness = .Claude}, SKT_UI); testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, os.write_entire_file(ready, transmute([]u8)string("1")), nil)
	wait_json :: proc(path: string) -> string { for _ in 0 ..< 1200 { core.inbox_drain(); if data, err := os.read_entire_file(path, context.temp_allocator); err == nil do return string(data); time.sleep(5 * time.Millisecond) }; return "" }
	g, o := wait_json(ok_out), wait_json(orphan_out)
	testing.expect(t, core.json_path(g, "reply.result.ok") == "true" && core.json_path(g, "reply.result.data.caller") == "claude" && core.json_path(o, "ppid") == "1" && core.json_path(o, "reply.result.error") == "this token works only from its Claude tab's own processes")
	core.run_command(core.Close_Tab{tab_id = r2.created_id}, SKT_UI)
	skt_check(t)
}

// ---- 8. Confirmation modes, Copy_Control_Token policy, child env isolation, and request cancel ----

@(test)
socket_confirmation_control_token_and_cancel :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t, with_pi = true)
	core.tk_home(t, "/tmp/pd-data-dir-test")
	@(static) clip, secret: string
	@(static) cleared: [4]int
	@(static) cleared_n: int
	clip, secret, cleared_n = "", "", 0
	testing.cleanup(t, proc(_: rawptr) {
		context.allocator = runtime.heap_allocator()
		core.socket_forget_tab(4242); browser_act_reset(); browser_agent_reset()
		for id, _ in browsers do browser_drop(id)
		win_os.set_clipboard, win_os.set_clipboard_secret, win_os.clear_clipboard_if = nil, nil, nil
		core.control_token_clip = {}
		delete(clip, runtime.heap_allocator()); delete(secret, runtime.heap_allocator()); clip, secret = "", ""
	}, nil)

	// Confirmation modes: ask -> trusted (own-caller token only) -> auto.
	core.run_command(core.Add_Project{cwd = "/tmp"}, SKT_UI)
	sess := core.run_command(core.New_Chat{project_id = state.selected_project}, SKT_UI).created_id
	state.settings.confirm_close[.Shell] = .Always
	c, _ := skt_hello(env, core.socket_mint_token({kind = .Control}, context.temp_allocator))
	tab := strings.clone(core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"new_shell_tab","session":%d}}`, sess)), "result.created_id"), context.temp_allocator)
	r := skt_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s}}`, tab))
	testing.expect(t, core.json_path(r, "result.error") == "needs_confirmation" && core.json_path(r, "result.needs_confirmation.by") == "user" && core.json_path(r, "result.needs_confirmation.token") == "<missing>")
	utok := strings.clone(state.pending_confirmations[0].token, context.temp_allocator)
	testing.expect_value(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, utok)), "result.error"), "only the user can confirm this, in Deckhand")
	testing.expect_value(t, core.json_path(skt_cmd(c, `{"type":"set_confirm_policy","caller":"control","class":"tab_close","mode":"auto"}`), "result.error"), "not allowed for this caller")
	core.run_command(core.Cancel_Confirmation{token = utok}, SKT_UI)

	core.run_command(core.Set_Confirm_Policy{caller = .Control, class = .Tab_Close, mode = .Trusted}, SKT_UI)
	r = skt_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s}}`, tab))
	ctok := strings.clone(core.json_path(r, "result.needs_confirmation.token"), context.temp_allocator)
	testing.expect(t, core.json_path(r, "result.needs_confirmation.by") == "caller" && len(ctok) > 10)
	other, _ := skt_hello(env, core.socket_mint_token({kind = .Script}, context.temp_allocator))
	core.run_command(core.Set_Confirm_Policy{caller = .Script, class = .Tab_Close, mode = .Trusted}, SKT_UI)
	testing.expect_value(t, core.json_path(skt_cmd(other, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, ctok)), "result.error"), "only the user can confirm this, in Deckhand")
	testing.expect_value(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s,"confirm":"%s"}}`, tab, ctok)), "result.ok"), "true")

	core.run_command(core.Set_Confirm_Policy{caller = .Control, class = .Tab_Close, mode = .Auto}, SKT_UI)
	tab2 := strings.clone(core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"new_shell_tab","session":%d}}`, sess)), "result.created_id"), context.temp_allocator)
	testing.expect(t, core.json_path(skt_cmd(c, fmt.tprintf(`{{"type":"close_tab","tab_id":%s}}`, tab2)), "result.ok") == "true" && len(state.pending_confirmations) == 0)

	// Copy_Control_Token: local UI window only, plain & concealed+TTL clipboard, never in result or log.
	win_os.set_clipboard = proc(s: string) { delete(clip, runtime.heap_allocator()); clip = strings.clone(s, runtime.heap_allocator()) }
	for caller in ([]core.Caller{{kind = .Control}, {kind = .Script}, {kind = .Panel}, {kind = .UI, hub = true}, {kind = .UI, web = true}}) {
		res := core.run_command(core.Copy_Control_Token{}, caller)
		testing.expect(t, !res.ok && res.error == "not allowed for this caller")
	}
	when core.TEST_HOOKS {
		l := core.window_link_swap_for_test(nil); testing.expect(t, !core.run_command(core.Copy_Control_Token{}, SKT_UI).ok)
		core.window_link_swap_for_test(l); l.web = true; testing.expect(t, !core.run_command(core.Copy_Control_Token{}, {kind = .Internal}).ok); l.web = false
	}
	res := core.run_command(core.Copy_Control_Token{}, SKT_UI)
	testing.expect(t, res.ok && res.data == "" && strings.has_prefix(clip, fmt.tprintf("export DECKHAND_SOCKET='%s' DECKHAND_TOKEN='", core.socket_path())))
	_, _, rest := strings.partition(clip, "DECKHAND_TOKEN='"); minted, _, _ := strings.partition(rest, "'")
	testing.expect(t, len(minted) == 64 && !strings.contains(core.command_json(core.Copy_Control_Token{}), minted))
	mc, hr := skt_hello(env, minted); testing.expect_value(t, core.json_path(hr, "result.data.caller"), "control"); skt_close(mc)
	win_os.set_clipboard_secret = proc(s: string) -> int { delete(secret, runtime.heap_allocator()); secret = strings.clone(s, runtime.heap_allocator()); return 41 }
	win_os.clear_clipboard_if = proc(cnt: int) { if cleared_n < len(cleared) { cleared[cleared_n] = cnt; cleared_n += 1 } }
	delete(clip, runtime.heap_allocator()); clip = ""
	testing.expect(t, core.run_command(core.Copy_Control_Token{}, SKT_UI).ok && strings.contains(secret, "DECKHAND_TOKEN='") && clip == "")
	core.control_token_clip_tick(); testing.expect_value(t, cleared_n, 0)
	core.control_token_clip.deadline = time.tick_now(); core.control_token_clip_tick(); core.control_token_clip_tick()
	testing.expect(t, cleared_n == 1 && cleared[0] == 41)

	// Child env isolation: DECKHAND_SHOTS_DIR for pi/Atlas only, never DECKHAND_DATA_DIR.
	count :: proc(e: []string, p: string) -> (n: int) { for x in e do if strings.has_prefix(x, p) do n += 1; return }
	core.tk_env(t, "DECKHAND_DATA_DIR", "/inherited"); core.tk_env(t, "DECKHAND_SHOTS_DIR", "/inherited/apps/shots")
	for ec in ([]struct { e: []string, shots: int }{
		{core.child_env(core.socket_pi_env({kind = .Panel, tab_id = 4242})), 1},
		{core.child_env(core.agent_env(4242)), 1},
		{core.socket_child_env({kind = .App, tab_id = 4242}), 0},
		{core.child_env(), 0},
	}) {
		testing.expect(t, count(ec.e, "DECKHAND_SHOTS_DIR=") == ec.shots && count(ec.e, "DECKHAND_DATA_DIR=") == 0)
		if ec.shots == 1 {
			found := false; for x in ec.e do if x == "DECKHAND_SHOTS_DIR=/tmp/pd-data-dir-test/apps/shots" do found = true
			testing.expect(t, found)
		}
	}
	core.home_root = ""
	seen_test := false
	for e in core.socket_pi_env({kind = .Panel, tab_id = 4242}) do if strings.has_prefix(e, "DECKHAND_SHOTS_DIR=") {
		v := e[len("DECKHAND_SHOTS_DIR="):]; seen_test = strings.has_prefix(v, "/") && strings.has_suffix(v, "/build/test-data/apps/shots")
	}
	testing.expect(t, seen_test)

	// Request cancel: only owning connection cancels; disconnect cancels running browser action.
	browser_act_reset(); browser_agent_reset()
	pt := core.find_session(sess).tabs[0].id
	bt := core.run_command(core.Browser_Open{session = sess, url = "https://a.example"}, SKT_UI).created_id
	ptok := core.socket_mint_token({kind = .Panel, tab_id = pt}, context.temp_allocator)
	p1, _ := skt_hello(env, ptok); p2, _ := skt_hello(env, ptok)
	click := fmt.tprintf(`{{"type":"browser_click","tab_id":%d,"selector":"#a"}}`, bt)
	rc := skt_cmd(p1, click); rid := strings.clone(core.json_path(rc, "request_id"), context.temp_allocator)
	testing.expect(t, core.json_path(rc, "result.pending") == "true" && rid != "" && len(act_ops) == 1)
	testing.expect(t, core.json_path(skt_req(p2, "k", fmt.tprintf(`{{"id":"k","v":1,"type":"cancel","request_id":%s}}`, rid)), "result.ok") == "false" && len(act_ops) == 1)
	testing.expect_value(t, core.json_path(skt_req(p1, "k", fmt.tprintf(`{{"id":"k","v":1,"type":"cancel","request_id":%s}}`, rid)), "result.ok"), "true")
	core.inbox_drain(); testing.expect_value(t, len(act_ops), 0)
	cancelled := false
	for _ in 0 ..< 5 { ev := skt_event(p1, 500); if ev == "" do break; if strings.contains(ev, `"cancelled"`) { cancelled = true; break } }
	testing.expect(t, cancelled && core.json_path(skt_cmd(p2, click), "result.pending") == "true" && len(act_ops) == 1)
	skt_close(p2)
	for dl := time.tick_now(); len(act_ops) > 0 && time.tick_since(dl) < 3 * time.Second; { core.inbox_drain(); time.sleep(5 * time.Millisecond) }
	testing.expect_value(t, len(act_ops), 0)
	skt_check(t)
}

// ---- 9. Concurrency stress, app hello-ordering race, immediate forget-tab, and script drain/timeout ----

@(test)
socket_app_and_concurrency_races :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	env := skt_begin(t)

	// 1. 8 concurrent worker threads x 25 rename_project commands.
	pid := core.run_command(core.Add_Project{cwd = "/tmp"}, SKT_UI).created_id
	N :: 8
	Worker :: struct { token: string, pid: u64, oks: int, done: bool }
	workers: [N]Worker; threads: [N]^thread.Thread
	for i in 0 ..< N {
		workers[i] = {token = core.socket_mint_token({kind = .Script}, context.temp_allocator), pid = pid}
		threads[i] = thread.create_and_start_with_poly_data(&workers[i], proc(w: ^Worker) {
			fd, ok := core.sock_connect(core.socket_path()); if !ok do return
			defer core.sock_close(fd)
			buf: [dynamic]u8; defer delete(buf)
			next :: proc(fd: core.Sock_Fd, buf: ^[dynamic]u8) -> string {
				for {
					if i := strings.index_byte(string(buf[:]), '\n'); i >= 0 {
						l := strings.clone(string(buf[:i]), context.temp_allocator); remove_range(buf, 0, i + 1); return l
					}
					chunk: [4096]u8; n := core.sock_read(fd, chunk[:]); if n <= 0 do return ""; append(buf, ..chunk[:n])
				}
			}
			send :: proc(fd: core.Sock_Fd, s: string) { core.sock_write_all(fd, transmute([]u8)strings.concatenate({s, "\n"}, context.temp_allocator)) }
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
	for t0 := time.tick_now(); time.tick_since(t0) < 10 * time.Second; {
		all := true; for &w in workers do if !sync.atomic_load(&w.done) do all = false
		if all do break
		core.inbox_drain(); time.sleep(time.Millisecond)
	}
	for th in threads { thread.join(th); thread.destroy(th) }
	for w, i in workers do testing.expectf(t, w.oks == 25, "worker %d: %d/25", i, w.oks)

	// 2. App hears nothing before hello reply (40 rounds) & socket_forget_tab disconnects immediately (20 rounds).
	Spam :: struct { tab: u64, stop: bool }
	TAB :: 777001
	early, sent, still := 0, 0, 0
	for _ in 0 ..< 40 {
		sp := Spam{tab = TAB}
		th := thread.create_and_start_with_poly_data(&sp, proc(sp: ^Spam) {
			for !sync.atomic_load(&sp.stop) do core.socket_app_send(sp.tab, `{"id":"a0","v":1,"type":"tab.visible","visible":true}`)
		})
		c := skt_connect(env)
		skt_send(c, fmt.tprintf(`{{"id":"h","v":1,"type":"hello","token":"%s"}}`, core.socket_mint_token({kind = .App, tab_id = TAB}, context.temp_allocator)))
		first := skt_recv(c); sync.atomic_store(&sp.stop, true); thread.join(th); thread.destroy(th)
		if core.json_path(first, "id") != "h" do early += 1
		if skt_recv(c, 1000) != "" do sent += 1
		skt_close(c)
		for _ in 0 ..< 200 { if !core.socket_app_connected(TAB) do break; time.sleep(time.Millisecond) }
	}
	testing.expect(t, early == 0 && sent > 0)
	for _ in 0 ..< 20 {
		tab, c := skt_app_tab(t, env); testing.expect(t, core.socket_app_connected(tab))
		core.socket_forget_tab(tab); if core.socket_app_connected(tab) do still += 1; skt_close(c)
	}
	testing.expect_value(t, still, 0)

	// 3. Test-script app_call: reply inside script_drain captured & finish timeout ceilings enforced.
	tab, app_c := skt_app_tab(t, env); skt_fast_tab, skt_fast_app = tab, app_c
	Saved :: struct { active, started: bool, next, failures: int, lines: []string, wait_req: u64, wait_until, wait_dl: time.Tick, timeout: time.Duration, last_fin: string }
	testing.cleanup(t, proc(p: rawptr) {
		context.allocator = runtime.heap_allocator(); s := (^Saved)(p)
		script_drain = core.inbox_drain; delete(autotest.last_finished); autotest.last_finished = s.last_fin
		core.autotest_active, autotest.started, autotest.next, autotest.failures, autotest.lines = s.active, s.started, s.next, s.failures, s.lines
		autotest.wait_request, autotest.wait_until, autotest.wait_request_deadline, script_finish_timeout = s.wait_req, s.wait_until, s.wait_dl, s.timeout
		skt_fast_app, skt_fast_tab = nil, 0; free(s, runtime.heap_allocator())
	}, new_clone(Saved{core.autotest_active, autotest.started, autotest.next, autotest.failures, autotest.lines, autotest.wait_request, autotest.wait_until, autotest.wait_request_deadline, script_finish_timeout, autotest.last_finished}, runtime.heap_allocator()))

	autotest.last_finished = ""
	script_drain = proc() {
		core.inbox_drain(); req := skt_recv(skt_fast_app)
		skt_send(skt_fast_app, fmt.tprintf(`{{"id":"%s","v":1,"type":"result","result":{{"ok":true,"data":{{"x":7}}}}}}`, core.json_path(req, "id")))
		for _ in 0 ..< 1000 {
			core.inbox_drain(); left := false; for _, p in pending do if p.tab_id == skt_fast_tab do left = true
			if !left do break; time.sleep(time.Millisecond)
		}
	}
	_, r, finished := script_command(core.App_Call{tab_id = tab, method = strings.clone("game.get")}, {kind = .Script})
	testing.expect(t, r.ok && r.pending && finished && core.json_path(autotest.last_finished, "data.x") == "7")
	core.result_free(r); script_drain = core.inbox_drain

	script_finish_timeout = 50 * time.Millisecond
	run_script :: proc(lines: []string, ms: time.Duration) {
		core.autotest_active, autotest.started, autotest.next, autotest.failures, autotest.wait_request, autotest.wait_until, autotest.lines = true, true, 0, 0, 0, {}, lines
		autotest_step()
		for t0 := time.tick_now(); autotest.failures == 0 && time.tick_since(t0) < ms; { core.inbox_drain(); autotest_step(); time.sleep(5 * time.Millisecond) }
	}
	run_script({fmt.tprintf(`command {{"type":"app_call","tab_id":%d,"method":"game.never"}}`, tab)}, 3 * time.Second)
	testing.expect(t, autotest.failures == 1 && autotest.wait_request == 0)
	app_fail_pending(tab, "the test ended", "tab_gone"); core.inbox_drain()
	run_script({fmt.tprintf(`command {{"type":"app_call","tab_id":%d,"method":"game.never","timeout_ms":600000}}`, tab)}, 150 * time.Millisecond)
	d := time.tick_diff(time.tick_now(), autotest.wait_request_deadline)
	testing.expect(t, autotest.failures == 0 && autotest.wait_request != 0 && d > 600 * time.Second && d <= 610 * time.Second)
	app_fail_pending(tab, "the test ended", "tab_gone"); core.inbox_drain(); testing.expect_value(t, autotest.wait_request, u64(0))
	skt_check(t)
}
