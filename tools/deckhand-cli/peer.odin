package deckhand_cli

// `deckhand peer`: curated cross-harness peer messaging CLI (shared with MCP `peer_read` and
// `peer_write`). All untrusted peer text (titles, paths, message bodies, replies) is returned
// strictly inside adaptive-fenced `content`; `peer_wait` is bounded to <= 60 s for CLI/MCP and
// `peer_ask` returns `ask_id` immediately without blocking.

import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:strconv"
import "core:strings"

PEER_WAIT_DEFAULT_S :: i64(30)
PEER_WAIT_MAX_S :: i64(60)
PEER_ASK_TTL_MIN_S :: i64(5)
PEER_ASK_TTL_MAX_S :: i64(600)

PEER_USAGE :: `usage: deckhand peer <subcommand> [ARGS]
  deckhand peer list [--project-id ID]
  deckhand peer send TAB MESSAGE|- [--expected-session-id ID] [--cwd-guard PATH]
  deckhand peer ask TAB MESSAGE|- [--ttl SECONDS] [--expected-session-id ID] [--cwd-guard PATH]
  deckhand peer wait ASK_ID [--timeout SECONDS]
  deckhand peer reply ASK_ID MESSAGE|-
  deckhand peer cancel ASK_ID
  deckhand peer pending
  deckhand peer read MAIL_ID`

@(private = "file")
peer_flag_alias :: proc(f: ^Flags, primary, alt: string) -> (val: string, has: bool, err: string) {
	v1, h1 := f.vals[primary]
	v2, h2 := f.vals[alt]
	if h1 && h2 do return "", false, fmt.aprintf("pass --%s or --%s, not both", primary, alt)
	if h1 do return v1, true, ""
	if h2 do return v2, true, ""
	return "", false, ""
}

@(private = "file")
peer_flag_alias3 :: proc(f: ^Flags, a, b, c: string) -> (val: string, has: bool, err: string) {
	count := 0
	if v, h := f.vals[a]; h { val, has = v, true; count += 1 }
	if v, h := f.vals[b]; h { val, has = v, true; count += 1 }
	if v, h := f.vals[c]; h { val, has = v, true; count += 1 }
	if count > 1 do return "", false, fmt.aprintf("pass only one of --%s / --%s", a, b)
	return val, has, ""
}

@(private = "file")
peer_read_message_arg :: proc(raw: string, read_stdin: proc() -> string) -> string {
	msg := raw
	if msg == "-" {
		msg = read_stdin != nil ? read_stdin() : ""
		msg = strings.trim_suffix(msg, "\n")
		msg = strings.trim_suffix(msg, "\r")
	}
	return msg
}

// Parses `deckhand peer <subcommand> ...`.
parse_peer_cli :: proc(rest: []string, read_stdin: proc() -> string = nil) -> (req: Req, err: string) {
	if len(rest) == 0 || rest[0] == "--help" || rest[0] == "-h" || rest[0] == "help" {
		req.name = "peer"
		return req, PEER_USAGE
	}
	sub := rest[0]
	args := rest[1:]
	req.name = fmt.aprintf("peer %s", sub)
	req.kind = .Peer
	req.timeout_ms = DEFAULT_TIMEOUT_MS
	w := jw_begin()

	no_more :: proc(f: ^Flags, n: int) -> string {
		if len(f.pos) > n do return fmt.aprintf("unexpected argument %q", f.pos[n])
		return ""
	}

	switch sub {
	case "list":
		req.type = "peer_list"
		f, e := parse_flags(args, {"project-id", "project_id"}, nil)
		if e != "" do return req, e
		if e = no_more(&f, 0); e != "" do return req, e
		if s, has, aerr := peer_flag_alias(&f, "project-id", "project_id"); aerr != "" {
			return req, aerr
		} else if has {
			id, ok := strconv.parse_i64_of_base(strings.trim_space(s), 10)
			if !ok || id <= 0 do return req, "--project-id must be a positive project id"
			jw_int(&w, "project_id", id)
		}

	case "send":
		req.type = "peer_send"
		f, e := parse_flags(args, {"expected-session-id", "expected_session_id", "cwd-guard", "cwd_guard"}, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 do return req, "TAB (target tab id) is required"
		tab, te := parse_tab(f.pos[0], "TAB")
		if te != "" do return req, te
		if len(f.pos) < 2 do return req, "MESSAGE is required (- reads stdin)"
		if e = no_more(&f, 2); e != "" do return req, e
		msg := peer_read_message_arg(f.pos[1], read_stdin)
		if strings.trim_space(msg) == "" do return req, "MESSAGE is required (- reads stdin)"
		req.tab = tab
		jw_int(&w, "to_tab", tab)
		jw_str(&w, "message", msg)
		if s, has, aerr := peer_flag_alias(&f, "expected-session-id", "expected_session_id"); aerr != "" {
			return req, aerr
		} else if has {
			v := strings.trim_space(s)
			if v == "" do return req, "--expected-session-id cannot be empty"
			jw_str(&w, "expected_session_id", v)
		}
		if s, has, aerr := peer_flag_alias(&f, "cwd-guard", "cwd_guard"); aerr != "" {
			return req, aerr
		} else if has {
			v := strings.trim_space(s)
			if v == "" do return req, "--cwd-guard cannot be empty"
			jw_str(&w, "cwd_guard", v)
		}

	case "ask":
		req.type = "peer_ask"
		f, e := parse_flags(args, {"ttl", "ttl-s", "ttl_s", "expected-session-id", "expected_session_id", "cwd-guard", "cwd_guard"}, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 do return req, "TAB (target tab id) is required"
		tab, te := parse_tab(f.pos[0], "TAB")
		if te != "" do return req, te
		if len(f.pos) < 2 do return req, "MESSAGE is required (- reads stdin)"
		if e = no_more(&f, 2); e != "" do return req, e
		msg := peer_read_message_arg(f.pos[1], read_stdin)
		if strings.trim_space(msg) == "" do return req, "MESSAGE is required (- reads stdin)"
		req.tab = tab
		jw_int(&w, "to_tab", tab)
		jw_str(&w, "message", msg)
		if s, has, aerr := peer_flag_alias3(&f, "ttl", "ttl-s", "ttl_s"); aerr != "" {
			return req, aerr
		} else if has {
			n, ok := parse_number(s)
			if !ok || n <= 0 do return req, "--ttl must be a positive number of seconds"
			ttl := clamp(i64(math.round(n)), PEER_ASK_TTL_MIN_S, PEER_ASK_TTL_MAX_S)
			jw_int(&w, "ttl_s", ttl)
		}
		if s, has, aerr := peer_flag_alias(&f, "expected-session-id", "expected_session_id"); aerr != "" {
			return req, aerr
		} else if has {
			v := strings.trim_space(s)
			if v == "" do return req, "--expected-session-id cannot be empty"
			jw_str(&w, "expected_session_id", v)
		}
		if s, has, aerr := peer_flag_alias(&f, "cwd-guard", "cwd_guard"); aerr != "" {
			return req, aerr
		} else if has {
			v := strings.trim_space(s)
			if v == "" do return req, "--cwd-guard cannot be empty"
			jw_str(&w, "cwd_guard", v)
		}

	case "wait":
		req.type = "peer_wait"
		f, e := parse_flags(args, {"timeout", "timeout-s", "timeout_s"}, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return req, "ASK_ID is required (from `deckhand peer ask`)"
		}
		if e = no_more(&f, 1); e != "" do return req, e
		timeout_s := PEER_WAIT_DEFAULT_S
		if s, has, aerr := peer_flag_alias3(&f, "timeout", "timeout-s", "timeout_s"); aerr != "" {
			return req, aerr
		} else if has {
			n, ok := parse_number(s)
			if !ok || n <= 0 do return req, "--timeout must be a positive number of seconds (max 60)"
			timeout_s = clamp(i64(math.round(n)), 1, PEER_WAIT_MAX_S)
		}
		jw_str(&w, "ask_id", strings.trim_space(f.pos[0]))
		jw_int(&w, "timeout_s", timeout_s)
		req.timeout_ms = int(timeout_s) * 1000 + 5000

	case "reply":
		req.type = "peer_reply"
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return req, "ASK_ID is required"
		}
		if len(f.pos) < 2 do return req, "MESSAGE is required (- reads stdin)"
		if e = no_more(&f, 2); e != "" do return req, e
		msg := peer_read_message_arg(f.pos[1], read_stdin)
		if strings.trim_space(msg) == "" do return req, "MESSAGE is required (- reads stdin)"
		jw_str(&w, "ask_id", strings.trim_space(f.pos[0]))
		jw_str(&w, "message", msg)

	case "cancel":
		req.type = "peer_cancel"
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return req, "ASK_ID is required"
		}
		if e = no_more(&f, 1); e != "" do return req, e
		jw_str(&w, "ask_id", strings.trim_space(f.pos[0]))

	case "pending":
		req.type = "peer_pending"
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if e = no_more(&f, 0); e != "" do return req, e

	case "read":
		req.type = "peer_read"
		f, e := parse_flags(args, nil, nil)
		if e != "" do return req, e
		if len(f.pos) < 1 || strings.trim_space(f.pos[0]) == "" {
			return req, "MAIL_ID is required (from `deckhand peer pending` or wake-up notice)"
		}
		if e = no_more(&f, 1); e != "" do return req, e
		jw_str(&w, "mail_id", strings.trim_space(f.pos[0]))

	case:
		return req, fmt.aprintf("unknown peer subcommand %q (expected list, send, ask, wait, reply, cancel, pending or read)", sub)
	}

	body := strings.to_string(w.b)
	cmd := strings.builder_make()
	fmt.sbprintf(&cmd, `{{"type":%s`, quoted(req.type))
	if len(body) > 1 {
		strings.write_byte(&cmd, ',')
		strings.write_string(&cmd, body[1:])
	}
	strings.write_byte(&cmd, '}')
	req.cmd = strings.to_string(cmd)
	return req, ""
}

// ---- Hints and curated fenced output formatting ----

peer_hint :: proc(code: string) -> string {
	switch code {
	case "timeout":                return "No reply arrived within timeout_s; the ask may still be active — call wait again (timeout_s <= 60) or cancel it."
	case "expired":                return "The ask expired or its session ended; do not retry replying to this ask_id."
	case "cancelled":              return "The ask was cancelled."
	case "dropped":                return "The user dropped the message."
	case "target_gone":            return "The target tab closed; call `deckhand peer list` to see live peer tabs."
	case "target_session_changed": return "The target tab switched sessions (/new, /clear, or /resume); call `deckhand peer list` for its new session_id."
	case "session_mismatch":       return "The target tab's session_id does not match expected_session_id; call `deckhand peer list` to inspect its current session."
	case "cwd_mismatch":           return "The target tab's working directory does not match cwd_guard."
	case "target_muted":           return "The target tab has peer messaging muted by the user."
	case "target_unavailable":     return "The target tab is not an eligible live local agent tab; call `deckhand peer list`."
	case "self_target":            return "A tab cannot message itself."
	case "account_mismatch":       return "The target tab belongs to a different harness account."
	case "atlas_blocked":          return "Messaging Atlas is blocked under the Strict permission level."
	case "project_unlinked":       return "The target tab belongs to an unlinked project."
	case "rate_limited":           return "Peer messaging rate limit exceeded for this tab; wait briefly before sending again."
	case "inbox_full":             return "The target tab's peer inbox is full (max 16 unread messages)."
	case "too_many_asks":          return "Too many active peer asks globally; wait for or cancel an existing ask first."
	case "cycle_detected":         return "Refused to prevent a wait deadlock cycle between tabs."
	case "already_answered":       return "This ask was already answered."
	case "not_found":              return "Unknown mail_id or ask_id."
	case "message_too_large":      return "Peer messages are capped at 16 KB UTF-8."
	}
	return ""
}

@(private = "file")
peer_safe_id :: proc(s: string) -> string {
	if len(s) == 0 || len(s) > 128 do return ""
	for c in transmute([]u8)s {
		if !((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.' || c == ':') {
			return ""
		}
	}
	return s
}

@(private = "file")
peer_fenced_block :: proc(head, label, body: string, already_fenced: bool) -> string {
	trimmed := strings.trim_right_space(body)
	if already_fenced && strings.contains(body, "```peer-message\n") && strings.has_suffix(trimmed, "```") {
		return strings.join({head, body}, "\n")
	}
	return fenced(head, label, body, DATA_NOTE)
}

peer_error_out :: proc(req: ^Req, result: json.Object) -> string {
	d := get_obj(result, "data")
	code := result_code(result)
	hint := peer_hint(code)
	err := get_text(result, "error")
	if err == "" do err = "unknown"
	head := fmt.aprintf("deckhand %s failed%s.", req.name, code != "" ? fmt.aprintf(" (%s)", code) : "")
	parts := make([dynamic]string)
	append(&parts, head)
	if hint != "" do append(&parts, hint)
	append(&parts, DATA_NOTE, fence("deckhand error", cap_text(err, 1000)))
	w := jw_begin()
	jw_bool(&w, "ok", false)
	jw_str(&w, "command", req.name)
	if req.tab > 0 do jw_int(&w, "tab", req.tab)
	if aid := peer_safe_id(get_text(d, "ask_id")); aid != "" do jw_str(&w, "ask_id", aid)
	if st := get_text(d, "status"); safe_word(st) do jw_str(&w, "status", st)
	if code != "" do jw_str(&w, "code", code)
	if hint != "" do jw_str(&w, "hint", hint)
	jw_str(&w, "content", strings.join(parts[:], "\n"))
	return jw_end(&w)
}

peer_format_ok :: proc(req: ^Req, result: json.Object) -> (string, int) {
	d := get_obj(result, "data")
	w := ok_begin(req)
	switch req.type {
	case "peer_list":
		peers := get_arr(d, "peers")
		if peers == nil do peers = get_arr(d, "tabs")
		if pl := get_text(d, "permission_level"); safe_word(pl) do jw_str(&w, "permission_level", pl)
		jw_int(&w, "count", i64(len(peers)))
		list := jw_list_begin()
		lines := make([dynamic]string)
		for pv in peers {
			p, _ := pv.(json.Object)
			e := jw_begin()
			tid, _ := get_int(p, "tab_id")
			jw_int(&e, "tab_id", tid)
			sid := peer_safe_id(get_text(p, "session_id"))
			if sid != "" do jw_str(&e, "session_id", sid)
			harness := get_text(p, "harness")
			if safe_word(harness) do jw_str(&e, "harness", harness)
			if pid, has_pid := get_int(p, "project_id"); has_pid do jw_int(&e, "project_id", pid)
			st := get_text(p, "state")
			if safe_word(st) do jw_str(&e, "state", st)
			jw_bool(&e, "peer_muted", is_true(p, "peer_muted"))
			jw_list_add(&list, jw_end(&e))
			muted := is_true(p, "peer_muted") ? " [muted]" : ""
			append(&lines, cap_text(fmt.aprintf("tab %d (%s, %s%s) project=%s title=%s cwd=%s session=%s",
				tid, harness, st, muted, quoted(get_text(p, "project_name")), quoted(get_text(p, "title")),
				quoted(get_text(p, "cwd")), sid != "" ? sid : "-"), LINE_MAX))
		}
		jw_raw(&w, "peers", jw_list_end(&list))
		if len(peers) == 0 {
			jw_str(&w, "message", "No reachable peer tabs.")
		} else {
			jw_str(&w, "content", fenced(fmt.aprintf("%d reachable peer tab(s):", len(peers)), "peer tabs", strings.join(lines[:], "\n"), DATA_NOTE))
		}
		return jw_end(&w), 0

	case "peer_send":
		mid := peer_safe_id(get_text(d, "mail_id"))
		st := get_text(d, "status")
		if mid != "" do jw_str(&w, "mail_id", mid)
		if safe_word(st) do jw_str(&w, "status", st)
		msg := st == "awaiting_approval" ? fmt.aprintf("Peer message %s to tab %d is awaiting user approval.", mid, req.tab) : fmt.aprintf("Queued peer message %s for tab %d.", mid, req.tab)
		jw_str(&w, "message", msg)
		return jw_end(&w), 0

	case "peer_ask":
		mid := peer_safe_id(get_text(d, "mail_id"))
		aid := peer_safe_id(get_text(d, "ask_id"))
		st := get_text(d, "status")
		if mid != "" do jw_str(&w, "mail_id", mid)
		if aid != "" do jw_str(&w, "ask_id", aid)
		if safe_word(st) do jw_str(&w, "status", st)
		if exp, ok := get_int(d, "expires_in_s"); ok do jw_int(&w, "expires_in_s", exp)
		jw_str(&w, "message", fmt.aprintf("Started peer ask %s (mail %s, status %s). Wait with `deckhand peer wait %s` (max 60 s per call) or cancel with `deckhand peer cancel %s`.", aid, mid, st, aid, aid))
		return jw_end(&w), 0

	case "peer_wait":
		aid := peer_safe_id(get_text(d, "ask_id"))
		st := get_text(d, "status")
		if aid != "" do jw_str(&w, "ask_id", aid)
		if safe_word(st) do jw_str(&w, "status", st)
		jw_bool(&w, "fenced", true)
		reply := cap_text(get_text(d, "reply"), REPLY_MAX)
		head := fmt.aprintf("Peer reply to ask %s (status: %s):", aid, st != "" ? st : "answered")
		jw_str(&w, "content", peer_fenced_block(head, "peer-message", reply, is_true(d, "fenced")))
		return jw_end(&w), 0

	case "peer_reply":
		aid := peer_safe_id(get_text(d, "ask_id"))
		st := get_text(d, "status")
		if aid != "" do jw_str(&w, "ask_id", aid)
		if safe_word(st) do jw_str(&w, "status", st)
		jw_str(&w, "message", fmt.aprintf("Answered peer ask %s.", aid))
		return jw_end(&w), 0

	case "peer_cancel":
		aid := peer_safe_id(get_text(d, "ask_id"))
		st := get_text(d, "status")
		if aid != "" do jw_str(&w, "ask_id", aid)
		if safe_word(st) do jw_str(&w, "status", st)
		jw_str(&w, "message", fmt.aprintf("Cancelled peer ask %s (status: %s).", aid, st != "" ? st : "cancelled"))
		return jw_end(&w), 0

	case "peer_pending":
		msgs := get_arr(d, "messages")
		asks := get_arr(d, "asks")
		total := len(msgs) + len(asks)
		jw_int(&w, "count", i64(total))
		list := jw_list_begin()
		lines := make([dynamic]string)
		add_item := proc(it: json.Object, list: ^JL, lines: ^[dynamic]string) {
			if it == nil do return
			e := jw_begin()
			mid := peer_safe_id(get_text(it, "mail_id"))
			aid := peer_safe_id(get_text(it, "ask_id"))
			if mid != "" do jw_str(&e, "mail_id", mid)
			if aid != "" do jw_str(&e, "ask_id", aid)
			kind := get_text(it, "kind")
			if safe_word(kind) do jw_str(&e, "kind", kind)
			st := get_text(it, "state")
			if safe_word(st) do jw_str(&e, "state", st)
			ft, _ := get_int(it, "from_tab")
			if ft > 0 do jw_int(&e, "from_tab", ft)
			fh := get_text(it, "from_harness")
			if safe_word(fh) do jw_str(&e, "from_harness", fh)
			if nb, ok := get_int(it, "bytes"); ok do jw_int(&e, "bytes", nb)
			jw_bool(&e, "needs_reply", is_true(it, "needs_reply"))
			if exp, ok := get_int(it, "expires_in_s"); ok do jw_int(&e, "expires_in_s", exp)
			jw_list_add(list, jw_end(&e))
			ask_part := aid != "" ? fmt.aprintf(" ask=%s", aid) : ""
			append(lines, cap_text(fmt.aprintf("%s [%s/%s%s] from tab %d (%s, %s) %s bytes",
				mid, kind, st, ask_part, ft, fh, quoted(get_text(it, "from_title")), get_text(it, "bytes")), LINE_MAX))
		}
		for mv in msgs {
			m, _ := mv.(json.Object)
			add_item(m, &list, &lines)
		}
		for av in asks {
			a, _ := av.(json.Object)
			add_item(a, &list, &lines)
		}
		jw_raw(&w, "messages", jw_list_end(&list))
		if total == 0 {
			jw_str(&w, "message", "No pending peer messages.")
		} else {
			jw_str(&w, "content", fenced(fmt.aprintf("%d pending peer message(s) (call `deckhand peer read MAIL_ID` to view):", total), "peer pending", strings.join(lines[:], "\n"), DATA_NOTE))
		}
		return jw_end(&w), 0

	case "peer_read":
		mid := peer_safe_id(get_text(d, "mail_id"))
		aid := peer_safe_id(get_text(d, "ask_id"))
		kind := get_text(d, "kind")
		st := get_text(d, "state")
		ft, _ := get_int(d, "from_tab")
		fh := get_text(d, "from_harness")
		fsid := peer_safe_id(get_text(d, "from_session_id"))
		if mid != "" do jw_str(&w, "mail_id", mid)
		if aid != "" do jw_str(&w, "ask_id", aid)
		if safe_word(kind) do jw_str(&w, "kind", kind)
		if safe_word(st) do jw_str(&w, "state", st)
		if ft > 0 do jw_int(&w, "from_tab", ft)
		if safe_word(fh) do jw_str(&w, "from_harness", fh)
		if fsid != "" do jw_str(&w, "from_session_id", fsid)
		jw_bool(&w, "fenced", true)
		payload := cap_text(get_text(d, "payload"), REPLY_MAX)
		head := aid != "" ? fmt.aprintf("Peer ask %s (mail %s) from tab %d (%s). Answer with `deckhand peer reply %s MESSAGE` (or peer_write action=reply).", aid, mid, ft, fh, aid) : fmt.aprintf("Peer message %s from tab %d (%s).", mid, ft, fh)
		jw_str(&w, "content", peer_fenced_block(head, "peer-message", payload, is_true(d, "fenced")))
		return jw_end(&w), 0
	}
	return local_error(req.name, "unknown peer command"), 1
}
