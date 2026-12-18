package main

// The window with a separate core (docs/plans/background-core.md §10.3 M4-C): the default, unless
// Settings › Sessions in a background core is off (or, in test and development builds,
// DECKHAND_SEPARATE_CORE=0, which wins over the setting); the core is
// `deckhand-core serve`, another process, and the window's link is core.sock.
//
// - Dial: core.sock in the runtime dir; none answers with a window token: the window launches one
//   (launchd, or directly in test mode: core.core_launch) and tries again for up to 15 s.
// - Before a byte goes, the window checks the peer: this user, and the core's designated
//   requirement (core.core_peer_check). Then the framed hello with run/window.token; the reply's
//   generation and version go through the skew table (§7.5). Every read after re-checks the peer.
// - `state` is core.state itself: the replica the core streams is decoded straight into it, so the
//   core's helpers the window calls (core.cur() and the rest) read it unchanged. Those few that
//   read the core's runtime read each tab's Tab_Live instead (core.replica_process). This process
//   never runs the core's loop, holder, socket server or jobs (main.odin's separate branch).
// - A command's reply is waited for at most CLIENT_WAIT (design Q9: 250 ms); past it the call shows
//   as pending, and the late result is dropped.
// - The core's connection ending (a crash, a SIGTERM, a handover's predecessor going) is not the
//   window's end: it dials again, launching a core if none answers (≤ 15 s), and restores from a
//   fresh state.full; its terminal copies attach again (client_core_reconnect). Only a core that
//   said window.request quit first (a Quit, Stop All, another window took over) ends the window.
// - Skew (§7.5, M4-E): at attach (client_core_connect, never a reconnect), a core that is not this
//   app's (older, below CORE_MIN, an older generation) is handed over to the app's own core at
//   once, before the window subscribes: the bundled Core.app is installed and made current,
//   core_handover{current} goes, and once that connection ends the window dials the new core. A
//   newer generation asks: Use this app's core (the same handover) or quit to update.

import "core:fmt"
import "core:hash"
import "core:os"
import "base:runtime"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:time"
import "core"
import cw "corewire"
import "trust"

CLIENT_WAIT :: 250 * time.Millisecond
CORE_START_WAIT :: 15 * time.Second
CORE_RELAUNCH_EVERY :: time.Second // while no core answers (client_core_dial)
RECONNECTS_MAX :: 6 // reconnect attempts (failed ones too) in RECONNECTS_PER: past it the window gives up (client_core_tick)
RECONNECTS_PER :: 60 * time.Second

// The longest a command waited for its result over core.sock this run (the 250 ms bound: Q9), and
// how many gave up waiting (test mode logs them).
client_wait_max: time.Duration
client_wait_gave_up: int

@(private = "file")
client_peer: trust.Peer
@(private = "file")
got_full: bool
@(private = "file")
client_peer_refused: trust.Peer // the peer a read saw when the check refused it (sock_open's peer_check)

@(private = "file")
client_peer_refused_text :: proc() -> string {return core.peer_change_text(client_peer, client_peer_refused)}

// The link is core.sock: the core is another process.
client_separate :: proc() -> bool {return client.sock != nil}

// What core.window_link_pump did for the window: in process the core reads what was sent now
// (true: it stopped at its cap); over core.sock, what is queued goes and what came is read.
client_pump :: proc() -> bool {
	if client.sock != nil {
		client_io(0)
		return false
	}
	return core.window_link_pump()
}

// The core's inbox runs (in process), or what the core sent is read (separate). Separate, the
// window's own inbox runs too: its workers' results for its caches (the Files tree's listing and
// git codes, the worktree switcher, the Changes tab: File_List_Done, Git_Status_Done,
// Worktrees_Done, Changes_*_Done; window_local_command).
client_drain :: proc() {
	if client.sock != nil {
		client_io(0)
		core.inbox_drain()
		return
	}
	core.inbox_drain()
}

// Over core.sock: writes what is queued, waits up to ms for the core, reads what came.
client_io :: proc(ms: int) {
	if client.sock == nil || client.lost do return
	cw.sock_flush(client.sock)
	if ms > 0 do cw.sock_wait(client.sock, ms)
	client_frames_read()
	if client.sock != nil do cw.sock_flush(client.sock)
}

// A command's result over core.sock, waited for at most CLIENT_WAIT; then it shows as pending.
client_wait :: proc(id: string) -> core.Result {
	start := time.tick_now()
	for !(id in client.results) && !client.lost {
		left := CLIENT_WAIT - time.tick_since(start)
		if left <= 0 do break
		client_io(max(1, int(time.duration_milliseconds(left))))
	}
	waited := time.tick_since(start)
	client_wait_max = max(client_wait_max, waited)
	if id in client.results do return client_take_result(id)
	client_wait_gave_up += 1
	client.abandoned[strings.clone(id, runtime.heap_allocator())] = true
	return {ok = true, pending = true}
}

// Whether this launch runs its core as another process: DECKHAND_SEPARATE_CORE (dev and test
// builds), else the saved setting (workspace.json's settings.separate_core, read before anything
// else is), else the default (core.separate_core_default_on).
separate_core_wanted :: proc(data: string) -> bool {
	switch core.hook_env(.Separate_Core) {
	case "1": return true
	case "0": return false
	}
	if data != "" {
		if b, err := os.read_entire_file(fmt.tprintf("%s/%s", data, core.WORKSPACE_FILE), context.temp_allocator); err == nil {
			switch core.json_path(string(b), "settings.separate_core") {
			case "true": return true
			case "false": return false
			}
		}
	}
	return core.separate_core_default_on
}

// A separate core still runs for data's runtime dir (its window.token is there and core.sock
// answers): the setting was turned off while its sessions run on, and core.lock is its, so this
// launch attaches to it all the same (main.odin) until Quit and Stop All Sessions ends it.
separate_core_running :: proc(data: string) -> bool {
	if core.hook_env(.Separate_Core) == "0" do return false // a test's or a developer's explicit choice
	run := core.hook_env(.Runtime_Dir)
	if run == "" do run = fmt.tprintf("%s/run", strings.trim_right(data, "/"))
	if !os.exists(fmt.tprintf("%s/%s", run, core.WINDOW_TOKEN_FILE)) do return false
	fd, ok := core.sock_connect(fmt.tprintf("%s/%s", run, core.CORE_SOCK))
	if !ok do return false
	core.sock_close(fd)
	return true
}

// Connects to the separate core (launching it if none runs), says the framed hello and subscribes:
// from here `state` is the replica. "" = attached, else why not. Main thread, at init.
client_core_connect :: proc(data: string) -> string {
	heap := runtime.heap_allocator()
	client.log = core.hook_env(.Proto_Log) == "1"
	client.main = sync.current_thread_id()
	client.results = make(map[string]core.Result, heap)
	client.abandoned = make(map[string]bool, heap)
	client.tab_facts_sent = make(map[u64]string, heap)
	hello, why, _ := client_core_dial(data)
	if why != "" do return why
	to: string
	if to, why = client_core_handover_to(hello, data); why != "" do return why
	if to != "" {
		// the old core hands over; its connection ends; the new core is dialled (never launched
		// here: the old core starts it, with the holder's secret)
		if why = client_core_handover(to); why != "" {
			if hello.skew != .Core_Older && hello.skew != .Ok do return why
			// it works as it is: stay with it
		} else if _, why, _ = client_core_dial(data, launch = false); why != "" {
			return why
		}
	}
	deferred_init(&client.deferred)
	client.attached = true
	core.replica_process = true
	core.claude_typed_send = proc(tab_id: u64) {client_internal(core.Claude_Typed{tab_id = tab_id})}
	core.claude_status_dismiss_send = proc(tab_id: u64) {client_internal(core.Claude_Status_Dismiss{tab_id = tab_id})}
	core.files_root_reset_send = proc(base: string) {client_send(core.Files_Set_Root{base = base})}
	core.replica_ui_send = proc(cmd: core.Command, menu: string) {client_send(cmd, menu)}
	core.replica_request = window_request_run // what this process's core package asks of the window (window_requests.odin)
	core.replica_mod_list = client_mods_read // Atlas's Mods and the Mods page (ui_control_plane.odin)
	core.replica_facts_text = proc() -> string {return client.facts_sent} // its own snapshot's facts (window_link.odin)
	core.replica_tab_facts_text = proc(tab_id: u64) -> string {return client.tab_facts_sent[tab_id] or_else ""}
	return client_core_subscribe()
}

// The core's mod list as the window last read it: Atlas's Mods, the Mods page and the Bridge's
// Mods row (core.replica_mod_list, read by ui_control_plane.odin's ui_cp_atlas while the frame
// builds its view). Never waited for: a read answers the last good list and only marks it wanted;
// client_mods_tick, after the core's tick and outside the view, asks the core then (a command of
// the window's own bumps Atlas's lists, which reads it again), and every CLIENT_MODS_EVERY_SHOWN
// while the Mods page or Settings is in front, every CLIENT_MODS_EVERY otherwise (never while
// nobody sees the window), for what the core changes itself (a proposal, an action, a crash, an
// approval from a browser). A list that differs makes Atlas's lists read again; a failed, lost or
// timed-out answer keeps the last good one. Before the first good answer the read is pending (the
// page says loading), or the last answer's error.
CLIENT_MODS_EVERY_SHOWN :: 2 * time.Second
CLIENT_MODS_EVERY :: 15 * time.Second
CLIENT_MODS_TIMEOUT :: 10 * time.Second

@(private)
client_mods: struct {
	async:    Client_Async,
	data:     string, // the last good answer's data (heap); "" before the first
	error:    string, // before a good answer: why the last one failed (heap; "" none yet)
	asked_at: time.Tick,
	wanted:   bool, // a read since the last ask: ask again (client_mods_tick)
	mine:     bool, // the next read is the one a new list caused: it wants nothing
}

// The last good list (strings temp); before one came, pending (loading) or the last answer's error.
client_mods_read :: proc() -> core.Result {
	if client_mods.mine do client_mods.mine = false
	else if !client_mods.wanted {
		client_mods.wanted = true
		app.redraw = true // the frame that asks
	}
	if client_mods.data == "" do return client_mods.error != "" ? core.fail(strings.clone(client_mods.error, context.temp_allocator)) : {pending = true}
	return {ok = true, data = strings.clone(client_mods.data, context.temp_allocator)}
}

// Each frame (client_after_tick): the answer, if it came, and the next ask when due.
client_mods_tick :: proc() {
	if client.sock == nil do return
	heap := runtime.heap_allocator()
	switch status, r := client_async_poll(&client_mods.async, CLIENT_MODS_TIMEOUT); status {
	case .Done:
		if r.pending || r.ok && r.data == client_mods.data do break
		if !r.ok {
			// a failure keeps the last good list; before one, it is what the page says
			if client_mods.data != "" || r.error == client_mods.error do break
			delete(client_mods.error, heap)
			client_mods.error = strings.clone(r.error != "" ? r.error : "Deckhand's core could not list the mods", heap)
		} else {
			delete(client_mods.data, heap)
			client_mods.data = strings.clone(r.data, heap)
		}
		client_mods.mine = true
		core.ui_control_plane_bump({.Atlas})
		app.redraw = true
	case .Idle:
		// the Mods page, or Settings (its Safety › Mods lists them; which section shows is the
		// page's own); nothing timed while nobody sees the window (hidden, minimised, covered)
		shown := state.layout.left_tab == .Mods || core.settings_focus(state.focus_widget)
		due := !client.hidden && time.tick_since(client_mods.asked_at) >= (shown ? CLIENT_MODS_EVERY_SHOWN : CLIENT_MODS_EVERY)
		if (!client_mods.wanted && !due) || client.lost do break
		client_mods.wanted = false
		client_mods.asked_at = time.tick_now()
		client_async_start(&client_mods.async, core.Mod_List{})
	case .Timed_Out:
		if client_mods.data != "" || client_mods.error != "" do break
		client_mods.error = strings.clone("Deckhand's core did not send the mods in time", heap)
		client_mods.mine = true
		core.ui_control_plane_bump({.Atlas})
		app.redraw = true
	case .Pending, .Lost:
	}
}

// No core came up and the window runs the core in its own process instead (main.odin's fallback):
// whatever client_core_connect set up goes, so the in-process link starts clean.
client_core_abandon :: proc() {
	if client.sock != nil {
		cw.sock_destroy(client.sock)
		free(client.sock, runtime.heap_allocator())
		client.sock = nil
	}
	client.attached, client.lost = false, false
	core.replica_process = false
	core.claude_typed_send, core.claude_status_dismiss_send, core.files_root_reset_send = nil, nil, nil
	core.replica_ui_send, core.replica_request, core.replica_facts_text, core.replica_tab_facts_text = nil, nil, nil, nil
}

// The connection to the core ended (client_core_lost), and the window is not quitting: the old
// link goes, the window dials again (or launches a core), and the replica, its terminal copies
// and the facts it sent start over from a fresh state.full. Blocks the main thread while it dials
// (a core that just died is usually back within a second; 15 s at most). "" = attached again.
// final: the dial waited its 15 s and no core said its hello (client_core_tick gives up then; any
// other failure, a launch or install error included, is tried again). A link that came up but sent no state is closed, so the core
// lets it go too. Main thread, outside the frame reader (the frame and the hidden window's timer
// call it).
client_core_reconnect :: proc() -> (why: string, final: bool) {
	if !client.lost || core.app_quitting do return "", false
	heap := runtime.heap_allocator()
	for k, r in client.results {
		core.result_free(r)
		delete(k, heap)
	}
	clear(&client.results)
	for k in client.abandoned do delete(k, heap)
	clear(&client.abandoned)
	for k in client.pending do delete(k, heap)
	clear(&client.pending)
	term_views_drop_all() // their channels were the old connection's (term_view_stream.odin)
	client_facts_forget_all()
	got_full = false
	old := client.sock // the dead link stays client.sock until a new one is up (client_separate holds)
	// never a handover here: the core that answers is the supervisor's or a successor's
	timed_out: bool
	if _, why, timed_out = client_core_dial(core.home_root); why != "" do return why, timed_out
	cw.sock_destroy(old)
	free(old, heap)
	client.lost = false
	why = client_core_subscribe()
	if why != "" && !client.lost {
		cw.sock_close(client.sock) // it never sent state: the core sees the end and lets it go
		client.lost = true
	}
	if why == "" do doc_win_relink_all() // the documents: opened again at the next flush (doc_client.odin)
	if why == "" && core.autotest_active do fmt.printfln("[autotest] core: reattached to pid %d", client.core_pid)
	if why == "" && client.replaced_other_login {
		client.replaced_other_login = false
		toast_show(CORE_OTHER_LOGIN_TOAST)
	}
	app.redraw = true
	return why, false
}

// The link is up: subscribe, wait for state.full (≤ 15 s), send the window's facts.
@(private = "file")
client_core_subscribe :: proc() -> string {
	client_send_raw(core.window_msg_subscribe())
	deadline := time.tick_add(time.tick_now(), CORE_START_WAIT)
	for !got_full && !client.lost && time.tick_diff(time.tick_now(), deadline) > 0 do client_io(50)
	if !got_full {
		if client.lost do return fmt.tprintf("Deckhand's background core sent no state (the connection ended: %s)", client_link_end_text())
		return "Deckhand's background core sent no state within 15 s"
	}
	// A separate core applied its defaults before this window connected.
	if win_os.set_appearance != nil do win_os.set_appearance(state.settings.appearance)
	client_facts()
	return ""
}

// Dials core.sock until a core with a window token answers its hello, for up to CORE_START_WAIT,
// launching one every CORE_RELAUNCH_EVERY while none does (unless !launch: a handover's successor
// is the old core's to start): a core that is still stopping (its handover and save, under
// core.lock) makes the first launch exit at once. why == "": client.sock is the link. timed_out:
// it waited its whole CORE_START_WAIT and no core said its hello (the one final failure for a
// reconnect: a launch, install or runtime-dir error, or a hello that failed, is tried again).
@(private = "file")
client_core_dial :: proc(data: string, launch := true) -> (hello: Core_Hello, why: string, timed_out: bool) {
	run, rwhy := core.sock_runtime_dir_why(context.temp_allocator)
	if rwhy != "" do return {}, rwhy, false
	path := fmt.tprintf("%s/%s", run, core.CORE_SOCK)
	deadline := time.tick_add(time.tick_now(), CORE_START_WAIT)
	last_launch: time.Tick
	core.core_refused_take(run) // an earlier core's: not this start's
	refused: string // why the last core launched refused to start (instance_guard), for the timeout's message
	replaced_other := false // a core from an ended login was replaced in this dial (at most one)
	client.refused_core_pid = 0 // this dial's (client_core_hello)
	for {
		if fd, ok := core.sock_connect(path); ok {
			if core.window_token_read(run) != "" {
				hello, why = client_core_hello(fd, run)
				if why == "" && hello.other_login {
					// a core from an ended GUI login (#202): stopped, and one launched from this login,
					// once per dial (client_core_replace_other_login); then the loop goes on as usual
					core.sock_close(fd)
					pid, start := hello.pid, hello.start
					hello = {}
					if why = client_core_replace_other_login(pid, start, &replaced_other); why != "" do return
					client.replaced_other_login = true
					deadline = time.tick_add(time.tick_now(), CORE_START_WAIT) // the stop took up to 20 s of it
					last_launch = {}
				} else {
					if why == "" do return
					core.sock_close(fd)
					return
				}
			} else {
				core.sock_close(fd) // not a core's (yet): no window token
			}
		}
		// a core refused to start (instance_guard) says why. Not final: one launched a second ago
		// may still be starting and hold the lock; told only if no core comes up
		if r := core.core_refused_take(run); r != "" do refused = r
		if launch && (last_launch == {} || time.tick_since(last_launch) >= CORE_RELAUNCH_EVERY) {
			last_launch = time.tick_now()
			if why = client_launch_hook(run, data, false); why != "" do return
		}
		if time.tick_diff(time.tick_now(), deadline) <= 0 {
			why = launch ? "Deckhand's background core did not start within 15 s" : "Deckhand's new background core did not start within 15 s"
			if refused != "" do why = fmt.tprintf("%s. It said: %s", why, strings.trim_right(refused, "."))
			return {}, why, true
		}
		time.sleep(20 * time.Millisecond)
	}
}

// The state.full came (client_on_frames).
client_got_state :: proc() {got_full = true}

// Launches a core for this data dir (the bundled deckhand-core, installed as the holder is).
@(private = "file")
client_core_launch :: proc(run, data: string, from_tab := false) -> string {
	bin := core.core_serve_bin_find(context.temp_allocator)
	if bin == "" do return "Deckhand Core.app (its deckhand-core-serve) is missing from this copy of Deckhand"
	exe, ok, why := core.core_install(bin, data)
	if !ok do return why
	if prev := core.core_use_previous_serve(data); prev != "" do exe = prev // the user's Use previous core
	if core.autotest_active do fmt.println("[autotest] core: launching", exe)
	// after an update the relaunch helper gives the holder's successor secret to the new window's
	// executable only (holder_successor.odin): its core says the holder's HELLO with it
	secret := core.successor_secret_take(run)
	defer core.trust_wipe(transmute([]u8)secret)
	if core.autotest_active && secret != "" do fmt.println("[autotest] core: launching with the successor secret")
	_, lok, lwhy := core.core_launch(exe, run, data, from_tab, secret = secret)
	if !lok do return lwhy
	return ""
}

// What the core's hello reply said (client_core_handover_to decides on it).
Core_Hello :: struct {
	skew:        cw.Skew,
	build:       string, // the core's two binaries' hash (core.core_build_of)
	other_login: bool, // the core runs in an ended GUI login (#202): no hello was sent; client_core_dial replaces it
	pid:         i32, // with other_login: the core's
	start:       i64, // ...and its start time (0: not known), read while the socket tied pid to it
}

CORE_OTHER_LOGIN_STOP_WAIT :: 20 * time.Second // its SIGTERM's save and handover, then SIGKILL

// A core from an ended GUI login (#202, core/login_session.odin): a process that outlived a logout,
// whose sessions can't reach the login's services. It gets SIGTERM, its clean stop (the workspace
// saved, the holder said a handover goodbye, so its supervisor relaunches nothing), and SIGKILL
// after CORE_OTHER_LOGIN_STOP_WAIT, by pid and start time (core.login_stop_pid: never a reused
// pid; its binary may be gone). At most one per dial (replaced): another one after it (an old
// supervisor's relaunch), or one that won't stop, is the dial's reason to fail, never a loop.
// The core this window then launches finds that login's holder and replaces it too.
client_core_replace_other_login :: proc(pid: i32, start: i64, replaced: ^bool, stop := core.login_stop_pid) -> string {
	if replaced^ do return fmt.tprintf("A Deckhand core from an earlier login (pid %d) is running again after it was stopped. Quit it in Activity Monitor (deckhand-core-serve), then open Deckhand again", pid)
	if start == 0 { // it exited as this window connected: gone already, this dial's one replacement
		replaced^ = true
		return ""
	}
	wlog("Deckhand: background core: pid", pid, "runs in a GUI login that has ended; stopping it and starting one here")
	if core.autotest_active do fmt.printfln("[autotest] core: replacing pid %d from another login", pid)
	if !stop(pid, start, CORE_OTHER_LOGIN_STOP_WAIT) {
		return fmt.tprintf("A Deckhand core from an earlier login (pid %d) could not be stopped. Quit it in Activity Monitor (deckhand-core-serve), then open Deckhand again", pid)
	}
	replaced^ = true
	return ""
}

// The toast after a window replaced a core from another login.
CORE_OTHER_LOGIN_TOAST :: "Replaced Deckhand's core from an earlier login: your sessions restart here."


// The window's half of the framed hello on fd (connected to core.sock). "" = the link is up.
@(private = "file")
client_core_hello :: proc(fd: core.Sock_Fd, run: string) -> (hello: Core_Hello, why: string) {
	peer: trust.Peer
	peer, why = core.core_peer_check(fd) // before a byte is sent (B4)
	if why != "" do return
	// a core from an ended GUI login, this window in the current one (#202): nothing is sent to it
	// (client_core_dial replaces it). Any other session (an ssh login's): attached as before
	if _, tok := trust.peer_read_token(fd); core.login_should_replace(tok, peer.pid) {
		start: i64
		if h, ok := core.lock_proc_ident(peer.pid); ok do start = h.start
		return {other_login = true, pid = peer.pid, start = start}, ""
	}
	token := core.window_token_read(run)
	line := fmt.tprintf("{{\"id\":\"w\",\"v\":%d,\"type\":\"hello\",\"framed\":true,\"token\":\"%s\"}}\n", core.PROTOCOL_VERSION, token)
	if !core.sock_write_all(fd, transmute([]u8)line) do return {}, "the background core closed the connection"
	buf := make([dynamic]u8, context.temp_allocator)
	chunk: [4096]u8
	nl := -1
	deadline := time.tick_add(time.tick_now(), 5 * time.Second)
	for nl < 0 {
		left := int(time.duration_milliseconds(time.tick_diff(time.tick_now(), deadline)))
		if left <= 0 || !core.sock_wait_readable(fd, left) do return {}, "the background core did not answer the hello"
		n := core.sock_read(fd, chunk[:])
		if n <= 0 do return {}, "the background core closed the connection"
		if now := trust.peer_read(fd); trust.peer_still(peer, now) != .Allow do return {}, fmt.tprintf("the process on core.sock changed (%s)", core.peer_change_text(peer, now))
		append(&buf, ..chunk[:n])
		nl = strings.index_byte(string(buf[:]), '\n')
		if len(buf) > 1 << 20 do return {}, "the background core's hello reply is too long"
	}
	reply := string(buf[:nl])
	if core.json_path(reply, "result.ok") != "true" {
		err := core.json_path(reply, "result.error")
		// a core from before the bundle id flip (its WINDOW_IDS lacks ours), passed by
		// core_peer_check above: main.odin may offer to restart it (core_offer_restart)
		if core.core_refused_identity(err) do client.refused_core_pid = peer.pid
		return {}, fmt.tprintf("the background core refused this window: %s", err)
	}
	if core.json_path(reply, "result.data.framed") != "true" do return {}, "the background core did not take a framed connection"
	gen, _ := strconv.parse_i64(core.json_path(reply, "result.data.generation"))
	hello.skew = cw.skew_check(cw.GENERATION, gen, core.core_version(), core.json_path(reply, "result.data.version"))
	hello.build = strings.clone(core.json_path(reply, "result.data.build"), context.temp_allocator)
	client_peer = peer
	start := core.holder_pid_start(peer.pid) // while the socket ties the pid to it
	if peer.pid != client.core_pid || start != client.core_start do client.core_epoch += 1 // another core: its document ids are its own (doc_client.odin)
	client.core_pid, client.core_start = peer.pid, start
	client.sock = new(cw.Sock_Transport, runtime.heap_allocator())
	client_peer_refused = {}
	cw.sock_open(client.sock, fd, peer_check = proc(fd: core.Sock_Fd, data: rawptr) -> bool {
		now := trust.peer_read(fd)
		if trust.peer_still((^trust.Peer)(data)^, now) == .Allow do return true
		client_peer_refused = now // what was seen, for the log (client_link_end_text)
		return false
	}, peer_data = &client_peer, initial = buf[nl + 1:], allocator = runtime.heap_allocator())
	return hello, ""
}

// Whether the core the window found is handed over to this app's own, and to what ("" = keep
// it), or why the window can't start. Installs this app's Core.app first (current: core_install).
client_core_handover_to :: proc(hello: Core_Hello, data: string) -> (to, why: string) {
	when core.TEST_HOOKS {
		if core.autotest_active && core.hook_env(.Core_Handover) == "self" do return "self", "" // installs nothing in test mode
	}
	bundled := core.core_serve_bin_find(context.temp_allocator)
	switch hello.skew {
	case .Ok:
		return "", "" // a development build (no version) never hands over to another of its kind
	case .Core_Older, .Core_Below_Min, .Core_Older_Generation:
		// the user's Use previous core holds (core_use_previous_serve): keep the core it chose
		if core.core_use_previous_serve(data) != "" {
			wlog("Deckhand: background core: keeping the previous core (Use previous core)")
			return "", hello.skew == .Core_Older ? "" : core.core_skew_message(hello.skew)
		}
	case .Core_Newer_Generation:
		msg := core.core_skew_message(hello.skew)
		if core.autotest_active || !platform_ask("Update Deckhand", fmt.tprintf("%s. Update Deckhand, or hand your sessions to this older app's core (they keep running).", msg), "Use This App's Core", "Quit") do return "", msg
	}
	if bundled == "" do return "", core.core_skew_message(hello.skew)
	if _, ok, iwhy := core.core_install(bundled, data); !ok {
		wlog("Deckhand: background core: cannot install this app's core:", iwhy)
		return "", hello.skew == .Ok || hello.skew == .Core_Older ? "" : core.core_skew_message(hello.skew)
	}
	return "current", ""
}

CORE_HANDOVER_WAIT :: 3 * time.Minute // its job runs get 2 min, then the handover itself

// core_handover{to} on the link that is up (not subscribed yet), then the wait for the old core
// to go: its connection ends. "" = handed over (the link is gone), else why not (the link stays).
client_core_handover :: proc(to: string) -> string {
	wlog("Deckhand: handing the background core over to this app's (", to, ")")
	if core.autotest_active do fmt.println("[autotest] core: handing over to", to)
	client.handing_over = true
	defer client.handing_over = false
	r, _ := client_call_wait(core.Core_Handover{to = to}, 15 * time.Second)
	if !r.ok && !client.lost { // gone already: it went ahead
		wlog("Deckhand: background core: the handover was refused:", r.error)
		return fmt.tprintf("Deckhand's background core could not be updated: %s", r.error)
	}
	start := time.tick_now()
	for !client.lost && time.tick_since(start) < CORE_HANDOVER_WAIT do client_io(100)
	if !client.lost do return "Deckhand's background core did not finish its handover"
	cw.sock_destroy(client.sock)
	free(client.sock, runtime.heap_allocator())
	client.sock, client.lost = nil, false
	return ""
}

// The core's connection ended. A core that said quit first (client_core_quit) takes the window with
// it; otherwise (a crash, a SIGTERM, a handover) the window reconnects at its next frame or timer
// turn (client_core_reconnect).
client_core_lost :: proc() {
	if client.lost do return
	client.lost = true
	if client.handing_over do return // client_core_handover dials the new core
	client_core_lost_why(fmt.tprintf("the background core's connection ended: %s", client_link_end_text()))
	if core.autotest_active do fmt.println("[autotest] core: connection ended")
	if core.app_quitting do app_request_quit()
}

// Why the link closed, in words: the transport's reason, and for a refused peer what was seen.
client_link_end_text :: proc() -> string {
	if client.sock == nil do return "no link"
	r := cw.sock_reason(client.sock)
	text := cw.sock_reason_text(r)
	if r == .Peer_Changed do text = fmt.tprintf("%s (%s)", text, client_peer_refused_text())
	return fmt.tprintf("%s, core pid %d", text, client.core_pid)
}

// window.request quit: the core ends on purpose, or let this window go for another; the window
// quits too and never reconnects.
client_core_quit :: proc(why: string) {
	wlog("Deckhand: the background core asked the window to quit:", why)
	if core.autotest_active do fmt.println("[autotest] core: quit:", why)
	core.app_quitting = true
	app_request_quit()
}

// window.request viewed_from: another machine's Deckhand (its hub link) took this core, the newest
// connection winning (docs/plans/background-core.md §10.4). The connection ends next; the window
// does not dial again until its user takes it back (client_core_tick asks).
client_core_viewed :: proc(machine: string, browser := false) {
	wlog(fmt.tprintf("Deckhand: the background core is viewed from %q%s", machine, browser ? " (a browser)" : ""))
	client.viewed_browser = browser
	if core.autotest_active do fmt.println("[autotest] core: viewed from", machine)
	delete(client.viewed_from, runtime.heap_allocator())
	client.viewed_from = strings.clone(machine != "" ? machine : "another machine", runtime.heap_allocator())
}

// The window's modal questions about its core (Take Back or Quit); tests swap it. Test builds:
// DECKHAND_ASK_ANSWER=yes|no answers them at once (a check of the real window with no click).
client_ask: proc(title, text, yes, no: string) -> bool = client_ask_default

client_ask_default :: proc(title, text, yes, no: string) -> bool {
	when core.TEST_HOOKS {
		if a := core.hook_env(.Ask_Answer); a == "yes" || a == "no" {
			wlog("Deckhand: answered by DECKHAND_ASK_ANSWER:", a == "yes" ? yes : no)
			return a == "yes"
		}
	}
	return platform_ask(title, text, yes, no)
}

// The frame's and the hidden window's turn: a lost connection is dialled again. One that cannot be
// (no core within 15 s, or more than RECONNECTS_MAX in RECONNECTS_PER) gives up, once. One that
// another machine took (viewed_from) asks first: Take Back dials again (and the other machine's
// link is let go), Quit closes the window.
//
// One question per displacement: the alert's modal loop runs the window's timer, and so this proc
// again. So viewed_from is taken before the question and `asking` makes those turns do nothing:
// no second question, and no dial before the user answers.
client_core_tick :: proc(at: time.Tick = {}) {
	now := at == {} ? time.tick_now() : at
	if !client.lost || core.app_quitting || client.gave_up || client.asking do return
	if client.viewed_from != "" {
		if core.autotest_active do return // test mode never shows the modal: the scene's log says it
		who := client.viewed_from
		client.viewed_from = ""
		defer delete(who, runtime.heap_allocator())
		client.asking = true
		wlog(fmt.tprintf("Deckhand: asking: Take Back or Quit (viewed from %q)", who))
		take := client.viewed_browser ? client_ask("Viewed in a browser", fmt.tprintf("A browser (%s) is showing this Mac's sessions now, over web access. They keep running. Take them back to show them here (the browser's view lets go).", who), "Take Back", "Quit") : client_ask(fmt.tprintf("Viewed from %s", who), fmt.tprintf("Deckhand on %s is showing this Mac's sessions now. They keep running. Take them back to show them here (%s's view lets go).", who, who), "Take Back", "Quit")
		client.asking = false
		if !take {
			client.gave_up = true
			app_request_quit()
			return
		}
		wlog("Take Back: dialling the background core again")
		client.reconnects_since, client.reconnects = {}, 0
		client_outage_reset()
	}
	entered := time.tick_now()
	defer client.tick_last = time.tick_add(now, time.tick_since(entered)) // this turn's end, on now's clock
	// no turn for a while (the Mac slept, the window was stopped): the outage's 15 s start again,
	// so a core that restarted meanwhile gets its full time
	if client.lost_at != {} && client.tick_last != {} && time.tick_diff(client.tick_last, now) >= RECONNECT_PAUSE {
		wlog(fmt.tprintf("no turn for %v (a sleep?): the reconnect's 15 s start again", time.tick_diff(client.tick_last, now)))
		client.lost_at = now
		if client.retry_at != {} do client.retry_at = now
	}
	// the reconnecting notice stays up until the outage ends (a refusal's note may replace it)
	if client.retry_toasted && toast.text == "" do toast_show_sticky(RECONNECTING_TOAST)
	if client.retry_at != {} && time.tick_diff(now, client.retry_at) > 0 do return // backing off
	if client.lost_at == {} do client.lost_at = now
	if !reconnect_allowed(&client.reconnects_since, &client.reconnects, now) {
		client_core_give_up(fmt.tprintf("it tried to reach its background core %d times in a minute (the core stopped, or refused or dropped the window), the last time: %s", RECONNECTS_MAX, client.last_try_why != "" ? client.last_try_why : "the core stopped again"))
		return
	}
	n := client.reconnects
	wlog(fmt.tprintf("reconnecting to the background core (attempt %d)", n))
	started := time.tick_now()
	why, final := client_reconnect_try()
	if why == "" {
		wlog(fmt.tprintf("reconnected to the background core, pid %d (attempt %d)", client.core_pid, n))
		if client.retry_toasted do toast_show(RECONNECTED_TOAST)
		client_outage_reset()
		return
	}
	// how long this outage has lasted: since the link was lost, the attempt's own time included
	out := time.tick_diff(client.lost_at, now) + time.tick_since(started)
	wlog(fmt.tprintf("reconnect attempt %d failed: %s", n, why))
	if final || out >= RECONNECT_FOR {
		client_core_give_up(why)
		return
	}
	delete(client.last_try_why, runtime.heap_allocator())
	client.last_try_why = strings.clone(why, runtime.heap_allocator())
	// a short backoff, doubling (RECONNECT_BACKOFF … RECONNECT_BACKOFF_MAX): never a tight loop
	if client.retry_delay == 0 do client.retry_delay = RECONNECT_BACKOFF
	else do client.retry_delay = min(client.retry_delay * 2, RECONNECT_BACKOFF_MAX)
	client.retry_at = time.tick_add(now, client.retry_delay)
	if !client.retry_toasted {
		client.retry_toasted = true
		toast_show_sticky(RECONNECTING_TOAST)
	}
}

RECONNECT_FOR :: CORE_START_WAIT // an outage the window waits out: no attempt in it attached
RECONNECT_BACKOFF :: 250 * time.Millisecond // the wait after a failed attempt, doubled after each
RECONNECT_BACKOFF_MAX :: 4 * time.Second
RECONNECTING_TOAST :: "Reconnecting to Deckhand's background core…"
RECONNECTED_TOAST :: "Reconnected to Deckhand's background core."
RECONNECT_PAUSE :: 5 * time.Second // no tick for this long: a sleep or a stop, not an outage's time

// While the link is lost: a ui command or a terminal's input is refused, not queued or replayed
// (the core that comes back starts from a fresh state, and a stale command could land on another
// tab). note: say so in a toast (a click's Set_Focus is refused quietly). ⌘S still saves the
// buffer itself (lost_core_save, before this). True: refused.
client_lost_refuse :: proc(note := true) -> bool {
	if !client.lost || client.sock == nil || client.handing_over do return false
	if note do toast_show(LOST_NOTE, true)
	return true
}

// One reconnect attempt (client_core_reconnect; tests swap it): why it failed ("" = attached
// again), and final: no core answered on core.sock at all (the dial waited CORE_START_WAIT).
client_reconnect_try: proc() -> (why: string, final: bool) = client_core_reconnect

// The retry state of an outage starts over (a reconnect worked, Take Back, tests).
client_outage_reset :: proc() {
	client.retry_at, client.lost_at, client.retry_delay, client.retry_toasted = {}, {}, 0, false
	delete(client.last_try_why, runtime.heap_allocator())
	client.last_try_why = ""
	delete(client.lost_why, runtime.heap_allocator())
	client.lost_why = ""
}

// The link ended (client_core_lost): why, as the window's log and a give-up's alert say it. The
// first reason of an outage is kept (the later ones are its attempts').
client_core_lost_why :: proc(why: string) {
	desk_error("core_link_lost")
	wlog(why)
	if client.lost_why == "" do client.lost_why = strings.clone(why, runtime.heap_allocator())
}

// Launches a core (client_core_launch; tests swap it).
client_launch_hook: proc(run, data: string, from_tab: bool) -> string = client_core_launch

// A command or a terminal's input while the link is lost: refused, not queued (client_lost_refuse).
LOST_NOTE :: "Not connected to Deckhand's background core yet. Try again in a moment."

// The give-up's alert (tests swap it).
client_alert: proc(title, text, button: string) = proc(title, text, button: string) {platform_alert(title, text, button)}

// At most RECONNECTS_MAX reconnects in any RECONNECTS_PER window that starts at the first one. The
// budget needs no reset after a reconnect that stays up: the window restarts at the first
// attempt past RECONNECTS_PER, so a link that stayed up a minute starts its next outage afresh.
reconnect_allowed :: proc(since: ^time.Tick, count: ^int, now: time.Tick) -> bool {
	if since^ == {} || time.tick_diff(since^, now) >= RECONNECTS_PER {
		since^, count^ = now, 0
	}
	count^ += 1
	return count^ <= RECONNECTS_MAX
}

// No core to reconnect to: said once (gave_up first, so the timer's turns inside the alert's modal
// loop do nothing), then the window closes as ⌘Q closes it. Never with app_quitting: a buffer with
// unsaved changes keeps the window open (QUIT_REQUESTED), and ⌘S still saves it (ui_do).
@(private = "file")
client_core_give_up :: proc(why: string) {
	desk_error("core_reconnect_failed")
	client.gave_up = true
	if toast.sticky do toast_clear()
	lost := client.lost_why != "" ? fmt.tprintf(" (first, %s)", client.lost_why) : ""
	wlog(fmt.tprintf("cannot reconnect to the background core: %s%s", why, lost))
	if core.autotest_active do fmt.println("[autotest] core: gave up:", why)
	else {
		log_at := window_log_path() != "" ? fmt.tprintf(" What happened is in %s.", window_log_path()) : ""
		client_alert("Deckhand lost its background core", core.redact_secrets(fmt.tprintf("Deckhand can't reach its background core: %s%s. Files with unsaved changes stay open so you can save them; then quit and open Deckhand again.%s", why, lost, log_at)), "OK")
	}
	app_request_quit()
}

// The window's layout facts the core wrote into its State itself in process (separate only):
// the panes' area and the shown session's pane rects.
client_layout_facts :: proc(f: ^core.Window_Facts) {
	if client.sock == nil do return
	f.centre = {app.centre.z, app.centre.w, app.dpi}
	@(static) exe: string
	if exe == "" do exe = strings.clone(core.executable_path(), runtime.heap_allocator())
	f.exe = exe // the bundle the core's updates replace (update.odin's update_window_exe)
	cs := core.cur()
	if cs == nil do return
	panes := make([]core.Pane_Fact, len(core.visible_tree(cs).panes), context.temp_allocator)
	for p, i in core.visible_tree(cs).panes do panes[i] = {session = cs.id, pane = p.id, rect = p.rect, frame = p.frame}
	f.panes = panes
}

// Test mode's script commands over core.sock: a ui command, its result waited for up to wait.
SCRIPT_CORE_WAIT :: 10 * time.Second

// Test mode over core.sock: until the core ran everything the window sent so far and its delta
// came back: a no-op command queued behind them, whose result comes after that delta (Q9).
// Bounded (SCRIPT_CORE_WAIT).
client_barrier :: proc() {
	client_facts()
	id := client_next_id()
	text, _ := core.window_msg_internal(core.Focus_Release{}, id) // widget "": changes nothing
	client_send_raw(text)
	start := time.tick_now()
	for !(id in client.results) && !client.lost && time.tick_since(start) < SCRIPT_CORE_WAIT do client_io(20)
	if id in client.results do client_take_result(id)
	else do client.abandoned[strings.clone(id, runtime.heap_allocator())] = true
}

client_call_wait :: proc(cmd: core.Command, wait: time.Duration, as: core.Caller = {}) -> (r: core.Result, request_id: u64) {
	client_facts()
	id := client_next_id()
	client_send_raw(core.window_msg_command(cmd, id, now = true, as = as))
	start := time.tick_now()
	for !(id in client.results) && !client.lost && time.tick_since(start) < wait do client_io(20)
	if !(id in client.results) {
		if !client.lost {
			if client.abandoned == nil do client.abandoned = make(map[string]bool, runtime.heap_allocator())
			client.abandoned[strings.clone(id, runtime.heap_allocator())] = true
		}
		return core.fail("the background core did not answer in time"), 0
	}
	request_id = client.pending[id] or_else 0 // pending: the core sends its finished (window_link_finished)
	return client_take_result(id), request_id
}

// Install agy…'s run as client_live_mirror last saw it (the core's: state.live.agy)
@(private = "file")
live_agy_phase: core.Agy_Install_Phase
@(private = "file")
live_agy_step: string
// The core's config folders at the last watch_sync (state.live.watch).
@(private = "file")
live_watch: [dynamic]string
@(private = "file")
live_watch_roots_sig: u64
@(private = "file")
live_watch_roots_has: bool

@(private = "file")
live_watch_same :: proc(want: []string) -> bool {
	if len(want) != len(live_watch) do return false
	for f, i in want do if f != live_watch[i] do return false
	return true
}

@(private = "file")
watch_roots_sig :: proc() -> u64 {
	h := hash.fnv64a(transmute([]u8)string("wr"))
	mix :: proc(h: u64, s: string) -> u64 {
		x := hash.fnv64a(transmute([]u8)s, h)
		sep := [1]u8{0}
		return hash.fnv64a(sep[:], x)
	}
	mix_b :: proc(h: u64, b: bool) -> u64 {
		v := [1]u8{b ? 1 : 0}
		return hash.fnv64a(v[:], h)
	}
	for p in state.projects {
		if p.machine != 0 do continue
		h = mix(h, p.cwd)
		h = mix_b(h, p.missing)
	}
	h = mix(h, "|s")
	for s in state.open_sessions {
		if s.machine != 0 do continue
		if s.home {
			if hf := core.home_files_dir(); hf != "" do h = mix(h, hf)
			continue
		}
		h = mix(h, s.cwd)
	}
	h = mix(h, "|c")
	for c in state.files.checkouts {
		h = mix(h, c.base)
		h = mix(h, c.path)
	}
	return h
}

client_live_watch_reset :: proc() {
	client_live_watch_synced(nil)
	live_watch_roots_sig = 0
	live_watch_roots_has = false
}

// A Watch_Sync request can run between frames while pi restarts. Remember
// the folders that sync used, even if the next frame sees the old list again.
client_live_watch_synced :: proc(want: []string) {
	if live_watch_same(want) do return
	for f in live_watch do delete(f, runtime.heap_allocator())
	clear(&live_watch)
	if live_watch.allocator.procedure == nil do live_watch.allocator = runtime.heap_allocator()
	for f in want do append(&live_watch, strings.clone(f, runtime.heap_allocator()))
}

// A separate core's runtime the window follows each frame (the replica's live section): its install
// run, into this process's core.harness_run (what the setup sheet reads), and pi's config folders
// for the file watcher (watch_sync reads core.reload_watch_dirs). The run's strings are the
// replica's; nothing here frees them (the core runs it: Harness_Install). When a run ends the
// checklist looks again, as the core's own does.
client_live_mirror :: proc(at: time.Tick = {}) {
	l := state.live.harness
	h := &core.harness_run
	if h.term_id != l.term_id do h.started = time.tick_now() // the Enter grace from when this window saw it start
	was := h.status
	h.term_id, h.item, h.action, h.command, h.status, h.exit = l.term_id, l.item, l.action, l.command, l.status, l.exit
	if was == .Running && h.status != .Running do core.harness_checklist_refresh(full = true)
	// Install agy…'s run (agy_install.odin): its row shows each step; once it ends, the checklist looks again
	if a := state.live.agy; a.phase != live_agy_phase || a.step != live_agy_step {
		ended := live_agy_phase == .Running && a.phase != .Running
		live_agy_phase = a.phase
		delete(live_agy_step)
		live_agy_step = strings.clone(a.step)
		if ended do core.harness_checklist_refresh()
		else do core.settings_gen += 1
	}
	// pi's config folders the core wants watched (live.watch), plus local project/session/checkout
	// roots while any file tab is open: only sync on change or retry due
	watch_changed := !live_watch_same(state.live.watch)
	roots_sig := watch_roots_sig()
	roots_changed := false
	if !live_watch_roots_has {
		live_watch_roots_sig = roots_sig
		live_watch_roots_has = true
	} else if roots_sig != live_watch_roots_sig {
		live_watch_roots_sig = roots_sig
		if len(editors) > 0 do roots_changed = true
	}
	if watch_changed || roots_changed || watch_retry_due(at) do watch_sync(at)
}

// `deckhand --ctl` with a separate core (main.odin, before core.ctl_main): when DECKHAND_SOCKET is
// this data dir's core.sock and nothing answers there, a core is launched as the window launches
// one, and waited for (≤ 15 s). So a call from a kept session finds a core after its core went
// (a crash, an idle exit); the tokens it holds come back with the held tabs (tokens.json). Any
// other socket, and the in-process mode, are left alone: there the window is the core.
ctl_core_ensure :: proc() {
	path := os.get_env("DECKHAND_SOCKET", context.temp_allocator) // as ctl_main reads it
	if path == "" do return
	data := core.data_dir(context.temp_allocator)
	if data == "" || !separate_core_wanted(data) do return
	core.home_root = data
	run, rwhy := core.sock_runtime_dir_why(context.temp_allocator)
	if rwhy != "" || path != fmt.tprintf("%s/%s", run, core.CORE_SOCK) do return
	if fd, ok := core.sock_connect(path); ok {
		core.sock_close(fd)
		return
	}
	if why := client_core_launch(run, data, from_tab = true); why != "" {
		fmt.eprintln("deckhand --ctl: cannot start Deckhand's background core:", why)
		return
	}
	deadline := time.tick_add(time.tick_now(), CORE_START_WAIT)
	for time.tick_diff(time.tick_now(), deadline) > 0 {
		if fd, ok := core.sock_connect(path); ok && core.window_token_read(run) != "" {
			core.sock_close(fd)
			return
		} else if ok do core.sock_close(fd)
		time.sleep(50 * time.Millisecond)
	}
	fmt.eprintln("deckhand --ctl: Deckhand's background core did not start within 15 s")
}

// No core came up (a crash loop, P6): the session holder's supervisor is asked directly. When a
// previous core is installed the user may pick Use Previous Core (the holder launches it). True:
// asked for it; dial again.
client_core_offer_previous :: proc() -> bool {
	run, rwhy := core.sock_runtime_dir_why(context.temp_allocator)
	if rwhy != "" do return false
	st, ok := core.holder_supervise_ask(run, "status")
	if !ok || !st.previous || st.core do return false
	text := fmt.tprintf("Deckhand's background core keeps stopping%s. Your sessions are still running. Use the background core from before the last update?", st.crashes > 0 ? fmt.tprintf(" (%d time%s in a row)", st.crashes, st.crashes == 1 ? "" : "s") : "")
	if core.autotest_active {
		fmt.println("[autotest] core: offer previous:", text)
		return false
	}
	if !platform_ask("Deckhand's background core isn't starting", text, "Use Previous Core", "Quit") do return false
	// sticky until another build is installed: the holder and this window launch previous
	if why := core.core_use_previous_set(core.home_root); why != "" {
		wlog("Deckhand: background core: Use previous core:", why)
		return false
	}
	_, ok = core.holder_supervise_ask(run, "use_previous")
	return ok
}
