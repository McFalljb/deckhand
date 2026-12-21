package deckhand_mod_host

// Supervised sandboxed mod host process (`deckhand-mod-host`, #191 item 5): runs each mod's
// worker/main.js in src/js_sandbox, and until Lua goes, an init.lua in src/lua_sandbox.
//
// Security invariants:
// - Receives bootstrap config (socket_path, keepalive_fd, mods: [{id, source, token, caps, lang?, events?}])
//   EXCLUSIVELY over an inherited fd (`--config-fd <N>`), closing it immediately after read.
//   Tokens NEVER appear in argv or environment variables, and the host never reads a worker from disk.
// - Monitors `--keepalive-fd <M>` via poll(); exits immediately on EOF/HUP when core dies or upgrades.
// - Each mod runs in its own isolated `js_sandbox.Mod_VM` with its own `.Mod` socket connection.
// - `deck.on` and `deck.action` are load-time only; handler errors are reported to core via
//   `mod_report_error` so core enforces the 3-error auto-disable rule. A VM that ran out of memory is
//   replaced by a new one from the same approved source: that mod's state starts over. When core
//   disabled the mod, or the source no longer loads, the mod leaves this process instead. So it does
//   at MAX_STRIKES errors in a row counted here: core refuses the report of a mod without display.
// - Only the events mod.toml declares are dispatched (js.event_declared), whatever the worker does.
// - An exec mod hears mod.exec.done for its own execs without subscribing (core delivers it to
//   its token's connection only), so `deck.exec` callbacks run without read_state.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"
import jg "../../src/jsonguard"
import js "../../src/js_sandbox"
import lua "../../src/lua_sandbox" // LEGACY-LUA (W5-B: delete)

PROTOCOL_VERSION :: 1
CONFIG_MAX_BYTES :: 8 * 1024 * 1024
SCRIPT_MAX_BYTES :: 256 * 1024
MAX_STRIKES      :: 3 // core's MOD_BLAME_LIMIT (src/core/mod_host.odin)
LINE_MAX_BYTES   :: 16 * 1024 * 1024 // a mod.exec.done line: 1 MiB of stdout and of stderr, JSON-escaped

Mod_Entry :: struct {
	id:                string,
	token:             string,
	has_read_state:    bool,
	fd:                posix.FD,
	open:              bool,
	buf:               [dynamic]u8,
	scanned:           int, // the first bytes of buf, known to hold no newline (buf_take_line)
	req_seq:           int,
	last_seq:          u64,
	dropped_at_seq:    u64,
	had_dropped:       bool,
	report_ok_pending: bool,
	strikes:           int, // handler errors since a handler last worked
	source:            string,
	events:            Maybe([]string), // mod.toml's [[events]]; nil: none declared
	vm:                ^js.Mod_VM,
	lua_vm:            ^lua.Mod_VM, // LEGACY-LUA (W5-B: delete)
	pending_events:    [dynamic]string, // events arrived while waiting for a synchronous reply
	sock_path:         string,
	reply:             string, // the last deck.call's, until the next one (heap)
}

@(private = "file")
read_fd_all :: proc(fd: posix.FD, max_bytes: int, allocator := context.allocator) -> (string, bool) {
	buf := make([dynamic]u8, 0, 1024, allocator)
	chunk: [4096]u8
	for {
		n := posix.read(fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		if len(buf) + int(n) > max_bytes do return "", false
		append(&buf, ..chunk[:n])
	}
	return string(buf[:]), true
}

@(private = "file")
sock_connect :: proc(path: string) -> (posix.FD, bool) {
	addr: posix.sockaddr_un
	if len(path) == 0 || len(path) >= len(addr.sun_path) do return -1, false
	addr.sun_family = .UNIX
	for i in 0 ..< len(path) do addr.sun_path[i] = c.char(path[i])
	when ODIN_OS == .Darwin do addr.sun_len = u8(size_of(addr))
	fd := posix.socket(.UNIX, .STREAM)
	if fd < 0 do return -1, false
	posix.fcntl(fd, .SETFD, posix.FD_CLOEXEC)
	when ODIN_OS == .Darwin {
		one: c.int = 1
		SO_NOSIGPIPE :: 0x1022
		posix.setsockopt(fd, posix.SOL_SOCKET, posix.Sock_Option(SO_NOSIGPIPE), &one, size_of(one))
	}
	if posix.connect(fd, (^posix.sockaddr)(&addr), size_of(addr)) != .OK {
		posix.close(fd)
		return -1, false
	}
	fl := posix.fcntl(fd, .GETFL)
	if fl >= 0 do posix.fcntl(fd, .SETFL, fl | i32(posix.O_NONBLOCK))
	return fd, true
}

@(private = "file")
sock_send_line :: proc(fd: posix.FD, line: string, timeout_ms := 5000) -> bool {
	payload := strings.concatenate({line, "\n"}, context.temp_allocator)
	rest := transmute([]u8)payload
	start := time.tick_now()
	flags: posix.Msg_Flags
	when ODIN_OS == .Linux {
		flags += {.NOSIGNAL}
	}
	for len(rest) > 0 {
		left := timeout_ms - int(time.duration_milliseconds(time.tick_since(start)))
		if left <= 0 do return false
		pfd := posix.pollfd{fd = fd, events = {.OUT}}
		pr := posix.poll(&pfd, 1, c.int(min(left, 200)))
		if pr < 0 && posix.errno() != .EINTR do return false
		if pr <= 0 do continue
		n := posix.send(fd, raw_data(rest), len(rest), flags)
		if n < 0 {
			e := posix.errno()
			if e == .EINTR || e == .EAGAIN || e == .EWOULDBLOCK do continue
			return false
		}
		if n == 0 do return false
		rest = rest[n:]
	}
	return true
}

// The first complete line in m.buf, taken out (temp). Only bytes not searched before are searched:
// a 16 MiB line read 8 KiB at a time is not searched again from its start after each read.
@(private = "file")
buf_take_line :: proc(m: ^Mod_Entry) -> (line: string, ok: bool) {
	m.scanned = min(m.scanned, len(m.buf))
	idx := strings.index_byte(string(m.buf[m.scanned:]), '\n')
	if idx < 0 {
		m.scanned = len(m.buf)
		return "", false
	}
	idx += m.scanned
	line = strings.clone(strings.trim_right(string(m.buf[:idx]), "\r"), context.temp_allocator)
	remove_range(&m.buf, 0, idx + 1)
	m.scanned = 0
	return line, true
}

@(private = "file")
sock_next_line :: proc(m: ^Mod_Entry, timeout_ms := 5000) -> (line: string, ok: bool, eof: bool) {
	start := time.tick_now()
	for {
		if out, got := buf_take_line(m); got do return out, true, false
		left := timeout_ms - int(time.duration_milliseconds(time.tick_since(start)))
		if left <= 0 do return "", false, false
		pfd := posix.pollfd{fd = m.fd, events = {.IN}}
		pr := posix.poll(&pfd, 1, c.int(min(left, 200)))
		if pr < 0 && posix.errno() != .EINTR do return "", false, true
		if pr <= 0 do continue
		chunk: [8192]u8
		n := posix.read(m.fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR || e == .EAGAIN || e == .EWOULDBLOCK do continue
			return "", false, true
		}
		if n == 0 do return "", false, true
		append(&m.buf, ..chunk[:n])
		if len(m.buf) > LINE_MAX_BYTES do return "", false, true
	}
}

@(private = "file")
write_json_quoted :: proc(b: ^strings.Builder, s: string) {
	strings.write_byte(b, '"')
	for i in 0 ..< len(s) {
		ch := s[i]
		switch ch {
		case '"':  strings.write_string(b, `\"`)
		case '\\': strings.write_string(b, `\\`)
		case '\n': strings.write_string(b, `\n`)
		case '\r': strings.write_string(b, `\r`)
		case '\t': strings.write_string(b, `\t`)
		case:
			if ch < 0x20 {
				fmt.sbprintf(b, `\u%04x`, ch)
			} else {
				strings.write_byte(b, ch)
			}
		}
	}
	strings.write_byte(b, '"')
}

@(private = "file")
parse_json_obj :: proc(s: string, allocator := context.temp_allocator) -> (json.Object, bool) {
	v, err := jg.parse_string(s, .JSON, true, allocator)
	if err != nil do return nil, false
	o, ok := v.(json.Object)
	return o, ok
}

@(private = "file")
mod_subscribe :: proc(m: ^Mod_Entry, use_since := true) {
	if !m.open || !m.has_read_state do return
	sb := strings.builder_make(context.temp_allocator)
	if use_since && m.last_seq > 0 {
		fmt.sbprintf(&sb, `{{"id":"sub","v":1,"type":"subscribe","since":%d}}`, m.last_seq)
	} else {
		strings.write_string(&sb, `{"id":"sub","v":1,"type":"subscribe"}`)
	}
	if !sock_send_line(m.fd, strings.to_string(sb)) do return

	start := time.tick_now()
	for {
		left := 5000 - int(time.duration_milliseconds(time.tick_since(start)))
		if left <= 0 do break
		sline, sgot, _ := sock_next_line(m, left)
		if !sgot do break
		so, sook := parse_json_obj(sline)
		if !sook do continue
		msg_type, _ := so["type"].(json.String)
		id_s, _ := so["id"].(json.String)
		if string(msg_type) == "result" && string(id_s) == "sub" {
			if sres, srok := so["result"].(json.Object); srok {
				if sdata, sdok := sres["data"].(json.Object); sdok {
					if seq_v, seq_ok := sdata["seq"].(json.Integer); seq_ok && seq_v > 0 && u64(seq_v) > m.last_seq {
						m.last_seq = u64(seq_v)
					}
				}
			}
			break
		}
		// Queue any non-reply lines (such as replayed events) so they are dispatched in order.
		append(&m.pending_events, strings.clone(sline, runtime.heap_allocator()))
	}
}

@(private = "file")
mod_connect_and_hello :: proc(m: ^Mod_Entry, sock_path: string) -> bool {
	if m.open {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
	}
	clear(&m.buf)
	m.scanned = 0
	fd, cok := sock_connect(sock_path)
	if !cok do return false
	m.fd, m.open = fd, true

	hb := strings.builder_make(context.temp_allocator)
	strings.write_string(&hb, `{"id":"h","v":1,"type":"hello","token":`)
	write_json_quoted(&hb, m.token)
	strings.write_byte(&hb, '}')
	if !sock_send_line(m.fd, strings.to_string(hb)) {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
		return false
	}
	line, got, _ := sock_next_line(m, 5000)
	if !got {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
		return false
	}
	o, ook := parse_json_obj(line)
	if !ook {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
		return false
	}
	res, rok := o["result"].(json.Object)
	if !rok {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
		return false
	}
	ok_v, bok := res["ok"].(json.Boolean)
	if !bok || !bool(ok_v) {
		posix.close(m.fd)
		m.fd = -1
		m.open = false
		return false
	}

	// Subscribe to semantic events if this mod holds read_state (replaying gaps via since=<last_seq>).
	mod_subscribe(m, use_since = true)
	return true
}

@(private = "file")
mod_send_command :: proc(m: ^Mod_Entry, cmd_json: string, timeout_ms := 35_000) -> (reply_json: string, err: string) {
	if !m.open do return "", "mod socket is closed"
	m.req_seq += 1
	req_id_str := fmt.tprintf("m%d", m.req_seq)
	wire := fmt.tprintf(`{{"id":"%s","v":%d,"type":"command","command":%s}}`, req_id_str, PROTOCOL_VERSION, cmd_json)
	if !sock_send_line(m.fd, wire, 5000) {
		return "", "failed to send command"
	}

	pending_rid: i64 = -1
	start := time.tick_now()
	for {
		left := timeout_ms - int(time.duration_milliseconds(time.tick_since(start)))
		if left <= 0 do return "", "command timed out"
		line, got, eof := sock_next_line(m, left)
		if !got {
			if eof do return "", "core closed connection"
			return "", "command timed out"
		}
		o, ook := parse_json_obj(line)
		if !ook do continue
		msg_type, _ := o["type"].(json.String)
		if string(msg_type) == "result" {
			id_s, _ := o["id"].(json.String)
			if string(id_s) == req_id_str {
				res_obj, rok := o["result"].(json.Object)
				if !rok do return "", "malformed result"
				if pend, pok := res_obj["pending"].(json.Boolean); pok && bool(pend) {
					if rid, rid_ok := o["request_id"].(json.Integer); rid_ok {
						pending_rid = i64(rid)
						continue
					}
				}
				if raw_res, merr := json.marshal(res_obj, {}, context.temp_allocator); merr == nil {
					return strings.clone(string(raw_res), context.temp_allocator), ""
				}
				return `{"ok":true}`, ""
			}
		} else if string(msg_type) == "event" {
			ev_name, _ := o["event"].(json.String)
			if pending_rid >= 0 && string(ev_name) == "finished" {
				if rid, rid_ok := o["request_id"].(json.Integer); rid_ok && i64(rid) == pending_rid {
					res_obj, rok := o["result"].(json.Object)
					if !rok do return "", "malformed finished event"
					if raw_res, merr := json.marshal(res_obj, {}, context.temp_allocator); merr == nil {
						return strings.clone(string(raw_res), context.temp_allocator), ""
					}
					return `{"ok":true}`, ""
				}
			}
			// Queue other events that arrived mid-call so we dispatch them right after
			append(&m.pending_events, strings.clone(line, runtime.heap_allocator()))
		}
	}
}

@(private = "file")
mod_call_bridge :: proc(ud: rawptr, cmd_json: string) -> (reply_json: string, err: string) {
	m := (^Mod_Entry)(ud)
	runtime.DEFAULT_TEMP_ALLOCATOR_TEMP_GUARD() // a run may make many calls before the loop frees temp
	timeout_ms := 35_000
	if strings.contains(cmd_json, `"mod_ui_prompt"`) {
		if o, ok := parse_json_obj(cmd_json); ok {
			if t, tok := o["type"].(json.String); tok && string(t) == "mod_ui_prompt" {
				pt := 30_000
				if tv, tvok := o["timeout_ms"].(json.Integer); tvok && tv > 0 {
					pt = min(int(tv), 60_000)
				}
				timeout_ms = pt + 5_000
			}
		}
	}
	reply_json, err = mod_send_command(m, cmd_json, timeout_ms)
	delete(m.reply, runtime.heap_allocator())
	m.reply = strings.clone(reply_json, runtime.heap_allocator())
	return m.reply, err // err: always a literal
}

@(private = "file")
mod_log_bridge :: proc(ud: rawptr, line: string) {
	m := (^Mod_Entry)(ud)
	fmt.eprintfln("[mod:%s] %s", m.id, line)
}

// disabled: core turned the mod off for it (the third error in a row). answered: core said which.
@(private = "file")
mod_report_error_to_core :: proc(m: ^Mod_Entry, kind, err_msg: string) -> (disabled, answered: bool) {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"type":"mod_report_error","kind":`)
	write_json_quoted(&b, kind)
	strings.write_string(&b, `,"error":`)
	write_json_quoted(&b, err_msg)
	strings.write_byte(&b, '}')
	reply, err := mod_send_command(m, strings.to_string(b), 5000)
	if err != "" do return false, false
	o, _ := parse_json_obj(reply)
	data, _ := o["data"].(json.Object)
	off, _ := data["disabled"].(json.Boolean)
	return bool(off), true
}

// Runs the mod's source in a new VM; "" when it loaded.
@(private = "file")
mod_load :: proc(m: ^Mod_Entry, is_lua: bool) -> (err: string) {
	if is_lua { // LEGACY-LUA (W5-B: delete)
		m.lua_vm, err = lua.mod_vm_create(m.id, m.source, fmt.tprintf("@%s/init.lua", m.id), {call_fn = mod_call_bridge, call_ud = m, log_fn = mod_log_bridge, log_ud = m}, context.temp_allocator)
		return
	}
	m.vm, err = js.mod_vm_create(m.source, fmt.tprintf("%s/worker/main.js", m.id), {events = m.events, call_fn = mod_call_bridge, call_ud = m, log_fn = mod_log_bridge, log_ud = m}, context.temp_allocator)
	return
}

@(private = "file")
mod_dispatch :: proc(m: ^Mod_Entry, event, line, action_id: string) -> (ok, ran: bool, err: string) {
	if m.lua_vm != nil { // LEGACY-LUA (W5-B: delete)
		ok, err = lua.mod_vm_dispatch(m.lua_vm, event, line, action_id, context.temp_allocator)
		return ok, m.lua_vm.last_ran, err
	}
	ok, err = js.mod_vm_dispatch(m.vm, event, line, action_id, context.temp_allocator)
	return ok, m.vm.last_ran, err
}

@(private = "file")
mod_unload :: proc(m: ^Mod_Entry) {
	js.mod_vm_destroy(m.vm)
	m.vm = nil
	if m.lua_vm != nil do lua.mod_vm_destroy(m.lua_vm) // LEGACY-LUA (W5-B: delete)
	m.lua_vm = nil
}

// The mod is done in this process: main's loop removes an entry that is not open (mods_remove).
@(private = "file")
mod_close :: proc(m: ^Mod_Entry) {
	mod_unload(m)
	if m.open do posix.close(m.fd)
	m.fd, m.open = -1, false
	for ev in m.pending_events do delete(ev, runtime.heap_allocator())
	clear(&m.pending_events)
	clear(&m.buf)
	delete(m.reply, runtime.heap_allocator())
	m.reply = ""
}

@(private = "file")
mods_remove :: proc(mods: ^[dynamic]^Mod_Entry, i: int) {
	m := mods[i]
	assert(!m.open && m.vm == nil && m.lua_vm == nil && m.reply == "", "a mod leaves only through mod_close")
	ordered_remove(mods, i)
}

// After a handler's error: the mod leaves when it is not to run any more; else a VM that ran out of
// memory is replaced.
@(private = "file")
mod_after_error :: proc(m: ^Mod_Entry, disabled, answered: bool) {
	if disabled || m.strikes >= MAX_STRIKES {
		mod_close(m)
		return
	}
	if m.vm == nil || !js.mod_vm_dead(m.vm) do return
	mod_unload(m)
	// Disabling a mod revokes its token, which may close the connection before the answer: then a new
	// hello tells whether the token still holds.
	if !answered && !mod_connect_and_hello(m, m.sock_path) {
		mod_close(m)
		return
	}
	if why := mod_load(m, false); why != "" {
		mod_report_error_to_core(m, "load", why)
		mod_close(m)
	}
}

@(private = "file")
mod_dispatch_event_line :: proc(m: ^Mod_Entry, line: string) {
	o, ook := parse_json_obj(line)
	if !ook do return
	msg_type, _ := o["type"].(json.String)
	if string(msg_type) != "event" do return
	if seq_v, sok := o["seq"].(json.Integer); sok && seq_v > 0 && u64(seq_v) > m.last_seq {
		m.last_seq = u64(seq_v)
	}
	ev_name, _ := o["event"].(json.String)
	if len(ev_name) == 0 || string(ev_name) == "finished" do return
	if string(ev_name) == "dropped" {
		if m.had_dropped && m.last_seq == m.dropped_at_seq {
			m.had_dropped = false
			mod_subscribe(m, use_since = false)
		} else {
			m.had_dropped = true
			m.dropped_at_seq = m.last_seq
			mod_subscribe(m, use_since = true)
		}
		return
	}
	if m.had_dropped && m.last_seq > m.dropped_at_seq {
		m.had_dropped = false
	}

	action_id := ""
	if string(ev_name) == "mod.action" {
		target_mod, _ := o["mod_id"].(json.String)
		if string(target_mod) != m.id do return
		aid, _ := o["action_id"].(json.String)
		action_id = string(aid)
	}

	if !js.event_declared(m.events, string(ev_name)) do return
	ok, ran, derr := mod_dispatch(m, string(ev_name), line, action_id)
	if !ok {
		m.report_ok_pending = true
		m.strikes += 1
		mod_after_error(m, mod_report_error_to_core(m, "handler", derr))
	} else if ran {
		m.strikes = 0
		if m.report_ok_pending {
			m.report_ok_pending = false
			mod_report_error_to_core(m, "ok", "")
		}
	}
}

// Dispatches every event already queued in m.pending_events and every complete newline-terminated
// line already buffered in m.buf (e.g. events read into m.buf behind a synchronous reply in
// sock_next_line) in FIFO order before blocking in poll(). Stops when the mod was closed (mod_close).
@(private = "file")
mod_drain_queued :: proc(m: ^Mod_Entry, a: runtime.Allocator) {
	for m.open {
		progressed := false
		for len(m.pending_events) > 0 {
			ev := m.pending_events[0]
			ordered_remove(&m.pending_events, 0)
			mod_dispatch_event_line(m, ev)
			delete(ev, a)
			progressed = true
		}
		if line, got := buf_take_line(m); got {
			mod_dispatch_event_line(m, line)
			progressed = true
		}
		if !progressed do break
	}
}

@(private = "file")
keepalive_closed :: proc(ka_fd: posix.FD) -> bool {
	if ka_fd < 0 do return false
	pfd := posix.pollfd{fd = ka_fd, events = {.IN}}
	r := posix.poll(&pfd, 1, 0)
	if r < 0 do return posix.errno() != .EINTR
	if r == 0 do return false
	if .HUP in pfd.revents || .ERR in pfd.revents || .NVAL in pfd.revents do return true
	if .IN in pfd.revents {
		buf: [16]u8
		n := posix.read(ka_fd, raw_data(buf[:]), len(buf))
		if n == 0 do return true
	}
	return false
}

main :: proc() {
	config_fd: posix.FD = -1
	keepalive_fd: posix.FD = -1
	check_path := ""
	check_lua := false // LEGACY-LUA (W5-B: delete)

	args := os.args[1:]
	for i := 0; i < len(args); i += 1 {
		if args[i] == "--check" && i + 1 < len(args) {
			check_path = args[i + 1]
			i += 1
		} else if args[i] == "--lua" {
			check_lua = true
		} else if args[i] == "--config-fd" && i + 1 < len(args) {
			if v, ok := strconv.parse_int(args[i + 1], 10); ok do config_fd = posix.FD(v)
			i += 1
		} else if args[i] == "--keepalive-fd" && i + 1 < len(args) {
			if v, ok := strconv.parse_int(args[i + 1], 10); ok do keepalive_fd = posix.FD(v)
			i += 1
		}
	}
	if check_path != "" {
		src := ""
		rok := false
		if check_path == "-" {
			src, rok = read_fd_all(posix.FD(0), SCRIPT_MAX_BYTES, context.temp_allocator)
			if !rok {
				fmt.eprintln("failed to read the source from stdin")
				os.exit(1)
			}
		} else {
			cpath := strings.clone_to_cstring(check_path, context.temp_allocator)
			fd := posix.open(cpath, {.NOFOLLOW, .NONBLOCK, .CLOEXEC})
			if fd < 0 {
				fmt.eprintln("cannot open the file for syntax check")
				os.exit(1)
			}
			st: posix.stat_t
			if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) || st.st_size < 0 || int(st.st_size) > SCRIPT_MAX_BYTES {
				posix.close(fd)
				fmt.eprintln("not a regular file within the size limit")
				os.exit(1)
			}
			src, rok = read_fd_all(fd, SCRIPT_MAX_BYTES, context.temp_allocator)
			posix.close(fd)
			if !rok {
				fmt.eprintln("failed to read the file")
				os.exit(1)
			}
		}
		ok, err := js.check_syntax(src, "worker/main.js", context.temp_allocator)
		if check_lua do ok, err = lua.mod_vm_check_syntax(src, "@init.lua", context.temp_allocator) // LEGACY-LUA (W5-B: delete)
		if !ok {
			fmt.eprintln(err)
			os.exit(1)
		}
		os.exit(0)
	}
	if config_fd < 0 {
		fmt.eprintln("deckhand-mod-host: --config-fd is required")
		os.exit(2)
	}

	cfg_raw, rok := read_fd_all(config_fd, CONFIG_MAX_BYTES, runtime.heap_allocator())
	posix.close(config_fd) // close bootstrap pipe immediately after reading
	if !rok || len(cfg_raw) == 0 {
		fmt.eprintln("deckhand-mod-host: failed to read config from --config-fd")
		os.exit(2)
	}

	cfg_obj, cok := parse_json_obj(cfg_raw, runtime.heap_allocator())
	if !cok {
		fmt.eprintln("deckhand-mod-host: invalid bootstrap config JSON")
		os.exit(2)
	}
	sock_v, sok := cfg_obj["socket_path"].(json.String)
	if !sok || len(sock_v) == 0 {
		fmt.eprintln("deckhand-mod-host: missing socket_path")
		os.exit(2)
	}
	sock_path := string(sock_v)
	if keepalive_fd < 0 {
		if kf, kok := cfg_obj["keepalive_fd"].(json.Integer); kok && kf >= 0 {
			keepalive_fd = posix.FD(kf)
		}
	}
	mods_arr, mok := cfg_obj["mods"].(json.Array)
	if !mok || len(mods_arr) == 0 {
		os.exit(0)
	}

	a := runtime.heap_allocator()
	mods := make([dynamic]^Mod_Entry, 0, len(mods_arr), a)
	for item in mods_arr {
		mo, is_o := item.(json.Object)
		if !is_o do continue
		id_s, id_ok := mo["id"].(json.String)
		src_s, src_ok := mo["source"].(json.String)
		tok_s, tok_ok := mo["token"].(json.String)
		if !id_ok || !src_ok || !tok_ok do continue

		has_rs := false
		if caps_arr, cap_ok := mo["caps"].(json.Array); cap_ok {
			for cv in caps_arr {
				if cs, cs_ok := cv.(json.String); cs_ok && string(cs) == "read_state" {
					has_rs = true
					break
				}
			}
		}

		m := new(Mod_Entry, a)
		m.id = strings.clone(string(id_s), a)
		m.token = strings.clone(string(tok_s), a)
		m.sock_path = sock_path
		m.has_read_state = has_rs
		m.fd = -1
		m.report_ok_pending = true
		m.buf = make([dynamic]u8, 0, 1024, a)
		m.pending_events = make([dynamic]string, 0, 4, a)

		if !mod_connect_and_hello(m, sock_path) {
			fmt.eprintfln("deckhand-mod-host: failed to connect mod %s", m.id)
			continue
		}
		m.source = strings.clone(string(src_s), a)
		if evs, declared := mo["events"].(json.Array); declared {
			events := make([]string, len(evs), a)
			for v, k in evs {
				name, _ := v.(json.String)
				events[k] = strings.clone(string(name), a)
			}
			m.events = events
		}
		lang, _ := mo["lang"].(json.String)
		verr := "the worker is empty or exceeds the size limit"
		if len(m.source) > 0 && len(m.source) <= SCRIPT_MAX_BYTES do verr = mod_load(m, string(lang) != "js")
		if verr != "" {
			mod_report_error_to_core(m, "load", verr)
			mod_close(m)
			continue
		}
		append(&mods, m)
	}

	if len(mods) == 0 {
		os.exit(0)
	}

	// Event loop: poll keepalive_fd + all mod sockets
	for len(mods) > 0 {
		free_all(context.temp_allocator)
		if keepalive_closed(keepalive_fd) do break

		// Drain events queued during synchronous deck.call replies and any complete lines already
		// buffered in m.buf before blocking in poll().
		for i := 0; i < len(mods); {
			mod_drain_queued(mods[i], a)
			if mods[i].open do i += 1
			else do mods_remove(&mods, i)
		}
		if len(mods) == 0 do break

		pfds := make([dynamic]posix.pollfd, 0, len(mods) + 1, context.temp_allocator)
		if keepalive_fd >= 0 {
			append(&pfds, posix.pollfd{fd = keepalive_fd, events = {.IN}})
		}
		for m in mods {
			append(&pfds, posix.pollfd{fd = m.fd, events = {.IN}})
		}

		pr := posix.poll(raw_data(pfds[:]), posix.nfds_t(len(pfds)), 250)
		if pr < 0 {
			if posix.errno() == .EINTR do continue
			break
		}
		if pr == 0 do continue

		offset := 0
		if keepalive_fd >= 0 {
			ka_rev := pfds[0].revents
			if .HUP in ka_rev || .ERR in ka_rev || .NVAL in ka_rev do break
			if .IN in ka_rev {
				buf: [16]u8
				if posix.read(keepalive_fd, raw_data(buf[:]), len(buf)) == 0 do break
			}
			offset = 1
		}

		i := 0
		for i < len(mods) {
			m := mods[i]
			rev := pfds[offset + i].revents
			if .IN in rev || .HUP in rev || .ERR in rev {
				chunk: [8192]u8
				n := posix.read(m.fd, raw_data(chunk[:]), len(chunk))
				if n > 0 {
					append(&m.buf, ..chunk[:n])
					mod_drain_queued(m, a)
					if !m.open {
						mods_remove(&mods, i)
						break
					}
				} else if n == 0 || (n < 0 && posix.errno() != .EAGAIN && posix.errno() != .EWOULDBLOCK && posix.errno() != .EINTR) {
					// Disconnected: try reconnecting once with since=<last_seq>; if token revoked, drop mod.
					if keepalive_closed(keepalive_fd) {
						os.exit(0)
					}
					if !mod_connect_and_hello(m, sock_path) {
						mod_close(m)
						mods_remove(&mods, i)
						break
					}
				}
			}
			i += 1
		}
	}

	for m in mods {
		if m.open do posix.close(m.fd)
		mod_unload(m)
	}
	os.exit(0)
}
