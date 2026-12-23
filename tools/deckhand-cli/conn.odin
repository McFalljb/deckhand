package deckhand_cli

// Deckhand's control socket, client side (Deckhand docs/PROTOCOL.md §1–2): NDJSON over the Unix
// socket in DECKHAND_SOCKET. One hello with the Claude tab's token (DECKHAND_CLAUDE_TOKEN,
// multi-use; never printed or logged), then commands one at a time; a `pending` reply is closed
// by a `finished` event with its request_id. Closing the connection (exit, a timeout) makes
// Deckhand cancel what this connection still runs.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:time"

PROTOCOL_VERSION :: 1
NOT_JSON :: "Deckhand sent a line this command cannot read (not valid JSON)"

Transport :: struct {
	// sends one command object (JSON) and returns its final result; err: our own words
	call:  proc(t: ^Transport, cmd: string, timeout_ms: int) -> (result: json.Object, err: string),
	data:  rawptr,
	// the socket (real transport)
	fd:    posix.FD,
	open:  bool,
	buf:   [dynamic]u8,
	n:     int,
	path:        string,
	token:       string,
	hello_ms:    int,
	claude_auth: bool,
	as_mod:      bool,
	mod_caps:    []string,
}

real_transport :: proc(path, token: string, hello_ms := 5000, claude_auth := true) -> Transport {
	return Transport{
		call        = sock_call,
		path        = path,
		token       = token,
		hello_ms    = hello_ms,
		claude_auth = claude_auth,
		fd          = -1,
		buf         = make([dynamic]u8, 0, 0, runtime.heap_allocator()),
	}
}

real_mod_transport :: proc(path, token: string, caps: []string, hello_ms := 5000, claude_auth := false) -> Transport {
	return Transport{
		call        = sock_call,
		path        = path,
		token       = token,
		hello_ms    = hello_ms,
		claude_auth = claude_auth,
		as_mod      = true,
		mod_caps    = caps,
		fd          = -1,
		buf         = make([dynamic]u8, 0, 0, runtime.heap_allocator()),
	}
}

// Verifies the hello reply envelope (type == "result" && id == "h") and that the core
// downgraded this connection to Caller_Kind.Mod with a subset of requested_caps.
verify_as_mod_hello_reply :: proc(o: json.Object, requested_caps: []string) -> bool {
	if o == nil do return false
	if get_text(o, "type") != "result" || get_text(o, "id") != "h" do return false
	r := get_obj(o, "result")
	if r == nil || !is_true(r, "ok") do return false
	return verify_as_mod_welcome(get_obj(r, "data"), requested_caps)
}

// Verifies that the core's hello welcome actually downgraded this connection to Caller_Kind.Mod
// and (when caps were requested) granted only a subset of the requested capabilities.
verify_as_mod_welcome :: proc(data: json.Object, requested_caps: []string) -> bool {
	if data == nil do return false
	if get_text(data, "caller") != "mod" do return false
	mc, has_mc := data["mod_caps"].(json.Array)
	if !has_mc do return false
	for item in mc {
		s, is_str := item.(json.String)
		if !is_str do return false
		if len(requested_caps) > 0 {
			found := false
			for req in requested_caps {
				if string(s) == req {
					found = true
					break
				}
			}
			if !found do return false
		}
	}
	return true
}

hello_refused_msg :: proc(why: string, claude_auth: bool) -> string {
	if why == "unknown token" {
		if claude_auth do return "Deckhand refused this Claude tab's token (the tab was closed or restarted)"
		return "Deckhand refused the token (expired, revoked, or Deckhand was restarted)"
	}
	return fmt.aprintf("Deckhand refused the connection: %s", why != "" ? why : "no reason given")
}

transport_close :: proc(t: ^Transport) {
	if t.open do posix.close(t.fd)
	t.open = false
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
	posix.fcntl(fd, .SETFD, posix.FD_CLOEXEC) // never inherited by anything we start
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
	if fl >= 0 {
		posix.fcntl(fd, .SETFL, fl | i32(posix.O_NONBLOCK))
	}
	return fd, true
}

@(private = "file")
sock_send :: proc(fd: posix.FD, line: string, deadline: time.Tick, limit_ms: int) -> (ok: bool, timed_out: bool) {
	data := transmute([]u8)strings.concatenate({line, "\n"})
	rest := data
	flags: posix.Msg_Flags
	when ODIN_OS == .Linux {
		flags += {.NOSIGNAL}
	}
	for len(rest) > 0 {
		left := limit_ms - int(time.duration_milliseconds(time.tick_since(deadline)))
		if left <= 0 do return false, true
		pfd := posix.pollfd{fd = fd, events = {.OUT}}
		pr := posix.poll(&pfd, 1, c.int(min(left, 1000)))
		if pr < 0 && posix.errno() != .EINTR do return false, false
		if pr <= 0 do continue
		n := posix.send(fd, raw_data(rest), len(rest), flags)
		if n < 0 {
			e := posix.errno()
			if e == .EINTR || e == .EAGAIN || e == .EWOULDBLOCK do continue
			return false, false
		}
		if n == 0 do return false, false
		rest = rest[n:]
	}
	return true, false
}

// The next line, waiting until the deadline. ok false: closed or timed out (timed_out says which).
@(private = "file")
next_line :: proc(t: ^Transport, deadline: time.Tick, limit_ms: int) -> (line: string, ok: bool, timed_out: bool) {
	for {
		if i := strings.index_byte(string(t.buf[:]), '\n'); i >= 0 {
			line = strings.clone(strings.trim_right(string(t.buf[:i]), "\r"))
			remove_range(&t.buf, 0, i + 1)
			return line, true, false
		}
		left := limit_ms - int(time.duration_milliseconds(time.tick_since(deadline)))
		if left <= 0 do return "", false, true
		pfd := posix.pollfd{fd = t.fd, events = {.IN}}
		r := posix.poll(&pfd, 1, c.int(min(left, 1000)))
		if r < 0 && posix.errno() != .EINTR do return "", false, false
		if r <= 0 do continue
		chunk: [16 * 1024]u8
		n := posix.read(t.fd, raw_data(chunk[:]), len(chunk))
		if n < 0 {
			e := posix.errno()
			if e == .EINTR || e == .EAGAIN || e == .EWOULDBLOCK do continue
			return "", false, false
		}
		if n == 0 do return "", false, false
		append(&t.buf, ..chunk[:n])
		if len(t.buf) > 64 << 20 do return "", false, false
	}
}

sock_call :: proc(t: ^Transport, cmd: string, timeout_ms: int) -> (result: json.Object, err: string) {
	call_start := time.tick_now()
	if !t.open {
		fd, ok := sock_connect(t.path)
		if !ok do return nil, "cannot connect to Deckhand (is it still running?)"
		t.fd, t.open = fd, true
		hw := jw_begin()
		jw_str(&hw, "id", "h")
		jw_int(&hw, "v", PROTOCOL_VERSION)
		jw_str(&hw, "type", "hello")
		jw_str(&hw, "token", t.token)
		if t.as_mod {
			jw_bool(&hw, "as_mod", true)
			if len(t.mod_caps) > 0 {
				cb := strings.builder_make()
				strings.write_byte(&cb, '[')
				for cap, i in t.mod_caps {
					if i > 0 do strings.write_byte(&cb, ',')
					strings.write_string(&cb, quoted(cap))
				}
				strings.write_byte(&cb, ']')
				jw_raw(&hw, "caps", strings.to_string(cb))
			}
		}
		hello := jw_end(&hw)
		hello_limit := min(t.hello_ms, timeout_ms)
		if sent, to := sock_send(t.fd, hello, call_start, hello_limit); !sent {
			transport_close(t)
			if to do return nil, "Deckhand did not accept the hello in time"
			return nil, "Deckhand closed the connection"
		}
		line, got, _ := next_line(t, call_start, hello_limit)
		if !got {
			transport_close(t)
			return nil, "Deckhand did not answer the hello"
		}
		o, _ := parse_obj(line)
		r := get_obj(o, "result")
		if !is_true(r, "ok") {
			transport_close(t)
			return nil, hello_refused_msg(get_text(r, "error"), t.claude_auth)
		}
		if t.as_mod && !verify_as_mod_hello_reply(o, t.mod_caps) {
			transport_close(t)
			return nil, "Deckhand core refused or does not support as_mod downgrade"
		}
	}
	t.n += 1
	id := fmt.aprintf("c%d", t.n)
	if sent, to := sock_send(t.fd, fmt.aprintf(`{{"id":%s,"v":%d,"type":"command","command":%s}}`, quoted(id), PROTOCOL_VERSION, cmd), call_start, timeout_ms); !sent {
		transport_close(t)
		if to do return nil, fmt.aprintf("no answer from Deckhand within %d s", timeout_ms / 1000)
		return nil, "Deckhand closed the connection"
	}
	request_id: i64 = -1
	for {
		line, got, timed_out := next_line(t, call_start, timeout_ms)
		if !got {
			transport_close(t) // Deckhand cancels what it still runs for us
			if timed_out do return nil, fmt.aprintf("no answer from Deckhand within %d s", timeout_ms / 1000)
			return nil, "Deckhand closed the connection"
		}
		o, ok := parse_obj(line)
		if !ok { // it may have been the reply: never wait for one that already came
			transport_close(t)
			return nil, NOT_JSON
		}
		type := get_text(o, "type")
		if request_id < 0 && type == "result" && get_text(o, "id") == id {
			r := get_obj(o, "result")
			if r == nil do return nil, "Deckhand sent a malformed reply"
			if !is_true(r, "pending") do return r, ""
			rid, has := get_int(o, "request_id")
			if !has do return nil, "Deckhand sent a pending reply without a request id"
			request_id = rid
			continue
		}
		if request_id >= 0 && type == "event" && get_text(o, "event") == "finished" {
			if rid, has := get_int(o, "request_id"); has && rid == request_id {
				r := get_obj(o, "result")
				if r == nil do return nil, "Deckhand sent a malformed finished event"
				return r, ""
			}
		}
	}
}
