package deckhand_cli

// `deckhand api`: discover and call any Deckhand command from its machine-readable schema
// (issue #191 item 1).
//
//   deckhand api list
//   deckhand api describe <command>
//   deckhand api call <command> [<json> | --stdin | key=value ...] [--timeout SECONDS]
//
// Prints one JSON object per call; exit codes: 0 ok, 1 command/transport error, 2 usage.

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import jg "../../src/jsonguard"

// Auth & socket discovery for `deckhand` CLI commands:
// 1. Claude/Codex tab (highest priority): DECKHAND_SOCKET + DECKHAND_CLAUDE_TOKEN
//    (or legacy PI_DESK_SOCKET + PI_DESK_CLAUDE_TOKEN when DECKHAND_* are unset).
// 2. Atlas / control caller / pi tab / plain shell: DECKHAND_CONTROL_TOKEN, then DECKHAND_TOKEN
//    (or legacy PI_DESK_TOKEN), with DECKHAND_SOCKET (or default core.sock discovery if unset).
// Never reads credentials/token files or bypasses token auth.
connect_env :: proc(c: ^Ctx) -> (path, token: string, claude_auth: bool) {
	// 1. Existing Claude/Codex tab auth (highest priority)
	if p, t := tab_env(c); p != "" && t != "" do return p, t, true

	// 2. Mod / Control / pi tab / shell token
	sock := c.getenv("DECKHAND_SOCKET")
	tok := c.getenv("DECKHAND_CLAUDE_TOKEN")
	if tok != "" {
		claude_auth = true
	} else {
		tok = c.getenv("DECKHAND_MOD_TOKEN")
		if tok == "" do tok = c.getenv("DECKHAND_CONTROL_TOKEN")
		if tok == "" do tok = c.getenv("DECKHAND_TOKEN")
	}
	if sock == "" && tok == "" {
		sock = c.getenv("PI_DESK_SOCKET")
		tok = c.getenv("PI_DESK_CLAUDE_TOKEN")
		if tok != "" do claude_auth = true
		else do tok = c.getenv("PI_DESK_TOKEN")
	}
	if sock == "" && tok != "" {
		sock = default_core_socket(c)
	}
	return sock, tok, claude_auth
}

// Verifies with lstat that dir is a real directory owned by us and not group/world-writable,
// and sock_path is a real Unix socket (never a symlink) owned by us.
@(private = "file")
socket_path_safe :: proc(dir, sock_path: string) -> bool {
	uid := posix.getuid()
	dst: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(dir, context.temp_allocator), &dst) != .OK do return false
	if !posix.S_ISDIR(dst.st_mode) || dst.st_uid != uid do return false
	if (dst.st_mode & {.IWGRP, .IWOTH}) != {} do return false

	sst: posix.stat_t
	if posix.lstat(strings.clone_to_cstring(sock_path, context.temp_allocator), &sst) != .OK do return false
	if !posix.S_ISSOCK(sst.st_mode) || sst.st_uid != uid do return false
	return true
}

// Default core.sock path under the user's Deckhand runtime dir (only if safe and present).
default_core_socket :: proc(c: ^Ctx) -> string {
	home := c.getenv("HOME")
	if !strings.has_prefix(home, "/") do return ""
	home = strings.trim_right(home, "/")
	when ODIN_OS == .Darwin {
		dirs := [2]string {
			fmt.aprintf("%s/Library/Application Support/Deckhand/run", home),
			fmt.aprintf("%s/Library/Application Support/pi-desk/run", home),
		}
	} else {
		dirs := [2]string {
			fmt.aprintf("%s/.local/state/deckhand/run", home),
			fmt.aprintf("%s/.local/share/deckhand/run", home),
		}
	}
	for dir in dirs {
		p := fmt.aprintf("%s/core.sock", dir)
		if socket_path_safe(dir, p) do return p
	}
	return ""
}

// Parses `deckhand api <subcommand> ...`.
parse_api_cli :: proc(rest: []string, read_stdin: proc() -> string = nil) -> (req: Req, err: string) {
	if len(rest) == 0 {
		return req, "api needs a subcommand: list, describe or call"
	}
	sub := rest[0]
	args := rest[1:]
	req.name = fmt.aprintf("api %s", sub)
	req.timeout_ms = DEFAULT_TIMEOUT_MS
	switch sub {
	case "list":
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if len(f.pos) > 0 do return req, fmt.aprintf("unexpected argument %q", f.pos[0])
		req.kind = .Api_List
		req.type = "list_commands"
		req.cmd = `{"type":"list_commands"}`
		return req, ""
	case "describe":
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return req, "COMMAND is required (e.g. deckhand api describe close_tab)"
		}
		if len(f.pos) > 1 do return req, fmt.aprintf("unexpected argument %q", f.pos[1])
		req.kind = .Api_Describe
		req.type = "describe"
		w := jw_begin()
		jw_str(&w, "type", "describe")
		jw_str(&w, "command", f.pos[0])
		req.cmd = jw_end(&w)
		return req, ""
	case "call":
		return parse_api_call(args, read_stdin)
	case:
		return req, fmt.aprintf("unknown api subcommand %q (expected list, describe or call)", sub)
	}
}

// Curated page/app/peer-data commands that must go through their fenced CLI subcommands
// (format.odin's WEB_NOTE / DATA_NOTE fencing and TEXT_MAX / REPLY_MAX caps) instead of raw `api call`.
// Fails closed on any browser_*, app_*, or peer_* command so future commands never bypass fencing.
@(private = "file")
api_curated_subcommand :: proc(cmd_type: string) -> string {
	switch cmd_type {
	case "get_state":          return "deckhand state"
	case "browser_read":       return "deckhand read"
	case "browser_console":    return "deckhand console"
	case "browser_network":    return "deckhand network"
	case "browser_tabs":       return "deckhand tabs"
	case "browser_comments":   return "deckhand comments"
	case "browser_screenshot": return "deckhand screenshot"
	case "browser_click":      return "deckhand click"
	case "browser_type":       return "deckhand type"
	case "browser_press":      return "deckhand press"
	case "browser_scroll":     return "deckhand scroll"
	case "browser_select":     return "deckhand select"
	case "browser_hover":      return "deckhand hover"
	case "browser_upload":     return "deckhand upload"
	case "app_call":           return "deckhand app call"
	case "app_events":         return "deckhand app events"
	case "app_screenshot":     return "deckhand app screenshot"
	case "app_tabs":           return "deckhand state"
	case "app_input":          return "deckhand app input"
	case "app_open", "new_app_tab": return "deckhand app open"
	case "app_close":          return "deckhand app close"
	case "app_restart":        return "deckhand app restart"
	case "app_declared":       return "deckhand app list-declared"
	case "peer_list":          return "deckhand peer list"
	case "peer_send":          return "deckhand peer send"
	case "peer_ask":           return "deckhand peer ask"
	case "peer_wait":          return "deckhand peer wait"
	case "peer_reply":         return "deckhand peer reply"
	case "peer_cancel":        return "deckhand peer cancel"
	case "peer_pending":       return "deckhand peer pending"
	case "peer_read":          return "deckhand peer read"
	case "peer_approve":       return "deckhand peer (peer_approve is user-only in Deckhand's UI)"
	case "peer_drop":          return "deckhand peer (peer_drop is user-only in Deckhand's UI)"
	case "peer_set_mute":      return "deckhand peer (peer_set_mute is user-only in Deckhand's UI)"
	}
	if strings.has_prefix(cmd_type, "browser_") do return "the curated deckhand browser subcommand"
	if strings.has_prefix(cmd_type, "app_") do return "the curated deckhand app subcommand"
	if strings.has_prefix(cmd_type, "peer_") do return "the curated deckhand peer subcommand"
	return ""
}

@(private = "file")
parse_api_call :: proc(args: []string, read_stdin: proc() -> string) -> (req: Req, err: string) {
	req.name = "api call"
	req.kind = .Api_Call
	req.timeout_ms = DEFAULT_TIMEOUT_MS
	f, e := parse_flags(args, {"timeout"}, {"stdin"})
	if e != "" do return req, e
	if s, has := f.vals["timeout"]; has {
		n, ok := parse_number(s)
		if !ok || n <= 0 do return req, "--timeout is seconds (a positive number)"
		req.timeout_ms = int(math.round(clamp(n, 1, 600) * 1000))
	}
	if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
		return req, "COMMAND is required (e.g. deckhand api call focus_session session=1)"
	}
	cmd_type := f.pos[0]
	if sub := api_curated_subcommand(cmd_type); sub != "" {
		return req, fmt.aprintf("%s carries untrusted page, app, or peer data; use `%s` instead (which fences and caps untrusted output)", cmd_type, sub)
	}
	req.type = cmd_type
	extra := f.pos[1:]
	use_stdin := f.bools["stdin"]

	if use_stdin {
		if len(extra) > 0 do return req, "cannot pass arguments with --stdin"
		raw := read_stdin != nil ? strings.trim_space(read_stdin()) : ""
		if raw == "" do raw = "{}"
		merged, merr := merge_api_json_object(cmd_type, raw)
		if merr != "" do return req, merr
		req.cmd = merged
		return req, ""
	}
	if len(extra) == 0 {
		w := jw_begin()
		jw_str(&w, "type", cmd_type)
		req.cmd = jw_end(&w)
		return req, ""
	}
	// Single JSON object argument
	if len(extra) == 1 && strings.has_prefix(strings.trim_space(extra[0]), "{") {
		merged, merr := merge_api_json_object(cmd_type, extra[0])
		if merr != "" do return req, merr
		req.cmd = merged
		return req, ""
	}
	// Otherwise key=value pairs
	w := jw_begin()
	jw_str(&w, "type", cmd_type)
	for arg in extra {
		k, sep, val := strings.partition(arg, "=")
		if sep == "" || k == "" {
			return req, fmt.aprintf("argument %q must be a JSON object or key=value", arg)
		}
		if k == "type" {
			return req, `cannot set "type" in key=value (the command name is the first argument)`
		}
		raw_val, verr := parse_kv_value(val)
		if verr != "" do return req, fmt.aprintf("argument %s: %s", k, verr)
		jw_raw(&w, k, raw_val)
	}
	req.cmd = jw_end(&w)
	return req, ""
}

@(private = "file")
merge_api_json_object :: proc(cmd_type, raw: string) -> (string, string) {
	o, ok := parse_obj(raw)
	if !ok || o == nil do return "", "JSON argument must be a JSON object"
	if tv, has := o["type"]; has {
		ts, is_str := tv.(json.String)
		if !is_str || string(ts) != cmd_type {
			return "", fmt.aprintf(`JSON "type" (%v) does not match command %q`, tv, cmd_type)
		}
	}
	w := jw_begin()
	jw_str(&w, "type", cmd_type)
	for k, v in o {
		if k == "type" do continue
		jw_raw(&w, k, json_text(v))
	}
	return jw_end(&w), ""
}

// Parses a key=value RHS into a compact JSON value literal:
// true/false/null -> literals, {...}/[...]/\"...\" -> strict JSON, integers/floats -> numbers,
// everything else -> JSON string.
@(private = "file")
parse_kv_value :: proc(s: string) -> (string, string) {
	switch s {
	case "true", "false", "null":
		return s, ""
	}
	if len(s) > 0 && (s[0] == '{' || s[0] == '[' || s[0] == '"') {
		v, err := jg.parse_string(s, .JSON, true)
		if err != nil do return "", "invalid JSON value"
		return json_text(v), ""
	}
	// Integer (avoid treating leading-zero strings like "0123" as numbers)
	if len(s) > 0 && (s == "0" || (s[0] != '0' && !(s[0] == '-' && len(s) > 2 && s[1] == '0'))) {
		if n, ok := strconv.parse_i64_of_base(s, 10); ok {
			return fmt.aprintf("%d", n), ""
		}
	}
	// Float (must contain '.' or 'e'/'E')
	if strings.contains_any(s, ".eE") {
		if f, ok := parse_number(s); ok {
			return num_text(f), ""
		}
	}
	return quoted(s), ""
}

// Clean JSON output for `deckhand api list | describe | call`.
api_format_ok :: proc(req: ^Req, result: json.Object) -> (string, int) {
	#partial switch req.kind {
	case .Api_List, .Api_Describe:
		d := get_obj(result, "data")
		w := jw_begin()
		jw_bool(&w, "ok", true)
		if d != nil {
			for k, v in d {
				if k == "ok" do continue
				jw_raw(&w, k, json_text(v))
			}
		}
		return jw_end(&w), 0
	case .Api_Call:
		return json_text(result), 0
	case:
		return local_error(req.name, "unexpected api kind"), 1
	}
}

api_format_err :: proc(req: ^Req, result: json.Object) -> string {
	w := jw_begin()
	jw_bool(&w, "ok", false)
	if err := get_text(result, "error"); err != "" {
		jw_str(&w, "error", cap_text(err, 1000))
	}
	if nc := get_obj(result, "needs_confirmation"); nc != nil {
		nw := jw_begin()
		if tok := get_text(nc, "token"); tok != "" do jw_str(&nw, "token", cap_text(tok, 256))
		if sum := get_text(nc, "summary"); sum != "" do jw_str(&nw, "summary", cap_text(sum, 500))
		if by := get_text(nc, "by"); by != "" do jw_str(&nw, "by", cap_text(by, 64))
		if id, has := get_int(nc, "id"); has do jw_int(&nw, "id", id)
		jw_raw(&w, "needs_confirmation", jw_end(&nw))
	}
	if d := get_obj(result, "data"); d != nil {
		raw := json_text(d)
		if len(raw) <= 2000 {
			jw_raw(&w, "data", raw)
		} else {
			dw := jw_begin()
			if code := get_text(d, "code"); code != "" do jw_str(&dw, "code", cap_text(code, 100))
			jw_bool(&dw, "truncated", true)
			jw_raw(&w, "data", jw_end(&dw))
		}
	}
	return jw_end(&w)
}
