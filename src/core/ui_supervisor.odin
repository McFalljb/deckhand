package core

// The headless UI host's supervisor (docs/programmable-ide/W01-ARCHITECTURE.md DR-07, §3.4,
// §4.1): while a browser is subscribed to the UI tree the core runs `deckhand-ui-host` (beside
// deckhand-mod-host: Deckhand Core.app/Contents/MacOS/ on macOS, the Linux tarball's folder),
// which composes the bundled ui/ package with the same src/uilua code as the window's local VM.
// The core never links Lua (scripts/check-core-boundary.sh): it speaks JSON lines to the host.
//
// - Config over an inherited fd (--config-fd, an unlinked 0600 file: mod_create_mem_file_fd):
//   the package's bytes as the core read them (O_NOFOLLOW, each file and the whole size-capped),
//   so the host never reads a source from disk. A keepalive pipe (--keepalive-fd): the host exits
//   when the core goes.
// - In (stdin): view.full once, then view.delta with the deck.view selectors that changed
//   (ui_view.odin, a browser's scope), and the browser's ui.subscribe / ui.event / ui.ack /
//   ui.unsubscribe (channel 0 JSON, additive: window_link.odin relays them here), each with
//   "client" set to the link's.
// - Out (stdout): "<client>\t<message>" lines; ui.full / ui.patch / ui.reset go to that client's
//   link verbatim. When the host dies the subscribed browser gets ui.reset{why:"host_restart"}.
// - It stops UI_HOST_IDLE_STOP after the last subscriber went (no idle work).

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:sys/posix"
import "core:time"

FEATURE_UI_TREE :: "ui_tree_v1"
UI_HOST_IDLE_STOP :: 60 * time.Second
UI_HOST_FILE_MAX :: 256 * 1024
UI_HOST_PACKAGE_MAX :: 8 * 1024 * 1024
UI_HOST_LINE_MAX :: 8 * 1024 * 1024
UI_HOST_WRITE_MAX :: 16 * 1024 * 1024 // queued for the host: past this it is stuck, and stopped

Ui_Supervisor :: struct {
	pid:          i32,
	stdin_fd:     posix.FD, // ours to write (the host's stdin)
	stdout_fd:    posix.FD, // ours to read
	keepalive_fd: posix.FD,
	rbuf:         [dynamic]u8,
	wbuf:         [dynamic]u8,
	sent:         map[string]u64, // selector -> the hash the host has
	sent_version: u64,
	subscribers:  map[string]bool, // client ids
	last_sub:     time.Tick, // when the last subscriber left (or the host started)
	bin_override: string, // tests
	dir_override: string, // tests: the ui/ folder
	starts:       int,
	stops:        int,
	resets:       int,
	relayed:      int,
}

ui_sup := Ui_Supervisor {
	stdin_fd     = -1,
	stdout_fd    = -1,
	keepalive_fd = -1,
}

ui_supervisor_running :: proc() -> bool {return ui_sup.pid > 0}

// The link's client id ("w<serial>": a new link is a new client).
ui_supervisor_client_id :: proc() -> string {return fmt.tprintf("w%d", window_link_serial())}

// A browser's ui.* message (window_link.odin): relayed to the host, which starts on the first
// ui.subscribe. obj is the parsed message; type its type.
ui_supervisor_client_message :: proc(obj: json.Object, type: string) {
	client := ui_supervisor_client_id()
	switch type {
	case "ui.subscribe":
		if !ui_supervisor_running() {
			if err := ui_supervisor_start(); err != "" {
				log_ln("Deckhand: the UI host did not start:", err)
				window_link_send(`{"v":1,"type":"ui.reset","why":"host_unavailable"}`)
				return
			}
		}
		if client not_in ui_sup.subscribers do ui_sup.subscribers[strings.clone(client)] = true
	case "ui.unsubscribe":
		if client in ui_sup.subscribers {
			k, _ := delete_key(&ui_sup.subscribers, client)
			delete(k)
			if len(ui_sup.subscribers) == 0 do ui_sup.last_sub = time.tick_now()
		}
	case "ui.event", "ui.ack":
	case:
		return
	}
	if !ui_supervisor_running() do return
	ui_supervisor_views() // the host composes against the State this message saw
	m := make(json.Object, len(obj) + 1, context.temp_allocator)
	for k, v in obj do m[k] = v
	m["client"] = json.String(client)
	text, err := json.marshal(m, {}, context.temp_allocator)
	if err != nil do return
	ui_supervisor_write(string(text))
}

// Each core tick: what changed in deck.view to the host, the host's lines to their clients, a
// host that died reaped (its browser told to subscribe again), an idle host stopped.
ui_supervisor_tick :: proc() {
	if !ui_supervisor_running() do return
	// a browser that went (another link now) is no subscriber
	if len(ui_sup.subscribers) > 0 && (!window_link_web() || ui_supervisor_client_id() not_in ui_sup.subscribers) {
		for k in ui_sup.subscribers do delete(k)
		clear(&ui_sup.subscribers)
		ui_sup.last_sub = time.tick_now()
	}
	st: i32
	if r := posix.waitpid(posix.pid_t(ui_sup.pid), &st, {.NOHANG}); r == posix.pid_t(ui_sup.pid) {
		ui_sup.pid = 0
		ui_supervisor_close()
		if len(ui_sup.subscribers) > 0 {
			ui_sup.resets += 1
			window_link_send(`{"v":1,"type":"ui.reset","why":"host_restart"}`)
		}
		for k in ui_sup.subscribers do delete(k)
		clear(&ui_sup.subscribers)
		return
	}
	if len(ui_sup.subscribers) == 0 && time.tick_since(ui_sup.last_sub) > UI_HOST_IDLE_STOP {
		ui_supervisor_stop()
		return
	}
	ui_supervisor_views()
	ui_supervisor_flush()
	ui_supervisor_read()
}

// view.full (first) or view.delta: the selectors whose JSON changed since the host had them.
@(private = "file")
ui_supervisor_views :: proc() {
	if ui_sup.sent_version == state.version && len(ui_sup.sent) > 0 do return
	scope := Ui_View_Scope{web = true, profile = "desktop", platform = "web"}
	full := len(ui_sup.sent) == 0
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"%s","rev":%d,"views":{{`, full ? "view.full" : "view.delta", state.version)
	n := 0
	for sel in UI_VIEW_SELECTORS {
		if sel == "client" do continue // the host's own, per profile
		text, hash := ui_view_json(&state, sel, scope)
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
	if n > 0 || full do ui_supervisor_write(strings.to_string(b))
}

@(private = "file")
ui_supervisor_write :: proc(line: string) {
	if len(ui_sup.wbuf) + len(line) + 1 > UI_HOST_WRITE_MAX {
		log_ln("Deckhand: the UI host does not read its input: stopped")
		ui_supervisor_stop()
		return
	}
	append(&ui_sup.wbuf, line)
	append(&ui_sup.wbuf, '\n')
	ui_supervisor_flush()
}

@(private = "file")
ui_supervisor_flush :: proc() {
	for len(ui_sup.wbuf) > 0 && ui_sup.stdin_fd >= 0 {
		n := posix.write(ui_sup.stdin_fd, raw_data(ui_sup.wbuf[:]), uint(len(ui_sup.wbuf)))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR do continue
			if e != .EAGAIN && e != .EWOULDBLOCK do ui_supervisor_stop()
			return
		}
		remove_range(&ui_sup.wbuf, 0, int(n))
	}
}

// The host's lines: a client's message to its link (the subscribed browser's only).
@(private = "file")
ui_supervisor_read :: proc() {
	for ui_sup.stdout_fd >= 0 {
		chunk: [65536]u8
		n := posix.read(ui_sup.stdout_fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR do continue
			break
		}
		if n == 0 do break
		append(&ui_sup.rbuf, ..chunk[:n])
		if len(ui_sup.rbuf) > UI_HOST_LINE_MAX {
			log_ln("Deckhand: the UI host sent a line over the limit: stopped")
			ui_supervisor_stop()
			return
		}
	}
	for {
		nl := slice.linear_search(ui_sup.rbuf[:], '\n') or_else -1
		if nl < 0 do break
		line := strings.clone(string(ui_sup.rbuf[:nl]), context.temp_allocator)
		remove_range(&ui_sup.rbuf, 0, nl + 1)
		client, msg, ok := ui_supervisor_split(line)
		if !ok do continue
		if client in ui_sup.subscribers && client == ui_supervisor_client_id() && window_link_web() {
			ui_sup.relayed += 1
			window_link_send(msg)
		}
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

// The bundled ui/ folder: Core.app's Resources/ui (beside it, or from the app's MacOS/), the
// tarball's ui/, a dev build's repository ui/ (build/../ui).
ui_host_ui_dir_find :: proc() -> string {
	if ui_sup.dir_override != "" do return ui_sup.dir_override
	exe := holder_own_exe()
	if exe == "" do return ""
	dir := filepath.dir(exe)
	for cand in ([]string{fmt.tprintf("%s/../Resources/ui", dir), fmt.tprintf("%s/../Helpers/Deckhand Core.app/Contents/Resources/ui", dir), fmt.tprintf("%s/ui", dir), fmt.tprintf("%s/../ui", dir)}) {
		if os.is_file(fmt.tprintf("%s/api.lua", cand)) do return cand
	}
	return ""
}

// The package JSON ({"files":[{path, provider, trust, source}]}) of the ui/ folder at root:
// .lua files only, O_NOFOLLOW (a link is refused), each under UI_HOST_FILE_MAX, the whole
// under UI_HOST_PACKAGE_MAX. Temp.
ui_host_package_json :: proc(root: string) -> (text: string, err: string) {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"files":[`)
	n, total := 0, 0
	walk :: proc(b: ^strings.Builder, dir, rel: string, depth: int, n, total: ^int) -> string {
		if depth > 6 do return "folders nested too deeply"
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
				if e := walk(b, fmt.tprintf("%s/%s", dir, name), child, depth + 1, n, total); e != "" do return e
				continue
			}
			if !posix.S_ISREG(st.st_mode) || !strings.has_suffix(name, ".lua") do continue
			if st.st_size < 0 || int(st.st_size) > UI_HOST_FILE_MAX || total^ + int(st.st_size) > UI_HOST_PACKAGE_MAX do return fmt.tprintf("%s: over the size limit", child)
			ffd := posix.openat(fd, cname, {.NOFOLLOW, .CLOEXEC})
			if ffd < 0 do return fmt.tprintf("%s: cannot open", child)
			buf := make([]u8, int(st.st_size), context.temp_allocator)
			got := 0
			for got < len(buf) {
				r := posix.read(ffd, &buf[got], uint(len(buf)) - uint(got))
				if r < 0 && posix.errno() == .EINTR do continue
				if r <= 0 do break
				got += int(r)
			}
			posix.close(ffd)
			total^ += got
			slash := strings.index_byte(child, '/')
			provider := slash > 0 ? child[:slash] : "deckhand"
			if n^ > 0 do strings.write_byte(b, ',')
			n^ += 1
			strings.write_string(b, `{"path":`)
			json_quote(b, child)
			strings.write_string(b, `,"provider":`)
			json_quote(b, provider)
			strings.write_string(b, `,"trust":"bundled","source":`)
			json_quote(b, string(buf[:got]))
			strings.write_byte(b, '}')
		}
		return ""
	}
	if e := walk(&b, root, "", 0, &n, &total); e != "" do return "", e
	if n == 0 do return "", "the ui folder has no .lua files"
	strings.write_string(&b, "]}")
	return strings.to_string(b), ""
}

// Starts the host. "" or why not.
ui_supervisor_start :: proc() -> string {
	bin := ui_host_bin_find()
	if bin == "" do return "deckhand-ui-host not found"
	root := ui_host_ui_dir_find()
	if root == "" do return "the bundled ui/ folder not found"
	pkg, perr := ui_host_package_json(root)
	if perr != "" do return perr
	cb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&cb, `{{"package":%s,"look":"deckhand.study06","light":%v,"platform":"web"}}`, pkg, theme_is_light())
	cfg_fd, cok := mod_create_mem_file_fd(strings.to_string(cb))
	if !cok do return "cannot make the config fd"
	posix.fcntl(cfg_fd, .SETFD, 0)
	in_p, out_p, ka_p: [2]posix.FD
	if posix.pipe(&in_p) != .OK {
		posix.close(cfg_fd)
		return "cannot make a pipe"
	}
	if posix.pipe(&out_p) != .OK {
		posix.close(cfg_fd); posix.close(in_p[0]); posix.close(in_p[1])
		return "cannot make a pipe"
	}
	if posix.pipe(&ka_p) != .OK {
		posix.close(cfg_fd); posix.close(in_p[0]); posix.close(in_p[1]); posix.close(out_p[0]); posix.close(out_p[1])
		return "cannot make a pipe"
	}
	for fd in ([]posix.FD{in_p[1], out_p[0], ka_p[1]}) do posix.fcntl(fd, .SETFD, posix.FD_CLOEXEC)
	cbin := strings.clone_to_cstring(bin, context.temp_allocator)
	cfg_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(cfg_fd)), context.temp_allocator)
	ka_arg := strings.clone_to_cstring(fmt.tprintf("%d", int(ka_p[0])), context.temp_allocator)
	argv := [6]cstring{cbin, "--config-fd", cfg_arg, "--keepalive-fd", ka_arg, nil}
	pid := posix.fork()
	if pid < 0 {
		for fd in ([]posix.FD{cfg_fd, in_p[0], in_p[1], out_p[0], out_p[1], ka_p[0], ka_p[1]}) do posix.close(fd)
		return "fork failed"
	}
	if pid == 0 {
		// the child: async-signal-safe calls only
		posix.dup2(in_p[0], 0)
		posix.dup2(out_p[1], 1)
		for fd := posix.FD(3); fd < posix.FD(1024); fd += 1 {
			if fd == cfg_fd || fd == ka_p[0] do continue
			posix.close(fd)
		}
		posix.execv(cbin, raw_data(argv[:]))
		posix._exit(127)
	}
	posix.close(cfg_fd)
	posix.close(in_p[0])
	posix.close(out_p[1])
	posix.close(ka_p[0])
	for fd in ([]posix.FD{in_p[1], out_p[0]}) {
		fl := posix.fcntl(fd, .GETFL)
		if fl >= 0 do posix.fcntl(fd, .SETFL, fl | i32(posix.O_NONBLOCK))
	}
	ui_sup.pid, ui_sup.stdin_fd, ui_sup.stdout_fd, ui_sup.keepalive_fd = i32(pid), in_p[1], out_p[0], ka_p[1]
	ui_sup.last_sub = time.tick_now()
	ui_sup.starts += 1
	for k in ui_sup.sent do delete(k)
	clear(&ui_sup.sent)
	ui_sup.sent_version = 0
	return ""
}

@(private = "file")
ui_supervisor_close :: proc() {
	for fd in ([]^posix.FD{&ui_sup.stdin_fd, &ui_sup.stdout_fd, &ui_sup.keepalive_fd}) {
		if fd^ >= 0 do posix.close(fd^)
		fd^ = -1
	}
	clear(&ui_sup.rbuf)
	clear(&ui_sup.wbuf)
	for k in ui_sup.sent do delete(k)
	clear(&ui_sup.sent)
}

// Stops the host (its keepalive closes: it exits), and reaps it.
ui_supervisor_stop :: proc() {
	if ui_sup.pid <= 0 do return
	pid := ui_sup.pid
	ui_sup.pid = 0
	ui_supervisor_close()
	posix.kill(posix.pid_t(pid), .SIGTERM)
	st: i32
	for i := 0; i < 50; i += 1 {
		if posix.waitpid(posix.pid_t(pid), &st, {.NOHANG}) != 0 do break
		time.sleep(10 * time.Millisecond)
	}
	ui_sup.stops += 1
	for k in ui_sup.subscribers do delete(k)
	clear(&ui_sup.subscribers)
}
