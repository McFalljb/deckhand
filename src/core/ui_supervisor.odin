package core

// The headless UI host's supervisor (docs/programmable-ide/W01-ARCHITECTURE.md DR-07, §3.4,
// §4.1): while a browser is subscribed to the UI tree the core runs `deckhand-ui-host` (beside
// deckhand-mod-host: Deckhand Core.app/Contents/MacOS/ on macOS, the Linux tarball's folder),
// which composes the bundled ui/ package with the same src/uilua code as the window's local VM.
// The core never links Lua (scripts/check-core-boundary.sh): it speaks JSON lines to the host.
//
// - Started with posix_spawn under fork_lock (pty.odin; never a plain fork, #78), its pipes
//   close-on-exec from birth, so no concurrent spawn inherits them. Config over fd 3 (an
//   unlinked 0600 file: mod_create_mem_file_fd): the package's bytes as the core read them
//   (O_NOFOLLOW | O_NONBLOCK, fstat on the opened fd, each file and the whole size-capped), so
//   the host never reads a source from disk: the bundled ui/, the user's <data_dir>/ui overrides
//   and components (trust user) and each approved running mod's approved ui/ bytes
//   (mods_running_ui; trust mod: never an unapproved or drifted mod's), with the user's pins
//   (<data_dir>/ui/winners.json, which the window's bridge saves). When that package or the pins
//   move (checked every UI_HOST_PACKAGE_CHECK) the host is restarted on the new one. A keepalive pipe on fd 4: the host exits when the
//   core goes. Its stdin is a socket written with SIGPIPE off (F_SETNOSIGPIPE on macOS,
//   MSG_NOSIGNAL on Linux): a host that died is a write error, never a signal that kills an
//   in-process core (the window's).
// - In (stdin): view.full once, then view.delta with the deck.view selectors that changed
//   (ui_view.odin, a browser's scope), config.theme when the user's look or appearance
//   changes, and the browser's ui.subscribe / ui.event / ui.ack / ui.unsubscribe (channel 0
//   JSON, additive: window_link.odin relays them here), each with "client" set to the link's.
//   A link that went is a ui.unsubscribe for its client.
// - Out (stdout): "<client>\t<message>" lines; ui.full / ui.patch / ui.reset go to that client's
//   link verbatim. Every way the host goes (it died, it stopped reading, a write failed, a line
//   over UI_HOST_LINE_MAX, an idle stop) tells a subscribed browser ui.reset{why} first.
// - Stopping never blocks the tick: SIGTERM, then the tick reaps it (WNOHANG), with SIGKILL
//   after UI_HOST_KILL_GRACE: no zombie.
// - It stops UI_HOST_IDLE_STOP after the last subscriber went (no idle work).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:mem"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"
import "../uiir"

FEATURE_UI_TREE :: "ui_tree_v1"
UI_HOST_IDLE_STOP :: 60 * time.Second
UI_HOST_KILL_GRACE :: 2 * time.Second // SIGTERM to SIGKILL
when TEST_HOOKS {
	ui_host_kill_grace := UI_HOST_KILL_GRACE // a test's shorter grace (ui_supervisor_test.odin); release: the constant
}
UI_HOST_FILE_MAX :: 256 * 1024
UI_HOST_PACKAGE_MAX :: 8 * 1024 * 1024
UI_HOST_LINE_MAX :: 8 * 1024 * 1024
UI_HOST_WRITE_MAX :: 16 * 1024 * 1024 // queued for the host: past this it is stuck, and stopped
UI_HOST_CONFIG_FD :: 3 // the host's fds (its argv says so)
UI_HOST_KEEPALIVE_FD :: 4

// A host told to stop and not reaped yet.
Ui_Stopping :: struct {
	pid:    i32,
	since:  time.Tick,
	killed: bool,
}

Ui_Event_Origin :: struct {
	serial:   u64,
	provider: string, // owned: the node may leave the tree before the answer arrives
	trust:    uiir.Trust,
	feedback: string, // command name (literal) whose draft is waiting for this press
	save_serial: u64, // only from the bundled button preset, never ui.event args
}

Ui_Supervisor :: struct {
	using shared: View_Shared, // the per-client view state this host shares with view.subscribe (view_stream.odin)
	views:        Ui_View_Cache,
	library:      Ui_Library,
	pid:          i32,
	stdin_fd:     posix.FD, // ours to write (the host's stdin: a socket)
	stdout_fd:    posix.FD, // ours to read
	keepalive_fd: posix.FD,
	rbuf:         [dynamic]u8,
	wbuf:         [dynamic]u8,
	sent:         map[string]u64, // selector -> the hash the host has
	sent_version: u64,
	sent_centre: Pane_Centre,
	sent_cp_rev:   u64, // ui_control_plane_rev when the host last got the views
	sent_ledger:   u64, // ledger_generation() of the Ship's Log the host last got
	sent_look:    string, // the look and appearance the host has (sent_look: a literal or owned)
	sent_light:   bool,
	subscribers:  map[string]bool, // client ids
	compact_subscribers: map[string]bool, // compact-profile client ids (compact home renders Unified Inbox)
	last_sub:     time.Tick, // when the last subscriber left (or the host started)
	stopping:     [dynamic]Ui_Stopping,
	bin_override: string, // tests
	dir_override: string, // tests: the ui/ folder
	data_override: string, // tests: the data folder (<data>/ui overrides, components, winners.json)
	cfg_hash:     u64, // the config the running host started with (its package, pins, look)
	cfg_at:       time.Tick, // when the package was last compared with the files
	cfg_stamp:    u64, // ui_supervisor_stamp when the package was last read (cheap: stat only)
	package_reads: int, // the package read again by the check (its stamp moved)
	package_restarts: int,
	starts:       int,
	stops:        int,
	resets:       int,
	last_reset:   string, // the last ui.reset's why (a literal)
	relayed:      int,
	tree:         uiir.Tree, // the single live web link's last relayed tree
	ticket:       json.Integer,
	owner:        u64, // paired device; ticket authority is still the individual link
	events:       map[json.Integer]Ui_Event_Origin,
	effects_refused: int,
}

ui_sup := Ui_Supervisor {
	stdin_fd     = -1,
	stdout_fd    = -1,
	keepalive_fd = -1,
}

ui_supervisor_running :: proc() -> bool {return ui_sup.pid > 0}

// File descriptors for serve_loop's poll(2): wake immediately when deckhand-ui-host
// has output to relay (or when queued writes can drain), instead of waiting for the
// 50–500 ms core timer.
ui_supervisor_poll_fds :: proc(out: []posix.pollfd) -> (n: int) {
	if !ui_supervisor_running() do return 0
	if ui_sup.stdout_fd >= 0 && n < len(out) {
		out[n] = {fd = ui_sup.stdout_fd, events = {.IN}}
		n += 1
	}
	if ui_sup.stdin_fd >= 0 && len(ui_sup.wbuf) > 0 && n < len(out) {
		out[n] = {fd = ui_sup.stdin_fd, events = {.OUT}}
		n += 1
	}
	return
}

// Fast-path flush after window_link_io() handled a browser command: push any new
// view.delta to deckhand-ui-host immediately before serve_loop sleeps in poll(2).
ui_supervisor_after_link_io :: proc() {
	if !ui_supervisor_running() do return
	if len(ui_sup.subscribers) > 0 && ui_sup.owner == viewport_live do ui_supervisor_views()
	ui_supervisor_flush()
	ui_supervisor_read()
}

// The link's client id ("w<serial>": a new link is a new client).
ui_supervisor_client_id :: proc() -> string {return fmt.tprintf("w%d", window_link_serial())}

// A browser's ui.* message (window_link.odin): relayed to the host, which starts on the first
// ui.subscribe. obj is the parsed message; type its type.
ui_supervisor_client_message :: proc(obj: json.Object, type: string) {
	client := ui_supervisor_client_id()
	switch type {
	case "ui.subscribe":
		if ui_sup.owner != 0 && ui_sup.owner != viewport_live {
			ui_supervisor_stop()
		}
		ui_sup.owner = viewport_live
		if !ui_supervisor_running() {
			if err := ui_supervisor_start(); err != "" {
				log_ln("Deckhand: the UI host did not start:", err)
				window_link_send(`{"v":1,"type":"ui.reset","why":"host_unavailable"}`)
				return
			}
		}
		if client not_in ui_sup.subscribers {
			ui_supervisor_clear_events()
			ui_sup.subscribers[strings.clone(client)] = true
		}
		profile, _ := obj["profile"].(json.String)
		if profile == "compact" {
			if client not_in ui_sup.compact_subscribers {
				ui_sup.compact_subscribers[strings.clone(client)] = true
				ui_sup.sent_version = ~state.version
			}
		} else if ck, had := delete_key(&ui_sup.compact_subscribers, client); had {
			delete(ck)
		}
	case "ui.unsubscribe":
		if client not_in ui_sup.subscribers do return
		ui_supervisor_clear_events()
		k, _ := delete_key(&ui_sup.subscribers, client)
		delete(k)
		if ck, had := delete_key(&ui_sup.compact_subscribers, client); had do delete(ck)
		if len(ui_sup.subscribers) == 0 do ui_sup.last_sub = time.tick_now()
	case "ui.event", "ui.ack":
		if client not_in ui_sup.subscribers do return
	case:
		return
	}
	if !ui_supervisor_running() do return
	ui_supervisor_views() // the host composes against the State this message saw
	m := make(json.Object, len(obj) + 1, context.temp_allocator)
	for k, v in obj do m[k] = v
	m["client"] = json.String(client)
	origin: Ui_Event_Origin
	if type == "ui.event" {
		origin = ui_supervisor_origin(obj)
		// A second click can arrive after the control disappeared or became disabled.
		if origin.provider == "" do return
		// Keep a sliding window: a missed reply must not wedge all later presses.
		ui_sup.ticket += 1
		expired := ui_sup.ticket - 256
		if old, pending := ui_sup.events[expired]; pending {
			delete(old.provider)
			delete_key(&ui_sup.events, expired)
		}
		m["ticket"] = ui_sup.ticket
	}
	text, err := json.marshal(m, {}, context.temp_allocator)
	if err != nil do return
	if type == "ui.event" && ui_supervisor_running() {
		origin.provider = strings.clone(origin.provider)
		ui_sup.events[ui_sup.ticket] = origin
	}
	ui_supervisor_write(string(text)) // nothing, if that stopped it
}

// Each core tick: stopped hosts reaped; what changed in deck.view and the look to the host, the
// host's lines to their clients, a host that died reaped (its browser told to subscribe again),
// an idle host stopped.
ui_supervisor_tick :: proc() {
	view_stream_tick() // a view.subscribe client's deltas, with or without this host (view_stream.odin)
	ui_supervisor_reap()
	if !ui_supervisor_running() {
		if ui_library_poll(&ui_sup.library) || ui_sup.library.worker == nil do ui_library_free(&ui_sup.library)
		return
	}
	ui_supervisor_link_check()
	st: i32
	if r := posix.waitpid(posix.pid_t(ui_sup.pid), &st, {.NOHANG}); r == posix.pid_t(ui_sup.pid) {
		ui_supervisor_reset("host_restart")
		ui_sup.pid = 0
		ui_supervisor_close()
		ui_supervisor_cp_free()
		return
	}
	if len(ui_sup.subscribers) == 0 && time.tick_since(ui_sup.last_sub) > UI_HOST_IDLE_STOP {
		ui_supervisor_stop()
		return
	}
	if ui_supervisor_package_moved() {
		// the user's files, a pin or the approved mods changed: a host on the new package (the
		// browser subscribes again: ui.reset)
		ui_sup.package_restarts += 1
		ui_supervisor_stop("ui_changed")
		return
	}
	ui_find_step(time.tick_now())
	// A parked VM must never be fed the next viewer’s filters.
	if len(ui_sup.subscribers) > 0 && ui_sup.owner == viewport_live {
		ui_web_copy_step()
		if cmd, due := files_filter_take(&ui_sup.filter_timer); due && window_link_web() && ui_supervisor_client_id() in ui_sup.subscribers {
			link_web_effect(command_wire_json(cmd), false)
			viewer.explorer_page = 0
		}
		if viewer.search.root != "" && viewer.search.next >= 0 && state.focus_widget == "project_search" && ui_search_step(&viewer.search, ui_web_files_root(), web = true) {
			ui_sup.sent_version = ~state.version
		}
		ui_supervisor_views()
		if ui_sup.filter_timer.submit_root != 0 && window_link_web() && ui_supervisor_client_id() in ui_sup.subscribers {
			root := ui_web_files_root()
			if path := files_filter_first(&ui_sup.filter_timer, root, web = true); path != "" {
				handle := fmt.tprintf("%s%s", ui_web_root_id(root), path[len(root):])
				if ui_web_file_path(root, handle) == path do link_web_effect(command_wire_json(Show_File{path = path}), false)
			}
		}
	}
	ui_supervisor_theme()
	ui_supervisor_flush()
	ui_supervisor_read()
	ui_supervisor_chat_tick()
}

UI_HOST_PACKAGE_CHECK :: 2 * time.Second

// Every UI_HOST_PACKAGE_CHECK: has the package the host would start with now (the user's
// overrides, the pins, a mod approved, revoked or drifted) moved from the running host's? The
// look is not compared (config.theme carries it).
// The cheap stamp goes first (ui_supervisor_stamp: stat only, no read or hash of a file): the
// package is read again only when it moved. A package that no longer builds (the bundled folder
// gone, a read error) fails closed: the host stops (it may hold a mod revoked since).
ui_supervisor_package_moved :: proc(now := time.Tick{}) -> bool {
	if !ui_supervisor_running() do return false
	now := now
	if now == {} do now = time.tick_now()
	if time.tick_diff(ui_sup.cfg_at, now) < UI_HOST_PACKAGE_CHECK do return false
	ui_sup.cfg_at = now
	stamp := ui_supervisor_stamp()
	if stamp == ui_sup.cfg_stamp do return false
	ui_sup.package_reads += 1
	_, key, err := ui_supervisor_config()
	if err != "" {
		log_ln("Deckhand: the UI host's package does not build:", err, "(stopped)")
		ui_supervisor_stop("ui_changed")
		return true
	}
	ui_sup.cfg_stamp = stamp
	return key != ui_sup.cfg_hash
}

// Mixes a string into an FNV-1a stamp with a 0xff separator.
@(private = "file")
ui_stamp_mix :: proc(h: ^u64, s: string) {
	for i in 0 ..< len(s) do h^ = (h^ ~ u64(s[i])) * 0x100000001b3
	h^ = (h^ ~ 0xff) * 0x100000001b3
}

// Mixes lstat metadata (mode, size, mtime, ctime, inode) into h; true when path is a directory.
// Including st_ctim catches same-size, same-second in-place rewrites on coarse-mtime filesystems.
@(private = "file")
ui_stamp_stat :: proc(h: ^u64, path: string) -> (dir: bool) {
	st: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(path, context.temp_allocator), &st) != .OK {
		ui_stamp_mix(h, "-")
		return false
	}
	ui_stamp_mix(h, fmt.tprintf("%v:%v:%v:%v:%v:%v:%v", st.st_mode, i64(st.st_size), i64(st.st_mtim.tv_sec), i64(st.st_mtim.tv_nsec), i64(st.st_ctim.tv_sec), i64(st.st_ctim.tv_nsec), u64(st.st_ino)))
	return posix.S_ISDIR(st.st_mode) // lstat: a link is never a folder here
}

// Walks dir up to MOD_UI_DEPTH_MAX + 1, mixing sorted entry names and lstat metadata into h.
ui_stamp_walk :: proc(h: ^u64, dir: string, depth: int) {
	if depth > MOD_UI_DEPTH_MAX + 1 do return
	fd := posix.open(strings.clone_to_cstring(dir, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 {
		ui_stamp_mix(h, "-")
		return
	}
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return
	}
	defer posix.closedir(d)
	names := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		name := strings.clone(string(cstring(raw_data(e.d_name[:]))), context.temp_allocator)
		if name != "." && name != ".." do append(&names, name)
	}
	slice.sort(names[:])
	for name in names {
		child := fmt.tprintf("%s/%s", dir, name)
		ui_stamp_mix(h, name)
		if ui_stamp_stat(h, child) do ui_stamp_walk(h, child, depth + 1)
	}
}

// Stat-only stamp of the bundled ui/ folder and <data_dir>/ui/{overrides,components,winners.json}:
// each entry's name, mode, size, mtime, ctime and inode (lstat, no file reads or hashing).
// Shared by ui_supervisor_stamp and the window bridge's ui_bridge_watch.
ui_package_dir_stamp :: proc(root, data: string) -> u64 {
	h := u64(0xcbf29ce484222325)
	ui_stamp_mix(&h, root)
	ui_stamp_mix(&h, data)
	if root != "" do ui_stamp_walk(&h, root, 0)
	if data != "" {
		d := strings.trim_right(data, "/")
		for sub in ([]string{"overrides", "components"}) {
			ui_stamp_stat(&h, fmt.tprintf("%s/ui/%s", d, sub))
			ui_stamp_walk(&h, fmt.tprintf("%s/ui/%s", d, sub), 1)
		}
		ui_stamp_stat(&h, fmt.tprintf("%s/ui/winners.json", d))
	}
	return h
}

// What the package is built from, by stat only: each bundled and user .lua file's name, size and
// change time (no link followed), winners.json's, and each mod's approval state (approved hash,
// runs, drift) with its folder's files' stats. Moves whenever ui_supervisor_config could.
ui_supervisor_stamp :: proc() -> u64 {
	root := ui_host_ui_dir_find()
	data := ui_sup.data_override != "" ? ui_sup.data_override : home_root
	h := ui_package_dir_stamp(root, data)
	if mod_host.init {
		ids := make([dynamic]string, context.temp_allocator)
		for id in mod_host.mods do append(&ids, id)
		slice.sort(ids[:])
		mods := mod_mods_dir(context.temp_allocator)
		for id in ids {
			r := mod_host.mods[id]
			runs := mod_should_run(r) && !r.drift
			ui_stamp_mix(&h, id)
			ui_stamp_mix(&h, runs ? r.approved.hash : "-")
			if runs && mods != "" do ui_stamp_walk(&h, fmt.tprintf("%s/%s", mods, id), 0)
		}
	}
	return h
}

// A browser that went (another link now, or none) is no subscriber: the host is told, so its
// client (and the profile it kept active) goes too.
ui_supervisor_link_check :: proc() {
	if len(ui_sup.subscribers) == 0 do return
	current := window_link_web() ? ui_supervisor_client_id() : ""
	gone := make([dynamic]string, context.temp_allocator)
	for k in ui_sup.subscribers do if k != current do append(&gone, k)
	if len(gone) == 0 do return
	for k in gone {
		delete_key(&ui_sup.subscribers, k)
		if ck, had := delete_key(&ui_sup.compact_subscribers, k); had do delete(ck)
	}
	if len(ui_sup.subscribers) == 0 {
		ui_supervisor_clear_events()
		ui_sup.last_sub = time.tick_now()
	}
	for k in gone {
		b := strings.builder_make(context.temp_allocator)
		strings.write_string(&b, `{"type":"ui.unsubscribe","client":`)
		json_quote(&b, k)
		strings.write_byte(&b, '}')
		ui_supervisor_write(strings.to_string(b))
		delete(k)
	}
}

// Tells the subscribed browser ui.reset{why} (it subscribes again) and drops the subscribers.
@(private = "file")
ui_supervisor_reset :: proc(why: string) {
	if len(ui_sup.subscribers) == 0 do return
	ui_sup.resets += 1
	ui_sup.last_reset = why
	if window_link_web() && ui_supervisor_client_id() in ui_sup.subscribers {
		window_link_send(fmt.tprintf(`{{"v":1,"type":"ui.reset","why":"%s"}}`, why))
	}
	for k in ui_sup.subscribers do delete(k)
	clear(&ui_sup.subscribers)
	for k in ui_sup.compact_subscribers do delete(k)
	clear(&ui_sup.compact_subscribers)
}

// The host's look: the user's theme ("deckhand.<theme>"), and light or dark.
@(private = "file")
ui_supervisor_look :: proc() -> (look: string, light: bool) {
	return fmt.tprintf("deckhand.%s", enum_wire_name(state.settings.theme)), theme_is_light()
}

// config.theme when the look or the appearance changed since the host had them.
ui_supervisor_theme :: proc() {
	if !ui_supervisor_running() do return
	look, light := ui_supervisor_look()
	if look == ui_sup.sent_look && light == ui_sup.sent_light do return
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"type":"config.theme","look":`)
	json_quote(&b, look)
	fmt.sbprintf(&b, `,"light":%v}}`, light)
	ui_supervisor_set_look(look, light)
	ui_supervisor_write(strings.to_string(b))
}

@(private = "file")
ui_supervisor_set_look :: proc(look: string, light: bool) {
	delete(ui_sup.sent_look)
	ui_sup.sent_look, ui_sup.sent_light = strings.clone(look), light
}

// The most of a diff a Lua host's view holds: ui.diff's text is one string of its tree (uiir).
UI_LUA_DIFF_MAX :: uiir.MAX_TEXT - 512

// view.full (first) or view.delta: the selectors whose JSON changed since the host had them.
@(private = "file")
ui_supervisor_views :: proc() {
	frame_io_scope("the core's tick") // never the disk (#635; frame_io.odin)
	if state.layout.left_tab == .Files && (state.files.filter != "" || viewer.files.filter.query != "") && files_filter_step(&viewer.files, ui_web_files_root(), state.files.filter) {
		ui_sup.sent_version = ~state.version
	}
	if ui_library_poll(&ui_sup.library) do state.version += 1
	if ui_sup.sent_version == state.version && ui_sup.sent_centre == pane_centre && ui_sup.sent_cp_rev == ui_control_plane_rev && ui_sup.sent_ledger == ledger_generation() && len(ui_sup.sent) > 0 && !ui_cp_snapshot_due() do return
	scope := Ui_View_Scope{cache = &ui_sup.views, web = true, profile = "desktop", platform = "web", library = &ui_sup.library}
	view := ui_supervisor_cp()^
	frame_io_part("library, worktrees, changes")
	view_compose_web(&view, &ui_sup.library) // the same browser composition as a web view stream's
	cp := &view
	full := len(ui_sup.sent) == 0
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"%s","rev":%d,"views":{{`, full ? "view.full" : "view.delta", state.version)
	n := 0
	for i in 0 ..= len(UI_VIEW_SELECTORS) {
		sel, text, hash := "queued_answers", "", u64(0)
		if i == len(UI_VIEW_SELECTORS) {
			answers := strings.builder_make(context.temp_allocator)
			ui_queued_answers(&answers, &state, false)
			text = strings.to_string(answers)
			hash = ui_view_hash(text)
		} else {
			sel = UI_VIEW_SELECTORS[i]
			if sel == "client" do continue // the host's own, per profile
			text, hash = ui_view_json(&state, sel, scope, cp)
		}
		if old, has := ui_sup.sent[sel]; has && old == hash do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		json_quote(&b, sel)
		strings.write_byte(&b, ':')
		strings.write_string(&b, text)
		if sel not_in ui_sup.sent do ui_sup.sent[strings.clone(sel)] = hash
		else do ui_sup.sent[sel] = hash
	}
	strings.write_string(&b, "}}")
	ui_sup.sent_version = state.version
	ui_sup.sent_centre = pane_centre
	ui_sup.sent_cp_rev = ui_control_plane_rev
	ui_sup.sent_ledger = ui_sup.cp_cache.atlas_ledger.key.ledger
	if n > 0 || full do ui_supervisor_write(strings.to_string(b))
}

// The Settings section is Lua-local. While Settings has focus it can switch
// to the library without another command. A browser connection alone is not a view.
ui_supervisor_wants_assignments :: proc() -> bool {
	return settings_focus(state.focus_widget) || state.layout.left_tab == .Tools ||
		state.layout.left_tab == .Inventory || state.layout.left_tab == .Project_Settings
}

// Whether any active view shows native third-party discovery (instructions, skills, Crew,
// prompts, Codex plugins/MCP). Never true on .Sessions, .Files, .Jobs, or Atlas, even when
// a browser client is connected.
ui_supervisor_wants_discovery :: proc() -> bool {
	return ui_supervisor_wants_assignments() || state.focus_widget == "setup"
}

// Whether any active view reads the heavy Settings / Tool Library inventory (skills,
// subagent profiles, policies, harness overlays, plugins, MCP servers, models).
// A browser client on .Sessions no longer forces Settings/native discovery.
ui_supervisor_wants_settings :: proc() -> bool {
	return ui_supervisor_wants_assignments() ||
		state.focus_widget == "shortcuts" ||
		state.focus_widget == "setup"
}

// The local bridge shares the supervisor's read-only store arenas in this process.
// A copied snapshot may borrow window-only data for the duration of one projection.

// The file snapshot (fsnap.odin) moved since the parts were gathered, or a part waits for it and
// it is ready now: the window draws a frame for it (main.odin), the core's tick sends the views.
// A gather that missed waits for the next snapshot (its misses woke the thread): never due on
// every frame or tick meanwhile.
ui_cp_snapshot_due :: proc() -> bool {
	// a window fed by its core: its own snapshot answers only its worktrees and Changes (ui_window_view)
	if replica_cp_fed do return fsnap_ready() && fsnap_moved() != ui_sup.replica_moved
	project, harness := ui_control_plane_focus(&state)
	keys := ui_cp_keys(project, harness, ui_supervisor_wants_assignments())
	c := &ui_sup.cp_cache
	stale := ui_supervisor_cp_stale(keys, ui_supervisor_wants_settings())
	if c.missed && !ui_cp_keys_moved_since_miss(c, keys, stale) do return false
	// (never before this process's first gather: one that does not gather, a window fed by the
	// core, would draw every frame)
	return (ui_sup.cp_waiting || (ui_sup.cp.gathered && stale != {})) && fsnap_ready()
}

// The window's control plane for a frame, with what the window adds itself (its jobs, worktrees,
// Changes): a separate core's as the state stream carried it (replica_cp), in process the core's
// own gather. A separate core without FEATURE_CONTROL_PLANE (an older one: Use previous core, a
// handover's predecessor) sends none: the window then gathers its own from its own snapshot, as
// before (a fallback kept until a later clean-up; docs/plans/state-model.md).
ui_window_view :: proc() -> (view: Ui_Control_Plane) {
	frame_io_scope("the window's frame", strict = frame_io_strict || fsnap_on) // never the disk (#635; frame_io.odin)
	fsnap_scope() // every file read here answers from the snapshot (fsnap.odin)
	if replica_cp_fed {
		view = replica_cp
		ui_sup.replica_moved = fsnap_moved() // the snapshot its worktrees and Changes read (ui_cp_snapshot_due)
		// a delta can bring another focus before the core's section for it (a reply flushed mid-drain):
		// its parts show empty until the section is the focus's, never the last one's under its name
		if p, h := ui_control_plane_focus(&state); p != replica_cp.focus_project || h != replica_cp.harness {
			c := &replica_cp
			view = {gathered = true, focus_project = p, harness = h, assignments = c.assignments, pi_extras = c.pi_extras, atlas = c.atlas, undo_change = c.undo_change, undo_area = c.undo_area, undo_project = c.undo_project}
		}
	} else do view = ui_supervisor_cp()^
	view.jobs = jobs_view()
	frame_io_part("worktrees, changes")
	root := uv_files_root(&state)
	if root != "" do view.worktrees = wt_repo_for(root)
	if t := active_tab(); t != nil do if changes, ok := t.kind.(Changes_Tab); ok {
		view.changes = changes_repo(changes.root)
		changes_ask(view.changes)
	}
	return
}

ui_window_view_free :: proc() {
	if !ui_supervisor_running() do ui_supervisor_cp_free()
}

// ---- the control_plane section: the core's control plane, to its window ----

FEATURE_CONTROL_PLANE :: "control_plane_v5" // the core sends a window link the control_plane section
SECTION_CONTROL_PLANE :: "control_plane"

// The window's (with a separate core): the core's control plane as the state stream last carried it
// (state_read.odin: the replica's allocator, so freed as the replica's sections are), whether its
// core sends one (its hello listed FEATURE_CONTROL_PLANE: client_core.odin), and whether the last
// section was read (else the window gathers its own). In process the window reads the core's own
// (ui_supervisor_cp).
replica_cp: Ui_Control_Plane
replica_cp_offered: bool
replica_cp_fed: bool

// A window in another process is attached (never a hub's or a browser's link): what it shows is
// gathered here, from the snapshot as the browser's is, and the link goes dirty when it moved, so
// the section goes with this drain's delta. Between commands (inbox_drain), main thread.
ui_cp_window_tick :: proc() {
	if !window_link_window_apart() do return
	gen := ui_sup.cp_gen
	_ = ui_supervisor_cp()
	if ui_sup.cp_gen != gen do window_link_dirty()
}

@(private = "file")
ui_cp_wire: struct {
	gen:  u64, // ui_sup.cp_gen when encoded (a host's stop frees cp, not gen: the last text stays until the next gather)
	text: string, // heap
}

// The control_plane section (state_wire.odin): the control plane as last gathered, in the stream's
// encoding of its type (STATE_WIRE_SKIPS leaves out what the window adds itself). Encoded again only
// when it moved.
ui_cp_section :: proc() -> string {
	if ui_cp_wire.text != "" && ui_cp_wire.gen == ui_sup.cp_gen do return ui_cp_wire.text
	b := strings.builder_make(context.temp_allocator)
	wire_write(&b, &ui_sup.cp, type_info_of(Ui_Control_Plane))
	delete(ui_cp_wire.text, runtime.heap_allocator())
	ui_cp_wire = {ui_sup.cp_gen, strings.clone(strings.to_string(b), runtime.heap_allocator())}
	return ui_cp_wire.text
}

// Why a decoded control plane can't be shown ("" = it can): what a view indexes is in range.
ui_cp_problem :: proc(cp: ^Ui_Control_Plane) -> string {
	for &t in cp.tools do for p in t.projects do if p.ws < 0 || p.ws >= len(cp.workspaces) do return "a tool's workspace is out of range"
	for &h in cp.harnesses do if len(h.account_dirs) > len(h.accounts) do return "an account folder has no label"
	return ""
}

// The window reads the control_plane section v (state_read.odin; a: the replica's allocator):
// null (or a state.full without it) is none; one it can't read is dropped, the rest of the message
// still applies. Either way the window gathers its own until a section reads again.
replica_cp_take :: proc(v: json.Value, a: runtime.Allocator) {
	@(static) logged: bool
	cp: Ui_Control_Plane
	_, null := v.(json.Null)
	ok := v != nil && !null
	if ok {
		why := wire_read(v, &cp, type_info_of(Ui_Control_Plane), a)
		if why == "" do why = ui_cp_problem(&cp)
		if why != "" {
			if !logged do fmt.eprintln("Deckhand: the core's control plane did not read, the window gathers its own:", why)
			logged = true
			wire_free(&cp, type_info_of(Ui_Control_Plane), a)
			ok = false
		}
	}
	replica_cp_set(cp, a)
	replica_cp_fed = ok
}

// The window takes the section's control plane (a: the replica's allocator).
replica_cp_set :: proc(cp: Ui_Control_Plane, a: runtime.Allocator) {
	wire_free(&replica_cp, type_info_of(Ui_Control_Plane), a)
	replica_cp = cp
	ui_tools_generation += 1 // the window's own numbering: another core's could repeat one
	replica_cp.tools_generation = ui_tools_generation
	ui_control_plane_rev += 1 // its views are projected again (ui_host_bridge.odin)
}

@(private = "file")
ui_cp_commit_slot :: proc(slot: ^Ui_Cp_Slot($K, $V), key: K, val: V, ok: bool) -> bool {
	ui_cp_done(&slot.arenas, ok)
	if ok {
		slot.data = val
		slot.key = key
		slot.valid = true
		slot.gen += 1
		slot.rebuilds += 1
	}
	return ok
}

// The control plane's parts, each read again only when an input that part actually reads moved
// (Ui_Cp_Keys / Ui_Cp_Cache: per-part fsnap movement, per-part revision, per-part in-memory input,
// plus only the focus/settings/ledger/projects fields that part depends on). The heavy Settings
// sub-parts only while a view shows them. Never on a timer, never on every State change. Each due
// part gathers into its own independent double-buffered arena: whole (no miss) commits, or dropped
// while its last whole arena stays.
@(private = "package")
ui_supervisor_cp :: proc() -> ^Ui_Control_Plane {
	frame_io_scope("the core's tick", strict = frame_io_strict || fsnap_on) // the window's frame too (ui_window_view); never the disk (#635)
	fsnap_scope()
	project, harness := ui_control_plane_focus(&state)
	// Trigger on-demand background discovery ONLY while a view showing native discovery is open.
	// Zero discovery I/O or active discovery watch roots on .Sessions, .Files, .Jobs, or Atlas.
	if ui_supervisor_wants_discovery() {
		ws := ""
		if project != 0 {
			if w, werr := catalog_workspace_key(project); werr == "" do ws = w
		}
		discovery_want(ws, view_driven = true)
	} else {
		discovery_note_closed()
	}
	assignments := ui_supervisor_wants_assignments()
	wants_settings := ui_supervisor_wants_settings()
	keys := ui_cp_keys(project, harness, assignments)
	c := &ui_sup.cp_cache
	stale := ui_supervisor_cp_stale(keys, wants_settings)
	ui_sup.cp_waiting = stale != {}

	any_committed := false
	non_atlas_committed := false
	ran_models_refresh := false
	if ui_sup.cp_waiting && ui_cp_snapshot_due() {
		ui_sup.gathers += 1
		eff_project: u64
		workspace := ""
		has_project := false
		if project != 0 {
			if ws, err := catalog_workspace_key(project); err == "" && ws != "" {
				eff_project, workspace, has_project = project, ws, true
			}
		}
		outer_temp := context.temp_allocator
		missed_parts: Ui_Cp_Parts

		if .Harnesses in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Harnesses_Part
			next := ui_cp_next(&c.harnesses.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Harnesses)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_harnesses(project, eff_project, ws, has_project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.harnesses, keys.harnesses, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Harnesses}
		}
		if .Catalog in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Catalog_Part
			next := ui_cp_next(&c.catalog.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Catalog)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_catalog(eff_project, ws, has_project, harness, assignments)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.catalog, keys.catalog, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Catalog}
		}
		if .Instructions in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Instructions_Part
			next := ui_cp_next(&c.instructions.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Instructions)
				ws := workspace != "" ? strings.clone(workspace, context.temp_allocator) : ""
				val = ui_cp_gather_instructions(ws, has_project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.instructions, keys.instructions, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Instructions}
		}
		if .Grants in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Grants_Part
			next := ui_cp_next(&c.grants.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Grants)
				val = ui_cp_gather_grants()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.grants, keys.grants, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Grants}
		}
		if .Settings_Models in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Models_Part
			next := ui_cp_next(&c.settings_models.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Models)
				if settings_focus(state.focus_widget) || state.focus_widget == "setup" do ran_models_refresh = true
				val = ui_cp_gather_settings_models()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_models, keys.settings_models, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Models}
		}
		if .Settings_Skills in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Skills_Part
			next := ui_cp_next(&c.settings_skills.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Skills)
				val = ui_cp_gather_settings_skills(project)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_skills, keys.settings_skills, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Skills}
		}
		if .Settings_Profiles in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Profiles_Part
			next := ui_cp_next(&c.settings_profiles.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Profiles)
				val = ui_cp_gather_settings_profiles()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_profiles, keys.settings_profiles, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Profiles}
		}
		if .Settings_Overlays in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Overlays_Part
			next := ui_cp_next(&c.settings_overlays.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Overlays)
				val = ui_cp_gather_settings_overlays()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_overlays, keys.settings_overlays, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Overlays}
		}
		if .Settings_Plugins in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Settings_Plugins_Part
			next := ui_cp_next(&c.settings_plugins.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Settings_Plugins)
				val = ui_cp_gather_settings_plugins()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.settings_plugins, keys.settings_plugins, val, next != nil && fsnap_misses() == m0) {
				any_committed, non_atlas_committed = true, true
			} else do missed_parts += {.Settings_Plugins}
		}
		if .Atlas_Ledger in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Ledger_Part
			next := ui_cp_next(&c.atlas_ledger.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Ledger)
				val = ui_cp_gather_atlas_ledger()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_ledger, keys.atlas_ledger, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Ledger}
		}
		if .Atlas_Mods in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Mods_Part
			next := ui_cp_next(&c.atlas_mods.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Mods)
				val = ui_cp_gather_atlas_mods()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_mods, keys.atlas_mods, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Mods}
		}
		if .Atlas_Proposals in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Proposals_Part
			next := ui_cp_next(&c.atlas_proposals.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Proposals)
				val = ui_cp_gather_atlas_proposals()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_proposals, keys.atlas_proposals, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Proposals}
		}
		if .Atlas_Memory in stale {
			m0 := fsnap_misses()
			val: Ui_Cp_Atlas_Memory_Part
			next := ui_cp_next(&c.atlas_memory.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				fsnap_part_scope(.Atlas_Memory)
				val = ui_cp_gather_atlas_memory()
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.atlas_memory, keys.atlas_memory, val, next != nil && fsnap_misses() == m0) {
				any_committed = true
			} else do missed_parts += {.Atlas_Memory}
		}

		if missed_parts != {} do fsnap_note_incomplete()
		c.missed = missed_parts != {}
		c.miss_parts = missed_parts
		c.miss_keys = keys
		ui_sup.cp_waiting = ui_supervisor_cp_stale(keys, wants_settings) != {}
	}
	if !ran_models_refresh && (settings_focus(state.focus_widget) || state.focus_widget == "setup") {
		frame_io_part("settings")
		fsnap_part_scope(.Settings_Models)
		pi_models_refresh()
	}

	// Another project or harness not read whole yet (snapshot not ready or a miss): its focus-
	// dependent parts show empty until ready, never the previous project's under its name.
	focus_ready := c.harnesses.valid && c.harnesses.key.project == project &&
		c.catalog.valid && c.catalog.key.project == project && c.catalog.key.harness == harness &&
		c.instructions.valid && c.instructions.key.project == project
	was_loading := c.loading
	focus_changed := c.focus_project != project || c.focus_harness != harness
	c.loading = !focus_ready

	// Applied is a pure in-memory derivation over catalog + instructions + focus (zero disk I/O).
	if focus_ready {
		applied_key := Ui_Cp_Applied_Key{
			catalog_gen      = c.catalog.gen,
			instructions_gen = c.instructions.gen,
			project          = c.harnesses.data.project,
			has_project      = c.harnesses.data.has_project,
			harness          = harness,
		}
		if !c.applied.valid || c.applied.key != applied_key {
			outer_temp := context.temp_allocator
			val: Ui_Cp_Applied_Part
			next := ui_cp_next(&c.applied.arenas)
			if next != nil {
				context.temp_allocator = virtual.arena_allocator(next)
				tmp := Ui_Control_Plane{
					project       = c.harnesses.data.project,
					workspace     = c.harnesses.data.workspace,
					has_project   = c.harnesses.data.has_project,
					harness       = harness,
					plans         = c.instructions.data.plans,
					tools         = c.catalog.data.tools,
					catalog_error = c.catalog.data.catalog_error,
				}
				val = ui_cp_gather_applied(&tmp)
			}
			context.temp_allocator = outer_temp
			if ui_cp_commit_slot(&c.applied, applied_key, val, next != nil) {
				any_committed, non_atlas_committed = true, true
			}
		}
	}

	if any_committed || was_loading != c.loading || focus_changed || !ui_sup.cp.gathered {
		if non_atlas_committed || was_loading != c.loading || focus_changed || !ui_sup.cp.gathered {
			ui_tools_generation += 1
			ui_sup.cp.tools_generation = ui_tools_generation
		}
		c.focus_project, c.focus_harness = project, harness
		ui_cp_assemble(&ui_sup.cp, c, project, harness, assignments)
		ui_sup.cp_gen += 1
	}

	// in memory: as they are now
	u := &ui_control_plane_undo
	if ui_sup.cp.undo_change != u.change_id || ui_sup.cp.undo_area != u.area || ui_sup.cp.undo_project != u.project_id do ui_sup.cp_gen += 1
	ui_sup.cp.undo_change, ui_sup.cp.undo_area, ui_sup.cp.undo_project = u.change_id, u.area, u.project_id
	when TEST_HOOKS do if why := ui_cp_cache_check(c, &ui_sup.cp); why != "" do panic(why)
	return &ui_sup.cp
}

// Which parts must be read again (keys: current per-part keys; wants_settings: whether any active
// view displays Settings / Tool Library inventory).
ui_supervisor_cp_stale :: proc(keys: Ui_Cp_Keys, wants_settings := false) -> Ui_Cp_Parts {
	// Atlas shows the Inbox badge on every section. Don't wake the rest of Settings
	// for it, or read inventory for a Home session behind another canvas.
	// Compact home also renders the Unified Atlas Inbox on cold start without
	// opening desktop Settings or full Atlas.
	inbox := state.layout.left_tab == .Sessions && (state.home_open || ui_focus_widget(state.focus_widget) == "atlas" || len(ui_sup.compact_subscribers) > 0 || view_stream_compact())
	return ui_cp_cache_stale(&ui_sup.cp_cache, keys, wants_settings, inbox)
}

// Which Settings sub-parts must be read again now: only while a view shows them, and then only the
// sub-parts whose own inputs moved since their own last read (including while Settings was closed).
ui_supervisor_settings_stale :: proc(keys: Ui_Cp_Keys) -> Ui_Cp_Parts {
	return ui_supervisor_cp_stale(keys, ui_supervisor_wants_settings()) & UI_CP_SETTINGS_PARTS
}

// The snapshot and everything its gather left in the per-part arenas, gone (a host stopped or died:
// the next one reads the stores again).
@(private = "package")
ui_supervisor_cp_free :: proc() {
	ui_cp_cache_free(&ui_sup.cp_cache)
	ui_sup.cp = {}
	ui_sup.cp_waiting = false
	ui_sup.replica_moved = 0
}

// Never reuse a generation, even after the store arenas have been freed.
@(private = "file")
ui_tools_generation: u64


// Queues a line for the running host (none: dropped, never kept for the next one).
@(private)
ui_supervisor_write :: proc(line: string) {
	if !ui_supervisor_running() do return
	if len(ui_sup.wbuf) + len(line) + 1 > UI_HOST_WRITE_MAX {
		log_ln("Deckhand: the UI host does not read its input: stopped")
		ui_supervisor_stop()
		return
	}
	append(&ui_sup.wbuf, line)
	append(&ui_sup.wbuf, '\n')
	ui_supervisor_flush()
}

@(private)
ui_supervisor_flush :: proc() {
	flags: posix.Msg_Flags
	when ODIN_OS == .Linux do flags = {.NOSIGNAL}
	for len(ui_sup.wbuf) > 0 && ui_sup.stdin_fd >= 0 {
		n := posix.send(ui_sup.stdin_fd, raw_data(ui_sup.wbuf[:]), len(ui_sup.wbuf), flags)
		if n < 0 {
			e := posix.errno()
			if e == .EINTR do continue
			if e != .EAGAIN && e != .EWOULDBLOCK do ui_supervisor_stop() // EPIPE: it went
			return
		}
		remove_range(&ui_sup.wbuf, 0, int(n))
	}
}

// May a user provider (the user's own files) have this command run as the user (its dispatch
// effect)? Only what anyone may send, that asks no confirmation and is not long running.
ui_bridge_untrusted_may :: proc(action_id: string) -> bool {
	spec := command_spec(action_id)
	if spec == nil || spec.who != .Anyone || spec.long_running do return false
	_, asks := spec.confirm.?
	return !asks
}

@(private = "file")
ui_supervisor_clear_events :: proc() {
	chat_search_delay(&ui_sup.chat_timer)
	files_filter_delay(&ui_sup.filter_timer)
	ui_find_clear()
	uiir.tree_destroy(&ui_sup.tree)
	for _, ev in ui_sup.events do delete(ev.provider)
	delete(ui_sup.events)
	ui_sup.events = nil
}

// The core binds a press to the provider in the tree it actually sent. The host checks the
// generation and action (including a still-valid press on the preceding generation).
@(private = "file")
ui_supervisor_origin :: proc(o: json.Object) -> Ui_Event_Origin {
	t := &ui_sup.tree
	node := string(o["node"].(json.String) or_else "")
	id, ok := strconv.parse_u64_of_base(strings.trim_prefix(node, "0x"), 16)
	gen := o["gen"].(json.Integer) or_else 0
	if !ok || id == 0 || gen <= 0 || u64(gen) > t.generation do return {}
	event := o["event"].(json.String) or_else ""
	for n in t.nodes do if u64(n.id) == id {
		if .Disabled in n.flags || .Hidden in n.flags do return {}
		for name, ek in uiir.EVENT_NAMES do if name == event && n.events[ek] != 0 {
			p := t.providers[n.provider]
			origin := Ui_Event_Origin{window_link_serial(), uiir.str_get(t, p.id), p.trust, "", 0}
			// The host can refuse an entire batch before returning any command names.
			// Read the draft's expected outcome only from the bundled node's preset.
			if p.trust == .Bundled && origin.provider == "deckhand" {
				raw := uiir.str_get(t, t.actions[n.events[ek]].args_json)
				if strings.contains(raw, `"web_result"`) {
					hint: struct {web_result: string, save_serial: u64}
					if decoded, _ := atlas_wire_decode(raw, &hint); decoded {
						if spec := command_spec(hint.web_result); spec != nil do origin.feedback = spec.type
						if origin.feedback == "job_create" do origin.save_serial = hint.save_serial
					}
				}
			}
			return origin
		}
	}
	return {}
}

@(private = "file")
ui_find_clear :: proc() {
	delete(ui_sup.find.query)
	delete(ui_sup.find.root)
	ui_sup.find = {}
}

// Only the last query in the burst gets a command. On a cold cache File_List_Done
// moves the revision, waking this query without another keypress or repeated searches.
ui_find_step :: proc(now: time.Tick) {
	f := &ui_sup.find
	if f.serial == 0 || time.tick_diff(f.started, now) < 90*time.Millisecond do return
	if f.serial != window_link_serial() || ui_supervisor_client_id() not_in ui_sup.subscribers || ui_focus_widget(state.focus_widget) != "palette" {
		ui_find_clear()
		return
	}
	if f.waiting != 0 && f.waiting == fs_model.list_revision+1 do return
	root := ui_web_files_root()
	if root == "" || ui_web_root_id(root) != f.root {
		link_web_result("find_files", fail("Checkout changed"), 0)
		ui_find_clear()
		return
	}
	if _, ready := fs_project_files_cached(root); !ready {
		f.waiting = fs_model.list_revision+1
		return
	}
	raw := command_wire_json(Find_Files{root = root, query = f.query})
	ui_find_clear()
	if why := link_web_effect(raw, false); why != "" do link_web_result("find_files", fail(why), 0)
}

// Resolve handles only for the current projected checkout. Refuse even a dangling
// symlink along a not-yet-created path. The command still runs its own fs_check.
@(private)
ui_web_file_path :: proc(root, path: string) -> string {
	prefix := fmt.tprintf("%s/", ui_web_root_id(root))
	if len(path) > 4096 || !strings.has_prefix(path, prefix) || strings.contains_any(path, "\x00\\") do return ""
	rel := path[len(prefix):]
	if fs_in_git(rel) do return ""
	full := root
	for part in strings.split(rel, "/", context.temp_allocator) {
		if part == "" || part == "." || part == ".." do return ""
		full = fmt.tprintf("%s/%s", full, part)
		st: posix.stat_t
		if posix.lstat(strings.clone_to_cstring(full, context.temp_allocator), &st) == .OK {
			if posix.S_ISLNK(st.st_mode) do return ""
		} else if posix.errno() != .ENOENT do return ""
	}
	if fs_real(full) != full || !within(full, root) || fs_credential_named(full) || changes_credential(full) || fs_credential_place(full) do return ""
	return full
}

// Fixed project-file shortcuts obey the same root, link and credential rules as the explorer.
@(private)
ui_web_project_file :: proc(root, name: string, create: ^bool = nil) -> string {
	if root == "" do return ""
	handle := fmt.tprintf("%s/%s", ui_web_root_id(root), name)
	path := ui_web_file_path(root, handle)
	if path == "" || settings_credential(path) do return ""
	kind := path_kind(path)
	if create != nil do create^ = kind == .Missing
	if kind == .File || (kind == .Missing && create != nil) do return handle
	return ""
}

// Whether s has the shape of a browser's handle: "@<32 hex>" or "@<32 hex>/rel" (ui_web_root_id).
@(private)
ui_web_is_handle :: proc(s: string) -> bool {
	if len(s) < 33 || s[0] != '@' || (len(s) > 33 && s[33] != '/') do return false
	for c in transmute([]u8)s[1:33] do if !(c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F') do return false
	return true
}

// Whether an argument that names a path, at any depth (path, paths, source_path, project_cwd…), is a
// browser's handle. Text that only looks like one (a prompt, a comment) is not looked at.
@(private)
ui_web_names_handle :: proc(v: json.Value, key := "") -> bool {
	#partial switch x in v {
	case json.String:
		switch key[strings.last_index_byte(key, '_') + 1:] {
		case "path", "paths", "from", "to", "cwd", "cwds", "root", "base", "dir", "file", "files", "folder":
			return ui_web_is_handle(string(x))
		}
	case json.Array:
		for e in x do if ui_web_names_handle(e, key) do return true
	case json.Object:
		for k, e in x do if ui_web_names_handle(e, k) do return true
	}
	return false
}

// A browser's arguments, each handle replaced by the path it stands for, checked against the checkout
// on its screen. False: one is not what the command takes. A command not listed here takes none.
@(private)
ui_web_file_args :: proc(id: string, args: json.Object) -> bool {
	args := args
	keys: []string
	checkout_key := ""
	switch id {
	case "markdown_open":
		// The palette names an existing tab or the built-in guide, never a path.
		if "tab" in args || "guide" in args do return "path" not_in args
		keys = {"path"}
	case "open_file", "show_file", "files_expand", "create_file", "create_dir", "delete_path": keys = {"path"}
	case "rename_path", "fs_copy": keys = {"from", "to"}
	case "changes_open":
		if "path" not_in args do return true // the active session, not a checkout button
		checkout_key = "path"
	case "new_shell_tab", "new_claude_session":
		if "cwd" not_in args do return true
		checkout_key = "cwd"
	case "worktree_session", "files_set_root", "worktree_cleanup": checkout_key = "path"
	case "restore_path": keys = {}
	case: return !ui_web_names_handle(args) // it takes none: never read as a relative path
	}
	root := ui_web_files_root()
	if root == "" || ui_view_hash(root) != viewer.explorer_hash do return false
	if checkout_key != "" {
		if "base" in args || "confirm" in args do return false
		handle := string(args[checkout_key].(json.String) or_else "")
		if id == "changes_open" && handle == ui_web_root_id(root) {
			args["path"] = json.String(root)
			return true
		}
		if !wt_switchable_base(root) do return false
		repo := wt_repo_for(root, counts = false)
		if repo == nil || !repo.loaded do return false
		for &x in repo.checkouts {
			if x.bare || x.missing || handle != ui_web_root_id(x.path) do continue
			if wt_sibling_err(root, x.path, true) != "" || fs_credential_place(x.path, fresh = true) do return false
			args[checkout_key] = json.String(x.path)
			return true
		}
		return false
	}
	if id == "restore_path" {
		for f in fs_trashed do if f.id == string(args["id"].(json.String) or_else "") {
			return within(f.path, root) && ui_web_file_path(root, fmt.tprintf("%s%s", ui_web_root_id(root), f.path[len(root):])) == f.path
		}
		return false
	}
	if id == "delete_path" && "paths" in args {
		paths, ok := args["paths"].(json.Array)
		if !ok || len(paths) == 0 || len(paths) > 500 || "path" in args do return false
		for &x in paths {
			full := ui_web_file_path(root, string(x.(json.String) or_else ""))
			if full == "" do return false
			x = json.String(full)
		}
		return true
	}
	for k in keys {
		full := ui_web_file_path(root, string(args[k].(json.String) or_else ""))
		if full == "" do return false
		args[k] = json.String(full)
	}
	return true
}

// Only copy values from the selected repository's latest rows, never free-form text
// from a UI effect. A handle selects a row; the clipboard gets its actual value.
ui_worktree_copy_text :: proc(root: string, args: json.Object, web: bool) -> string {
	if root == "" || web && !wt_switchable_base(root) do return ""
	repo := wt_repo_for(root, counts = false)
	if repo == nil || !repo.loaded do return ""
	branch := string(args["branch"].(json.String) or_else "")
	if "path" not_in args {
		for &br in repo.branches do if !br.checkout && br.name == branch do return br.name
		return ""
	}
	path := string(args["path"].(json.String) or_else "")
	for &x in repo.checkouts {
		if path != (web ? ui_web_root_id(x.path) : x.path) do continue
		if web && (x.bare || x.missing || wt_sibling_err(root, x.path, true) != "" || fs_credential_place(x.path, fresh = true)) do return ""
		if "branch" in args do return x.branch == branch ? x.branch : ""
		return x.path
	}
	return ""
}

// The originating host supplies the command door. A browser never receives a
// window runner or selects its caller from the effect's arguments.
Ui_Native_Window :: struct {
	data: rawptr,
	desk: ^State,
	run: proc(data: rawptr, cmd: Command, bundled: bool) -> Result,
	find: proc(id: u64) -> (^Open_Session, ^Tab, int),
	clipboard: proc(text: string),
	toast: proc(text: string),
	undo: ^Files_Undo_Stack,
	generation: ^u64,
	platform: string,
	action: proc(id: string),
	redraw: ^bool,
}

@(private)
ui_native_send :: proc(w: ^Ui_Native_Window, cmd: Command, bundled := false) -> (Result, string) {
	if w != nil {
		r := w.run(w.data, cmd, bundled)
		return r, r.error
	}
	reply: Web_Batch_Result
	why := link_web_effect(command_wire_json(cmd), false, &reply)
	return reply.result, why
}

ui_native_worktree_copy :: proc(root: string, o: json.Object, clipboard: proc(text: string), web: bool) -> string {
	if clipboard == nil do return "Clipboard unavailable"
	text := ui_worktree_copy_text(root, o, web)
	if text == "" do return "Worktree or branch changed"
	clipboard(text)
	return ""
}

// Open in the owning session first. A failed open never focuses the drop
// target, and moving the only tab out of another pane would collapse it.
ui_native_open :: proc(id, root: string, page: int, o: json.Object, w: ^Ui_Native_Window = nil) -> string {
	web, drop := w == nil, id == "drop_open"
	desk := web ? &state : w.desk
	path := string(o["path"].(json.String) or_else "")
	if web {
		path = ui_web_file_path(root, path)
		if desk.layout.left_tab != .Files || path == "" do return "Select the visible item again"
	}
	if (web || !drop) && !files_batch_paths(root, {path}, page, web) do return "Select the visible item again"
	if id == "explorer_open_terminal" {
		if !files_terminal_here(root) do return "Open the session's own checkout to start a terminal"
		dir := files_paste_target(root, path, path_kind(path) == .Dir)
		r, why := ui_native_send(w, New_Shell_Tab{session = desk.current_session, cwd = dir})
		if web && why == "" && !r.ok do return "Could not open a terminal here"
		return why
	}
	pane, before: u64
	if drop {
		pane = u64(o["pane"].(json.Integer) or_else 0)
		if web ? path_kind(path) == .Dir : os.is_dir(path) do return ""
		s := cur()
		if pane != 0 && (s == nil || session_pane(s, pane) == nil) do return web ? "The pane closed" : "the pane closed"
		if !web && s != nil {
			if tree_for_pane(s, pane) != &s.ide do pane = 0
			before = s.active_tab
		}
	}
	cmd: Command = Open_File{path = path}
	if web do cmd = Show_File{path = path}
	r, why := ui_native_send(w, cmd, bundled = drop)
	if web && why != "" || !r.ok || r.pending || r.created_id == 0 do return why
	if !web && drop && r.data != "" {
		// A binary/oversized file can open a refusal tab instead of failing.
		data: struct {refused: string}
		if ok, _ := atlas_wire_decode(r.data, &data); ok && data.refused != "" {
			if before != 0 do ui_native_send(w, Focus_Tab{tab_id = before}, bundled = true)
			return ""
		}
	}
	if drop && pane == 0 do return ""
	lookup := web ? find_tab : w.find
	owner, tab, _ := lookup(r.created_id)
	if tab != nil {
		if pane_tab_count(owner, tab.pane) <= 1 do return ""
		if !drop {
			_, err := ui_native_send(w, Split_Pane{pane = tab.pane, direction = .Right, tab_id = tab.id})
			return err
		}
		if tab.pane == pane || session_pane(owner, pane) == nil do return ""
	} else if web || !drop do return "" // a new tab may not yet be in the window replica
	_, err := ui_native_send(w, Move_Tab{tab_id = r.created_id, pane = pane, index = -1}, bundled = true)
	return err
}

ui_native_filter_submit :: proc(root: string, o: json.Object, timer: ^Files_Filter_Timer, w: ^Ui_Native_Window = nil) -> string {
	text := string(o["text"].(json.String) or_else "")
	files_filter_delay(timer)
	if root == "" || w == nil && state.layout.left_tab != .Files || strings.trim_space(text) == "" do return ""
	r, why := ui_native_send(w, Set_Files_Filter{text = text}, bundled = true)
	if w == nil && why != "" do return why
	if !r.ok do return r.error
	if w == nil do viewer.explorer_page = 0
	files_filter_delay(timer, text, root)
	if w == nil do ui_sup.sent_version = ~state.version
	return why
}

ui_native_page :: proc(o: json.Object, page: ^int, web: bool) -> string {
	n := o["page"].(json.Integer) or_else -1
	if n < 0 || n > EXPLORER_PAGE_LAST do return web ? "Invalid page" : "invalid page"
	page^ = int(n)
	return ""
}

ui_native_refresh :: proc(root: string, web: bool) {
	// Preserve each host's invalidation order.
	if web do files_refresh()
	fs_model_changed(root)
	if !web do files_refresh()
}

// A missing search string opens the search UI; even an empty string is a
// submitted query and clears the previous search.
ui_native_search :: proc(search: ^Ui_Search, root: string, o: json.Object, a: runtime.Allocator, w: ^Ui_Native_Window = nil) -> string {
	text, typed := o["text"].(json.String)
	if !typed {
		if w == nil do return link_web_effect(command_wire_json(Set_Focus{"project_search"}), false)
		w.action("search_project")
		return ""
	}
	root := root
	if w == nil {
		if state.focus_widget != "project_search" || len(text) > 4096 do return "Search changed"
	} else {
		if w.platform == "web" do return "only in the local window"
		w.generation^ += 1
		root = uv_files_root(w.desk)
	}
	if why := ui_search_start(search, root, string(text), a); why != "" do return why
	if w == nil do ui_sup.sent_version = ~state.version
	else do w.redraw^ = true
	return ""
}

@(private)
ui_supervisor_dispatch :: proc(origin: Ui_Event_Origin, effect: json.Value, approved: bool) -> string {
	e, _ := effect.(json.Object)
	if (e["kind"].(json.String) or_else "") != "deck.actions.dispatch" do return "Unsupported browser effect"
	d, _ := e["data"].(json.Object)
	id := string(d["action"].(json.String) or_else "")
	kind, named := d["kind"].(json.String)
	if id == "" || (!named && "kind" in d) do return "Invalid UI action"
	if kind == "native" {
		// Bundled browser equivalents never invoke native window actions.
		if origin.trust != .Bundled || origin.provider != "deckhand" do return "This action is only available at the Mac"
		args, _ := d["args"].(json.Object)
		if id == "changes_select" || id == "changes_open_hunk" || id == "comment_add" {
			why := ui_native_change(id, args)
			// Failures go through ui_supervisor_effect. A successful enqueue
			// also needs a receipt before the sheet can retire its draft.
			if id == "comment_add" && why == "" do link_web_result(id, {ok = true}, 0)
			return why
		}
		root := ui_web_files_root()
		if root == "" || ui_view_hash(root) != viewer.explorer_hash do return "The checkout changed"
		switch id {
		case "worktree_copy":
			if why := ui_native_worktree_copy(root, args, window_clipboard_set, web = true); why != "" do return why
		case "drop_open", "explorer_open_terminal", "explorer_open_side":
			return ui_native_open(id, root, viewer.explorer_page, args)
		case "explorer_insert", "explorer_move", "explorer_copy", "explorer_copy_paths", "explorer_undo":
			_, why := ui_native_batch(id, root, viewer.explorer_page, args)
			return why
		case "search_project":
			return ui_native_search(&viewer.search, root, args, runtime.heap_allocator())
		case "files_refresh":
			ui_native_refresh(root, web = true)
		case "explorer_filter_submit":
			return ui_native_filter_submit(root, args, &ui_sup.filter_timer)
		case "explorer_page":
			if why := ui_native_page(args, &viewer.explorer_page, web = true); why != "" do return why
		case: return "This action is only available at the Mac"
		}
		ui_sup.sent_version = ~state.version
		return ""
	}
	if named && kind != "core" && !(kind == "mod" && origin.trust == .Mod) do return "Unsupported UI action"
	switch origin.trust {
	case .Bundled:
		if origin.provider != "deckhand" do return "Unknown bundled provider"
	case .User:
		if origin.provider != "user" || !ui_bridge_untrusted_may(id) do return "User UI may not run this action"
	case .Mod:
		if approved && mod_id_ok(id) {
			return link_web_effect(command_wire_json(Mod_Action{mod_id = origin.provider, action_id = id}), false)
		}
		return "Not an approved mod action"
	}
	args, ok := d["args"].(json.Object)
	if !ok && "args" in d do return "Invalid UI action arguments"
	if !ok do args = make(json.Object, context.temp_allocator)
	if origin.trust == .Bundled {
		if id == "find_files" {
			query := string(args["query"].(json.String) or_else "")
			root := string(args["root"].(json.String) or_else "")
			ui_find_clear()
			if query == "" do return ""
			if len(query) > 4096 || len(root) > 64 do return "Invalid file query"
			ui_sup.find = {strings.clone(root), strings.clone(query), origin.serial, time.tick_now(), 0}
			return ""
		}
		if !ui_web_file_args(id, args) do return "File unavailable or checkout changed. Refresh and try again."
		// Web has no native tab host. show_file creates a core-owned tab instead.
		if id == "open_file" || id == "markdown_open" && "path" in args {
			line := args["line"].(json.Integer) or_else 0
			return link_web_effect(command_wire_json(Show_File{path = string(args["path"].(json.String)), line = int(line)}), false)
		}
	}
	args["type"] = json.String(id) // never an argument's type
	text, err := json.marshal(args, {}, context.temp_allocator)
	if err != nil do return "Invalid UI action arguments"
	if id == "set_files_filter" && origin.trust == .Bundled {
		cmd, why := link_web_command(string(text))
		if why != "" do return why
		query := cmd.(Set_Files_Filter).text
		files_filter_delay(&ui_sup.filter_timer, query)
		if query != "" do return ""
		viewer.explorer_page = 0
	}
	if id == "search_chats" {
		if origin.trust != .Bundled do return "Only bundled Chats can search"
		cmd, why := link_web_command(string(text))
		if why != "" do return why
		chat_search_delay(&ui_sup.chat_timer, cmd.(Search_Chats))
		return ""
	}
	return link_web_effect(string(text), origin.trust == .User, save_serial = origin.save_serial)
}

// A ticket is good for one batch on the same subscribed link. Nothing in Lua's effect data
// (including provenance) can select the recipient or the authority of any command.
@(private)
ui_supervisor_effect :: proc(msg: string) {
	v, err := jg.parse_string(msg, .JSON, true, context.temp_allocator)
	o, _ := v.(json.Object)
	ticket := o["ticket"].(json.Integer) or_else 0
	origin, pending := ui_sup.events[ticket]
	if err != nil || !pending || (o["type"].(json.String) or_else "") != "ui.effect" {
		ui_sup.effects_refused += 1
		return
	}
	delete_key(&ui_sup.events, ticket)
	defer delete(origin.provider)
	client := ui_supervisor_client_id()
	if !window_link_web() || origin.serial != window_link_serial() || client not_in ui_sup.subscribers {
		ui_sup.effects_refused += 1
		return
	}
	effects, ok := o["effects"].(json.Array)
	// A stale press (e.g. a toggle changed) has no provider and no effects.
	same_client := string(o["client"].(json.String) or_else "") == client
	provider := string(o["provider"].(json.String) or_else "?")
	trust := string(o["trust"].(json.String) or_else "?")
	if ok && same_client && len(effects) == 0 && provider == "" && trust == "" do return
	if !ok || !same_client || provider != origin.provider || trust != uiir.TRUST_NAMES[origin.trust] {
		ui_sup.effects_refused += 1
		link_web_result(origin.feedback, fail("UI event refused. Try again."), 0, save_serial = origin.save_serial)
		window_link_toast("UI event refused. Try again.", true)
		return
	}
	if bool(o["overflow"].(json.Boolean) or_else false) {
		ui_sup.effects_refused += 1
		link_web_result(origin.feedback, fail("Too many UI actions. Nothing was run."), 0, save_serial = origin.save_serial)
		window_link_toast("Too many UI actions. Nothing was run.", true)
		return
	}
	approved := false
	if origin.trust == .Mod && len(effects) > 0 do for m in mods_running_ui() {
		if m.id == origin.provider && len(m.files) > 0 do approved = true
	}
	for effect in effects {
		if origin.serial != window_link_serial() || client not_in ui_sup.subscribers do return
		if why := ui_supervisor_dispatch(origin, effect, approved); why != "" {
			ui_sup.effects_refused += 1
			if origin.trust == .Bundled && origin.provider == "deckhand" {
				e, _ := effect.(json.Object)
				d, _ := e["data"].(json.Object)
				id := string(d["action"].(json.String) or_else "")
				link_web_result(id != "" ? id : origin.feedback, fail(why), 0, save_serial = origin.save_serial)
			}
			window_link_toast(why, true)
		}
	}
}

// The host's lines: a client's message to its link (the subscribed browser's only).
@(private)
ui_supervisor_read :: proc() {
	ran_effect := false
	searched := 0 // rbuf[:searched] holds no '\n' (searched in an earlier read of this drain): a long line is searched once, not once per chunk
	for ui_sup.stdout_fd >= 0 {
		chunk: [65536]u8
		n := posix.read(ui_sup.stdout_fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR do continue
			break
		}
		if n == 0 {
			// EOF on stdout means the host closed its pipe / is gone: drop the fd and stop
			// so serve_loop never spins on POLLHUP while waiting for waitpid.
			ui_supervisor_stop("host_restart")
			return
		}
		append(&ui_sup.rbuf, ..chunk[:n])
		// the complete lines first: the limit is each line's (and the unterminated tail's), never
		// the sum of lines read in one drain
		start := 0
		for {
			skip := max(searched - start, 0)
			nl := slice.linear_search(ui_sup.rbuf[start + skip:], '\n') or_else -1
			if nl < 0 do break
			nl += skip
			if nl > UI_HOST_LINE_MAX do break
			line := strings.clone(string(ui_sup.rbuf[start:start + nl]), context.temp_allocator)
			start += nl + 1
			client, msg, ok := ui_supervisor_split(line)
			if !ok do continue
			if client == "*" {
				// A command may pump the link, stop the host and clear rbuf, even
				// starting another host on the same fd before the command returns.
				starts := ui_sup.starts
				ui_supervisor_effect(msg)
				ran_effect = true
				if starts != ui_sup.starts || start > len(ui_sup.rbuf) do return
				continue
			}
			if client not_in ui_sup.subscribers || client != ui_supervisor_client_id() || !window_link_web() do continue
			// Only canonical host tree frames are browser messages. Mirror them for event attribution.
			switch {
			case strings.has_prefix(msg, `{"v":1,"type":"ui.full",`):
				tree, err := uiir.decode_full(msg)
				if err != "" {ui_supervisor_stop(); return}
				uiir.tree_destroy(&ui_sup.tree)
				ui_sup.tree = tree
			case strings.has_prefix(msg, `{"v":1,"type":"ui.patch",`):
				patch, err := uiir.decode_patch(msg, context.temp_allocator)
				if err != "" || ui_sup.tree.generation == 0 {ui_supervisor_stop(); return}
				if applied, _ := uiir.tree_apply_patch(&ui_sup.tree, patch); !applied {ui_supervisor_stop(); return}
			case strings.has_prefix(msg, `{"v":1,"type":"ui.reset",`):
				ui_supervisor_clear_events()
			case:
				ui_sup.effects_refused += 1
				continue
			}
			ui_sup.relayed += 1
			window_link_send(msg)
		}
		remove_range(&ui_sup.rbuf, 0, start)
		// what is left holds no '\n' (or its first is past the limit, and so is its length)
		searched = len(ui_sup.rbuf)
		if searched > UI_HOST_LINE_MAX {
			log_ln("Deckhand: the UI host sent a line over the limit: stopped")
			ui_supervisor_stop("too_large")
			return
		}
	}
	if ran_effect && ui_supervisor_running() && len(ui_sup.subscribers) > 0 && ui_sup.owner == viewport_live {
		ui_supervisor_views()
		ui_supervisor_flush()
	}
}

// "<client>\t<message>" -> (client, message).
ui_supervisor_split :: proc(line: string) -> (client, msg: string, ok: bool) {
	tab := strings.index_byte(line, '\t')
	if tab <= 0 || tab + 1 >= len(line) || line[tab + 1] != '{' do return "", "", false
	return line[:tab], line[tab + 1:], true
}

// The deckhand-ui-host binary beside the core (never from the data folder).
ui_host_bin_find :: proc() -> string {
	if ui_sup.bin_override != "" do return os.is_file(ui_sup.bin_override) ? ui_sup.bin_override : ""
	exe := holder_own_exe()
	if exe == "" do return ""
	dir := filepath.dir(exe)
	for cand in ([]string{fmt.tprintf("%s/deckhand-ui-host", dir), fmt.tprintf("%s/../Helpers/Deckhand Core.app/Contents/MacOS/deckhand-ui-host", dir)}) {
		if os.is_file(cand) do return cand
	}
	return ""
}

// The bundled ui/ folder (what it finds loads as bundled: natives allowed).
ui_host_ui_dir_find :: proc() -> string {
	if ui_sup.dir_override != "" do return ui_sup.dir_override
	exe := holder_own_exe()
	if exe == "" do return ""
	return ui_host_ui_dir_in(filepath.dir(exe))
}

// The bundled ui/ folder for an executable in dir: on macOS (app_bundle) Core.app's Resources/ui
// (beside it, or from the app's MacOS/), the tarball's ui/ beside the binaries, and a repository build's ui/
// (<repo>/build/../ui, only when dir is a "build" folder beside the repository's src/uilua).
// Never an arbitrary <dir>/../ui (a tarball unpacked in ~/Downloads must not load ~/Downloads/ui).
ui_host_ui_dir_in :: proc(dir: string, app_bundle := ODIN_OS == .Darwin) -> string {
	cands := make([dynamic]string, context.temp_allocator)
	// Core.app's bundle paths are macOS's only: elsewhere they lie outside the install
	when ODIN_OS == .Darwin do if app_bundle do append(&cands, fmt.tprintf("%s/../Resources/ui", dir), fmt.tprintf("%s/../Helpers/Deckhand Core.app/Contents/Resources/ui", dir))
	append(&cands, fmt.tprintf("%s/ui", dir))
	if filepath.base(dir) == "build" && os.is_dir(fmt.tprintf("%s/../src/uilua", dir)) do append(&cands, fmt.tprintf("%s/../ui", dir))
	for cand in cands do if os.is_file(fmt.tprintf("%s/api.lua", cand)) do return cand
	return ""
}

// The package JSON ({"files":[{path, provider, trust, source}]}) of the ui/ folder at root:
// .lua files only, O_NOFOLLOW (a link is refused) and O_NONBLOCK (a FIFO swapped in never
// blocks the tick), checked with fstat on the opened fd (a regular file under UI_HOST_FILE_MAX,
// the whole under UI_HOST_PACKAGE_MAX; one that grows while read is refused). Temp.
ui_host_package_json :: proc(root: string) -> (text: string, err: string) {
	return ui_host_package_full_json(root, "", nil)
}

// A mod's approved UI files for the headless host (mods_running_ui's).
Ui_Host_Mod :: struct {
	id:    string,
	files: [][2]string, // {path under ui/, source}
}

// The package JSON as the window's bridge composes it (ui_host_bridge.odin): the bundled ui/
// folder at root (trust "bundled"), then the user's own files under <data_dir>/ui/overrides and
// <data_dir>/ui/components as "user/overrides/…" and "user/components/…" (trust "user"; a folder
// that does not read is left out, logged: the rest still loads), then each approved running mod's
// approved bytes as "mods/<id>/…" (trust "mod"; never read from its folder here). Temp.
ui_host_package_full_json :: proc(root, data_dir: string, mods: []Ui_Host_Mod) -> (text: string, err: string) {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"files":[`)
	n, total := 0, 0
	if e := ui_host_walk(&b, root, "", "", "bundled", 0, &n, &total); e != "" do return "", e
	if n == 0 do return "", "the ui folder has no .lua files"
	if data_dir != "" do for sub in ([]string{"overrides", "components"}) {
		dir := fmt.tprintf("%s/ui/%s", strings.trim_right(data_dir, "/"), sub)
		if !os.is_dir(dir) do continue
		// a user folder that does not read: left out whole (what it added so far undone)
		mark, mn, mtotal := strings.builder_len(b), n, total
		if e := ui_host_walk(&b, dir, fmt.tprintf("user/%s", sub), "user", "user", 1, &n, &total); e != "" {
			log_ln("Deckhand: the UI host leaves out", dir, ":", e)
			resize(&b.buf, mark)
			n, total = mn, mtotal
		}
	}
	for m in mods {
		if m.id == "" || m.id == "deckhand" || m.id == "user" || strings.contains_any(m.id, "/\\") || strings.has_prefix(m.id, ".") do continue
		// a mod over the limits: left out whole (what it added undone), logged; the rest loads (as
		// the window's bridge leaves out a mod that does not add)
		mark, mn, mtotal := strings.builder_len(b), n, total
		for f in m.files {
			if f[0] == "" || strings.contains(f[0], "..") || strings.has_prefix(f[0], "/") || !strings.has_suffix(f[0], ".lua") do continue
			if len(f[1]) > UI_HOST_FILE_MAX || total + len(f[1]) > UI_HOST_PACKAGE_MAX {
				log_ln("Deckhand: the UI host leaves out mod", m.id, ": over the size limit")
				resize(&b.buf, mark)
				n, total = mn, mtotal
				break
			}
			total += len(f[1])
			ui_host_file_json(&b, &n, fmt.tprintf("mods/%s/%s", m.id, f[0]), m.id, "mod", f[1])
		}
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b), ""
}

@(private = "file")
ui_host_file_json :: proc(b: ^strings.Builder, n: ^int, path, provider, trust, body: string) {
	if n^ > 0 do strings.write_byte(b, ',')
	n^ += 1
	strings.write_string(b, `{"path":`)
	json_quote(b, path)
	strings.write_string(b, `,"provider":`)
	json_quote(b, provider)
	strings.write_string(b, `,"trust":`)
	json_quote(b, trust)
	strings.write_string(b, `,"source":`)
	json_quote(b, body)
	strings.write_byte(b, '}')
}

// The .lua files under dir as rel/…: provider the first folder of the path (bundled), or the
// given one.
@(private = "file")
ui_host_walk :: proc(b: ^strings.Builder, dir, rel, provider, trust: string, depth: int, n, total: ^int) -> string {
	if depth > MOD_UI_DEPTH_MAX + 1 do return "folders nested too deeply"
	fd := posix.open(strings.clone_to_cstring(dir, context.temp_allocator), {.DIRECTORY, .NOFOLLOW, .CLOEXEC})
	if fd < 0 do return fmt.tprintf("%s: cannot open (or a link)", dir)
	d := posix.fdopendir(fd)
	if d == nil {
		posix.close(fd)
		return fmt.tprintf("%s: cannot read", dir)
	}
	defer posix.closedir(d)
	names := make([dynamic]string, context.temp_allocator)
	for {
		e := posix.readdir(d)
		if e == nil do break
		name := strings.clone(string(cstring(raw_data(e.d_name[:]))), context.temp_allocator)
		if !strings.has_prefix(name, ".") do append(&names, name)
	}
	slice.sort(names[:])
	for name in names {
		child := rel == "" ? name : fmt.tprintf("%s/%s", rel, name)
		cname := strings.clone_to_cstring(name, context.temp_allocator)
		st: posix.stat_t
		if posix.fstatat(fd, cname, &st, {.SYMLINK_NOFOLLOW}) != .OK do return fmt.tprintf("%s: cannot stat", child)
		if posix.S_ISLNK(st.st_mode) do return fmt.tprintf("%s: a link (refused)", child)
		if posix.S_ISDIR(st.st_mode) {
			if e := ui_host_walk(b, fmt.tprintf("%s/%s", dir, name), child, provider, trust, depth + 1, n, total); e != "" do return e
			continue
		}
		if !posix.S_ISREG(st.st_mode) || !strings.has_suffix(name, ".lua") do continue
		body, rerr := ui_host_read_at(fd, cname, child, UI_HOST_PACKAGE_MAX - total^)
		if rerr != "" do return rerr
		total^ += len(body)
		prov := provider
		if prov == "" {
			slash := strings.index_byte(child, '/')
			prov = slash > 0 ? child[:slash] : "deckhand"
		}
		ui_host_file_json(b, n, child, prov, trust, body)
	}
	return ""
}

// The user's conflict-chooser pins (<data_dir>/ui/winners.json, the window's bridge writes them):
// the flat {"<component>":"<provider>"} object, or "" when there is none or it is not one.
ui_host_winners_json :: proc(data_dir: string) -> string {
	if data_dir == "" do return ""
	path := fmt.tprintf("%s/ui/winners.json", strings.trim_right(data_dir, "/"))
	data, err := ui_host_read_file(path) // a link, a FIFO or an oversized file: refused unread
	if err != "" do return ""
	v, perr := jg.parse_string(data, .JSON, true, context.temp_allocator)
	o, ok := v.(json.Object)
	if perr != nil || !ok do return ""
	for _, x in o do if _, is := x.(json.String); !is do return ""
	return data
}

// The running approved mods' UI files now (mods_running_ui: approved, running, not drifted, the
// folder on disk still the approved bytes). Temp.
ui_host_mods :: proc() -> []Ui_Host_Mod {
	running := mods_running_ui()
	out := make([]Ui_Host_Mod, len(running), context.temp_allocator)
	for m, i in running do out[i] = {m.id, m.files}
	return out
}

// The whole config the host starts with: the package (bundled, the user's, the approved mods'),
// the pins, the look and the platform; key: what restarts the host when it moves (the package and
// the pins, not the look: config.theme carries that). Temp.
ui_supervisor_config :: proc() -> (cfg: string, key: u64, err: string) {
	root := ui_host_ui_dir_find()
	if root == "" do return "", 0, "the bundled ui/ folder not found"
	data := ui_sup.data_override != "" ? ui_sup.data_override : home_root
	pkg, perr := ui_host_package_full_json(root, data, ui_host_mods())
	if perr != "" do return "", 0, perr
	cfg, key = ui_supervisor_config_of(pkg, data)
	if len(cfg) > UI_HOST_CONFIG_MAX {
		// the escaped text is larger than the sources (a control byte is \u00XX): over the host's
		// limit it would exit at every start; the bundled package alone keeps web and phone up
		log_ln("Deckhand: the UI host's config is over its limit with the user's and the mods' files: the bundled UI only")
		pkg, perr = ui_host_package_full_json(root, "", nil)
		if perr != "" do return "", 0, perr
		cfg, key = ui_supervisor_config_of(pkg, data)
		if len(cfg) > UI_HOST_CONFIG_MAX do return "", 0, "the UI host's config is over its limit"
	}
	return cfg, key, ""
}

// The host's config limit: deckhand-ui-host's CONFIG_MAX_BYTES (tools/deckhand-ui-host/main.odin;
// a test keeps the two equal).
UI_HOST_CONFIG_MAX :: 16 * 1024 * 1024

@(private = "file")
ui_supervisor_config_of :: proc(pkg, data: string) -> (cfg: string, key: u64) {
	look, light := ui_supervisor_look()
	cb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&cb, `{{"package":%s`, pkg)
	if w := ui_host_winners_json(data); w != "" do fmt.sbprintf(&cb, `,"winners":%s`, w)
	strings.write_string(&cb, `,"user_commands":[`)
	first := true
	for spec in COMMAND_SPECS {
		if !ui_bridge_untrusted_may(spec.type) do continue
		if !first do strings.write_byte(&cb, ',')
		json_quote(&cb, spec.type)
		first = false
	}
	strings.write_byte(&cb, ']')
	key = hash.fnv64a(cb.buf[:])
	strings.write_string(&cb, `,"look":`)
	json_quote(&cb, look)
	fmt.sbprintf(&cb, `,"light":%v,"platform":"web"}}`, light)
	return strings.to_string(cb), key
}

// One package file, as package_load.odin's read_file_at: what was opened is what is checked.
@(private = "file")
ui_host_read_at :: proc(dir_fd: posix.FD, name: cstring, rel: string, room: int) -> (body: string, err: string) {
	r := fsio_read_at(dir_fd, string(name), {
		max_bytes    = min(UI_HOST_FILE_MAX, max(room, 0)),
		nofollow     = true,
		check_growth = true,
	})
	return ui_host_read_result(r, rel, room)
}

// A small file at path read as the package's files are (ui_host_read_at): O_NOFOLLOW (a link is
// refused), O_NONBLOCK (a FIFO swapped in never blocks), fstat on the opened fd (a regular file of
// at most UI_HOST_FILE_MAX bytes and room), never more read than that. The user's pins
// (winners.json) for both the headless host and the window's bridge. Temp.
ui_host_read_file :: proc(path: string, room := UI_HOST_FILE_MAX) -> (body: string, err: string) {
	r := fsio_read(path, {
		max_bytes    = min(UI_HOST_FILE_MAX, max(room, 0)),
		nofollow     = true,
		check_growth = true,
		use_fsnap    = false,
	})
	return ui_host_read_result(r, path, room)
}

@(private = "file")
ui_host_read_result :: proc(r: Fsio_Read_Result, rel: string, room: int) -> (body: string, err: string) {
	switch r.err {
	case .None:
		if room < 0 do return "", fmt.tprintf("%s: over the size limit", rel)
		return r.text, ""
	case .Symlink:     return "", fmt.tprintf("%s: a link (refused)", rel)
	case .Not_Regular: return "", fmt.tprintf("%s: not a regular file", rel)
	case .Too_Large:   return "", fmt.tprintf("%s: over the size limit", rel)
	case .Changed:     return "", fmt.tprintf("%s: changed while it was read", rel)
	case .Missing, .Uid_Mismatch, .Hard_Linked, .Refused, .Io_Error:
		if !r.stat_ok do return "", fmt.tprintf("%s: cannot open", rel)
		return "", fmt.tprintf("%s: cannot read", rel)
	}
	return "", fmt.tprintf("%s: cannot read", rel)
}

// Starts the host. "" or why not.
ui_supervisor_start :: proc() -> string {
	bin := ui_host_bin_find()
	if bin == "" do return "deckhand-ui-host not found"
	stamp := ui_supervisor_stamp() // before the read: a change during it is read again
	cfg, key, cerr := ui_supervisor_config()
	if cerr != "" do return cerr
	look, light := ui_supervisor_look()
	cfg_fd, cok := mod_create_mem_file_fd(cfg) // close-on-exec
	if !cok do return "cannot make the config fd"

	// every descriptor close-on-exec before any other thread can spawn (fork_lock, pty.odin);
	// the ones the child gets go to fixed numbers (0, 1, 3, 4) by its file actions
	in_s, out_p, ka_p: [2]posix.FD = {-1, -1}, {-1, -1}, {-1, -1}
	ok := false
	sync.rw_mutex_lock(&fork_lock)
	if posix.socketpair(.UNIX, .STREAM, .IP, &in_s) == .OK && posix.pipe(&out_p) == .OK && posix.pipe(&ka_p) == .OK {
		ok = true
		for fd in ([]posix.FD{in_s[0], in_s[1], out_p[0], out_p[1], ka_p[0], ka_p[1]}) do ok = ok && posix.fcntl(fd, .SETFD, i32(posix.FD_CLOEXEC)) >= 0
		// above the child's fixed numbers, so no file action overwrites another's source
		for fd in ([]^posix.FD{&cfg_fd, &ka_p[0], &in_s[0], &out_p[1]}) {
			if !ok || fd^ > UI_HOST_KEEPALIVE_FD do continue
			hi := posix.FD(posix.fcntl(fd^, .DUPFD_CLOEXEC, i32(10)))
			posix.close(fd^)
			fd^ = hi
			ok = hi >= 0
		}
	}
	sync.rw_mutex_unlock(&fork_lock)
	all := []posix.FD{cfg_fd, in_s[0], in_s[1], out_p[0], out_p[1], ka_p[0], ka_p[1]}
	if !ok {
		for fd in all do if fd >= 0 do posix.close(fd)
		return "cannot make a pipe"
	}
	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	cfg_arg := strings.clone_to_cstring(fmt.tprintf("%d", UI_HOST_CONFIG_FD), context.temp_allocator)
	ka_arg := strings.clone_to_cstring(fmt.tprintf("%d", UI_HOST_KEEPALIVE_FD), context.temp_allocator)
	argv := [6]cstring{cbin, "--config-fd", cfg_arg, "--keepalive-fd", ka_arg, nil}
	attr, fa: [512]u8 // opaque (a pointer on macOS, a struct elsewhere)
	posix_spawnattr_init(&attr)
	defer posix_spawnattr_destroy(&attr)
	posix_spawnattr_setflags(&attr, i16(POSIX_SPAWN_CLOEXEC_DEFAULT))
	posix_spawn_file_actions_init(&fa)
	defer posix_spawn_file_actions_destroy(&fa)
	posix_spawn_file_actions_adddup2(&fa, i32(in_s[0]), 0)
	posix_spawn_file_actions_adddup2(&fa, i32(out_p[1]), 1)
	posix_spawn_file_actions_adddup2(&fa, i32(cfg_fd), UI_HOST_CONFIG_FD)
	posix_spawn_file_actions_adddup2(&fa, i32(ka_p[0]), UI_HOST_KEEPALIVE_FD)
	when ODIN_OS == .Darwin do posix_spawn_file_actions_addinherit_np(&fa, 2) // its diagnostics: our stderr
	pid: posix.pid_t
	sync.rw_mutex_shared_lock(&fork_lock)
	serr := posix.posix_spawn(&pid, cbin, rawptr(&fa), rawptr(&attr), raw_data(argv[:]), posix.environ)
	sync.rw_mutex_shared_unlock(&fork_lock)
	posix.close(cfg_fd)
	posix.close(in_s[0])
	posix.close(out_p[1])
	posix.close(ka_p[0])
	if serr != .NONE {
		for fd in ([]posix.FD{in_s[1], out_p[0], ka_p[1]}) do posix.close(fd)
		return "the UI host did not start"
	}
	// a host gone mid-write: an error, not SIGPIPE (an in-process core may not ignore it)
	when ODIN_OS == .Darwin {
		F_SETNOSIGPIPE :: 73
		posix.fcntl(in_s[1], posix.FCNTL_Cmd(F_SETNOSIGPIPE), i32(1))
	}
	for fd in ([]posix.FD{in_s[1], out_p[0]}) {
		fl := posix.fcntl(fd, .GETFL)
		if fl >= 0 do posix.fcntl(fd, .SETFL, fl | i32(posix.O_NONBLOCK))
	}
	ui_sup.pid, ui_sup.stdin_fd, ui_sup.stdout_fd, ui_sup.keepalive_fd = i32(pid), in_s[1], out_p[0], ka_p[1]
	ui_sup.last_sub = time.tick_now()
	ui_sup.starts += 1
	clear(&ui_sup.rbuf)
	clear(&ui_sup.wbuf)
	for k in ui_sup.sent do delete(k)
	clear(&ui_sup.sent)
	ui_sup.sent_version = 0
	ui_sup.cfg_hash = key
	ui_sup.cfg_stamp = stamp
	ui_sup.cfg_at = time.tick_now()
	ui_supervisor_set_look(look, light)
	return ""
}

@(private = "file")
ui_supervisor_close :: proc() {
	ui_view_cache_free(&ui_sup.views)
	delete(ui_sup.web_cleanup)
	ui_sup.web_cleanup = nil
	delete(ui_sup.web_results)
	ui_sup.web_results = nil
	ui_sup.owner, ui_sup.web_result_seq = 0, 0
	ui_supervisor_clear_events()
	for fd in ([]^posix.FD{&ui_sup.stdin_fd, &ui_sup.stdout_fd, &ui_sup.keepalive_fd}) {
		if fd^ >= 0 do posix.close(fd^)
		fd^ = -1
	}
	clear(&ui_sup.rbuf)
	clear(&ui_sup.wbuf)
	for k in ui_sup.sent do delete(k)
	clear(&ui_sup.sent)
}

// Stops the host: its subscribed browser is told (ui.reset{why}), its pipes and keepalive
// close, SIGTERM; ui_supervisor_reap reaps it (never a wait here: the tick goes on).
ui_supervisor_stop :: proc(why := "host_restart") {
	if ui_sup.pid <= 0 do return
	ui_supervisor_reset(why)
	pid := ui_sup.pid
	ui_sup.pid = 0
	ui_supervisor_close()
	ui_supervisor_cp_free()
	posix.kill(posix.pid_t(pid), .SIGTERM)
	append(&ui_sup.stopping, Ui_Stopping{pid = pid, since = time.tick_now()})
	ui_sup.stops += 1
	ui_supervisor_reap()
}

// Reaps the stopped hosts that exited (WNOHANG); SIGKILL to one still there after
// UI_HOST_KILL_GRACE.
ui_supervisor_reap :: proc() {
	for i := len(ui_sup.stopping) - 1; i >= 0; i -= 1 {
		s := &ui_sup.stopping[i]
		st: i32
		r := posix.waitpid(posix.pid_t(s.pid), &st, {.NOHANG})
		if r == posix.pid_t(s.pid) || (r < 0 && posix.errno() == .ECHILD) {
			unordered_remove(&ui_sup.stopping, i)
			continue
		}
		grace := UI_HOST_KILL_GRACE
		when TEST_HOOKS do grace = ui_host_kill_grace
		if !s.killed && time.tick_since(s.since) > grace {
			posix.kill(posix.pid_t(s.pid), .SIGKILL)
			s.killed = true
		}
	}
}

web_changes_clear :: proc(v: ^Changes_View) {
	delete(v.root)
	delete(v.sel_path)
	delete(v.diff)
	delete(v.notice)
	v^ = {}
}

web_change_allowed :: proc(root: string, f: ^Change_File) -> bool {
	if f == nil || f.credential || f.binary do return false
	h := ui_web_root_id(root)
	for path in ([2]string{f.path, f.old_path}) do if path != "" {
		if ui_web_file_path(root, fmt.tprintf("%s/%s", h, path)) == "" do return false
	}
	return f.path != ""
}

// Reviewing or editing a listed sibling never changes the Files write root.
@(private) // the browser composition (view_compose_web, view_stream.odin) reads it too
web_changes_root_allowed :: proc(root: string) -> bool {
	if root == "" || fs_credential_place(root, fresh = true) do return false
	if list_index(fs_roots_for({kind = .UI, web = true}), root) >= 0 do return true
	base := ui_web_files_root()
	return base != "" && wt_sibling_err(base, root, true) == ""
}

// Both views select the exact listed change. Only the browser needs a fresh
// checkout authorization and only the window can supply an editor cursor.
ui_native_change :: proc(id: string, o: json.Object, w: ^Ui_Native_Window = nil, cursor: proc(tab: u64) -> int = nil) -> string {
	web := w == nil
	if web && id == "changes_select" { // the wire command's (view_stream.odin)
		str :: proc(o: json.Object, k: string) -> string {return string(o[k].(json.String) or_else "")}
		why := viewer_changes_select({u64(o["tab_id"].(json.Integer) or_else 0), str(o, "path"), str(o, "scope"), str(o, "status"), bool(o["staged"].(json.Boolean) or_else false)}, web = true)
		if why == "" do ui_sup.sent_version = ~state.version
		return why
	}
	tab := active_tab()
	if tab == nil || tab.id != u64(o["tab_id"].(json.Integer) or_else 0) || web && (viewport_live == 0 || tab.machine != 0) {
		return web ? "Not the active local tab" : "not the active local tab"
	}
	c, ok := tab.kind.(Changes_Tab)
	if !ok do return web ? "Checkout changed" : "not a Changes tab"
	v: ^Changes_View
	root := c.root
	if web {
		if !web_changes_root_allowed(root) do return "Checkout changed"
		v = &viewer.changes
	} else {
		v = changes_view(tab.id)
		if v == nil do return "no Changes view"
		root = v.root
	}
	path := string(o["path"].(json.String) or_else "")
	status := change_status_of_wire(string(o["status"].(json.String) or_else ""))
	scope := string(o["scope"].(json.String) or_else "")
	if status == 0 || (scope != "committed" && scope != "uncommitted") do return web ? "Invalid change" : "invalid change"
	repo := changes_repo(root)
	if web && repo == nil do return "Invalid change"
	f := changes_find(repo, path, scope == "committed" ? .Committed : .Uncommitted, status)
	if web && !web_change_allowed(root, f) do return "Change unavailable"
	if f == nil do return "change no longer listed"
	if id == "changes_select" {
		staged := bool(o["staged"].(json.Boolean) or_else false)
		changes_select(v, f.path, f.scope, f.status, staged && f.staged == .Partly)
		w.generation^ += 1
		return ""
	}
	if web && (v.tab_id != tab.id || v.root != root || v.diff_gen == 0) do return "Cannot open this change"
	if web && id == "comment_add" {
		// Only a row of the browser's current authorized diff. No arbitrary
		// Internal command, crop, path, line or snippet from the client.
		if !changes_is_selected(v, f^) || v.diff_loading || v.diff_gen != u64(o["diff_gen"].(json.Integer) or_else 0) do return "Change refreshed"
		row := int(o["row"].(json.Integer) or_else -1)
		lines := strings.split_lines(v.diff, context.temp_allocator)
		if row < 0 || row >= len(lines) do return "Invalid diff row"
		text := string(o["text"].(json.String) or_else "")
		r := run_command(Comment_Add{source = .Code, tab_id = tab.id, file = f.path, line = diff_new_line(v.diff, row), hunk = lines[row], text = text})
		return r.error
	}
	if !changes_is_selected(v, f^) || v.diff_loading || f.credential || f.binary || f.status == 'D' do return web ? "Cannot open this change" : "cannot open this change"
	abs := fmt.tprintf("%s/%s", root, f.path)
	if web {
		// web_change_allowed just checked both paths on this exact listed entry.
		return link_web_effect(command_wire_json(Show_File{path = abs, line = diff_new_line(v.diff, 0)}), false)
	}
	row := cursor(tab.id)
	if row < 0 do return "cannot open this change"
	abs = fs_real(abs)
	if !within(abs, root) || changes_credential(abs) do return "cannot open this path"
	r, _ := ui_native_send(w, Open_File{session = w.desk.current_session, path = abs, line = diff_new_line(v.diff, row)})
	return r.ok ? "" : r.error
}

web_diff_done :: proc(c: Changes_Diff_Done) {
	if c.gen == 0 do return
	rt := viewer
	if rt.changes.diff_gen != c.gen {
		for _, slot in viewports do if slot.rt.changes.diff_gen == c.gen {
			rt = slot.rt
			break
		}
	}
	v := &rt.changes
	if v.tab_id != c.tab_id || v.diff_gen != c.gen || !v.diff_loading do return
	v.diff_loading = false
	delete(v.diff)
	delete(v.notice)
	v.diff, v.notice = "", ""
	if rt == viewer {
		ui_sup.sent_version = ~state.version
		view_stream_mark_dirty()
	}
	_, f := changes_selected(v)
	window := rt == &mac_runtime // the native window's stream: its own paths
	allowed := window ? f != nil && !f.credential && !f.binary : web_change_allowed(v.root, f)
	if !allowed || looks_binary(transmute([]u8)c.text) do return
	if c.err != "" {
		v.notice = strings.clone(uv_red(cut_utf8(c.err, 1024), window))
		return
	}
	// whoever reads it: each projection cuts it to what its client holds (Ui_View_Scope.diff_max)
	v.diff = strings.clone(cut_utf8(uv_red(cut_utf8(c.text, VIEW_DIFF_MAX), window), VIEW_DIFF_MAX))
	if len(c.text) > VIEW_DIFF_MAX do v.notice = strings.clone(DIFF_TRUNCATED)
}
