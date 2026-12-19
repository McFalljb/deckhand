package core

// The window's door over core.sock (docs/plans/background-core.md §5.3 "Window → core", §10.3
// M4-C): with a separate core (`deckhand-core serve`), the window is another process and the
// `ui` caller comes over the socket. Only a framed hello gets it, and only when every check holds,
// in this order, before the reply:
//   1. its token is run/window.token's (0600, written when the core starts: window_token_publish);
//   2. the peer read at accept (before any byte was read) is this user, and still that process;
//   3. its code has the window's designated requirement as our own signature gives it
//      (trust.peer_dr_check over WINDOW_IDS: under the self-signed identity, our certificate);
//   4. its version is not below the window floor (the newest window that attached to this core);
//   5. it does not descend from this core or its session holder (a tab's program is no window).
// Any other framed hello is refused: the framed wire is the window's only (M4-B's review).
//
// The hub (§10.4 M6-A): another machine's core, through `deckhand-core-serve connect` run here over
// its ssh, says the framed hello with "peer":"hub" and this run's window token (connect reads it
// as this user). It is a second way to `ui`, so the door is closed unless the user opened it here
// (Settings › Machines › Allow other machines to connect to this one, machines_reachable, off by
// default), and then it gets the window's checks in the same order, with the core's identifier
// (trust.CORE_IDS) in place of the window's and no window floor (the hub checks skew itself): the
// token; this user, still that process; the core's code; then it must have come in through ssh (a
// root-owned sshd or sshd-session among its ancestors: a process a tab detached has launchd's);
// not a descendant of this core or its holder; and not this core itself (the hub sends its core's
// id, `--core`: a Mac that sshes to itself). Its link is the window's (window_link.odin, `hub`
// set): the newest connection wins, and the other side is told who took it (Viewed from <machine>).
// What is left: a process of this user that can ssh here (Remote Login on, its keys) while the
// setting is on can be a hub; this user's own code is the user's trust boundary (§5.4).
// Ad hoc and self-signed builds stop accidents, not a determined process of the same user (§5.4).
//
// A framed connection leaves the line server (conn_handoff): the reader thread queues it here
// (window_arrived) and wakes the main thread, which attaches it (window_door_tick) as the
// window's link (window_link.odin). From then on the link owns it: socket_stop does not see it,
// so window_door_stop ends it at shutdown, and the transport re-reads the peer before every read
// (trust.peer_still). The window token is the core's for its whole run: nothing revokes it
// before the core exits, when the file goes.

import "base:runtime"
import "core:crypto"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import "core:unicode/utf8"

import cw "../corewire"
import "../trust"

WINDOW_TOKEN_FILE :: "window.token"

// The identifiers a window's code may have (the unit tests set the test binary's own).
when TEST_HOOKS {
	window_peer_ids: []string = trust.WINDOW_IDS
	hub_peer_ids: []string = trust.CORE_IDS
} else {
	window_peer_ids :: trust.WINDOW_IDS
	hub_peer_ids :: trust.CORE_IDS
}

@(private = "file")
Window_Arrival :: struct {
	fd:       Sock_Fd,
	leftover: []u8, // heap
	peer:     trust.Peer,
	version:  string, // heap: the window's release version ("" for a development build)
	hub:      bool, // another machine's core (its hello said "peer":"hub")
	from:     string, // heap: that machine's name (a browser's: its name)
	web:      bool, // a paired browser (web_http.odin's relay): fd is the core's end of its socketpair
	device:   string, // heap: the browser's device id
	take:     bool, // the browser's hello said "take": its user asked for the view (web_http.odin)
	hello_id: string, // heap: the browser's hello's id
}

@(private = "file")
door: struct {
	mu:         sync.Mutex,
	on:         bool, // a separate core's: framed hellos are looked at
	token:      [64]u8, // hex
	path:       string, // heap: run/window.token
	floor:      cw.Version, // the newest window version that attached (WINDOW_FLOOR_FILE keeps it across runs)
	holder_pid: i32, // the session holder's (main thread keeps it current)
	own_pid:    i32,
	core_id:    [64]u8, // hex: this run's, which a hub of this core sends (`--core`): a core is not its own hub
	hub_ok:     bool, // Settings › Machines › Allow other machines to connect (main thread keeps it current)
	hub_known:  bool, // ...from the saved settings: the loop's first turn (a hub hello waits for it, ≤ 5 s)
	hub_no_sshd: bool, // test builds: DECKHAND_HUB_WITHOUT_SSHD=1 (the --via scenes have no sshd)
	web_admin_anywhere: bool, // test builds: DECKHAND_WEB_ADMIN_ANYWHERE=1 (tests/web-smoke.py has no sshd or login)
	arrived:    [dynamic]Window_Arrival,
}

// Writes run/window.token (a fresh token, 0600, replacing one from an earlier run) and opens the
// door. Main thread, at serve's start. False: the file could not be written.
window_token_publish :: proc(run_dir: string) -> bool {
	raw: [32]u8
	crypto.rand_bytes(raw[:])
	hex := hex32(raw)
	trust.wipe(raw[:])
	path := fmt.tprintf("%s/%s", run_dir, WINDOW_TOKEN_FILE)
	tmp := fmt.tprintf("%s.new", path)
	os.remove(tmp)
	fd := posix.open(strings.clone_to_cstring(tmp, context.temp_allocator), {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return false
	ok := posix.write(fd, raw_data(hex), len(hex)) == len(hex)
	posix.close(fd)
	if !ok || posix.rename(strings.clone_to_cstring(tmp, context.temp_allocator), strings.clone_to_cstring(path, context.temp_allocator)) != 0 {
		os.remove(tmp)
		return false
	}
	crypto.rand_bytes(raw[:])
	id := hex32(raw)
	trust.wipe(raw[:])
	sync.guard(&door.mu)
	copy(door.token[:], hex)
	copy(door.core_id[:], id)
	when TEST_HOOKS do door.hub_no_sshd = hook_env(.Hub_Without_Sshd) == "1"
	when TEST_HOOKS do door.web_admin_anywhere = hook_env(.Web_Admin_Anywhere) == "1"
	delete(door.path, runtime.heap_allocator())
	door.path = strings.clone(path, runtime.heap_allocator())
	door.own_pid = i32(posix.getpid())
	door.on = true
	socket_framed_handler = window_arrived
	return true
}

// The window's side: the token a running core wrote ("" = none, or not readable as one).
window_token_read :: proc(run_dir: string, allocator := context.temp_allocator) -> string {
	path := fmt.tprintf("%s/%s", run_dir, WINDOW_TOKEN_FILE)
	st: posix.stat_t
	cp := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.lstat(cp, &st) != .OK || !posix.S_ISREG(st.st_mode) || st.st_uid != posix.getuid() do return ""
	if st.st_mode & {.IRGRP, .IWGRP, .IROTH, .IWOTH} != {} do return "" // not 0600: not one a core wrote
	b, err := fsio_read_bytes(path, {max_bytes = 4096, nofollow = true, check_uid = true, use_fsnap = false})
	if err != .None || !hex64_ok(string(b)) do return ""
	return strings.clone(string(b), allocator)
}

// The window's checks, as facts (window_hello_refusal decides; table-tested).
Window_Hello :: struct {
	token_ok:     bool, // its token is the core's window token
	same_user:    bool, // trust.peer_allowed at accept
	still:        bool, // trust.peer_still: the process checked at accept sent the hello
	code:         trust.Decision, // trust.peer_dr_check over window_peer_ids
	floor:        cw.Floor, // its version against the window floor
	holder_child: bool, // it descends from this core or its session holder
	hub:          bool, // a hub hello: the core's identifier, no window floor
	allowed:      bool, // a hub: this machine lets other machines connect (machines_reachable)
	via_sshd:     bool, // a hub: a root-owned sshd or sshd-session is among its ancestors
	self:         bool, // a hub: its core is this one
	no_window:    bool, // this OS has no window (Linux): only a hub may say a framed hello
}

// Linux (docs/plans/background-core.md §8.3): with no code signing, a window hello would be any
// same-user process's way to `ui`, past the hub's opt-in and its sshd check.
NO_WINDOW_HERE :: "this core has no window here: only a hub may connect in framed mode"

HUB_NOT_ALLOWED :: "this machine does not let other machines connect (Settings › Machines › Allow other machines to connect to this one)"

// "" = the window may attach; else why not (in the order the checks run).
window_hello_refusal :: proc(h: Window_Hello) -> string {
	if !h.hub && h.no_window do return NO_WINDOW_HERE
	if h.hub && !h.allowed do return HUB_NOT_ALLOWED // closed: nothing else is looked at
	if !h.token_ok do return "framed mode is only for Deckhand's window (with the core's window token)"
	who := h.hub ? "the hub" : "the window"
	if !h.same_user do return fmt.tprintf("%s must run as this user", who)
	if !h.still do return fmt.tprintf("%s's process changed since it connected", who)
	if h.code != .Allow do return fmt.tprintf(h.hub ? "the hub's code is not Deckhand's core (%v)" : "the window's code is not Deckhand's (%v)", h.code)
	if !h.hub && h.floor != .Allow do return "This Deckhand is older than the one last used with these sessions"
	if h.hub && !h.via_sshd do return "the hub must come in through ssh"
	if h.holder_child do return h.hub ? "a program running in a Deckhand tab can't be its hub" : "a program running in a Deckhand tab can't be its window"
	if h.hub && h.self do return "a core can't be its own hub"
	return ""
}

// A window hello's refusal (result.error) for the window's code's identifier: what a core from
// before the bundle id flip says to a dev.deckhand.app window (its WINDOW_IDS has dev.pi-desk.app
// only; every release since 0.2.0 words it so). The window may then offer to restart that core
// (main.odin core_offer_restart).
CORE_REFUSED_IDENTITY :: "the window's code is not Deckhand's (Wrong_Identity)"

core_refused_identity :: proc(err: string) -> bool {return strings.contains(err, CORE_REFUSED_IDENTITY)}

// The hello of `deckhand-core-serve web on|off|pair|list|revoke|listen` (coremain/web_cli.odin): a
// line hello with "peer":"web-admin", the window token, and op and arg. Its checks, as a window's
// minus the code check: the token (a file only this user reads); this user, still the process
// that connected; not a program in a Deckhand tab (an agent there is not the user at this
// machine); and come in over ssh (pid_from_outside: a root-owned sshd or sshd-session above it),
// since a tab's program can fork, let its parent exit and so stop being a tab's
// descendant. What it does not stop: a program that can itself ssh into this machine (a key
// without a passphrase, an agent socket) passes as the user would.
WEB_ADMIN_PEER :: "web-admin"

WEB_ADMIN_NOT_OUTSIDE :: "web: ssh into this machine and run it there (at its own screen too: ssh localhost); on a Mac, Settings › Machines › Web access"

web_admin_check :: proc(fd: Sock_Fd, at_accept: trust.Peer, token: string) -> string {
	sync.lock(&door.mu)
	on, want, holder, own, anywhere := door.on, door.token, door.holder_pid, door.own_pid, door.web_admin_anywhere
	sync.unlock(&door.mu)
	if !on || !hex64_equal(string(want[:]), token) do return "web: not this core's window token"
	if trust.peer_allowed(.Adhoc, trust.own_uid(), at_accept) != .Allow do return "web: must run as this user"
	if trust.peer_still(at_accept, trust.peer_read(fd)) != .Allow do return "web: the process changed since it connected"
	if pid_descends_from(at_accept.pid, {own, holder}) do return "web: not from a program in a Deckhand tab: run it in a terminal of your own on this machine (ssh in, or the machine's own console)"
	if !anywhere && !pid_from_outside(at_accept.pid) do return WEB_ADMIN_NOT_OUTSIDE
	return ""
}

// What a web-admin op runs (with the internal caller: the terminal is the user's yes).
web_admin_command :: proc(op, arg: string) -> (cmd: Command, err: string) {
	switch op {
	case "on":     return Set_Web_Access{on = true}, ""
	case "off":    return Set_Web_Access{on = false}, ""
	case "pair":   return Web_Pair{}, ""
	case "list":   return Web_Devices{}, ""
	case "revoke": return Web_Revoke{id = arg}, ""
	case "listen": return Set_Web_Listen{address = arg}, ""
	}
	return nil, "web: on, off, pair, list, revoke ID or listen ADDRESS"
}

// The framed hello's checks (a connection's reader thread, before the reply). at_accept and tok:
// the peer as read at accept. version: the window's, for the floor (temp allocator). core_id: a
// hub hello's `core` (its core's id).
window_hello_check :: proc(fd: Sock_Fd, at_accept: trust.Peer, tok: trust.Audit_Token, token: string, hub := false, core_id := "") -> (why, version: string) {
	// a core that connect just launched: the saved setting is read in the loop's first turn
	for i := 0; hub && i < 250; i += 1 {
		sync.lock(&door.mu)
		known := door.hub_known
		sync.unlock(&door.mu)
		if known do break
		time.sleep(20 * time.Millisecond)
	}
	sync.lock(&door.mu)
	on, want, holder, own, floor := door.on, door.token, door.holder_pid, door.own_pid, door.floor
	hub_ok, no_sshd, own_id := door.hub_ok, door.hub_no_sshd, door.core_id
	sync.unlock(&door.mu)
	h := Window_Hello{hub = hub, allowed = hub_ok, no_window = ODIN_OS == .Linux}
	if !hub && h.no_window do return window_hello_refusal(h), ""
	if hub && !hub_ok do return window_hello_refusal(h), ""
	h.token_ok = on && hex64_equal(string(want[:]), token)
	h.same_user = trust.peer_allowed(.Adhoc, trust.own_uid(), at_accept) == .Allow
	h.still = trust.peer_still(at_accept, trust.peer_read(fd)) == .Allow
	h.code = .No_Code
	if h.token_ok && h.same_user && h.still {
		d, got := trust.peer_dr_check(tok, hub ? hub_peer_ids : window_peer_ids)
		h.code, version = d, got.version
	}
	if hub do version = "" // a core's version: not the window floor's
	h.floor = hub ? .Allow : cw.window_floor_check(floor, version)
	h.holder_child = pid_descends_from(at_accept.pid, {own, holder})
	if hub {
		h.via_sshd = no_sshd || pid_via_sshd(at_accept.pid)
		h.self = core_id != "" && hex64_equal(string(own_id[:]), core_id)
	}
	return window_hello_refusal(h), version
}

// A hub hello's machine name as the window shows it (Viewed from <machine>): printable (text_ok),
// at most 64 bytes, else "another machine" (temp allocator).
hub_from_name :: proc(from: string) -> string {
	if from == "" || len(from) > 64 || !text_ok(from) do return "another machine"
	return strings.clone(from, context.temp_allocator)
}

// Text from another machine is shown only when every rune is printable: valid UTF-8, no C0 or
// C1 control, DEL, line or paragraph separator, BOM, or bidi control (which could reorder what
// the user reads).
text_rune_ok :: proc(r: rune) -> bool {
	switch r {
	case utf8.RUNE_ERROR, 0x00 ..< 0x20, 0x7f ..= 0x9f: return false
	case 0x061c, 0x200e, 0x200f, 0x202a ..= 0x202e, 0x2066 ..= 0x2069: return false // bidi
	case 0x2028, 0x2029, 0xfeff: return false
	}
	return true
}

text_ok :: proc(s: string) -> bool {
	for r in s do if !text_rune_ok(r) do return false
	return true
}

// s with every rune text_ok refuses as '?', cut at a rune's edge to at most max bytes (temp
// allocator): another machine's version, error and name as State carries them.
text_clean :: proc(s: string, max: int) -> string {
	b := strings.builder_make(context.temp_allocator)
	for r in s {
		w := text_rune_ok(r) ? utf8.rune_size(r) : 1
		if strings.builder_len(b) + w > max do break
		if text_rune_ok(r) do strings.write_rune(&b, r)
		else do strings.write_byte(&b, '?')
	}
	return strings.to_string(b)
}

// A process's parent, effective uid and executable's name (0, 0, "": gone or not readable).
Proc_Look :: #type proc(pid: i32) -> (parent: i32, uid: u32, name: string)

// Whether a root-owned sshd or sshd-session is among pid's ancestors (itself excluded), within
// 64 steps: the peer came in through ssh. Only root makes a root-owned process, so a same-user
// process can't fake one; one a tab detached (nohup, setsid, launchctl) is launchd's.
pid_via_sshd :: proc(pid: i32, look: Proc_Look = proc_look) -> bool {
	return pid_root_ancestor(pid, {"sshd", "sshd-session"}, look)
}

// Whether pid came into this machine from outside: a root-owned sshd or sshd-session among its
// ancestors (as the hub's). Not login: macOS's `/usr/bin/login -f $USER` is setuid root and asks
// the same user for no password, so a tab's detached program could start one above itself.
pid_from_outside :: proc(pid: i32, look: Proc_Look = proc_look) -> bool {
	return pid_via_sshd(pid, look)
}

@(private = "file")
pid_root_ancestor :: proc(pid: i32, names: []string, look: Proc_Look) -> bool {
	p := pid
	for _ in 0 ..< 64 {
		if p <= 1 do return false
		parent, _, _ := look(p)
		if parent <= 1 || parent == p do return false
		_, uid, name := look(parent)
		if uid == 0 do for n in names do if name == n do return true
		p = parent
	}
	return false
}

// Whether pid's ancestors (itself included) hold one of these pids (0s skipped). At most 64 steps.
pid_descends_from :: proc(pid: i32, of: []i32) -> bool {
	p := pid
	for _ in 0 ..< 64 {
		if p <= 1 do return false
		for o in of do if o > 0 && p == o do return true
		p = pid_parent(p)
	}
	return false
}

// socket_framed_handler: a window passed its hello (a reader thread). It waits for the main thread.
@(private = "file")
window_arrived :: proc(fd: Sock_Fd, caller: Caller, leftover: []u8, peer: trust.Peer, version: string, hub: bool, from: string) {
	heap := runtime.heap_allocator()
	a := Window_Arrival{fd = fd, leftover = make([]u8, len(leftover), heap), peer = peer, version = strings.clone(version, heap), hub = hub, from = strings.clone(from, heap)}
	copy(a.leftover, leftover)
	sync.lock(&door.mu)
	if !door.on {
		sync.unlock(&door.mu)
		sock_close(fd)
		delete(a.leftover, heap)
		delete(a.version, heap)
		delete(a.from, heap)
		return
	}
	if door.arrived == nil do door.arrived = make([dynamic]Window_Arrival, heap)
	append(&door.arrived, a)
	sync.unlock(&door.mu)
	if platform.wake != nil do platform.wake()
}

// A paired browser's WebSocket is up (web_http.odin's relay thread): fd, the core's end of its
// socketpair, waits for the main thread as a window's does. Closed if the door is shut.
web_arrived :: proc(fd: Sock_Fd, device, name: string, take := false, hello_id := "") {
	heap := runtime.heap_allocator()
	sync.lock(&door.mu)
	if !door.on {
		sync.unlock(&door.mu)
		sock_close(fd)
		return
	}
	if door.arrived == nil do door.arrived = make([dynamic]Window_Arrival, heap)
	append(&door.arrived, Window_Arrival{fd = fd, web = true, from = strings.clone(name, heap), device = strings.clone(device, heap), take = take, hello_id = strings.clone(hello_id, heap)})
	sync.unlock(&door.mu)
	if platform.wake != nil do platform.wake()
}

// Main thread, each turn of the core loop: windows that said their hello attach (the newest one
// stays), and the door learns the holder's pid.
window_door_tick :: proc() {
	link_linger_tick() // links let go for a newer one close once their peer read the last word
	sync.lock(&hc.mu)
	holder := hc.pid
	sync.unlock(&hc.mu)
	sync.lock(&door.mu)
	door.holder_pid = holder
	door.hub_ok, door.hub_known = state.settings.machines_reachable, true // Settings › Machines › Allow other machines to connect
	if len(door.arrived) == 0 {
		sync.unlock(&door.mu)
		return
	}
	got := door.arrived
	door.arrived = nil
	sync.unlock(&door.mu)
	heap := runtime.heap_allocator()
	now := time.to_unix_seconds(time.now())
	// the newest one attaches, except that a browser's own connect (no "take") never beats a window
	// in the same batch (core_attach_window_sock's rule, for arrivals in one turn): the winner goes
	// first, so a browser that lost to a window is told the window has the view (View here)
	win := len(got) - 1
	for a in got do if !a.hub && !a.web {
		for i := len(got) - 1; i >= 0; i -= 1 do if !got[i].web || got[i].take {win = i; break}
		break
	}
	order := make([dynamic]int, 0, len(got), context.temp_allocator)
	append(&order, win)
	for i in 0 ..< len(got) do if i != win do append(&order, i)
	for i in order {
		a := got[i]
		// a browser checked on its connection's thread: revoked or expired since, it is not attached.
		// Checked and attached as one step (web_device_hold): an unpair waits, then kicks it.
		live := true
		if a.web do live = web_device_hold(a.device, now)
		attached := live && i == win && core_attach_window_sock(a.fd, a.leftover, a.peer, a.hub, a.from, a.web, a.device, a.take, a.hello_id)
		if live && !attached && a.web && !a.take && i != win && window_link_is_window() do web_viewing_elsewhere(a.fd, a.hello_id, a.from)
		if a.web do web_device_release()
		if attached {
			if a.web do rescan_when_active() // a browser shows sessions started outside Deckhand too (commands.odin)
			if !a.hub && !a.web { // a window's version raises the floor; a hub's is a core's, a browser has none
				sync.lock(&door.mu)
				was := door.floor
				door.floor = cw.window_floor_raise(door.floor, a.version)
				now := door.floor
				sync.unlock(&door.mu)
				if now != was do window_floor_save(now)
			}
		} else do sock_close(a.fd)
		delete(a.leftover, heap)
		delete(a.version, heap)
		delete(a.from, heap)
		delete(a.device, heap)
		delete(a.hello_id, heap)
	}
	delete(got)
}

// The window floor on disk (P5), so a core that exits (idle, a crash, a handover) and starts again
// keeps it: <data>/window-floor, one "X.Y.Z" line. None, or not a version: no floor yet.
WINDOW_FLOOR_FILE :: "window-floor"

// Main thread, at serve's start (home_root set).
window_floor_load :: proc() {
	if home_root == "" do return
	b, err := fsio_read_bytes(fmt.tprintf("%s/%s", home_root, WINDOW_FLOOR_FILE), {max_bytes = 4096, use_fsnap = false})
	if err != .None do return
	v, ok := cw.version_parse(strings.trim_space(string(b)))
	if !ok do return
	sync.guard(&door.mu)
	door.floor = v
}

// The floor changed: written through a temp file and a rename (a crash leaves the old one).
window_floor_save :: proc(v: cw.Version) {
	if home_root == "" do return
	path := fmt.tprintf("%s/%s", home_root, WINDOW_FLOOR_FILE)
	tmp := fmt.tprintf("%s.new", path)
	text := fmt.tprintf("%d.%d.%d\n", v.major, v.minor, v.patch)
	if os.write_entire_file(tmp, transmute([]u8)text) != nil || os.rename(tmp, path) != nil {
		log_ln("Deckhand: the window floor could not be saved in", path)
		os.remove(tmp)
	}
}

// The core stops: no more windows; the attached one and any waiting are let go, and the token file
// goes. Main thread.
window_door_stop :: proc() {
	sync.lock(&door.mu)
	door.on = false
	got := door.arrived
	door.arrived = nil
	if door.path != "" do os.remove(door.path)
	sync.unlock(&door.mu)
	for a in got {
		sock_close(a.fd)
		delete(a.leftover, runtime.heap_allocator())
		delete(a.version, runtime.heap_allocator())
		delete(a.from, runtime.heap_allocator())
		delete(a.device, runtime.heap_allocator())
		delete(a.hello_id, runtime.heap_allocator())
	}
	delete(got)
	if window_link_is_sock() do core_detach_window()
	link_linger_tick(all = true)
}

// ---- the window's side: the core it dials ----

// The identifiers a separate core's code may have (the unit tests' fake core sets its own).
when TEST_HOOKS {
	core_peer_ids: []string = trust.CORE_IDS
} else {
	core_peer_ids :: trust.CORE_IDS
}

// The window checks the core before it sends a byte (§5.3 B4): the peer of fd, read now, is this
// user and its code has the core's designated requirement (Deckhand Core.app's). "" = it may be
// talked to; peer: what transport reads compare with (trust.peer_still).
core_peer_check :: proc(fd: Sock_Fd) -> (peer: trust.Peer, why: string) {
	p, tok := trust.peer_read_token(fd)
	if d := trust.peer_allowed(.Adhoc, trust.own_uid(), p); d != .Allow do return p, fmt.tprintf("the process on core.sock is not ours (%v)", d)
	if d, got := trust.peer_dr_check(tok, core_peer_ids); d != .Allow {
		return p, fmt.tprintf("the process on core.sock is not Deckhand's core: its code: %v (identifier %q, status %d)", d, got.identifier, got.status)
	}
	return p, ""
}

// The process on fd is still the one core_peer_check found (connect's relay, src/coremain).
core_peer_still :: proc(fd: Sock_Fd, peer: trust.Peer) -> bool {
	return trust.peer_still(peer, trust.peer_read(fd)) == .Allow
}

// What the window says when a core's hello reply shows skew (§7.5; M4-E adds the handovers).
// "" = it works.
core_skew_message :: proc(s: cw.Skew) -> string {
	switch s {
	case .Ok, .Core_Older: return ""
	case .Core_Below_Min: return "Deckhand's background core is out of date: Quit Deckhand and Stop All Sessions, then open Deckhand again"
	case .Core_Newer_Generation: return "Update Deckhand: its background core is newer than this app"
	case .Core_Older_Generation: return "Deckhand's background core is older than this app: Quit Deckhand and Stop All Sessions, then open Deckhand again"
	}
	return ""
}

// This run's core id (hex), which this core's hub links send (`--core`, machines.odin).
window_door_core_id :: proc() -> string {
	sync.guard(&door.mu)
	return strings.clone(string(door.core_id[:]), context.temp_allocator)
}

when TEST_HOOKS {
	// Tests: the hub door's setting, and the sshd check off (as DECKHAND_HUB_WITHOUT_SSHD).
	window_door_hub_for_test :: proc(allowed, without_sshd: bool) {
		sync.guard(&door.mu)
		door.hub_ok, door.hub_no_sshd, door.hub_known = allowed, without_sshd, true
	}
}

when TEST_HOOKS {
	// Tests: web_admin_check's from-outside check off (as DECKHAND_WEB_ADMIN_ANYWHERE).
	window_door_web_admin_anywhere_for_test :: proc(on: bool) {
		sync.guard(&door.mu)
		door.web_admin_anywhere = on
	}
}

// Tests: the pids a window must not descend from (the test's client is its own process).
window_door_pids_for_test :: proc(own, holder: i32) {
	sync.guard(&door.mu)
	door.own_pid, door.holder_pid = own, holder
}

when TEST_HOOKS {
	// Tests: the door opened or shut (window_token_publish's), and a window's arrival as its
	// hello's reader would leave it (window_arrived) for window_door_tick.
	window_door_on_for_test :: proc(on: bool) {
		sync.guard(&door.mu)
		door.on = on
	}
	window_arrived_for_test :: proc(fd: Sock_Fd, peer: trust.Peer) {
		window_arrived(fd, {}, nil, peer, "", false, "")
	}
}
