package deckhand_cli

// `deckhand`: the command Claude Code runs inside a Deckhand Claude tab (the plugin's bin/pi-desk
// execs this binary, which ships inside Deckhand.app so plugin and app always match). It drives
// the tab's own session's browser and app tabs through Deckhand's control socket, prints one JSON
// object per call (page and app data only inside a fenced `content`), and is the plugin's hooks
// (`deckhand hook …`). Deckhand enforces every rule; this tool only shapes calls and output.
//
// Exit status: 0 ok, 1 the command failed (or Deckhand could not be reached), 2 usage.
// Hooks always exit 0.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:time"
import "core:strings"
import "core:sys/posix"

MANUAL :: #load("manual.md", string)

Ctx :: struct {
	write_out:  proc(c: ^Ctx, s: string) -> bool, // stdout (written at once: a hook's output goes before claude.attached); false: not all written
	write_err:  proc(c: ^Ctx, s: string),
	read_stdin: proc() -> string,
	getenv:     proc(k: string) -> string,
	clock:      proc() -> u64, // a hook's order stamp (monotonic ns at its start); nil = none (tests)
	started:    u64, // clock() when run began (before stdin is read): the hook's seq
	tr:         ^Transport, // nil: made from the environment on first use
	mcp:        bool, // `deckhand mcp` (a Codex tab): screenshots say view_image, not the Read tool
	run_cmd:    proc(c: ^Ctx, command, stdin_text: string) -> int, // tests: the user's status line instead of /bin/sh (nil = statusline_run_user)
	out:        strings.Builder, // tests: what was written
	err:        strings.Builder,
}

main :: proc() {
	c := Ctx {
		write_out  = proc(c: ^Ctx, s: string) -> bool {return fd_write(1, s)},
		write_err  = proc(c: ^Ctx, s: string) {fd_write(2, s)},
		read_stdin = stdin_all,
		getenv     = proc(k: string) -> string {return os.get_env(k, context.allocator)}, // env-read-ok: the CLI getenv wrapper: its callers are checked
		clock      = proc() -> u64 {return u64(time.tick_now()._nsec)},
	}
	code := run(&c, os.args[1:])
	if c.tr != nil do transport_close(c.tr)
	os.exit(code)
}

fd_write :: proc(fd: posix.FD, s: string) -> bool {
	rest := transmute([]u8)s
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), len(rest))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do return false
		rest = rest[n:]
	}
	return true
}

STDIN_MAX :: 4 << 20

stdin_all :: proc() -> string {
	b: [dynamic]u8
	chunk: [16 * 1024]u8
	for len(b) < STDIN_MAX {
		n := posix.read(0, raw_data(chunk[:]), len(chunk))
		if n < 0 && posix.errno() == .EINTR do continue
		if n <= 0 do break
		append(&b, ..chunk[:n])
	}
	return string(b[:])
}

// The tab's socket and token: DECKHAND_SOCKET and DECKHAND_CLAUDE_TOKEN, else (both unset) their
// old names PI_DESK_SOCKET and PI_DESK_CLAUDE_TOKEN: a Claude tab started before 0.1.7, or held
// across the update, keeps the environment it started with.
tab_env :: proc(c: ^Ctx) -> (path, token: string) {
	path = c.getenv("DECKHAND_SOCKET")
	token = c.getenv("DECKHAND_CLAUDE_TOKEN")
	if path == "" && token == "" {
		path = c.getenv("PI_DESK_SOCKET")
		token = c.getenv("PI_DESK_CLAUDE_TOKEN")
	}
	return
}

// DECKHAND_SHOTS_DIR, else its old name PI_DESK_SHOTS_DIR (as tab_env).
shots_env :: proc(c: ^Ctx) -> string {
	if d := c.getenv("DECKHAND_SHOTS_DIR"); d != "" do return d
	return c.getenv("PI_DESK_SHOTS_DIR")
}

// The transport from connect_env, or why there is none.
transport :: proc(c: ^Ctx, hello_ms := 5000) -> (^Transport, string) {
	if c.tr != nil do return c.tr, ""
	path, token, claude_auth := connect_env(c)
	if path == "" || token == "" do return nil, "no Deckhand socket or token found (DECKHAND_SOCKET or DECKHAND_CLAUDE_TOKEN is not set; outside a Claude tab, set DECKHAND_CONTROL_TOKEN or DECKHAND_TOKEN)"
	t := new(Transport)
	t^ = real_transport(path, token, hello_ms, claude_auth)
	c.tr = t
	return t, ""
}

println_out :: proc(c: ^Ctx, s: string) {c.write_out(c, strings.concatenate({s, "\n"}))}

run :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) == 0 || args[0] == "--help" || args[0] == "-h" || args[0] == "help" {
		c.write_out(c, strings.concatenate({USAGE, "\n"}))
		return len(args) == 0 ? 2 : 0
	}
	if args[0] == "diagnostics" && len(args) == 1 do return diagnostics_report(c)
	if args[0] == "--skill" {
		c.write_out(c, MANUAL)
		return 0
	}
	if args[0] == "hook" {
		if c.clock != nil && c.started == 0 do c.started = c.clock() // the hook's start, before its stdin
		run_hook(c, len(args) > 1 ? args[1] : "")
		return 0
	}
	if args[0] == "statusline" && len(args) == 1 {
		return run_statusline(c) // Claude Code's status line (statusline.odin): never JSON of ours on stdout
	}
	if args[0] == "mcp" && len(args) == 1 {
		mcp_serve(c) // Codex tabs: these commands as MCP tools over stdio (mcp.odin)
		return 0
	}
	if args[0] == "memory" {
		return run_memory(c, args[1:])
	}
	if args[0] == "skill" {
		return run_skill(c, args[1:])
	}
	if args[0] == "do" {
		return run_do(c, args[1:])
	}
	if args[0] == "mod" {
		return run_mod(c, args[1:])
	}
	if args[0] == "shot" do return run_shot(c, args[1:])
	out, code := command(c, args)
	println_out(c, out)
	return code
}

// One command (args without the program name): its JSON line and exit status (the CLI's, and
// each MCP tool's).
command :: proc(c: ^Ctx, args: []string) -> (string, int) {
	req, uerr := parse_cli(args, c.read_stdin)
	if uerr != "" {
		w := jw_begin()
		jw_bool(&w, "ok", false)
		if req.name != "" do jw_str(&w, "command", req.name)
		jw_str(&w, "error", uerr)
		jw_str(&w, "usage", "deckhand --help (or deckhand --skill for the manual)")
		return jw_end(&w), 2
	}
	t, terr := transport(c)
	if terr != "" do return local_error(req.name, terr), 1
	result, err := t.call(t, req.cmd, req.timeout_ms)
	if err != "" do return local_error(req.name, err), 1
	if !is_true(result, "ok") {
		if req.kind == .Api_List || req.kind == .Api_Describe || req.kind == .Api_Call do return api_format_err(&req, result), 1
		if req.kind == .Peer do return peer_error_out(&req, result), 1
		return req.kind == .Show ? show_error_out(&req, result) : error_out(&req, result), 1
	}
	return format_ok(c, &req, result)
}

// memory and skill: one command sent and its reply printed as
// {ok, command, data}; a usage error (uerr) exits 2 and sends nothing, a failure exits 1
run_core_subcommand :: proc(c: ^Ctx, name, cmd, uerr, usage: string, timeout_ms := DEFAULT_TIMEOUT_MS) -> int {
	if uerr != "" {
		w := jw_begin()
		jw_bool(&w, "ok", false)
		jw_str(&w, "command", name)
		jw_str(&w, "error", uerr)
		jw_str(&w, "usage", usage)
		println_out(c, jw_end(&w))
		return 2
	}
	t, terr := transport(c)
	if terr != "" {
		println_out(c, local_error(name, terr))
		return 1
	}
	result, err := t.call(t, cmd, timeout_ms)
	if err != "" {
		println_out(c, local_error(name, err))
		return 1
	}
	if !is_true(result, "ok") {
		req := Req{name = name}
		println_out(c, error_out(&req, result))
		return 1
	}
	data := get_obj(result, "data")
	if name == "memory pending-naps" {
		n, ok := get_int(data, "total_pending")
		if !ok || n < 0 {
			println_out(c, local_error(name, "invalid pending-naps response"))
			return 1
		}
		writable := false
		if n > 0 {
			if scopes, sok := data["scopes"].(json.Array); sok {
				for item in scopes {
					if obj, ook := item.(json.Object); ook && get_obj(obj, "next_nap") != nil {
						writable = true
						break
					}
				}
			}
		}
		if n == 0 || !writable {
			println_out(c, "[]")
			return 0
		}
		raw, err := json.marshal(data, {sort_maps_by_key = true})
		if err != nil do return 1
		println_out(c, string(raw))
		return 0
	}
	w := jw_begin()
	jw_bool(&w, "ok", true)
	jw_str(&w, "command", name)
	if data != nil {
		if raw, merr := json.marshal(data); merr == nil {
			jw_raw(&w, "data", string(raw))
		}
	}
	println_out(c, jw_end(&w))
	return 0
}

format_ok :: proc(c: ^Ctx, req: ^Req, result: json.Object) -> (string, int) {
	d := get_obj(result, "data")
	switch req.kind {
	case .Tabs:       return tabs_out(req, d), 0
	case .Open:       return open_out(req, result), 0
	case .Nav:        return nav_out(req), 0
	case .Read:       return read_out(req, d), 0
	case .Wait:       return wait_out(req, d), 0
	case .Console, .Network: return log_out(req, d), 0
	case .Comments:   return comments_out(req, d), 0
	case .Act:        return act_out(req, d), 0
	case .App_Call:   return app_call_out(req, result), 0
	case .App_Input:  return app_input_out(req, d, req.n_events), 0
	case .App_Events: return app_events_out(req, d), 0
	case .App_Open:   return app_open_out(req, result), 0
	case .App_Tab_Op: return app_tab_op_out(req), 0
	case .App_Declared: return app_declared_out(req, d), 0
	case .State:      return state_out(req, result), 0
	case .Show:       return show_out(req, result), 0
	case .Api_List, .Api_Describe, .Api_Call:
		return api_format_ok(req, result)
	case .Peer:
		return peer_format_ok(req, result)
	case .Shot, .App_Shot:
		return shot_out(req, d, shots_env(c), c.mcp ? MCP_VIEW_IT : READ_IT)
	}
	return local_error(req.name, "unknown command kind"), 1
}

shot_out :: proc(req: ^Req, d: json.Object, shots_dir: string, read_it := READ_IT) -> (string, int) {
	path, why := shot_check(req.tab, get_text(d, "path"), shots_dir)
	if why != "" do return local_error(req.name, fmt.aprintf("the screenshot Deckhand wrote is not usable: %s", why)), 1
	w := ok_begin(req)
	jw_str(&w, "path", path)
	for k in ([]string{"w", "h", "bytes", "scale", "seq", "tick"}) do if n, ok := get_num(d, k); ok do jw_num(&w, k, n)
	if r := get_obj(d, "rect"); r != nil {
		rw := jw_begin()
		for k in ([]string{"x", "y", "w", "h"}) do if n, ok := get_num(r, k); ok do jw_num(&rw, k, n)
		jw_raw(&w, "rect", jw_end(&rw))
	}
	if req.kind == .Shot {
		if v, has := get_bool(d, "on_screen"); has do jw_bool(&w, "on_screen", v)
		hidden := is_false(d, "on_screen") ? " The tab is not on screen (no pane shows it): Deckhand painted it for this, unseen." : ""
		jw_str(&w, "note", strings.concatenate({SHOT_NOTE, hidden, read_it}))
	} else {
		if v, has := get_bool(d, "visible"); has do jw_bool(&w, "visible", v)
		hidden := is_false(d, "visible") ? " The tab is not on screen (no pane shows it): the last frame it showed." : ""
		jw_str(&w, "note", strings.concatenate({APP_SHOT_NOTE, hidden, read_it}))
	}
	return jw_end(&w), 0
}
