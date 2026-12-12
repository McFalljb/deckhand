package main

// The session holder's pure parts on the app side (holder_client.odin, holder_adopt.odin): the
// socket name, OUTPUT and TAIL offset arithmetic, handover.json's checks, the query-reply drop
// for replayed bytes, and held ids in workspace.json. No holder runs here (holder_test_allowed
// stays false: holder_client_start never connects or launches under odin test).

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"
import "core"
import gh "ghostty"
import hw "holderwire"
import "trust"

// A send into a fake that stopped reading fails after this (SO_SNDTIMEO; the app's is HOLDER_WAIT):
// the tests that lose the holder that way need only the timeout, not its length.
@(private = "file")
SEND_TIMEOUT_LOST :: 50 * time.Millisecond

// HOLDER_RECHECKS' four retries with no wait between them, for a socket whose every connect is
// refused at once and stays refused (nothing listens, or a backlog nothing drains): the tries are
// the same, only the waits go. holder_never_drained_unlinked and holder_full_backlog_not_unlinked
// keep the real waits (they check them).
@(private = "file")
RECHECKS_NOW :: [len(core.HOLDER_RECHECKS)]time.Duration{}

@(test)
holder_sock_names :: proc(t: ^testing.T) {
	testing.expect(t, core.holder_sock_name_ok("holder-0123abcd.sock"))
	for bad in ([]string{"holder-0123ABCD.sock", "holder-0123abc.sock", "holder-0123abcde.sock", "holder-0123abcd.sock.x", "core.sock", "holder-../ab.sock", "xholder-0123abcd.sock", ""}) {
		testing.expectf(t, !core.holder_sock_name_ok(bad), "%q accepted", bad)
	}
}

@(test)
held_output_offsets :: proc(t: ^testing.T) {
	cases := []struct {
		next, start: u64,
		n:           int,
		skip:        int,
		gap:         bool,
	} {
		{100, 100, 10, 0, false}, // contiguous
		{100, 95, 10, 5, false}, // overlap: the first 5 were received
		{100, 90, 10, 10, false}, // all of it was received
		{100, 50, 10, 10, false},
		{100, 101, 10, 0, true}, // a byte never came
		{0, 0, 0, 0, false},
		{max(u64), 0, 10, 10, false}, // no overflow
	}
	for c, i in cases {
		skip, gap := core.held_output_place(c.next, c.start, c.n)
		testing.expectf(t, skip == c.skip && gap == c.gap, "case %d: skip %d gap %v", i, skip, gap)
	}
}

@(test)
held_tail_offsets :: proc(t: ^testing.T) {
	cases := []struct {
		snap, start, end: u64,
		skip:             int,
		exact, ok:        bool,
	} {
		{100, 100, 150, 0, true, true}, // the tail starts at the snapshot: exact
		{100, 60, 150, 40, true, true}, // skip the overlap
		{150, 60, 150, 90, true, true}, // nothing printed since
		{100, 120, 150, 0, false, true}, // 20 bytes lost (the tail's cap): inexact, the whole tail
		{200, 60, 150, 0, false, false}, // a snapshot ahead of the holder: not this terminal's
		{100, 160, 150, 0, false, false}, // a tail ending before it starts
		{0, 0, 0, 0, true, true},
	}
	for c, i in cases {
		skip, exact, ok := core.held_tail_skip(c.snap, c.start, c.end)
		testing.expectf(t, skip == c.skip && exact == c.exact && ok == c.ok, "case %d: %d %v %v", i, skip, exact, ok)
	}
}

@(test)
handover_parse_rules :: proc(t: ^testing.T) {
	SHA :: "abababababababababababababababababababababababababababababababab"
	sha := SHA
	good := fmt.tprintf(`{{"v":1,"min_reader":1,"holder":"aa","written":9,"terminals":[{{"term":3,"offset":10,"sha256":"%s","format":"ghostsnp/1","inexact":false}}]}}`, sha)
	f, ok, why := core.handover_parse(good)
	testing.expect(t, ok, why)
	testing.expect(t, len(f.terminals) == 1 && f.terminals[0].term == 3 && f.terminals[0].offset == 10)
	testing.expect_value(t, f.holder, "aa")
	bad := []string {
		"",
		"[1]",
		"{not json",
		strings.repeat("[", 10000, context.temp_allocator), // a depth bomb
		`{"v":1,"terminals":[{"term":0,"offset":1,"sha256":"` + SHA + `"}]}`, // id 0
		`{"v":1,"terminals":[{"term":4294967296,"offset":1,"sha256":"` + SHA + `"}]}`, // past u32
		`{"v":1,"terminals":[{"term":-1,"offset":1,"sha256":"` + SHA + `"}]}`,
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"` + SHA + `"},{"term":3,"offset":1,"sha256":"` + SHA + `"}]}`, // twice
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"abc"}]}`, // short hash
		`{"v":1,"terminals":[{"term":3,"offset":1,"sha256":"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"}]}`, // not hex
		`{"v":1,"terminals":[{"term":"3","offset":1,"sha256":"` + SHA + `"}]}`, // wrong type
		"{\"v\":1,\"holder\":\"\xff\"}", // invalid UTF-8
	}
	for b, i in bad {
		_, bok, _ := core.handover_parse(b)
		testing.expectf(t, !bok, "bad case %d accepted", i)
	}
}

// §7.2 P4: a query in bytes replayed at adopt gets no reply; one in live output does.
@(test)
replayed_queries_dropped :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	term := new(core.Term)
	defer free(term)
	testing.expect(t, core.term_init(term, 40, 4))
	defer core.term_free(term)
	core.term_feed_replayed(term, transmute([]u8)string("hi\x1b[c\x1b[6n\x1b]11;?\x07"))
	testing.expect_value(t, term.replies_dropped, 3)
	testing.expect(t, !term.mute_replies)
	before := term.replies_dropped
	q := "\x1b[c"
	gh.terminal_vt_write(term.gt, raw_data(q), len(q)) // live: answered (to a closed pty here)
	testing.expect_value(t, term.replies_dropped, before)
}

// Held ids in workspace.json: written for a running held tab while the holder keeps sessions,
// read back into the restored tabs (pi tab, shells, Home), and refused when out of range.
@(test)
held_ids_persist :: proc(t: ^testing.T) {
	context.allocator = tk_window_reset()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	proj := fmt.aprintf("%s/deckhand-held-%d", strings.trim_right(tmp, "/"), os.get_pid())
	os.make_directory_all(proj)
	defer os.remove(proj)

	text := fmt.tprintf(`{{"v":1,"projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"hhhh-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":7,"readonly":true}},{{"kind":"shell","title":"a","cwd":"%s","held":8}},{{"kind":"shell","title":"b","cwd":"%s","held":4294967296}},{{"kind":"shell","title":"c","cwd":"%s","held":0}}],"active_tab":1}}]}}`, proj, proj, proj, proj, proj, proj)
	testing.expect_value(t, core.workspace_restore(text), "")
	testing.expect_value(t, len(state.open_sessions), 1)
	if len(state.open_sessions) != 1 do return
	s := &state.open_sessions[0]
	testing.expect_value(t, len(s.tabs), 4)
	if len(s.tabs) != 4 do return
	testing.expect_value(t, s.tabs[0].held, u32(7))
	testing.expect(t, !s.tabs[0].kind.(core.Pi_Tab).readonly) // an older file's read-only mark: ignored (read-only chats were removed)
	testing.expect_value(t, s.tabs[1].held, u32(8))
	testing.expect_value(t, s.tabs[2].held, u32(0)) // past u32: refused
	testing.expect_value(t, s.tabs[3].held, u32(0))

	// written only while the holder keeps sessions, and only for running held terminals
	x := core.new_term(s.tabs[1].id)
	x.running = true
	x.pty.held = 8
	testing.expect(t, !strings.contains(core.workspace_json(), `"held"`))
	core.hc.handover = true
	saved := core.workspace_json()
	core.hc.handover = false
	testing.expect(t, strings.contains(saved, `"held":8`), saved)
	testing.expect(t, !strings.contains(saved, `"held":7`), saved) // the pi tab did not start here
	x.pty.held = 0 // never a RELEASE from a test
	x.running = false
}

// A holder socket that answers but gives no WELCOME (refused, another wire after an update, too
// slow, a bad TAIL) means a holder runs there with its sessions: no second holder is launched
// (restored tabs would start duplicates of what it runs); the app runs without one, and says so.
@(test)
holder_answered_no_second_launch :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Refuse}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	toast_clear()
	testing.expect(t, !core.holder_client_start(), "attached to something")
	files, _ := os.read_all_directory_by_path(f.dir, context.temp_allocator)
	for x in files do testing.expectf(t, !core.holder_sock_name_ok(x.name) || x.name == "holder-0000fa01.sock", "a second holder: %s", x.name)
	testing.expect(t, os.exists(f.path), "the answering holder's socket is kept")
	testing.expect(t, strings.contains(toast.text, "session holder"), toast.text)
	testing.expect(t, !core.holder_wanted(), "new tabs run on their own PTYs")
}

// A holder whose code is not ours (an older build signed otherwise) gets nothing, not even a HELLO:
// no second holder starts beside it, and the user is asked once whether to replace it. "No" runs
// on without one; "yes" signals only a process that runs a holder binary (here the fake is this
// test binary: refused).
@(test)
holder_other_build_asked :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	when core.TEST_HOOKS do core.holder_peer_ids = trust.CORE_IDS // the fake's own identifier is not the holder's
	toast_clear()
	testing.expect(t, !core.holder_client_start(), "attached to another build's holder")
	testing.expect_value(t, core.state.holder_ask.pid, i32(posix.getpid()))
	testing.expect_value(t, len(core.fake_holder_got(&f)), 0)
	testing.expect(t, !sync.atomic_load(&f.helloed), "a HELLO went to another build's holder")
	files, _ := os.read_all_directory_by_path(f.dir, context.temp_allocator)
	for x in files do testing.expectf(t, !core.holder_sock_name_ok(x.name) || x.name == "holder-0000fa01.sock", "a second holder: %s", x.name)
	r := core.run_command(core.Holder_Replace{stop = true}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "gone"), r.error) // not a holder binary: never signalled
	core.state.holder_ask = {pid = i32(posix.getpid())}
	r = core.run_command(core.Holder_Replace{stop = false}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, core.state.holder_ask, core.Holder_Ask{})
	testing.expect(t, strings.contains(toast.text, "without a session holder"), toast.text)
	testing.expect(t, !core.holder_wanted(), "new tabs run on their own PTYs")
}

// A holder that waits for the Deckhand an update relaunches (REFUSED{secret}) runs every kept
// session: like any holder that answers without a WELCOME, the restored tabs it keeps must wait
// for it (hc.unreachable: held_away, their held ids saved again), never start a second copy.
@(test)
holder_refused_secret_unreachable :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Refuse, refuse_code = "secret"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	toast_clear()
	testing.expect(t, !core.holder_client_start(), "attached to something")
	testing.expect(t, core.hc.refused_secret)
	testing.expect(t, core.hc.unreachable, "not taken for a holder that keeps sessions")
	testing.expect(t, strings.contains(toast.text, "update"), toast.text)
	testing.expect(t, !strings.contains(toast.text, "another copy"), toast.text) // it may be the successor itself
	testing.expect(t, !core.holder_wanted(), "new tabs run on their own PTYs")
}

// The reservation lapses after SUCCESSOR_TTL (the successor never came, or this was it without
// its secret): the attach is tried again then, once, and the tabs that waited are adopted.
@(test)
holder_refused_secret_retried :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Refuse, refuse_code = "secret"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	testing.expect(t, !core.holder_client_start())
	core.holder_successor_retry_tick()
	testing.expect(t, !core.hc.on, "retried before the reservation lapsed")
	testing.expect(t, core.hc.successor_retry != {}, "no retry planned")
	f.mode = .Welcome // the reservation lapsed: the holder welcomes anyone
	core.hc.successor_retry = time.tick_now()
	core.holder_successor_retry_tick()
	testing.expect(t, core.hc.on, "not attached on the retry")
	testing.expect(t, !core.hc.unreachable)
	testing.expect(t, core.hc.adopt_done, "the retry's adopt did not run")
}

// A dead holder's socket (nobody listening: kill -9) is removed, and with keep_sessions off it
// does not use up the one start of this run: turning the setting on later still starts one.
@(test)
holder_stale_socket_removed :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{no_listen = true}
	core.fake_holder_start(t, &f, keep = false)
	defer core.fake_holder_stop(&f)
	stale := fmt.tprintf("%s/holder-0000dead.sock", f.dir)
	fd, ok := core.sock_listen(stale)
	testing.expect(t, ok)
	core.sock_close(fd) // the file stays; a connect is refused
	was := core.HOLDER_RECHECKS
	core.HOLDER_RECHECKS = RECHECKS_NOW
	defer core.HOLDER_RECHECKS = was
	testing.expect(t, !core.holder_client_start())
	testing.expect(t, !os.exists(stale), "the dead holder's socket is removed")
	testing.expect(t, !core.hc.tried, "the start is not used up")
}

// A holder started mid-run (keep_sessions turned on, then the first new tab) writes tokens.json
// from then on, as one attached at launch does: else a quit and relaunch finds no tokens for
// the tabs it spawned (pi "can't reach Deckhand").
@(test)
holder_midrun_writes_tokens :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, previous = "none"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	testing.expect(t, core.holder_wanted(), "attached")
	core.socket_tokens_bind(101, 1, {kind = .Shell})
	path := fmt.tprintf("%s/tokens.json", core.home_root)
	_, ok, why := core.macfile_read(path, core.TOKENS_KIND, f.key[:], context.temp_allocator)
	testing.expect(t, ok, why)
}

// A send that times out part-way (the holder stopped reading) leaves half a frame on the wire:
// the connection is done for, the holder lost (never more frames after the half one).
@(test)
holder_partial_send_loses :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, previous = "none", no_read = true}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	testing.expect(t, core.holder_wanted(), "attached")
	big := make([]u8, 4 << 20)
	defer delete(big)
	core.holder_input(1, big) // fills the socket buffer, then times out
	testing.expect(t, core.wait_until(2000, proc() -> bool {return sync.atomic_load(&core.hc.lost)}), "the holder is lost after a partial send")
}

// §7.7 "disk full while writing the handover: abort before GOODBYE; sessions kept": when the
// handover folder can't be written, no GOODBYE goes out and neither does a RELEASE at close:
// the held tabs run on (the next launch restores them crash-style, from the tails).
@(test)
holder_handover_unwritable_keeps :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, previous = "none"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	testing.expect(t, core.holder_wanted(), "attached")
	h := new(core.Held)
	h.id, h.spawn, h.pid = 5, .Spawned, i32(os.get_pid())
	core.hc.held[5] = h
	x := core.new_term(9101)
	x.running, x.pty = true, core.Pty{fd = -1, held = 5}
	defer {
		x.pty.held, x.running = 0, false
		core.drop_term(9101)
	}
	// the handover folder is a file: it cannot be made
	_ = os.write_entire_file(fmt.tprintf("%s/handover", core.home_root), transmute([]u8)string("x"))
	core.holder_handover()
	testing.expect(t, core.holder_keeps_sessions(), "the held tabs are saved as held")
	core.pty_close(&x.pty) // close_all
	time.sleep(150 * time.Millisecond)
	testing.expect_value(t, core.fake_holder_count(&f, .Goodbye), 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Release), 0)
}

// #135: a separate core's clean stop with no held tab (holder_handover has nothing to hand over)
// still says GOODBYE, so the holder records a handover, not a crash; once only.
@(test)
holder_clean_stop_says_goodbye :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, previous = "none"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	testing.expect(t, core.holder_wanted(), "attached")
	testing.expect(t, !core.holder_handover(), "no held tab: nothing handed over")
	core.holder_stop_clean()
	core.holder_stop_clean()
	for i := 0; i < 200 && core.fake_holder_count(&f, .Goodbye) == 0; i += 1 do time.sleep(10 * time.Millisecond)
	time.sleep(50 * time.Millisecond) // a second one would be there by now
	got := core.fake_holder_got(&f)
	n := 0
	for g in got do if g.kind == .Goodbye {
		n += 1
		testing.expect_value(t, g.mode, "handover")
	}
	testing.expect_value(t, n, 1)
}

// Review of #137: an update's quit with nothing handed over keeps the old crash-style end (no
// GOODBYE), so the holder's supervisor still relaunches a core if the successor never comes.
@(test)
holder_clean_stop_not_at_handover :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, previous = "none"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	testing.expect(t, core.holder_wanted(), "attached")
	when core.TEST_HOOKS {
		core.core_handover_quit_set(true)
		defer core.core_handover_quit_set(false)
		testing.expect(t, !core.holder_handover(), "no held tab: nothing handed over")
		core.holder_stop_clean()
		time.sleep(150 * time.Millisecond)
		testing.expect_value(t, core.fake_holder_count(&f, .Goodbye), 0)
	}
}

// ---- adopt at launch, against a fake holder ----

@(private = "file")
fake_term :: proc(id: i64, tail: string) -> hw.Welcome_Terminal {
	return {id = id, pid = i64(os.get_pid()), pgid = i64(os.get_pid()), cols = 80, rows = 24, offset = u64(len(tail))}
}

// A clean State, the fake's tokens.json written as an earlier run would have (binds: term ->
// what it was started as), then workspace `text` restored and holder_adopt_all run.
@(private = "file")
adopt_run :: proc(t: ^testing.T, f: ^core.Fake_Holder, text: string, binds: map[u32]core.Held_Start, clean := true, tokens := true) {
	for _, x in core.terms {
		x.pty.held, x.running = 0, false // never a RELEASE or kill from here
		core.term_free(x)
		free(x)
	}
	clear(&core.terms)
	context.allocator = tk_window_reset()
	state.settings = {keep_sessions = true}
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
	path := fmt.tprintf("%s/tokens.json", core.home_root)
	core.socket_tokens_enable(path, f.key[:])
	tab := u64(900)
	for term, st in binds {
		tab += 1
		core.socket_tokens_bind(tab, term, st)
	}
	core.socket_tokens_disable(false)
	if !tokens do os.remove(path) // removed (or failing its MAC): nothing authenticated says what a terminal is
	testing.expect_value(t, core.workspace_restore(text), "")
	core.persist.restored_clean = clean
	core.holder_adopt_all()
}

@(private = "file")
adopt_proj :: proc() -> string {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	proj := fmt.aprintf("%s/deckhand-adopt-%d", strings.trim_right(tmp, "/"), os.get_pid())
	os.make_directory_all(proj)
	return proj
}

// What a terminal was started as comes from the MAC'd tokens.json: a pi tab keeps the extensions
// it started with (no false restart offer), Atlas keeps its applied model; a terminal mapped to another kind of tab (a
// Claude into a shell tab) is not adopted; entries for terminals the holder no longer lists go.
@(test)
holder_adopt_checks_start :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "pi\r\n"), fake_term(4, "claude\r\n"), fake_term(5, "atlas\r\n")}, tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("claude\r\n"), transmute([]u8)string("atlas\r\n")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi, extras = 9}
	binds[4] = {kind = .Claude}
	binds[5] = {kind = .Pi}
	binds[6] = {kind = .Shell} // gone from the holder
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"shell","title":"a","cwd":"%s","held":4}}],"active_tab":0}}],"home":{{"pi_session_id":"hhhh-home","held":5,"model_applied":"m-applied"}}}}`, f.instance, proj, proj, proj, proj)
	delete(core.agent_model_starting)
	core.agent_model_starting = strings.clone("m-other")
	adopt_run(t, &f, text, binds)
	s: ^core.Open_Session
	for &x in state.open_sessions do if !x.home do s = &x
	testing.expect(t, s != nil && len(s.tabs) == 2, "restored")
	if s == nil || len(s.tabs) != 2 do return
	testing.expect_value(t, s.tabs[0].status, core.Tab_Status.Running)
	testing.expect_value(t, s.tabs[0].reload.extras, u64(9))
	testing.expect_value(t, s.tabs[1].status, core.Tab_Status.Not_Started) // a Claude is not a shell tab
	testing.expect(t, core.term_of(s.tabs[1].id) == nil, "not adopted")
	hs := core.home_session()
	testing.expect(t, hs != nil && hs.tabs[0].status == .Running, "Atlas adopted")
	testing.expect_value(t, core.agent_model_starting, "m-applied")
	_, f6 := core.socket_tokens_start_of(6)
	testing.expect(t, !f6, "term 6 is no longer listed: pruned")
}

// Regression for #281: after a Deckhand Core upgrade handover, adopted pi/Atlas tabs whose
// bundled integrations/pi stamp differs from the new core's (including 0 from a pre-stamp core)
// are flagged integration_stale and surface the Restart bar ("Deckhand updated"), while tabs
// matching the new core's stamp are not flagged.
@(test)
holder_adopt_flags_outdated_pi_integration :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	tmp_base, terr := os.make_directory_temp("", "dh-int-adopt-*", context.temp_allocator)
	testing.expect(t, terr == nil, "temp dir")
	defer os.remove_all(tmp_base)
	make_int :: proc(root, body: string) {
		os.make_directory_all(fmt.tprintf("%s/extensions/desk", root))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", root), transmute([]u8)string(`{"v":1,"extensions":[{"name":"desk","required":true,"does":"desk"}]}`))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions/desk/index.ts", root), transmute([]u8)body)
	}
	int_v1 := fmt.tprintf("%s/core-v1/pi", tmp_base)
	int_v1_copy := fmt.tprintf("%s/core-v1-copy/pi", tmp_base)
	int_v2 := fmt.tprintf("%s/core-v2/pi", tmp_base)
	make_int(int_v1, "// desk v1\n")
	make_int(int_v1_copy, "// desk v1\n")
	make_int(int_v2, "// desk v2\n")

	saved_ov := core.pi_integration_override
	defer {
		core.pi_integration_override = saved_ov
		core.pi_integration_forget()
	}
	core.pi_integration_override = int_v1
	core.pi_integration_forget()
	stamp_v1 := core.pi_integration_stamp()
	testing.expect(t, stamp_v1 != 0, "v1 stamp non-zero")

	// Identical content in a different core path keeps the exact same stamp (no false restart bar).
	core.pi_integration_override = int_v1_copy
	core.pi_integration_forget()
	testing.expect_value(t, core.pi_integration_stamp(), stamp_v1)

	// Updated integration content produces a distinct stamp.
	core.pi_integration_override = int_v2
	core.pi_integration_forget()
	stamp_v2 := core.pi_integration_stamp()
	testing.expect(t, stamp_v2 != 0 && stamp_v2 != stamp_v1, "v2 stamp differs from v1")
	extras_now := core.pi_integration_extras()

	f := core.Fake_Holder{
		mode = .Welcome,
		terms = {fake_term(3, "pi-old\r\n"), fake_term(4, "pi-cur\r\n"), fake_term(5, "atlas-legacy\r\n")},
		tails = {transmute([]u8)string("pi-old\r\n"), transmute([]u8)string("pi-cur\r\n"), transmute([]u8)string("atlas-legacy\r\n")},
	}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi, extras = extras_now, integration = stamp_v1} // old core with stamp
	binds[4] = {kind = .Pi, extras = extras_now, integration = stamp_v2} // already on new core
	binds[5] = {kind = .Pi, extras = extras_now, integration = 0}        // pre-stamp core (0.11.4)
	text := fmt.tprintf(
		`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[` +
		`{{"pi_session_id":"old-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}},` +
		`{{"pi_session_id":"cur-2","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":4}}],"active_tab":0}}` +
		`],"home":{{"pi_session_id":"atlas-3","held":5}}}}`,
		f.instance, proj, proj, proj, proj, proj,
	)
	adopt_run(t, &f, text, binds)

	old_tab, cur_tab: ^core.Tab
	for &s in state.open_sessions {
		if s.home do continue
		if s.pi_session_id == "old-1" do old_tab = &s.tabs[0]
		if s.pi_session_id == "cur-2" do cur_tab = &s.tabs[0]
	}
	hs := core.home_session()
	testing.expect(t, old_tab != nil && cur_tab != nil && hs != nil, "all 3 sessions restored")
	if old_tab == nil || cur_tab == nil || hs == nil do return
	atlas_tab := &hs.tabs[0]

	testing.expect(t, old_tab.reload.integration_stale && core.reload_outdated(old_tab), "old core pi tab flagged stale")
	testing.expect(t, atlas_tab.reload.integration_stale && core.reload_outdated(atlas_tab), "pre-stamp Atlas tab flagged stale")
	testing.expect(t, !cur_tab.reload.integration_stale && !core.reload_outdated(cur_tab), "current core pi tab not flagged")

	// Original integration stamp is preserved in tokens.json for a subsequent handover.
	s3, f3 := core.socket_tokens_start_of(3)
	testing.expect(t, f3 && s3.integration == stamp_v1, "v1 stamp preserved across adopt")

	// Restart bar shows "Deckhand updated" for the 2 outdated tabs.
	old_tab.agent = .Idle
	atlas_tab.agent = .Idle
	cur_tab.agent = .Idle
	testing.expect(t, core.restart_bar_shows(), "restart bar shows after upgrade handover")
	msg, can := core.reload_message(true)
	testing.expect(t, can && strings.has_prefix(msg, "Deckhand updated — Restart 2 idle tabs"), msg)
}

// After an update, pi tabs that load the integration through <data>/core/current take changed
// content with /reload (the reload bar: "Deckhand updated — Reload N idle tabs"), never a restart;
// with the same content nothing is offered. A tab on an older version's own folder, or adopted
// from a core that kept no record of its folder, is offered a restart even with the same content,
// and keeps the collection of old versions from removing what it uses (core_collect_keep).
@(test)
holder_adopt_pi_tabs_follow_current :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, terr := os.make_directory_temp("", "dh-follow-*", context.temp_allocator)
	testing.expect(t, terr == nil, "temp dir")
	defer os.remove_all(root)
	vdir := fmt.tprintf("%s/core", root)
	old_key, new_key := "0.1.0-aaaaaaaaaaaa", "0.2.0-bbbbbbbbbbbb"
	rel := "Deckhand Core.app/Contents/Resources/integrations/pi"
	make_int :: proc(root, body: string) {
		os.make_directory_all(fmt.tprintf("%s/extensions/desk", root))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions.json", root), transmute([]u8)string(`{"v":1,"extensions":[{"name":"desk","required":true,"does":"desk"}]}`))
		_ = os.write_entire_file(fmt.tprintf("%s/extensions/desk/index.ts", root), transmute([]u8)body)
	}
	make_int(fmt.tprintf("%s/%s/%s", vdir, old_key, rel), "// desk v1\n")
	new_int := fmt.tprintf("%s/%s/%s", vdir, new_key, rel)
	make_int(new_int, "// desk v2\n")
	testing.expect_value(t, core.core_make_current(vdir, old_key), "")
	testing.expect_value(t, core.core_make_current(vdir, new_key), "") // the update
	saved_ov := core.pi_integration_override
	defer {
		core.pi_integration_override = saved_ov
		core.pi_integration_forget()
	}
	core.pi_integration_override = fmt.tprintf("%s/%s/%s", vdir, old_key, rel)
	core.pi_integration_forget()
	stamp_v1 := core.pi_integration_stamp()
	core.pi_integration_override = new_int // this core: the new version, current
	core.pi_integration_forget()
	stamp_v2 := core.pi_integration_stamp()
	testing.expect(t, stamp_v1 != 0 && stamp_v2 != 0 && stamp_v1 != stamp_v2, "the update changed the integration")
	old_build, _ := core.core_key_build(old_key)
	new_build, _ := core.core_key_build(new_key)
	extras := core.pi_integration_extras()

	f := core.Fake_Holder{
		mode = .Welcome,
		terms = {fake_term(3, "a\r\n"), fake_term(4, "b\r\n"), fake_term(5, "c\r\n"), fake_term(6, "d\r\n")},
		tails = {transmute([]u8)string("a\r\n"), transmute([]u8)string("b\r\n"), transmute([]u8)string("c\r\n"), transmute([]u8)string("d\r\n")},
	}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi, extras = extras, integration = stamp_v1, origin = .Link, build = old_build} // through current, before the update
	binds[4] = {kind = .Pi, extras = extras, integration = stamp_v2, origin = .Link, build = new_build} // through current, already the new content
	binds[5] = {kind = .Pi, extras = extras, integration = stamp_v2, origin = .Version, build = old_build} // the old version's own folder, same content
	binds[6] = {kind = .Pi, extras = extras, integration = stamp_v2} // an older core's record: no folder
	text := fmt.tprintf(
		`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[` +
		`{{"pi_session_id":"link-old","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}},` +
		`{{"pi_session_id":"link-new","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":4}}],"active_tab":0}},` +
		`{{"pi_session_id":"version-old","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":5}}],"active_tab":0}},` +
		`{{"pi_session_id":"unknown","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":6}}],"active_tab":0}}` +
		`]}}`,
		f.instance, proj, proj, proj, proj, proj, proj, proj, proj, proj,
	)
	adopt_run(t, &f, text, binds)
	tabs: map[string]^core.Tab
	defer delete(tabs)
	for &s in state.open_sessions do if !s.home && len(s.tabs) > 0 do tabs[s.pi_session_id] = &s.tabs[0]
	link_old, link_new, version_old, unknown := tabs["link-old"], tabs["link-new"], tabs["version-old"], tabs["unknown"]
	testing.expect(t, link_old != nil && link_new != nil && version_old != nil && unknown != nil, "all four adopted")
	if link_old == nil || link_new == nil || version_old == nil || unknown == nil do return
	for x in ([]^core.Tab{link_old, link_new, version_old, unknown}) {
		testing.expect_value(t, x.status, core.Tab_Status.Running)
		x.agent = .Idle
	}
	// through current, content changed: a reload, not a restart
	testing.expect(t, link_old.reload.stale && !link_old.reload.integration_stale && !core.reload_outdated(link_old), "link tab with changed content: reload")
	testing.expect_value(t, link_old.reload.origin, core.Pi_Origin.Link)
	// through current, same content: nothing
	testing.expect(t, !link_new.reload.stale && !core.reload_outdated(link_new), "link tab with the same content: nothing")
	// the old version's folder and no record: a restart, though the content is the same
	testing.expect(t, !version_old.reload.stale && core.reload_outdated(version_old), "old version's folder: restart")
	testing.expect(t, !unknown.reload.stale && core.reload_outdated(unknown), "unknown folder: restart")
	msg, can := core.reload_message(false)
	testing.expect(t, core.reload_bar_shows() && can && strings.has_prefix(msg, "Deckhand updated — Reload 1 idle tab"), msg)
	rmsg, rcan := core.reload_message(true)
	testing.expect(t, core.restart_bar_shows() && rcan && strings.has_prefix(rmsg, "Deckhand updated — Restart 2 idle tabs"), rmsg)
	// the records stay for the next handover
	s3, f3 := core.socket_tokens_start_of(3)
	testing.expect(t, f3 && s3.origin == .Link && s3.build == old_build && s3.integration == stamp_v1, "link record kept")
	// the collection keeps the old version's folder for its tab, and nothing goes while a tab of
	// unknown folder runs
	keep, unk := core.core_collect_keep()
	testing.expect(t, unk, "a tab of unknown folder")
	testing.expect(t, len(keep) == 1 && keep[0] == old_build, "the old version's tab keeps it")
	unknown.status = .Exited
	_, unk = core.core_collect_keep()
	testing.expect(t, !unk, "known once that tab ended")
	// a reload with another -e list than a start passes now loaded the old list: no restamp, a restart
	names := link_old.reload.names
	link_old.reload.names = 12345
	core.reload_took_integration(link_old)
	testing.expect(t, link_old.reload.integration == stamp_v1 && link_old.reload.integration_stale, "another -e list: restart, no restamp")
	link_old.reload.names, link_old.reload.integration_stale = names, false
	// the reload went through: the tab runs the new content, its record too
	core.reload_took_integration(link_old)
	testing.expect_value(t, link_old.reload.integration, stamp_v2)
	testing.expect_value(t, link_old.reload.build, new_build)
	s3, f3 = core.socket_tokens_start_of(3)
	testing.expect(t, f3 && s3.integration == stamp_v2 && s3.build == new_build, "record restamped")
}

// The collection's keep list (core_collect_keep) beyond the open pi tabs: a pi terminal kept
// running unseen keeps its version folder; one with no record of how it started, a tab waiting for
// a holder that did not attach, and a holder that did not attach or was lost stop every removal.
@(test)
holder_collect_keep_kept_and_away :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	old_key :: "0.1.0-aaaaaaaaaaaa"
	old_build, _ := core.core_key_build(old_key)
	f := core.Fake_Holder{
		mode = .Welcome,
		terms = {fake_term(3, "a\r\n"), fake_term(4, "b\r\n")},
		tails = {transmute([]u8)string("a\r\n"), transmute([]u8)string("b\r\n")},
	}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi, origin = .Version, build = old_build} // no tab claims it: kept unseen
	// term 4: no record at all, no tab: kept unseen
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[]}}`, f.instance, proj)
	adopt_run(t, &f, text, binds, clean = false)
	kept := 0
	for _, h in core.hc.held do if h.kept do kept += 1
	testing.expect_value(t, kept, 2)
	keep, unk := core.core_collect_keep()
	testing.expect(t, unk, "a kept terminal with no record: unknown")
	testing.expect(t, len(keep) == 1 && keep[0] == old_build, "the kept pi keeps its version")
	core.hc.held[4].eof = true // it ended
	keep, unk = core.core_collect_keep()
	testing.expect(t, !unk && len(keep) == 1 && keep[0] == old_build, "known once it ended")
	// a tab waiting for a holder that kept its process (held_away)
	tab := core.Tab{id = 77, kind = core.Shell_Tab{}, held_away = 9}
	append(&state.open_sessions, core.Open_Session{id = 76})
	append(&state.open_sessions[len(state.open_sessions) - 1].tabs, tab)
	_, unk = core.core_collect_keep()
	testing.expect(t, unk, "a tab waiting for a holder: unknown")
	state.open_sessions[len(state.open_sessions) - 1].tabs[0].held_away = 0
	_, unk = core.core_collect_keep()
	testing.expect(t, !unk, "known again")
	// a holder that answered but did not attach, or was lost
	core.hc.unreachable = true
	_, unk = core.core_collect_keep()
	testing.expect(t, unk, "an unreachable holder: unknown")
	core.hc.unreachable = false
	core.hc.lost = true
	_, unk = core.core_collect_keep()
	testing.expect(t, unk, "a lost holder: unknown")
	core.hc.lost = false
}

// A Codex tab's codex is recorded as "codex" (tokens.json, MAC'd), not "claude": a saved tab
// relabelled from "codex" to "claude" (workspace.json is not MAC'd) never adopts a running codex as
// a Claude tab (Claude's looser composer rule), nor the reverse; a Codex tab adopts its own.
@(test)
holder_adopt_codex_kind :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "pi\r\n"), fake_term(4, "codex\r\n"), fake_term(5, "codex\r\n"), fake_term(6, "claude\r\n")}, tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("codex\r\n"), transmute([]u8)string("codex\r\n"), transmute([]u8)string("claude\r\n")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	binds[4] = {kind = .Codex} // relabelled "claude" below
	binds[5] = {kind = .Codex}
	binds[6] = {kind = .Claude} // relabelled "codex" below
	id1, id2, id3 := "01a1d0d6-5353-7ff3-9308-ff91070ad531", "01a1d0d6-5353-7ff3-9308-ff91070ad532", "01a1d0d6-5353-7ff3-9308-ff91070ad533"
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"claude","claude_session_id":"%s","held":4}},{{"kind":"codex","claude_session_id":"%s","held":5}},{{"kind":"codex","claude_session_id":"%s","held":6}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj, id1, id2, id3)
	adopt_run(t, &f, text, binds)
	s: ^core.Open_Session
	for &x in state.open_sessions do if !x.home do s = &x
	testing.expect(t, s != nil && len(s.tabs) == 4, "restored")
	if s == nil || len(s.tabs) != 4 do return
	testing.expect_value(t, s.tabs[0].status, core.Tab_Status.Running)
	testing.expect(t, core.term_of(s.tabs[1].id) == nil, "a codex never adopted as a Claude tab")
	testing.expect(t, core.tab_harness(s.tabs[2]) == .Codex && core.term_of(s.tabs[2].id) != nil, "a Codex tab adopts its codex")
	testing.expect(t, core.term_of(s.tabs[3].id) == nil, "a claude never adopted as a Codex tab")
	st, _ := core.socket_tokens_start_of(5)
	testing.expect_value(t, st.kind, core.Held_Kind.Codex)
}

// A plain Codex tab (an old Codex, codex.odin) keeps its mark across a relaunch: tokens.json says
// it started plain, whatever its token trust and whatever codex is on disk now (none here), so a
// prompt is still refused rather than queued for hooks it never had; and the record says so again
// for the next relaunch. A Codex tab started with hooks is not marked.
@(test)
holder_adopt_codex_plain :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "pi\r\n"), fake_term(4, "codex\r\n"), fake_term(5, "codex\r\n")}, tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("codex\r\n"), transmute([]u8)string("codex\r\n")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	binds[4] = {kind = .Codex, plain = {0, 160, 2}}
	binds[5] = {kind = .Codex}
	id1, id2 := "01a1d0d6-5353-7ff3-9308-ff91070ad541", "01a1d0d6-5353-7ff3-9308-ff91070ad542"
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"codex","claude_session_id":"%s","held":4}},{{"kind":"codex","claude_session_id":"%s","held":5}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj, id1, id2)
	adopt_run(t, &f, text, binds)
	s: ^core.Open_Session
	for &x in state.open_sessions do if !x.home do s = &x
	testing.expect(t, s != nil && len(s.tabs) == 3, "restored")
	if s == nil || len(s.tabs) != 3 do return
	plain, full := s.tabs[1].id, s.tabs[2].id
	testing.expect(t, core.term_of(plain) != nil && core.term_of(full) != nil, "both adopted")
	testing.expect_value(t, core.codex_plain_version(plain), "0.160.2")
	testing.expect_value(t, core.codex_plain_version(full), "")
	r := core.run_command(core.Claude_Prompt{tab_id = plain, text = "hello"}, {kind = .Control})
	testing.expect_value(t, r.error, core.CODEX_PLAIN_REFUSAL)
	st4, _ := core.socket_tokens_start_of(4)
	st5, _ := core.socket_tokens_start_of(5)
	testing.expect(t, st4.plain == {0, 160, 2} && st5.plain == {}, fmt.tprint("the records after the adoption:", st4, st5))
	for tab in s.tabs do if x := core.term_of(tab.id); x != nil do x.pty.held, x.running = 0, false // never a RELEASE from a test
}

// No authenticated record (tokens.json removed, or failing its MAC): workspace.json alone never
// decides what a live agent process is, so no held pi, Claude or Codex is adopted into an agent tab
// (the path of a terminal tokens.json does not vouch for: not adopted, the tab starts afresh when
// shown); a shell tab still adopts its shell.
@(test)
holder_adopt_needs_record :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "pi\r\n"), fake_term(4, "codex\r\n"), fake_term(5, "sh\r\n")}, tails = {transmute([]u8)string("pi\r\n"), transmute([]u8)string("codex\r\n"), transmute([]u8)string("sh\r\n")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	binds[4] = {kind = .Codex}
	binds[5] = {kind = .Shell}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"aaaa-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"claude","claude_session_id":"01a1d0d6-5353-7ff3-9308-ff91070ad531","held":4}},{{"kind":"shell","title":"a","cwd":"%s","held":5}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj, proj)
	adopt_run(t, &f, text, binds, clean = false, tokens = false)
	s: ^core.Open_Session
	for &x in state.open_sessions do if !x.home do s = &x
	testing.expect(t, s != nil && len(s.tabs) == 3, "restored")
	if s == nil || len(s.tabs) != 3 do return
	testing.expect(t, core.term_of(s.tabs[0].id) == nil, "no pi adopted without a record")
	testing.expect(t, core.term_of(s.tabs[1].id) == nil, "a relabelled codex is never adopted as a Claude tab")
	testing.expect_value(t, s.tabs[2].status, core.Tab_Status.Running) // a shell has no harness
}

// Terminals no restored tab claims are hung up only when that is known to be safe: the saved
// workspace restored cleanly and listed them (or they already ended). Otherwise (--fresh, a
// workspace moved aside, a crash before the first save) they keep running in the holder, their
// output not kept by the app, and a toast says so: a launch never hangs up a kept pi or Claude
// it knows nothing about.
@(test)
holder_unclaimed_kept :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	ended := fake_term(7, "")
	ended.exit = hw.Exit_Status{code = 0}
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, ""), ended}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	toast_clear()
	adopt_run(t, &f, `{"v":1,"projects":[],"open_sessions":[]}`, nil, clean = false) // as --fresh
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Release, 7) >= 1 do break
		time.sleep(5 * time.Millisecond)
	}
	time.sleep(80 * time.Millisecond)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 3), 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 7), 1) // it ended: nothing to lose
	testing.expect(t, strings.contains(toast.text, "1 kept session wasn't restored"), toast.text)
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && h.kept, "kept, not shown")
	sync.unlock(&core.hc.mu)
}

// A clean restore whose tab listed the terminal but could not take it (here: tokens.json says it
// was started as a pi, the tab is a shell): released, as before. One nobody listed: kept.
@(test)
holder_unclaimed_released_when_known :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, ""), fake_term(8, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	binds[8] = {kind = .Shell}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"bbbb-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj, proj)
	adopt_run(t, &f, text, binds)
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Release, 3) >= 1 do break
		time.sleep(5 * time.Millisecond)
	}
	time.sleep(80 * time.Millisecond)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 3), 1)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 8), 0)
}

// A session saved without a pi session file (no pi on that machine, #135: "no_file") comes back
// not gone, its held shell adopts its terminal (none left unclaimed), and it is saved again while
// that shell runs.
@(test)
holder_adopt_session_without_pi :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "sh\r\n")}, tails = {transmute([]u8)string("sh\r\n")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Shell}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"dddd-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":1}}]}}`, f.instance, proj, proj, proj, proj)
	toast_clear()
	adopt_run(t, &f, text, binds)
	s: ^core.Open_Session
	for &x in state.open_sessions do if !x.home do s = &x
	testing.expect(t, s != nil && len(s.tabs) == 2, "restored")
	if s == nil || len(s.tabs) != 2 do return
	testing.expect(t, !s.missing, "not gone")
	testing.expect_value(t, s.tabs[1].status, core.Tab_Status.Running)
	testing.expect(t, core.term_of(s.tabs[1].id) != nil, "adopted")
	testing.expect_value(t, s.tabs[0].status, core.Tab_Status.Not_Started) // pi: tried again when shown
	testing.expect(t, !strings.contains(toast.text, "wasn't restored"), toast.text)
	testing.expect(t, strings.contains(core.workspace_json(), `"pi_session_id":"dddd-nopi","no_file":true`), core.workspace_json())
	if x := core.term_of(s.tabs[1].id); x != nil do x.pty.held, x.running = 0, false // never a RELEASE from a test
}

// workspace.json's held ids are for the holder they were saved with (its instance id): another
// holder's terminals with the same numbers are never adopted (two holders both count from 1).
@(test)
holder_adopt_needs_same_instance :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Shell}
	text := fmt.tprintf(`{{"v":1,"holder":"another-holder","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"cccc-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":0}}]}}`, proj, proj, proj, proj)
	adopt_run(t, &f, text, binds)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	testing.expect_value(t, s.tabs[1].status, core.Tab_Status.Not_Started)
	core.wait_until(80, proc() -> bool {return false})
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 3), 0) // not this workspace's: kept
	// and the instance is saved with the held ids
	x := core.new_term(9201)
	x.running, x.pty = true, core.Pty{fd = -1, held = 3}
	defer {
		x.pty.held, x.running = 0, false
		core.drop_term(9201)
	}
	testing.expect(t, strings.contains(core.workspace_json(), fmt.tprintf(`"holder":"%s"`, f.instance)), core.workspace_json())
}

// A holder attached mid-run (after the launch's adopt) that lists terminals keeps them, not shown.
@(test)
holder_midrun_lists_kept :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "x")}, tails = {transmute([]u8)string("x")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	core.hc.adopt_done = true
	testing.expect(t, core.holder_wanted(), "attached")
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && h.kept && len(h.buf) == 0, "kept, its output not kept")
	sync.unlock(&core.hc.mu)
}

// Its OUTPUT may come while the app is still attaching: the reader thread runs by then, so the
// terminals are marked kept before it starts (no unlocked write beside its hc.mu reads; a
// -sanitize:thread build reported one), and that OUTPUT is not kept either.
@(test)
holder_midrun_kept_before_reader :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "x")}, tails = {transmute([]u8)string("x")}, output = transmute([]u8)string("more output")}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	core.hc.adopt_done = true
	testing.expect(t, core.holder_wanted(), "attached")
	core.wait_until(2000, proc() -> bool {
		sync.lock(&core.hc.mu)
		defer sync.unlock(&core.hc.mu)
		h := core.hc.held[3]
		return h != nil && h.next == u64(1 + len("more output"))
	})
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && h.kept && len(h.buf) == 0 && h.tail_len == 0, "kept, its output not kept")
	if h != nil do testing.expect_value(t, h.next, u64(1 + len("more output"))) // its offset still followed
	sync.unlock(&core.hc.mu)
}

@(test)
held_release_unclaimed_rule :: proc(t: ^testing.T) {
	cases := []struct {
		ended, clean, same, listed, want: bool,
	} {
		{true, false, false, false, true}, // ended: nothing to lose
		{false, true, true, true, true}, // a clean restore listed it, and no tab could take it
		{false, false, true, true, false}, // --fresh, moved aside, missing
		{false, true, false, true, false}, // saved with another holder
		{false, true, true, false, false}, // a crash before the save that would have listed it
	}
	for c, i in cases do testing.expectf(t, core.held_release_unclaimed(c.ended, c.clean, c.same, c.listed) == c.want, "case %d", i)
}

// A holder that answers but does not attach (here: refused, as after an update to another wire)
// still runs the sessions it kept: a restored pi or Claude tab with a held id stays not started
// (no `pi --session` beside the holder's copy on the same file), says so, and keeps its held id
// in workspace.json, so the launch that reaches the holder again adopts it.
@(test)
holder_unattached_held_tabs_wait :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Refuse}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"dddd-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}},{{"kind":"shell","title":"a","cwd":"%s","held":4}},{{"kind":"shell","title":"b","cwd":"%s"}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj, proj, proj)
	adopt_run(t, &f, text, nil)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	if !testing.expect_value(t, len(s.tabs), 3) do return
	s.missing = false // its session file is not made here
	core.focus_session(s.id, {kind = .UI}) // shown: its restored tabs start
	testing.expect_value(t, s.tabs[0].status, core.Tab_Status.Not_Started)
	testing.expect(t, core.term_of(s.tabs[0].id) == nil, "a pi started beside the holder's")
	testing.expect_value(t, s.tabs[1].status, core.Tab_Status.Not_Started)
	testing.expect_value(t, s.tabs[2].status, core.Tab_Status.Running) // never held: starts as always
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"held":3`) && strings.contains(saved, `"held":4`), saved)
	testing.expect(t, strings.contains(saved, fmt.tprintf(`"holder":"%s"`, f.instance)), saved)
	testing.expect_value(t, core.fake_holder_count(&f, .Spawn), 0)
	_, _, extra := tab_label(s, s.tabs[0])
	testing.expect(t, strings.contains(extra, "session holder"), extra)
	if x := core.term_of(s.tabs[2].id); x != nil do core.pty_kill_group(&x.pty, i32(posix.Signal.SIGKILL))
}

// Mid-run, the holder lost (a send timed out) but still running: it keeps the sessions, so a held
// pi tab is not "dead": no Restart, no restart on opening its session, an explicit restart is
// refused, and workspace.json keeps its held id and the holder's instance for the next launch.
@(test)
holder_lost_alive_no_restart :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, no_read = true, terms = {fake_term(3, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"eeee-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj)
	adopt_run(t, &f, text, binds)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	s.missing = false // its session file is not made here
	tab := &s.tabs[0]
	if !testing.expect_value(t, tab.status, core.Tab_Status.Running) do return
	big := make([]u8, 4 << 20)
	defer delete(big)
	core.holder_input(3, big) // fills the socket buffer, then times out: lost
	testing.expect(t, core.wait_until(2000, proc() -> bool {return sync.atomic_load(&core.hc.lost)}), "lost")
	for _ in 0 ..< 50 {
		core.pump_all()
		if tab.status == .Exited do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, tab.status, core.Tab_Status.Exited)
	testing.expect(t, !core.tab_is_dead(tab), "offered a Restart while the holder runs it")
	core.restart_if_dead(s, user = true)
	testing.expect_value(t, tab.status, core.Tab_Status.Exited)
	r := core.run_command(core.Pi_Restart{tab_id = tab.id}, {kind = .UI})
	testing.expect(t, !r.ok, "restarted while the holder runs it")
	testing.expect_value(t, tab.status, core.Tab_Status.Exited)
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"held":3`), saved)
	testing.expect(t, strings.contains(saved, fmt.tprintf(`"holder":"%s"`, f.instance)), saved)
}

// The state holder_lost_alive_no_restart reaches: a pi tab adopted from terminal 3, then the holder
// lost while it still runs (a send timed out), the tab ended here and its process held away.
@(private = "file")
lost_alive_setup :: proc(t: ^testing.T, f: ^core.Fake_Holder, proj: string) -> (s: ^core.Open_Session, ok: bool) {
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"eeee-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj)
	adopt_run(t, f, text, binds)
	s = &state.open_sessions[len(state.open_sessions) - 1]
	s.missing = false // its session file is not made here
	tab := &s.tabs[0]
	if !testing.expect_value(t, tab.status, core.Tab_Status.Running) do return
	big := make([]u8, 4 << 20)
	defer delete(big)
	core.holder_input(3, big) // fills the socket buffer, then times out: lost
	if !testing.expect(t, core.wait_until(2000, proc() -> bool {return sync.atomic_load(&core.hc.lost)}), "lost") do return
	for _ in 0 ..< 50 {
		core.pump_all()
		if tab.status == .Exited do break
		time.sleep(10 * time.Millisecond)
	}
	if !testing.expect_value(t, tab.status, core.Tab_Status.Exited) do return
	if !testing.expect_value(t, core.tab_held_away(tab), u32(3)) do return
	return s, true
}

// #108: the holder lost while it still runs. The window says so (holder_lost_view: what it means)
// and offers one action. When the old holder answers again, Restart session holder attaches to
// it (no second holder) and the tab that waited for it gets its terminal back, the same process:
// nothing spawned, nothing restarted, and new tabs are held again.
@(test)
holder_recover_reattaches :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, no_read = true, terms = {fake_term(3, "")}, rejoin_output = transmute([]u8)string("back again")}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	s, ok := lost_alive_setup(t, &f, proj)
	if !ok do return
	tab := &s.tabs[0]
	v := core.holder_lost_view()
	testing.expect(t, v.lost && v.alive && !v.stop, "the window is not told the holder is lost")
	sync.atomic_store(&f.no_read, false) // it answers again
	r := core.run_command(core.Holder_Recover{}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.hc.on && !sync.atomic_load(&core.hc.lost), "not attached again")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2)
	testing.expect_value(t, tab.status, core.Tab_Status.Running)
	testing.expect_value(t, core.tab_held_away(tab), u32(0))
	if x := core.term_of(tab.id); testing.expect(t, x != nil, "no terminal") do testing.expect_value(t, x.pty.held, u32(3))
	for _ in 0 ..< 50 {
		core.pump_all()
		if term_shows(tab.id, "back again") do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, term_shows(tab.id, "back again"), "the holder's output after the reattach never reached the tab")
	testing.expect(t, !core.holder_lost_view().lost, "the notice stays")
	testing.expect(t, core.holder_wanted(), "new tabs are not held again")
	testing.expect_value(t, core.fake_holder_count(&f, .Spawn), 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 3), 0)
}

// Another holder run answers on that socket (the old one is gone: its pid now runs another
// instance): the tab whose terminal was in it ends, saying why, and restarts as usual; new tabs
// are held by the new holder. And Restart is refused when nothing is lost.
@(test)
holder_recover_old_run_gone :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	// terminal 4: kept unseen at launch; this core's "let go of" set names it (review #145, 4): an
	// id of the old run, never released in another run that happens to list the same id
	f := core.Fake_Holder{mode = .Welcome, no_read = true, terms = {fake_term(3, ""), fake_term(4, "")}, rejoin_instance = "another-holder-run"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	s, ok := lost_alive_setup(t, &f, proj)
	if !ok do return
	tab := &s.tabs[0]
	sync.lock(&core.hc.mu)
	core.hc.released[4] = true
	sync.unlock(&core.hc.mu)
	sync.atomic_store(&f.no_read, false)
	r := core.run_command(core.Holder_Recover{}, {kind = .UI})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, core.hc.on, "not attached")
	testing.expect_value(t, tab.status, core.Tab_Status.Exited)
	testing.expect_value(t, core.tab_held_away(tab), u32(0))
	testing.expect(t, core.tab_is_dead(tab), "no Restart offered")
	testing.expect(t, term_shows(tab.id, "session holder stopped"), "the tab does not say why it ended")
	testing.expect_value(t, core.fake_holder_count(&f, .Spawn), 0) // nothing restarted by itself
	time.sleep(100 * time.Millisecond)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 4), 0)
	r = core.run_command(core.Holder_Recover{}, {kind = .UI})
	testing.expect(t, !r.ok, "a restart with nothing lost")
}

// Review #145, 1 and 3: the old holder runs but takes no connection (paused; its listen backlog
// full: macOS refuses then). Restart never takes its socket for a dead one's: the socket stays,
// nothing is launched, the action says it still isn't answering and offers the stop; and what this
// core let go of meanwhile is still to be released at a later attach.
@(test)
holder_recover_alive_attach_only :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, no_read = true, terms = {fake_term(3, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	if _, ok := lost_alive_setup(t, &f, proj); !ok do return
	// the fake stops taking connections: its socket is a full backlog's now
	sync.atomic_store(&f.stop, true)
	thread.join(f.th)
	thread.destroy(f.th)
	f.th = nil
	core.sock_close(f.lfd)
	core.sock_unlink(f.path)
	f.lfd = -1
	b := backlog_full(t, f.dir)
	defer backlog_done(&b)
	delete(core.hc.path)
	core.hc.path = strings.clone(b.path)
	sync.lock(&core.hc.mu)
	core.hc.released[9] = true // a tab closed while it waited
	sync.unlock(&core.hc.mu)
	rechecks := core.HOLDER_RECHECKS
	core.HOLDER_RECHECKS = RECHECKS_NOW
	defer core.HOLDER_RECHECKS = rechecks
	r := core.run_command(core.Holder_Recover{}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "still isn't answering"), r.error)
	testing.expect(t, os.exists(b.path), "the running holder's socket was removed")
	files, _ := os.read_all_directory_by_path(f.dir, context.temp_allocator)
	for x in files do testing.expectf(t, !core.holder_sock_name_ok(x.name) || x.name == "holder-0000b10c.sock", "another holder: %s", x.name)
	testing.expect(t, sync.atomic_load(&core.hc.lost) && core.holder_lost_view().stop, "the stop is not offered")
	sync.lock(&core.hc.mu)
	testing.expect(t, core.hc.released[9], "the closed tab's terminal is forgotten: never released later")
	sync.unlock(&core.hc.mu)
}

// Review #145, 2: Stop signals only the holder this core attached to: the process at that pid now
// must have started when that one did (a pid reused by another Deckhand's holder is not ours).
@(test)
holder_stop_identity_rule :: proc(t: ^testing.T) {
	ours := core.Lock_Holder{pid = 42, start = 1000, exe = "/x/deckhand-core"}
	testing.expect(t, core.holder_stop_ours(1000, ours, true))
	testing.expect(t, !core.holder_stop_ours(1000, ours, false), "gone")
	testing.expect(t, !core.holder_stop_ours(0, ours, true), "no start recorded")
	other := ours
	other.start = 2000
	testing.expect(t, !core.holder_stop_ours(1000, other, true), "a reused pid")
	other = ours
	other.exe = "/x/zsh"
	testing.expect(t, !core.holder_stop_ours(1000, other, true), "not a holder binary")
	// the stop itself checks again right before each signal (round 2): a process at that pid that
	// is not the holder (here a sleep, as a pid reused during the wait would be) gets none
	pid := posix.fork()
	if pid == 0 {
		posix.execv("/bin/sleep", raw_data([]cstring{"/bin/sleep", "30", nil}))
		posix._exit(1)
	}
	if !testing.expect(t, pid > 0, "fork") do return
	defer {
		posix.kill(pid, .SIGKILL)
		st: c.int
		posix.waitpid(pid, &st, {})
	}
	for i := 0; i < 5000 && !strings.has_suffix(core.holder_pid_exe(i32(pid)), "/sleep"); i += 1 do time.sleep(time.Millisecond) // exec'd
	testing.expect(t, strings.has_suffix(core.holder_pid_exe(i32(pid)), "/sleep"), "the child did not exec /bin/sleep")
	core.holder_stop_pid(i32(pid), core.holder_pid_start(i32(pid)))
	st: c.int
	testing.expect(t, posix.waitpid(pid, &st, {.NOHANG}) == 0, "a process that is not the holder was signalled")
}

// The old holder still runs but does not answer: no second holder beside it. The action then
// says it stops it and ends its sessions; it signals only a process that runs a session holder
// binary (the fake is this test binary: refused, nothing changes).
@(test)
holder_recover_hung_asks_to_stop :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, no_read = true, terms = {fake_term(3, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = SEND_TIMEOUT_LOST
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	s, ok := lost_alive_setup(t, &f, proj)
	if !ok do return
	tab := &s.tabs[0]
	core.hc.recover_failed = true // a reconnect found it still not answering (5 s per try: not run here)
	v := core.holder_lost_view()
	testing.expect(t, v.lost && v.alive && v.stop, "the stop is not offered")
	msg, button := holder_bar_text(v)
	testing.expect(t, strings.contains(button, "Stop") && strings.contains(button, "end"), button)
	testing.expect(t, strings.contains(msg, "can't be reached"), msg)
	r := core.run_command(core.Holder_Recover{stop = true}, {kind = .UI})
	testing.expect(t, !r.ok && strings.contains(r.error, "not a session holder"), r.error)
	testing.expect(t, sync.atomic_load(&core.hc.lost), "no longer lost")
	testing.expect_value(t, core.tab_held_away(tab), u32(3))
	saved := core.workspace_json()
	testing.expect(t, strings.contains(saved, `"held":3`), saved) // still kept for the next launch
}

// What the bar says: the holder gone (its sessions ended) or not answering; new tabs not kept.
@(test)
holder_bar_texts :: proc(t: ^testing.T) {
	msg, button := holder_bar_text({lost = true})
	testing.expect(t, strings.contains(msg, "stopped") && strings.contains(msg, "new tabs"), msg)
	testing.expect_value(t, button, "Restart session holder")
	msg, button = holder_bar_text({lost = true, alive = true})
	testing.expect(t, strings.contains(msg, "isn't answering") && strings.contains(msg, "new tabs"), msg)
	testing.expect_value(t, button, "Restart session holder")
	msg, button = holder_bar_text({lost = true, alive = true, stop = true, sessions = 2})
	testing.expect(t, strings.contains(button, "2 sessions"), button)
	_, button = holder_bar_text({lost = true, alive = true, stop = true, sessions = 1})
	testing.expect(t, strings.contains(button, "1 session") && !strings.contains(button, "sessions"), button)
	spec := core.command_spec("holder_recover")
	testing.expect(t, spec != nil && spec.who == .User_Here, "holder_recover is not this machine's user's only")
}

// #108: the holder dropped this core (its pong timeout: the core was stopped, or the Mac slept)
// while both still run. The core attaches to the same holder again, as after an upgrade, and the
// pi tab stays the same running terminal: the holder's TAIL and what follows reach it, input
// reaches the holder on the new connection, nothing is spawned or restarted, nothing is lost.
@(test)
holder_dropped_core_rejoins :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, rejoin_output = transmute([]u8)string("after the drop")}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Pi}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"eeee-1","cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi","held":3}}],"active_tab":0}}]}}`, f.instance, proj, proj, proj)
	adopt_run(t, &f, text, binds)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	s.missing = false
	tab := &s.tabs[0]
	if !testing.expect_value(t, tab.status, core.Tab_Status.Running) do return
	fp := &f
	sync.atomic_store(&fp.drop, true)
	rejoined := false
	for _ in 0 ..< 300 { // the drop, then the second HELLO and its OUTPUT
		core.pump_all()
		sync.lock(&core.hc.mu)
		h := core.hc.held[3]
		got := h != nil && strings.contains(string(h.buf[:]), "after the drop")
		sync.unlock(&core.hc.mu)
		if sync.atomic_load(&fp.hellos) >= 2 && (got || term_shows(tab.id, "after the drop")) {
			rejoined = true
			break
		}
		time.sleep(10 * time.Millisecond)
	}
	testing.expectf(t, rejoined, "not attached again: hellos %d, lost %v", sync.atomic_load(&fp.hellos), sync.atomic_load(&core.hc.lost))
	testing.expect(t, !sync.atomic_load(&core.hc.lost), "the holder was taken for lost")
	testing.expect(t, core.hc.on, "not attached")
	for _ in 0 ..< 20 {
		core.pump_all()
		time.sleep(10 * time.Millisecond)
	}
	testing.expect_value(t, tab.status, core.Tab_Status.Running)
	testing.expect_value(t, core.tab_held_away(tab), u32(0))
	testing.expect(t, !core.holder_term_lost(3), "its terminal was marked lost")
	testing.expect(t, term_shows(tab.id, "after the drop"), "the output after the rejoin never reached the tab")
	core.holder_input(3, transmute([]u8)string("typed after"))
	typed := false
	for _ in 0 ..< 200 {
		for g in core.fake_holder_got(fp) do if g.kind == .Input && g.terminal == 3 && g.conn == 2 && strings.contains(g.payload, "typed after") do typed = true
		if typed do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, typed, "input after the rejoin did not reach the holder on the new connection")
	testing.expect_value(t, core.fake_holder_count(fp, .Spawn), 0)
	testing.expect_value(t, core.fake_holder_count(fp, .Release), 0)
}

// The rejoin takes only the same holder run: a WELCOME with another instance (another holder on
// that socket) is not adopted. The core loses the holder as before, and its tab is never
// restarted while the holder still runs (holder_lost_alive_no_restart).
@(test)
holder_rejoin_other_instance_refused :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, rejoin_instance = "another-holder-run", terms = {fake_term(3, "")}, rejoin_output = transmute([]u8)string("not ours")}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	sync.atomic_store(&f.drop, true)
	testing.expect(t, core.wait_until(3000, proc() -> bool {return sync.atomic_load(&core.hc.lost)}), "not lost")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2) // it tried the rejoin
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && h.lost && !strings.contains(string(h.buf[:]), "not ours"), "took another holder run's terminal")
	sync.unlock(&core.hc.mu)
	testing.expect_value(t, core.fake_holder_count(&f, .Spawn), 0)
}

// Review #117, 1: Quit Deckhand and Stop All Sessions while the core reattaches: the GOODBYE waits
// for the reattach and goes to the holder on the new connection (not dropped while fd is -1).
@(test)
holder_quit_during_rejoin_says_goodbye :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, relisten_delay = 400 * time.Millisecond}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, core.wait_until(2000, proc() -> bool {return sync.atomic_load(&core.hc.rejoining)}), "no rejoin") do return
	core.holder_shutdown()
	fp := &f
	said := false
	for _ in 0 ..< 200 {
		for g in core.fake_holder_got(fp) do if g.kind == .Goodbye && g.mode == "shutdown" && g.conn == 2 do said = true
		if said do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, said, "the GOODBYE{shutdown} never reached the holder after the reattach")
}

// Review #117, 2: an upgrade asked for while the core reattaches is refused at once (try again),
// never sent ahead of the new connection's HELLO, and leaves nothing upgrading: input flows after.
@(test)
holder_upgrade_during_rejoin_refused :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, rejoin_delay = 400 * time.Millisecond}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, core.wait_until(2000, proc() -> bool {return sync.atomic_load(&core.hc.rejoining)}), "no rejoin") do return
	r := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r.error)
	testing.expectf(t, !r.ok && strings.contains(r.error, "reattaching"), "upgrade during a rejoin: ok %v %q", r.ok, r.error)
	testing.expect(t, !core.holder_upgrading(), "left upgrading")
	testing.expect(t, core.wait_until(3000, proc() -> bool {return !sync.atomic_load(&core.hc.rejoining) && core.hc.on}), "not reattached")
	core.holder_input(3, transmute([]u8)string("after"))
	fp := &f
	typed := false
	for _ in 0 ..< 200 {
		for g in core.fake_holder_got(fp) do if g.kind == .Input && g.conn == 2 do typed = true
		if typed do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, typed, "input did not flow after the refused upgrade")
	testing.expect_value(t, core.fake_holder_count(fp, .Upgrade), 0)
}

// Review #117, 2: an UPGRADE the holder never took (it dropped this core, unread) is answered on the
// reattach by the same image with previous = crash: reported as not upgraded, nothing left upgrading.
@(test)
holder_upgrade_answered_by_a_drop :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, upgrade_drops = true}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	r := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r.error)
	testing.expectf(t, !r.ok && strings.contains(r.error, "nothing was upgraded"), "ok %v %q", r.ok, r.error)
	testing.expect(t, !core.holder_upgrading(), "left upgrading")
	testing.expect(t, core.hc.on && !sync.atomic_load(&core.hc.lost), "not attached")
}

// Deterministic regression test for the race between upgrade_finish_locked (setting up_done) and
// upgrade_release (clearing hc.upgrading and flushing pending frames): even if the reader thread is
// preempted between the two, holder_upgrade must not return while holder_upgrading() is still true,
// and an immediate second holder_upgrade call must not be refused as "already running".
@(test)
holder_upgrade_waits_for_release :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, upgrade_drops = true}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	when ODIN_TEST do core.holder_test_before_upgrade_release = proc() {time.sleep(150 * time.Millisecond)}
	defer when ODIN_TEST do core.holder_test_before_upgrade_release = nil
	r := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r.error)
	testing.expectf(t, !r.ok && strings.contains(r.error, "nothing was upgraded"), "ok %v %q", r.ok, r.error)
	testing.expect(t, !core.holder_upgrading(), "holder_upgrade returned before upgrade_release cleared upgrading")
	testing.expect(t, core.holder_wanted(), "holder_wanted refused a new tab right after holder_upgrade returned")
	// A second upgrade right after the first must not be refused as "already running".
	r2 := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r2.error)
	testing.expectf(t, !r2.ok && strings.contains(r2.error, "nothing was upgraded"), "second upgrade refused or unexpected: ok %v %q", r2.ok, r2.error)
	testing.expect(t, !core.holder_upgrading(), "second holder_upgrade left upgrading set")
	testing.expect_value(t, core.fake_holder_count(&f, .Upgrade), 2)
}

// Losing the holder during an upgrade (a different holder answers the reattach, so holder_lose
// runs) must report lost, clear hc.upgrading, and drop any queued pending frames without sending them.
@(test)
holder_upgrade_lost_clears_upgrading :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, upgrade_drops = true, rejoin_instance = "another-holder-run"}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	// Seed a pending frame so the test proves upgrade_release clears the queue on loss.
	rel := make([dynamic]u8, context.temp_allocator)
	hw.encode(&rel, .Release, 9, hw.Empty{})
	sync.lock(&core.hc.wmu)
	append(&core.hc.pending, ..rel[:])
	sync.unlock(&core.hc.wmu)
	r := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r.error)
	testing.expectf(t, r.lost && !r.ok, "expected lost result, got ok=%v lost=%v err=%q", r.ok, r.lost, r.error)
	testing.expect(t, !core.holder_upgrading(), "left upgrading after holder loss")
	sync.lock(&core.hc.wmu)
	pending_len := len(core.hc.pending)
	sync.unlock(&core.hc.wmu)
	testing.expect_value(t, pending_len, 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Release, 9), 0)
}

@(private = "file")
Upgrade_Race_Sync :: struct {
	reader_at_drop:      sync.Sema,
	release_reader:      sync.Sema,
	upgrade_after_send:  sync.Sema,
	release_upgrade:     sync.Sema,
	rejoin_fd_closed:    sync.Sema,
	release_rejoin_conn: sync.Sema,
	pause_reader:        bool,
	pause_upgrade_fail:  bool,
	pause_connect_close: bool,
	connect_closed:      bool, // atomic: holder_connect_again closed the dead fd
	both_seen:           bool, // atomic: upgrading && rejoining ever observed simultaneously
	reattached:          bool, // atomic: holder_reattach ran before upgrade_release
	fake:                ^core.Fake_Holder,
}

@(private = "file")
race_sync: Upgrade_Race_Sync

@(private = "file")
race_check_mutex_invariant :: proc() {
	if sync.atomic_load(&core.hc.upgrading) && sync.atomic_load(&core.hc.rejoining) {
		sync.atomic_store(&race_sync.both_seen, true)
	}
}

@(private = "file")
race_hooks_unblock :: proc() {
	sync.atomic_store(&race_sync.pause_reader, false)
	sync.atomic_store(&race_sync.pause_upgrade_fail, false)
	sync.atomic_store(&race_sync.pause_connect_close, false)
	sync.sema_post(&race_sync.release_reader)
	sync.sema_post(&race_sync.release_upgrade)
	sync.sema_post(&race_sync.release_rejoin_conn)
}

@(private = "file")
race_hooks_clear :: proc() {
	when ODIN_TEST {
		core.holder_test_after_reader_drop = nil
		core.holder_test_after_upgrade_send = nil
		core.holder_test_after_connect_close = nil
		core.holder_test_before_upgrade_release = nil
	}
}

@(private = "file")
race_upgrade_worker :: proc(res: ^core.Holder_Upgrade_Result) {
	context.allocator = runtime.heap_allocator()
	res^ = core.holder_upgrade("/fake/deckhand-core")
}

// Behaviour check: upgrade gets EPIPE while reader pauses after seeing EOF; both resume and
// settle "cannot send UPGRADE" while the reader rejoins and keeps terminal 3. The guarantee
// against the old unlocked double-read rests on both flags being written under hc.wmu; this test
// checks the settled outcome, not the old interleaving.
@(test)
holder_upgrade_racing_reader_drop_keeps_holder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}}
	race_sync = {pause_reader = true, pause_upgrade_fail = true, fake = &f}
	defer race_hooks_clear()
	when ODIN_TEST {
		core.holder_test_after_reader_drop = proc() {
			race_check_mutex_invariant()
			if sync.atomic_load(&race_sync.pause_reader) {
				sync.atomic_store(&race_sync.pause_reader, false)
				sync.sema_post(&race_sync.reader_at_drop)
				sync.sema_wait(&race_sync.release_reader)
			}
			race_check_mutex_invariant()
		}
		core.holder_test_after_upgrade_send = proc(sent: bool) {
			race_check_mutex_invariant()
			if !sent && sync.atomic_load(&race_sync.pause_upgrade_fail) {
				sync.atomic_store(&race_sync.pause_upgrade_fail, false)
				sync.sema_post(&race_sync.upgrade_after_send)
				sync.sema_wait(&race_sync.release_upgrade)
			}
			race_check_mutex_invariant()
		}
		core.holder_test_after_connect_close = proc() {
			race_check_mutex_invariant()
			sync.atomic_store(&race_sync.connect_closed, true)
		}
	}

	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	defer race_hooks_unblock()
	if !testing.expect(t, core.holder_wanted(), "attached") do return

	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.reader_at_drop, 3 * time.Second), "reader did not see drop") do return

	res: core.Holder_Upgrade_Result
	th := thread.create_and_start_with_poly_data(&res, race_upgrade_worker)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.upgrade_after_send, 3 * time.Second), "upgrade did not hit EPIPE send fail") {
		race_hooks_unblock()
		thread.join(th)
		thread.destroy(th)
		delete(res.error)
		return
	}
	sync.sema_post(&race_sync.release_reader)
	sync.sema_post(&race_sync.release_upgrade)
	thread.join(th)
	thread.destroy(th)
	defer delete(res.error)

	// Wait for the rejoin itself to close the dead fd and complete HELLO #2 (or for a broken build
	// to mark hc.lost); do not rely on !rejoining && hc.on alone, which is already true before
	// the reader runs.
	testing.expect(t, core.wait_until(3000, proc() -> bool {
		if sync.atomic_load(&core.hc.lost) do return true
		return sync.atomic_load(&race_sync.connect_closed) && !sync.atomic_load(&core.hc.rejoining) && core.hc.on && sync.atomic_load(&race_sync.fake.hellos) >= 2
	}), "rejoin did not settle")
	testing.expectf(t, !res.ok && !res.lost && strings.contains(res.error, "cannot send UPGRADE"), "expected cannot send UPGRADE, got ok=%v lost=%v err=%q", res.ok, res.lost, res.error)
	testing.expect(t, core.hc.on && !sync.atomic_load(&core.hc.lost), "holder was spuriously lost")
	testing.expect(t, !core.holder_upgrading(), "left upgrading")
	testing.expect(t, !sync.atomic_load(&core.hc.rejoining), "left rejoining")
	testing.expect(t, !sync.atomic_load(&race_sync.both_seen), "upgrading and rejoining observed together")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2)
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && !h.lost && !h.eof, "kept terminal 3 lost")
	sync.unlock(&core.hc.mu)
}

// Behaviour check: when the reader has already entered rejoin and closed the dead socket, a
// concurrent holder_upgrade is refused as "reattaching: try again" and the rejoin still finishes
// with terminal 3 kept.
@(test)
holder_upgrade_refused_while_rejoin_paused_after_close :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}}
	race_sync = {pause_connect_close = true, fake = &f}
	defer race_hooks_clear()
	when ODIN_TEST {
		core.holder_test_after_connect_close = proc() {
			race_check_mutex_invariant()
			if sync.atomic_load(&race_sync.pause_connect_close) {
				sync.atomic_store(&race_sync.pause_connect_close, false)
				sync.sema_post(&race_sync.rejoin_fd_closed)
				sync.sema_wait(&race_sync.release_rejoin_conn)
			}
			race_check_mutex_invariant()
		}
	}

	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	defer race_hooks_unblock()
	if !testing.expect(t, core.holder_wanted(), "attached") do return

	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.rejoin_fd_closed, 3 * time.Second), "reader did not enter rejoin") do return

	r2 := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r2.error)
	race_check_mutex_invariant()
	sync.sema_post(&race_sync.release_rejoin_conn)

	testing.expectf(t, !r2.ok && !r2.lost && strings.contains(r2.error, "reattaching"), "expected reattaching refusal, got ok=%v lost=%v err=%q", r2.ok, r2.lost, r2.error)
	testing.expect(t, !core.holder_upgrading(), "left upgrading")
	testing.expect(t, core.wait_until(3000, proc() -> bool {
		if sync.atomic_load(&core.hc.lost) do return true
		return !sync.atomic_load(&core.hc.rejoining) && core.hc.on && sync.atomic_load(&race_sync.fake.hellos) >= 2
	}), "rejoin did not finish")
	testing.expect(t, core.hc.on && !sync.atomic_load(&core.hc.lost), "holder lost")
	testing.expect(t, !sync.atomic_load(&race_sync.both_seen), "upgrading and rejoining observed together")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2)
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && !h.lost && !h.eof, "kept terminal 3 lost")
	sync.unlock(&core.hc.mu)
}

// A failed UPGRADE write (!sent) must settle and clear hc.upgrading
// before unlocking hc.wmu so upgrade_release never runs after hc.wmu is free to race holder_rejoin
// or holder_reattach (which would wipe hc.pending while hc.fd == -1 or write ahead of HELLO).
@(test)
holder_upgrade_failed_write_does_not_corrupt_rejoin_pending :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}}
	race_sync = {pause_reader = true, pause_upgrade_fail = true, pause_connect_close = true, fake = &f}
	defer race_hooks_clear()
	when ODIN_TEST {
		core.holder_test_after_reader_drop = proc() {
			race_check_mutex_invariant()
			if sync.atomic_load(&race_sync.pause_reader) {
				sync.atomic_store(&race_sync.pause_reader, false)
				sync.sema_post(&race_sync.reader_at_drop)
				sync.sema_wait(&race_sync.release_reader)
			}
			race_check_mutex_invariant()
		}
		core.holder_test_after_upgrade_send = proc(sent: bool) {
			race_check_mutex_invariant()
			if !sent && sync.atomic_load(&race_sync.pause_upgrade_fail) {
				sync.atomic_store(&race_sync.pause_upgrade_fail, false)
				sync.sema_post(&race_sync.upgrade_after_send)
				sync.sema_wait(&race_sync.release_upgrade)
			}
			race_check_mutex_invariant()
		}
		core.holder_test_after_connect_close = proc() {
			race_check_mutex_invariant()
			if sync.atomic_load(&race_sync.pause_connect_close) {
				sync.atomic_store(&race_sync.pause_connect_close, false)
				sync.sema_post(&race_sync.rejoin_fd_closed)
				sync.sema_wait(&race_sync.release_rejoin_conn)
			}
			race_check_mutex_invariant()
		}
	}

	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	defer race_hooks_unblock()
	if !testing.expect(t, core.holder_wanted(), "attached") do return

	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.reader_at_drop, 3 * time.Second), "reader did not see drop") do return

	res: core.Holder_Upgrade_Result
	th := thread.create_and_start_with_poly_data(&res, race_upgrade_worker)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.upgrade_after_send, 3 * time.Second), "upgrade did not hit EPIPE") {
		race_hooks_unblock()
		thread.join(th)
		thread.destroy(th)
		delete(res.error)
		return
	}

	// While upgrade is paused right after !sent (before settling), hc.wmu must still be held.
	// Checking via try_lock is event-driven (no sleep/timeout race): on a broken build that
	// unlocks hc.wmu early, wmu_released_early is deterministically true and we drive the reader
	// straight into holder_connect_again to observe the dropped pending frame as well.
	wmu_released_early := sync.try_lock(&core.hc.wmu)
	if wmu_released_early do sync.unlock(&core.hc.wmu)
	sync.sema_post(&race_sync.release_reader)
	if wmu_released_early {
		// Unfixed race path: reader does not wait for upgrade; pause it with hc.fd == -1, queue
		// input, then let upgrade_release run while hc.fd == -1.
		if sync.sema_wait_with_timeout(&race_sync.rejoin_fd_closed, 3 * time.Second) {
			core.holder_input(3, transmute([]u8)string("queued-during-rejoin"))
		}
		sync.sema_post(&race_sync.release_upgrade)
		thread.join(th)
		thread.destroy(th)
		sync.sema_post(&race_sync.release_rejoin_conn)
	} else {
		// Fixed path: reader waits on hc.wmu; release upgrade so it finishes upgrade_release_locked
		// and unlocks hc.wmu, then reader enters rejoin and pauses with hc.fd == -1 && hc.rejoining.
		sync.sema_post(&race_sync.release_upgrade)
		thread.join(th)
		thread.destroy(th)
		if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.rejoin_fd_closed, 3 * time.Second), "reader did not reach rejoin close") {
			delete(res.error)
			return
		}
		core.holder_input(3, transmute([]u8)string("queued-during-rejoin"))
		sync.sema_post(&race_sync.release_rejoin_conn)
	}
	defer delete(res.error)

	testing.expect(t, !wmu_released_early, "failed UPGRADE write unlocked hc.wmu before upgrade_release finished")
	testing.expect(t, !sync.atomic_load(&race_sync.both_seen), "upgrading and rejoining observed together")
	testing.expect(t, core.wait_until(3000, proc() -> bool {
		if sync.atomic_load(&core.hc.lost) do return true
		return !sync.atomic_load(&core.hc.rejoining) && core.hc.on && sync.atomic_load(&race_sync.fake.hellos) >= 2
	}), "rejoin did not complete")
	testing.expect(t, !sync.atomic_load(&core.hc.lost) && !core.holder_upgrading(), "lost or left upgrading")

	// Queued frame must arrive on connection 2 AFTER conn 2's HELLO (never dropped, never ahead of HELLO).
	fp := &f
	got_input := false
	for _ in 0 ..< 200 {
		for g in core.fake_holder_got(fp) do if g.kind == .Input && g.terminal == 3 && g.conn == 2 && strings.contains(g.payload, "queued-during-rejoin") do got_input = true
		if got_input do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, got_input, "input queued during rejoin never arrived on connection 2 after HELLO")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2)
}

// Behaviour check: when the peer half-closes the connection (shutdown(SHUT_WR)) so the reader sees
// EOF while a concurrent holder_upgrade's write still succeeds, the reader takes holder_reattach
// once hc.upgrading is set, settles "nothing was upgraded", clears hc.upgrading, and keeps
// terminal 3. Checks the reattach path and the half-closed fake; mutual exclusion against the old
// unlocked race rests on both flags being written under hc.wmu.
@(test)
holder_upgrade_reattach_after_half_close :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, drop_half_close = true}
	race_sync = {pause_reader = true, fake = &f}
	defer race_hooks_clear()
	when ODIN_TEST {
		core.holder_test_after_reader_drop = proc() {
			if sync.atomic_load(&race_sync.pause_reader) {
				sync.atomic_store(&race_sync.pause_reader, false)
				sync.sema_post(&race_sync.reader_at_drop)
				sync.sema_wait(&race_sync.release_reader)
			}
		}
		core.holder_test_after_upgrade_send = proc(sent: bool) {
			if sent do sync.sema_post(&race_sync.upgrade_after_send)
		}
		core.holder_test_before_upgrade_release = proc() {
			sync.atomic_store(&race_sync.reattached, true)
		}
	}

	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	defer race_hooks_unblock()
	if !testing.expect(t, core.holder_wanted(), "attached") do return

	sync.atomic_store(&f.drop, true)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.reader_at_drop, 3 * time.Second), "reader did not see EOF") do return

	res: core.Holder_Upgrade_Result
	th := thread.create_and_start_with_poly_data(&res, race_upgrade_worker)
	if !testing.expect(t, sync.sema_wait_with_timeout(&race_sync.upgrade_after_send, 3 * time.Second), "upgrade write did not succeed on half-closed socket") {
		race_hooks_unblock()
		thread.join(th)
		thread.destroy(th)
		delete(res.error)
		return
	}
	// Now sent == true && hc.upgrading == true; wake the reader to make its decision.
	sync.sema_post(&race_sync.release_reader)
	thread.join(th)
	thread.destroy(th)
	defer delete(res.error)

	testing.expect(t, sync.atomic_load(&race_sync.reattached), "reader did not take holder_reattach when upgrading was set")
	testing.expectf(t, !res.ok && !res.lost && !res.timed_out && strings.contains(res.error, "nothing was upgraded"), "expected nothing was upgraded, got ok=%v lost=%v timed_out=%v err=%q", res.ok, res.lost, res.timed_out, res.error)
	testing.expect(t, !core.holder_upgrading(), "left upgrading after reattach")
	testing.expect(t, !sync.atomic_load(&core.hc.rejoining), "left rejoining")
	testing.expect(t, core.hc.on && !sync.atomic_load(&core.hc.lost), "holder not attached after reattach")
	testing.expect_value(t, sync.atomic_load(&f.hellos), 2)
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expect(t, h != nil && !h.lost && !h.eof, "kept terminal 3 lost")
	sync.unlock(&core.hc.mu)
}

// Review #117, 3: a tab closed while the holder is dropping this core: its RELEASE sat unread when
// the holder closed the connection. After the reattach the holder still lists that terminal, so
// its RELEASE goes again; a terminal this core still holds is not released.
@(test)
holder_release_lost_in_drop_resent :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, ""), fake_term(4, "")}}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	sync.atomic_store(&f.deaf, true)
	core.holder_release(3)
	sync.atomic_store(&f.drop, true)
	fp := &f
	again := false
	for _ in 0 ..< 300 {
		for g in core.fake_holder_got(fp) do if g.kind == .Release && g.terminal == 3 && g.conn == 2 do again = true
		if again do break
		time.sleep(10 * time.Millisecond)
	}
	testing.expect(t, again, "terminal 3's RELEASE was not sent again after the reattach")
	testing.expect_value(t, core.fake_holder_count(fp, .Release, 4), 0)
	testing.expect(t, !sync.atomic_load(&core.hc.lost), "lost")
}

@(private = "file")
term_shows :: proc(tab_id: u64, text: string) -> bool {
	tm := core.term_of(tab_id)
	return tm != nil && strings.contains(gt_screen_text(tm.gt), text)
}

// macOS refuses a connect with ECONNREFUSED when the listen backlog is full, too: a live
// holder's socket refused is tried again, with backoff (HOLDER_RECHECKS), before it is taken
// for a dead one's and removed.
@(private = "file")
Backlog :: struct {
	path:     string,
	lfd:      posix.FD,
	filled:   [dynamic]core.Sock_Fd,
}

// A listening socket at <dir>/holder-0000b10c.sock with its backlog full: connects are refused.
@(private = "file")
backlog_full :: proc(t: ^testing.T, dir: string) -> (b: Backlog) {
	b.path = fmt.tprintf("%s/holder-0000b10c.sock", dir)
	b.lfd = posix.socket(.UNIX, .STREAM)
	addr: posix.sockaddr_un
	addr.sun_family = .UNIX
	for i in 0 ..< len(b.path) do addr.sun_path[i] = c.char(b.path[i])
	testing.expect(t, posix.bind(b.lfd, (^posix.sockaddr)(&addr), size_of(addr)) == .OK)
	testing.expect(t, posix.listen(b.lfd, 1) == .OK)
	b.filled = make([dynamic]core.Sock_Fd, context.temp_allocator)
	for _ in 0 ..< 8 {
		fd, ok, refused := core.sock_connect_why(b.path)
		if !ok {
			testing.expect(t, refused, "not refused")
			break
		}
		append(&b.filled, fd)
	}
	_, ok0, _ := core.sock_connect_why(b.path)
	testing.expect(t, !ok0, "the backlog is not full")
	return
}

@(private = "file")
backlog_done :: proc(b: ^Backlog) {
	for fd in b.filled do core.sock_close(fd)
	posix.close(b.lfd)
	posix.unlink(strings.clone_to_cstring(b.path, context.temp_allocator))
}

@(test)
holder_full_backlog_not_unlinked :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{no_listen = true}
	core.fake_holder_start(t, &f, keep = false)
	defer core.fake_holder_stop(&f)
	b := backlog_full(t, f.dir)
	defer backlog_done(&b)
	// the holder is busy for longer than the first recheck, and starts accepting well inside the
	// retry window (HOLDER_RECHECKS adds up to 750 ms; a slow machine has 600 ms of slack)
	Drain :: struct {
		lfd:  posix.FD,
		done: bool,
	}
	dr := Drain{lfd = b.lfd}
	drain := thread.create_and_start_with_poly_data(&dr, proc(dr: ^Drain) {
		time.sleep(150 * time.Millisecond)
		posix.fcntl(dr.lfd, .SETFL, posix.O_Flags{.NONBLOCK})
		for !sync.atomic_load(&dr.done) { // every connect of holder_client_start is taken and closed
			for {
				fd := posix.accept(dr.lfd, nil, nil)
				if fd < 0 do break
				posix.close(fd)
			}
			time.sleep(5 * time.Millisecond)
		}
	})
	testing.expect(t, !core.holder_client_start())
	sync.atomic_store(&dr.done, true)
	thread.join(drain)
	thread.destroy(drain)
	testing.expect(t, os.exists(b.path), "a live holder's socket was removed")
}

// A socket whose backlog never drains (nothing will ever accept) is still a dead holder's once
// the retries are used up: removed, within the retry window.
@(test)
holder_never_drained_unlinked :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{no_listen = true}
	core.fake_holder_start(t, &f, keep = false)
	defer core.fake_holder_stop(&f)
	b := backlog_full(t, f.dir)
	defer backlog_done(&b)
	start := time.tick_now()
	testing.expect(t, !core.holder_client_start())
	took := time.tick_since(start)
	testing.expect(t, !os.exists(b.path), "a socket nobody accepts on is left")
	testing.expectf(t, took >= 700 * time.Millisecond, "removed after %v: before the retries were used up", took)
	testing.expectf(t, took < 3 * time.Second, "removed after %v", took)
}

// A holder that closes an attaching app's connection without a byte (or never answers it) may be
// one that was shutting down ("Quit and Stop All Sessions", then a relaunch at once): looked for
// again once a moment later, and gone by then, it is no "holder that runs but does not answer".
@(test)
holder_hangup_rescanned :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Hangup}
	core.fake_holder_start(t, &f, keep = false)
	defer core.fake_holder_stop(&f)
	toast_clear()
	testing.expect(t, !core.holder_client_start())
	testing.expect(t, !core.hc.unreachable, "taken for a holder that runs and does not answer")
	testing.expect(t, !strings.contains(toast.text, "isn't answering"), toast.text)
	testing.expect(t, !core.hc.tried, "the start is used up: a holder is never launched this run")
}

// An upgrade only goes up (§7.3); a holder that never said its rev is not upgraded, nor one that
// cannot upgrade at all: rev 1 (before UPGRADE existed) or an upgrade's keeper (it never exec'd).
@(test)
holder_rev_order :: proc(t: ^testing.T) {
	cases := []struct {
		running, bundled: i64,
		keeper, want:     bool,
	} {
		{2, 3, false, true},
		{2, 2, false, false},
		{3, 2, false, false}, // never down
		{1, 2, false, false}, // rev 1 answers "does not upgrade yet": not asked
		{0, 2, false, false},
		{-1, 2, false, false},
		{2, 3, true, false}, // a keeper serves: it ends with its sessions
	}
	for c, i in cases do testing.expectf(t, core.holder_upgradable(c.running, c.bundled, c.keeper) == c.want, "case %d", i)
}

// What the palette's Restart says: an adoption says degraded, a slow outcome never claims "as
// before" (it may still succeed, or the keeper may have the sessions).
@(test)
holder_restart_texts :: proc(t: ^testing.T) {
	m, e := core.holder_restart_text({ok = true, holder_rev = 2})
	testing.expect(t, !e && strings.contains(m, "every session kept"), m)
	m, e = core.holder_restart_text({adopted = true, error = "x"})
	testing.expect(t, e && strings.contains(m, "degraded"), m)
	m, e = core.holder_restart_text({timed_out = true, error = "slow"})
	testing.expect(t, e && !strings.contains(m, "as before") && strings.contains(m, "still"), m)
	m, e = core.holder_restart_text({error = "refused"})
	testing.expect(t, e && strings.contains(m, "as before"), m)
	m, e = core.holder_restart_text({lost = true, error = "gone"})
	testing.expect(t, e && strings.contains(m, "lost"), m)
}

// A SPAWN while an upgrade runs fails at once (the tab starts directly), never queued behind it:
// queued, it blocked the main thread for the whole spawn wait, and the holder later ran it too.
@(test)
holder_spawn_during_upgrade_fails_fast :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	sync.lock(&core.hc.wmu)
	core.hc.upgrading = true
	sync.unlock(&core.hc.wmu)
	start := time.tick_now()
	_, ok := core.holder_spawn({"/bin/sh"}, "/", {"PATH=/usr/bin:/bin"}, 80, 24, 640, 384)
	took := time.tick_since(start)
	sync.lock(&core.hc.wmu)
	queued := len(core.hc.pending)
	core.hc.upgrading = false
	clear(&core.hc.pending)
	sync.unlock(&core.hc.wmu)
	testing.expect(t, !ok, "spawned while upgrading")
	testing.expectf(t, took < time.Second, "the spawn waited %v", took)
	testing.expect_value(t, queued, 0)
}

// Quit while an upgrade has not finished: no GOODBYE into it (it would go to the old image's
// closed socket and the handover be lost): after a bounded wait, which keeps pulling output,
// the app leaves crash-style (the holder keeps every terminal, restored from the tails).
@(test)
holder_goodbye_during_upgrade_leaves :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	was := core.holder_quit_upgrade_wait
	core.holder_quit_upgrade_wait = 80 * time.Millisecond
	defer core.holder_quit_upgrade_wait = was
	sync.lock(&core.hc.wmu)
	core.hc.upgrading = true
	sync.unlock(&core.hc.wmu)
	@(static) pumped: int
	pumped = 0
	start := time.tick_now()
	sent := core.holder_goodbye("handover", proc(_: rawptr) {pumped += 1})
	took := time.tick_since(start)
	testing.expect(t, !sent, "a GOODBYE went out mid-upgrade")
	testing.expectf(t, took < 2 * time.Second, "quit waited %v", took)
	testing.expect(t, core.hc.handed && core.hc.handover, "not left crash-style (holder_leave)")
	testing.expect(t, pumped > 0, "output was not pulled while it waited")
	core.wait_until(80, proc() -> bool {return false})
	testing.expect_value(t, core.fake_holder_count(&f, .Goodbye), 0)
	sync.lock(&core.hc.wmu)
	core.hc.upgrading = false
	sync.unlock(&core.hc.wmu)
}

// The upgrade's outcome is in, but the frames held back during it are not sent yet: a GOODBYE
// waits for them (a queued RELEASE must reach the holder first, or it keeps a closed tab's
// process as a kept session).
@(test)
holder_goodbye_after_pending :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	rel := make([dynamic]u8, context.temp_allocator)
	hw.encode(&rel, .Release, 9, hw.Empty{})
	sync.lock(&core.hc.wmu)
	core.hc.upgrading = true
	append(&core.hc.pending, ..rel[:])
	sync.unlock(&core.hc.wmu)
	sync.lock(&core.hc.mu)
	core.hc.up_done = true // the reattach set the outcome; upgrade_release has not run yet
	sync.unlock(&core.hc.mu)
	th := thread.create_and_start(proc() {
		time.sleep(80 * time.Millisecond)
		core.upgrade_release()
	})
	defer thread.destroy(th)
	testing.expect(t, core.holder_goodbye("shutdown"), "no GOODBYE")
	thread.join(th)
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Goodbye) > 0 do break
		time.sleep(5 * time.Millisecond)
	}
	got := core.fake_holder_got(&f)
	ri, gi := -1, -1
	for g, i in got {
		if g.kind == .Release && g.terminal == 9 && ri < 0 do ri = i
		if g.kind == .Goodbye && gi < 0 do gi = i
	}
	testing.expectf(t, ri >= 0 && gi > ri, "RELEASE at %d, GOODBYE at %d: the GOODBYE overtook it", ri, gi)
}

// Exit codes from the wire: -1 is unknown (an orphan that ended before its keeper watched it).
@(test)
holder_exit_of_wire :: proc(t: ^testing.T) {
	testing.expect_value(t, core.exit_of_wire(3, 0), core.Exit_Info{known = true, code = 3})
	testing.expect_value(t, core.exit_of_wire(0, 15), core.Exit_Info{known = true, signal = 15})
	testing.expect_value(t, core.exit_of_wire(-1, 0), core.Exit_Info{})
	testing.expect_value(t, core.exit_of_wire(999, 0), core.Exit_Info{known = true, code = 255})
}

// Restart session holder is offered only for a holder built from source (build/ beside build.sh).
@(test)
holder_restart_dev_only :: proc(t: ^testing.T) {
	d := fmt.tprintf("%s/hc-devbuild-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), os.get_pid())
	defer os.remove_all(d)
	os.make_directory_all(fmt.tprintf("%s/repo/build", d))
	_ = os.write_entire_file(fmt.tprintf("%s/repo/build.sh", d), transmute([]byte)string("#!/bin/sh\n"))
	testing.expect(t, core.holder_bin_dev_build(fmt.tprintf("%s/repo/build/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", d)))
	testing.expect(t, !core.holder_bin_dev_build(fmt.tprintf("%s/Applications/Deckhand.app/Contents/Helpers/Deckhand Core.app/Contents/MacOS/deckhand-core", d)))
	testing.expect(t, core.holder_bin_dev_build(fmt.tprintf("%s/repo/build/Deckhand.app/Contents/Helpers/deckhand-core", d)))
	testing.expect(t, core.holder_bin_dev_build(fmt.tprintf("%s/repo/build/deckhand-core", d)))
	testing.expect(t, !core.holder_bin_dev_build(fmt.tprintf("%s/Applications/Deckhand.app/Contents/Helpers/deckhand-core", d)))
	testing.expect(t, !core.holder_bin_dev_build(fmt.tprintf("%s/other/build/deckhand-core", d))) // no build.sh beside it
}

// After an upgrade the new image's WELCOME, TAILs and the frames behind them (OUTPUT, then
// EXITED) can arrive in one read, and a quiet session sends nothing more: the reattach handles
// them at once, not when the next bytes come (as holder_reader does after a first attach).
@(test)
holder_reattach_frames_behind_tails :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "x")}, tails = {transmute([]u8)string("x")}, upgrade_output = transmute([]u8)string("after the upgrade")}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	if !testing.expect(t, core.holder_wanted(), "attached") do return
	r := core.holder_upgrade("/fake/deckhand-core")
	defer delete(r.error)
	testing.expectf(t, r.ok, "upgrade: %q", r.error)
	done := core.wait_until(1000, proc() -> bool {
		sync.lock(&core.hc.mu)
		defer sync.unlock(&core.hc.mu)
		h := core.hc.held[3]
		return h != nil && h.eof && strings.contains(string(h.buf[:]), "after the upgrade")
	})
	sync.lock(&core.hc.mu)
	h := core.hc.held[3]
	testing.expectf(t, done, "the frames behind the TAILs waited for more bytes: %q, eof %v", h != nil ? string(h.buf[:]) : "", h != nil && h.eof)
	if h != nil do testing.expect_value(t, h.exit, core.Exit_Info{known = true, code = 7})
	sync.unlock(&core.hc.mu)
}

// The automatic upgrade (holder_upgrade_tick): once per run, only after the launch's adopt, only
// for an older holder, never beside a running one (the palette's Restart).
@(test)
holder_upgrade_due_rule :: proc(t: ^testing.T) {
	cases := []struct {
		tried, adopt_done, wanted, running, want: bool,
	} {
		{false, true, true, false, true},
		{true, true, true, false, false}, // once: a failed upgrade is not tried again this run
		{false, false, true, false, false}, // the adopt first (its tabs claim their terminals)
		{false, true, false, false, false}, // same rev, newer, or no holder
		{false, true, true, true, false}, // Restart session holder runs
	}
	for c, i in cases do testing.expectf(t, core.holder_upgrade_due(c.tried, c.adopt_done, c.wanted, c.running) == c.want, "case %d", i)
}

// GOODBYE_ACK's successor secret is kept in hc's fixed buffer only: the frame's bytes (in the
// reader's stream) and the decoded copy are wiped once it is taken.
@(test)
goodbye_ack_secret_wiped :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	core.holder_client_forget()
	defer core.holder_client_forget()
	secret := "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
	out := make([dynamic]u8, context.temp_allocator)
	hw.encode(&out, .Goodbye_Ack, 0, hw.Goodbye_Ack{terminals = {{id = 3, offset = 9}}, successor_secret = secret})
	rx: hw.Stream
	defer hw.stream_destroy(&rx)
	hw.stream_feed(&rx, out[:])
	f, err := hw.stream_next(&rx)
	testing.expect_value(t, err, hw.Frame_Error.None)
	testing.expect(t, core.goodbye_ack_take(f))
	testing.expect_value(t, string(core.hc.successor[:core.hc.successor_len]), secret)
	testing.expect_value(t, core.hc.ack[3], u64(9))
	for b, i in f.payload do if b != 0 {
		testing.expectf(t, false, "payload byte %d not wiped", i)
		break
	}
}

// A tab opened while the holder upgrades runs on its own PTY (it stops at quit): the user is told
// once per upgrade, not at every tab.
@(test)
holder_upgrading_told_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	core.holder_client_forget()
	defer core.holder_client_forget()
	saved := state.settings.keep_sessions
	defer state.settings.keep_sessions = saved
	state.settings.keep_sessions = true
	core.hc.on, core.hc.tried, core.hc.upgrading = true, true, true
	toast_clear()
	testing.expect(t, !core.holder_wanted(), "spawned in the holder mid-upgrade")
	testing.expect(t, strings.contains(toast.text, "upgrad"), toast.text)
	toast_clear()
	testing.expect(t, !core.holder_wanted())
	testing.expect_value(t, toast.text, "")
	core.hc.upgrading = false
}

// An older holder that can't be upgraded in place (rev 1): holder_upgrade_tick says so once per
// run, as plain information, and starts no upgrade.
@(test)
holder_upgrade_unavailable_told_once :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	core.holder_client_forget()
	defer core.holder_client_forget()
	core.hc.on, core.hc.adopt_done, core.hc.holder_rev = true, true, 1
	toast_clear()
	core.holder_upgrade_tick()
	testing.expect(t, strings.contains(toast.text, "can't be updated in place"), toast.text)
	testing.expect(t, !toast.err, "shown as an error")
	testing.expect(t, !core.hc.upgrading, "an upgrade started for a rev-1 holder")
	toast_clear()
	core.holder_upgrade_tick()
	testing.expect_value(t, toast.text, "")
}

// hc.rx lives as long as the connection and the reader thread appends to it: its buffer is the
// heap's whatever allocator holder_client_start's caller has (the app switches context.allocator
// to temp in places; a temp buffer would be freed under the reader by the next free_all).
@(test)
holder_rx_on_the_heap :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	// the heap underneath (what the caller's allocations are freed with later), but not the heap's
	// procedure, so a buffer that adopted the caller's allocator shows
	forward :: proc(data: rawptr, mode: runtime.Allocator_Mode, size, alignment: int, old_memory: rawptr, old_size: int, loc := #caller_location) -> ([]byte, runtime.Allocator_Error) {
		return runtime.heap_allocator_proc(data, mode, size, alignment, old_memory, old_size, loc)
	}
	context.allocator = runtime.Allocator{forward, nil}
	ok := core.holder_client_start()
	context.allocator = runtime.heap_allocator()
	testing.expect(t, ok, "not attached")
	testing.expect(t, core.hc.rx.buf.allocator.procedure == runtime.heap_allocator_proc, "hc.rx took the caller's allocator")
}


// ---- #135: is a held shell tab at its prompt? ----

@(private = "file")
FG_UNKNOWN :: "this tab's state is not known yet (the session holder has not answered); try again in a moment"
@(private = "file")
FG_BUSY :: "a program is running in this tab; control callers type only at a shell prompt"

@(private = "file")
fg_held :: proc(id: u32) -> ^core.Held {
	sync.lock(&core.hc.mu)
	defer sync.unlock(&core.hc.mu)
	return core.hc.held[id]
}

// A session with a held shell tab (term 3) and a held Log in… tab (term 4, started as a command:
// tokens.json says so), adopted from the fake.
@(private = "file")
fg_adopt :: proc(t: ^testing.T, f: ^core.Fake_Holder, proj: string) -> ^core.Open_Session {
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Shell}
	binds[4] = {kind = .Shell, command = true}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"ffff-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}},{{"kind":"shell","title":"Log in to x","cwd":"%s","held":4}}],"active_tab":1}}]}}`, f.instance, proj, proj, proj, proj, proj)
	adopt_run(t, f, text, binds)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	testing.expect(t, len(s.tabs) == 3 && s.tabs[1].status == .Running && s.tabs[2].status == .Running, "adopted")
	return s
}

@(private = "file")
fg_unhold :: proc(s: ^core.Open_Session) {
	for tab in s.tabs do if x := core.term_of(tab.id); x != nil do x.pty.held, x.running = 0, false // never a RELEASE from a test
}

// Set (atomic) when fg_asked_locked gave up without seeing the question: the helper then acted
// before the check asked, so what the test checks did not happen. The test fails on it.
@(private = "file")
fg_unasked: bool

// Takes hc.mu once the check under way has asked: its FOREGROUND for terminal 3 is out and it
// waits for the answer on hc.cond (hc.mu free). Polls for at most 5 s (an upper bound, not a
// timing requirement); past it, fg_unasked says so.
@(private = "file")
fg_asked_locked :: proc() {
	sync.lock(&core.hc.mu)
	for i := 0; i < 5000 && !core.hc.held[3].fg_out; i += 1 {
		sync.unlock(&core.hc.mu)
		time.sleep(time.Millisecond)
		sync.lock(&core.hc.mu)
	}
	if !core.hc.held[3].fg_out do sync.atomic_store(&fg_unasked, true)
}

@(private = "file")
reattach_soon :: proc() {
	fg_asked_locked()
	core.hc.epoch += 1 // as holder_reattach_on
	for _, h in core.hc.held do h.fg_out = false
	sync.cond_broadcast(&core.hc.cond)
	sync.unlock(&core.hc.mu)
}

@(private = "file")
answer_late :: proc() {
	fg_asked_locked()
	h := core.hc.held[3]
	h.fg, h.fg_out = i32(os.get_pid()), false // "at the prompt", taken in now
	sync.cond_broadcast(&core.hc.cond)
	time.sleep(250 * time.Millisecond) // the waiter gets hc.mu back past its deadline
	sync.unlock(&core.hc.mu)
}

// A close under auto and a control send_text ask the holder each time and take only the answer to
// that question, on the same connection, within one 200 ms deadline: no answer, a late one (to an
// earlier question, saying "at the prompt"), a reattach meanwhile, a lost holder: not idle (close
// asks, control is refused). A Log in… tab (ssh in place) stays busy after an adoption. Only an
// exit the holder reported ends it.
@(test)
holder_shell_busy_check :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pid := i64(os.get_pid()) // the shell's own group: at its prompt
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, ""), fake_term(4, "")}, fg_pgid = pid}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	s := fg_adopt(t, &f, proj)
	if len(s.tabs) != 3 do return
	defer fg_unhold(s)
	sh, login := s.tabs[1].id, s.tabs[2].id
	send :: proc(tab: u64) -> string {return core.run_command(core.Send_Text{tab_id = tab, text = "y"}, {kind = .Control}).error}

	// Log in…'s ssh (adopted: tokens.json said it was a command) is never at a prompt, and its
	// record still says so for the next relaunch; the shell's record (no key: 0.4.0's) is a shell
	testing.expect(t, core.close_needs_confirm(s.tabs[2]), "login: closing asks")
	testing.expect_value(t, send(login), FG_BUSY)
	st4, _ := core.socket_tokens_start_of(4)
	st3, _ := core.socket_tokens_start_of(3)
	testing.expect(t, st4.command && !st3.command, "the records after the adoption")

	// at the prompt: both go through
	testing.expect(t, !core.close_needs_confirm(s.tabs[1]), "at the prompt: closes")
	testing.expect_value(t, send(sh), "")

	// no answer in time: closing asks, control is refused
	sync.atomic_store(&f.fg_pgid, 0)
	testing.expect(t, core.close_needs_confirm(s.tabs[1]), "no answer: closing asks")
	testing.expect_value(t, send(sh), FG_UNKNOWN)

	// ssh started: the late answer to the earlier question ("at the prompt") is not this check's
	sync.atomic_store(&f.fg_pgid, 424242)
	testing.expect(t, core.close_needs_confirm(s.tabs[1]), "busy: closing asks")
	testing.expect_value(t, send(sh), FG_BUSY)

	// a reattach while a check waits: unknown, never the old connection's "at the prompt"
	sync.atomic_store(&f.fg_pgid, pid)
	testing.expect(t, !core.close_needs_confirm(s.tabs[1]), "at the prompt again")
	sync.atomic_store(&f.fg_pgid, 0)
	sync.atomic_store(&fg_unasked, false)
	th := thread.create_and_start(reattach_soon)
	x := core.term_of(sh)
	testing.expect_value(t, core.pty_foreground(&x.pty), core.Foreground.Unknown)
	thread.join(th)
	thread.destroy(th)
	testing.expect(t, !sync.atomic_load(&fg_unasked), "the reattach came before the check's FOREGROUND was seen")

	// an answer taken in only after the deadline does not count
	sync.atomic_store(&fg_unasked, false)
	th = thread.create_and_start(answer_late)
	testing.expect_value(t, core.pty_foreground(&x.pty), core.Foreground.Unknown)
	thread.join(th)
	thread.destroy(th)
	testing.expect(t, !sync.atomic_load(&fg_unasked), "the late answer came before the check's FOREGROUND was seen")

	// a session's close: many unanswered terminals, one deadline (not 200 ms each)
	ids := make([dynamic]u32, context.temp_allocator)
	pids := make([dynamic]i32, context.temp_allocator)
	for _ in 0 ..< 8 {
		p, ok := core.holder_spawn({"/bin/sh"}, "/", {"PATH=/usr/bin:/bin"}, 80, 24, 640, 384)
		testing.expect(t, ok, "spawned")
		append(&ids, p.held)
		append(&pids, p.pid)
	}
	start := time.tick_now()
	testing.expect_value(t, core.holder_foreground_check(ids[:], pids[:]), core.Foreground.Unknown)
	took := time.tick_since(start)
	testing.expectf(t, took < 1 * time.Second, "8 unanswered took %v", took)

	// the holder went away (EOF without an exit): it may run on, so not idle
	h := fg_held(3)
	sync.lock(&core.hc.mu)
	h.eof, h.lost = true, true
	sync.unlock(&core.hc.mu)
	testing.expect(t, core.close_needs_confirm(s.tabs[1]), "lost: closing asks")
	testing.expect_value(t, send(sh), FG_UNKNOWN)

	// it exited (EXITED): idle
	sync.lock(&core.hc.mu)
	h.lost = false
	sync.unlock(&core.hc.mu)
	testing.expect_value(t, core.pty_foreground(&x.pty), core.Foreground.Idle)
	testing.expect(t, !core.close_needs_confirm(s.tabs[1]), "exited: closes")
}

// A FOREGROUND that can't go out at once (the socket full: a holder that does not read) is never
// waited behind: unknown at once.
@(test)
holder_busy_check_full_socket :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, ""), fake_term(4, "")}, fg_pgid = i64(os.get_pid()), no_read = true}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	was := core.holder_send_timeout
	core.holder_send_timeout = 200 * time.Millisecond // the teardown's GOODBYE gives up soon
	defer core.holder_send_timeout = was
	proj := adopt_proj()
	defer os.remove(proj)
	s := fg_adopt(t, &f, proj)
	if len(s.tabs) != 3 do return
	defer fg_unhold(s)
	// fill the socket without blocking (what goes in is never read)
	fd := posix.FD(core.hc.fd)
	fl := posix.fcntl(fd, .GETFL)
	posix.fcntl(fd, .SETFL, fl | i32(posix.O_Flags{.NONBLOCK}))
	junk := make([]u8, 64 * 1024, context.temp_allocator)
	for posix.write(fd, raw_data(junk), len(junk)) > 0 {}
	posix.fcntl(fd, .SETFL, fl)
	start := time.tick_now()
	testing.expect(t, core.close_needs_confirm(s.tabs[1]), "full: closing asks")
	took := time.tick_since(start)
	testing.expectf(t, took < 150 * time.Millisecond, "waited %v", took)
	h := fg_held(3)
	sync.lock(&core.hc.mu)
	fg_out := h.fg_out
	stuck := sync.atomic_load(&core.hc.stuck)
	sync.unlock(&core.hc.mu)
	testing.expect(t, !fg_out && !stuck, "full socket: FOREGROUND returned immediately without sending or blocking")
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = s.tabs[1].id, text = "y"}, {kind = .Control}).error, FG_UNKNOWN)
}

// A shell tab adopted with no record of how it started (tokens.json missing or rejected) may be
// Log in…'s ssh: busy until it exits (fails closed).
@(test)
holder_busy_check_no_record :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, terms = {fake_term(3, "")}, fg_pgid = i64(os.get_pid())}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	binds := make(map[u32]core.Held_Start, context.temp_allocator)
	binds[3] = {kind = .Shell}
	text := fmt.tprintf(`{{"v":1,"holder":"%s","projects":[{{"cwd":"%s","added":true}}],"open_sessions":[{{"pi_session_id":"ffff-nopi","no_file":true,"cwd":"%s","session_dir":"","project":"%s","tabs":[{{"kind":"pi"}},{{"kind":"shell","title":"a","cwd":"%s","held":3}}],"active_tab":1}}]}}`, f.instance, proj, proj, proj, proj)
	adopt_run(t, &f, text, binds, tokens = false)
	s := &state.open_sessions[len(state.open_sessions) - 1]
	if !testing.expect(t, len(s.tabs) == 2 && s.tabs[1].status == .Running, "adopted") do return
	defer fg_unhold(s)
	testing.expect(t, core.close_needs_confirm(s.tabs[1]), "no record: closing asks")
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = s.tabs[1].id, text = "y"}, {kind = .Control}).error, FG_BUSY)
}

// ---- #141: the holder checks a control send_text as it writes it ----

@(private = "file")
BRACKETED :: "\x1b[?2004h" // the shell turned bracketed paste on

@(private = "file")
got_payload :: proc(f: ^core.Fake_Holder, kind: hw.Kind, term: u32) -> string {
	last := ""
	for g in core.fake_holder_got(f) do if g.kind == kind && g.terminal == term do last = g.payload
	return last
}

// A holder that checks input itself (holder_rev 8): a control send_text into a held shell tab is
// one INPUT_IF_IDLE, ok only on its "written"; busy, gone or no answer is refused, with no
// FOREGROUND asked and no plain INPUT sent. Its Enter lands after the bracketed paste, as a key.
@(test)
holder_input_guarded :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	pid := i64(os.get_pid())
	f := core.Fake_Holder{mode = .Welcome, holder_rev = 8, terms = {fake_term(3, ""), fake_term(4, "")}, fg_pgid = pid}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	s := fg_adopt(t, &f, proj)
	if len(s.tabs) != 3 do return
	defer fg_unhold(s)
	sh, login := s.tabs[1].id, s.tabs[2].id
	core.term_feed_replayed(core.term_of(sh), transmute([]u8)string(BRACKETED))
	send :: proc(tab: u64, text := "ls\n") -> string {return core.run_command(core.Send_Text{tab_id = tab, text = text}, {kind = .Control}).error}

	testing.expect_value(t, send(sh), "")
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Input_If_Idle, 3) >= 1 do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, got_payload(&f, .Input_If_Idle, 3), "\x1b[200~ls\x1b[201~\r")
	testing.expect_value(t, core.fake_holder_count(&f, .Foreground, 3), 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Input, 3), 0)

	// Log in…'s ssh: refused in the core, nothing sent
	testing.expect_value(t, send(login), FG_BUSY)
	testing.expect_value(t, core.fake_holder_count(&f, .Input_If_Idle, 4), 0)

	// more than a prompt takes: refused before anything is sent (a big frame could block the main
	// thread on a holder that does not read)
	testing.expect_value(t, send(sh, strings.repeat("x", 65 * 1024, context.temp_allocator)), "text too long for a shell prompt: a control caller sends at most 64 KB")
	testing.expect_value(t, core.fake_holder_count(&f, .Input_If_Idle, 3), 1)

	sync.atomic_store(&f.fg_pgid, 424242)
	testing.expect_value(t, send(sh), FG_BUSY)
	sync.atomic_store(&f.fg_pgid, 0)
	testing.expect_value(t, send(sh), FG_UNKNOWN)
	sync.atomic_store(&f.input_gone, true)
	testing.expect_value(t, send(sh), "the tab's process has exited")
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Input_If_Idle, 3) >= 4 do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, core.fake_holder_count(&f, .Input_If_Idle, 3), 4)
	testing.expect_value(t, core.fake_holder_count(&f, .Foreground, 3), 0)
	testing.expect_value(t, core.fake_holder_count(&f, .Input, 3), 0)

	// the user's own paste is unchanged: plain INPUT, its newline kept inside the paste
	core.run_command(core.Send_Text{tab_id = sh, text = "ls\n"}, {kind = .UI})
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Input, 3) >= 1 do break
		time.sleep(5 * time.Millisecond)
	}
	ui := got_payload(&f, .Input, 3)
	testing.expectf(t, strings.has_suffix(ui, "\x1b[201~"), "the user's paste: %q", ui)
}

// An older holder (no INPUT_IF_IDLE): #140's check, FOREGROUND then INPUT; the Enter after the
// paste all the same.
@(test)
holder_input_old_holder :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	f := core.Fake_Holder{mode = .Welcome, holder_rev = 7, terms = {fake_term(3, ""), fake_term(4, "")}, fg_pgid = i64(os.get_pid())}
	core.fake_holder_start(t, &f)
	defer core.fake_holder_stop(&f)
	proj := adopt_proj()
	defer os.remove(proj)
	s := fg_adopt(t, &f, proj)
	if len(s.tabs) != 3 do return
	defer fg_unhold(s)
	core.term_feed_replayed(core.term_of(s.tabs[1].id), transmute([]u8)string(BRACKETED))
	testing.expect_value(t, core.run_command(core.Send_Text{tab_id = s.tabs[1].id, text = "ls\r\n"}, {kind = .Control}).error, "")
	testing.expect_value(t, core.fake_holder_count(&f, .Input_If_Idle), 0)
	testing.expect(t, core.fake_holder_count(&f, .Foreground, 3) >= 1, "asked FOREGROUND")
	for _ in 0 ..< 400 {
		if core.fake_holder_count(&f, .Input, 3) >= 1 do break
		time.sleep(5 * time.Millisecond)
	}
	testing.expect_value(t, got_payload(&f, .Input, 3), "\x1b[200~ls\x1b[201~\r")
}
