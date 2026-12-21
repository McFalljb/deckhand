package main

// Control socket verification (`./build.sh test`): protocol framing/hostile-input/limits matrix,
// small-scope exhaustive replay BFS model, visibility/privacy/ring properties, declarative
// caller-auth & mod-downgrade matrix, tokens.json persistence & fail-closed matrix, pi/Claude
// bridge & scope contracts, confirmation/control-token/cancel contracts, and concurrency races.

import "base:runtime"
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
	core.tk_env(t, "DECKHAND_CMD", "exec sleep 30")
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
		_ = tk_window_reset()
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
skt_check :: proc(t: ^testing.T, loc := #caller_location) {
	when ODIN_TEST do testing.expect_value(t, core.socket_state_check(), "", loc = loc)
}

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

// ---- 6. Pi bridge lifecycle, token swap, snapshot isolation, and Issue #321 pi_rename contract ----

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
	_, _, ct := core.agent_tab_of(ctab); testing.expect_value(t, ct.session_id, sid)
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
