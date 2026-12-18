package core

// Events: every command run (except queries) and every long command's finish.
// They go to the command log, the test mode and the control socket's
// subscribers (socket.odin, docs/PROTOCOL.md). Events never carry
// confirmation tokens or pasted text (see event_json).

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:time"

Command_Event :: struct {
	seq:          u64,
	request_id:   u64,
	caller:       Caller,
	version:      u64, // state.version after the command
	changed:      bool,
	command:      Command,
	result:       Result,
	confirmation: u64, // the pending confirmation this run consumed (Pending_Confirmation.id; 0 = none)
}

Finished_Event :: struct {
	seq:        u64,
	request_id: u64,
	result:     Result,
	private:    bool, // its data is a web page's content (browser_read): only the requester gets it; the log and other subscribers see its size
}

// Semantic events: high-level lifecycle transitions across tabs and sessions.
Tab_Status_Event :: struct {
	seq:        u64,
	session_id: u64,
	tab_id:     u64,
	harness:    string, // "pi", "claude", "codex", "agy", or "" for non-agent tabs
	from:       string, // "idle", "working", "waiting", "error", "exited"
	to:         string,
	reason:     string, // optional: "bridge", "osc7501", "hooks", "permission", "question", "auth", "exited"
	ts:         time.Time,
}

Turn_Finished_Event :: struct {
	seq:        u64,
	session_id: u64,
	tab_id:     u64,
	harness:    string, // "pi", "claude", "codex", "agy"
	status:     string, // "idle", "waiting", "error"
	question:   bool,
	ts:         time.Time,
}

Tab_Exited_Event :: struct {
	seq:           u64,
	session_id:    u64,
	tab_id:        u64,
	kind:          string, // "pi", "shell", "claude", "app", ...
	harness:       string, // optional: "pi", "claude", "codex", "agy"
	has_exit_code: bool,
	exit_code:     int,
	signal:        int,
	ts:            time.Time,
}

Session_Opened_Event :: struct {
	seq:        u64,
	session_id: u64,
	project_id: u64,
	harness:    string, // optional: "pi", "claude", "codex", "agy"
	is_chat:    bool,
	ts:         time.Time,
}

Session_Closed_Event :: struct {
	seq:        u64,
	session_id: u64,
	project_id: u64,
	harness:    string, // optional: "pi", "claude", "codex", "agy"
	is_chat:    bool,
	reason:     string, // optional: "user", "closed", "empty"
	ts:         time.Time,
}

Prompt_Submitted_Event :: struct {
	seq:        u64,
	session_id: u64,
	tab_id:     u64,
	harness:    string, // "pi", "claude", "codex", "agy"
	title:      string, // redacted, tightly capped single-line preview (never raw prompt or secrets)
	ts:         time.Time,
}

Session_Focused_Event :: struct {
	seq:        u64,
	session_id: u64,
	title:      string,
	ts:         time.Time,
}

Core_Tick_Event :: struct {
	seq:     u64,
	ts_unix: i64,
	ts:      time.Time,
}

Event :: union {
	Command_Event,
	Finished_Event,
	Job_Event, // job.finished (jobs.odin)
	Tab_Status_Event,
	Turn_Finished_Event,
	Tab_Exited_Event,
	Session_Opened_Event,
	Session_Closed_Event,
	Session_Focused_Event,
	Prompt_Submitted_Event,
	Mod_Action_Event,
	Core_Tick_Event,
	Mod_Exec_Done_Event, // mod.exec.done (mod_exec.odin): its mod's token only
	Service_Changed_Event, // service.changed (services_run.odin)
}

// Command log: <dir>/commands.log, rotated at LOG_CAP bytes into .1 and .2
// (three files at most).
LOG_CAP :: 10 * 1024 * 1024

@(private = "file")
log_file: ^os.File
@(private = "file")
log_path: string
@(private = "file")
log_size: i64
log_cap: i64 = LOG_CAP // tests lower it

// Opens <dir>/commands.log for appending (JSON lines). Called by the window
// layer at startup; without it events are not logged.
event_log_open :: proc(dir: string) {
	if !private_dir(dir) do return
	log_path, _ = filepath.join({dir, "commands.log"}, context.allocator)
	log_reopen()
}

// Makes `dir` (the data dir) private: created 0700, or set to 0700 if group
// or others had any access. False if it could not be created.
private_dir :: proc(dir: string) -> bool {
	OWNER :: os.Permissions{.Read_User, .Write_User, .Execute_User}
	if os.make_directory_all(dir, OWNER) != nil && !os.is_dir(dir) do return false
	if fi, err := os.stat(dir, context.temp_allocator); err == nil && fi.mode - OWNER != {} do os.chmod(dir, OWNER)
	return true
}

event_log_close :: proc() {
	if log_file != nil do os.close(log_file)
	log_file = nil
}

event_log_path :: proc() -> string {
	return log_path
}

@(private = "file")
log_reopen :: proc() {
	f, err := os.open(log_path, {.Write, .Create, .Append}, {.Read_User, .Write_User})
	if err != nil do return
	log_file = f
	log_size, _ = os.file_size(f)
}

@(private = "file")
log_write :: proc(line: string) {
	if log_file == nil do return
	if log_size > 0 && log_size + i64(len(line)) + 1 > log_cap {
		event_log_close()
		p1 := fmt.tprintf("%s.1", log_path)
		p2 := fmt.tprintf("%s.2", log_path)
		os.remove(p2)
		os.rename(p1, p2)
		os.rename(log_path, p1)
		log_reopen()
		if log_file == nil do return
	}
	os.write_string(log_file, line)
	os.write_string(log_file, "\n")
	log_size += i64(len(line)) + 1
}

@(private = "file")
event_next_seq: u64

// Last emitted semantic status per local tab (static literals only; never heap-allocated).
@(private = "file")
tab_last_status: map[u64]string

// Tightly capped single-line preview for prompt.submitted (bytes).
PROMPT_PREVIEW_MAX :: 64

event_seq_of :: proc(ev: Event) -> u64 {
	switch e in ev {
	case Command_Event:          return e.seq
	case Finished_Event:         return e.seq
	case Job_Event:              return e.seq
	case Tab_Status_Event:       return e.seq
	case Turn_Finished_Event:    return e.seq
	case Tab_Exited_Event:       return e.seq
	case Session_Opened_Event:   return e.seq
	case Session_Closed_Event:   return e.seq
	case Session_Focused_Event:  return e.seq
	case Prompt_Submitted_Event: return e.seq
	case Mod_Action_Event:       return e.seq
	case Core_Tick_Event:        return e.seq
	case Mod_Exec_Done_Event:    return e.seq
	case Service_Changed_Event:  return e.seq
	}
	return 0
}

@(private = "file")
event_set_seq :: proc(ev: ^Event, seq: u64) {
	switch &e in ev {
	case Command_Event:          e.seq = seq
	case Finished_Event:         e.seq = seq
	case Job_Event:              e.seq = seq
	case Tab_Status_Event:       e.seq = seq
	case Turn_Finished_Event:    e.seq = seq
	case Tab_Exited_Event:       e.seq = seq
	case Session_Opened_Event:   e.seq = seq
	case Session_Closed_Event:   e.seq = seq
	case Session_Focused_Event:  e.seq = seq
	case Prompt_Submitted_Event: e.seq = seq
	case Mod_Action_Event:       e.seq = seq
	case Core_Tick_Event:        e.seq = seq
	case Mod_Exec_Done_Event:    e.seq = seq
	case Service_Changed_Event:  e.seq = seq
	}
}

// Current highest assigned event sequence number (main thread / tests).
event_current_seq :: proc() -> u64 {return event_next_seq}

CORE_TICK_EVENT_INTERVAL :: 30 * time.Second

@(private = "file")
last_core_tick_event: time.Tick

// Main thread (core_loop.odin): emits core.tick every 30s when at least one
// subscriber (including mod hosts with .Read_State) is listening.
core_tick_event_tick :: proc(now: time.Tick) {
	if replica_process do return
	if !socket_has_subscribers() do return
	if last_core_tick_event != {} && time.tick_diff(last_core_tick_event, now) < CORE_TICK_EVENT_INTERVAL do return
	last_core_tick_event = now
	t := time.now()
	emit_event(Core_Tick_Event{ts_unix = time.to_unix_seconds(t), ts = t})
}

// Resets sequence counter, status deduplication map, and socket replay ring (tests / shutdown).
events_reset :: proc() {
	event_next_seq = 0
	last_core_tick_event = {}
	clear(&tab_last_status)
	socket_ring_reset()
}

// Removes a closed tab from the status deduplication map.
events_forget_tab :: proc(tab_id: u64) {
	delete_key(&tab_last_status, tab_id)
}

// Wire harness name for a tab ("pi", "claude", "codex", "agy"), or "" for non-agent tabs.
event_tab_harness :: proc(tab: Tab) -> string {
	#partial switch k in tab.kind {
	case Pi_Tab:     return "pi"
	case Claude_Tab: return harness_word(k.harness)
	}
	return ""
}

// Wire harness name for an open session ("pi", "claude", "codex", "agy"), or "" for Files sessions.
event_session_harness :: proc(s: ^Open_Session) -> string {
	if s == nil do return ""
	switch s.agent {
	case .Pi:    return "pi"
	case .Files: return ""
	case .Claude:
		if len(s.tabs) > 0 {
			if ct, ok := s.tabs[0].kind.(Claude_Tab); ok do return harness_word(ct.harness)
		}
		return "claude"
	}
	return ""
}

// Canonical semantic status string + optional reason for tab.status_changed.
semantic_tab_status :: proc(tab: Tab) -> (status: string, reason: string) {
	if tab.status == .Exited do return "exited", "exited"
	v := tab_status_view(tab)
	src_reason :: proc(src: Status_Source, tab: Tab) -> string {
		switch src {
		case .Bridge:  return "bridge"
		case .Osc7501: return "osc7501"
		case .None:
			if _, is_claude := tab.kind.(Claude_Tab); is_claude do return "hooks"
			return ""
		}
		return ""
	}
	switch v.dot {
	case .Running:  return "working", src_reason(v.source, tab)
	case .Waiting:
		r := v.kind != .None ? PROG_KIND_NAMES[v.kind] : src_reason(v.source, tab)
		return "waiting", r
	case .Question: return "waiting", "question"
	case .Error:    return "error", src_reason(v.source, tab)
	case .Exited:   return "exited", "exited"
	case .None, .Unseen:
		return "idle", src_reason(v.source, tab)
	}
	return "idle", ""
}

// Emits tab.status_changed if a local tab's semantic status transitioned (deduplicated).
event_check_tab_status :: proc(s: ^Open_Session, tab: ^Tab, now: time.Time) {
	if s == nil || tab == nil || replica_process || s.machine != 0 do return
	if tab_last_status == nil do tab_last_status = make(map[u64]string, 16, runtime.heap_allocator())
	status, reason := semantic_tab_status(tab^)
	prev, known := tab_last_status[tab.id]
	if !known {
		tab_last_status[tab.id] = status
		if status == "idle" do return // initial idle baseline is not a transition
		prev = "idle"
	} else if prev == status {
		return // deduplicated: no-op refresh
	} else {
		tab_last_status[tab.id] = status
	}
	emit_event(Tab_Status_Event{
		session_id = s.id,
		tab_id     = tab.id,
		harness    = event_tab_harness(tab^),
		from       = prev,
		to         = status,
		reason     = reason,
		ts         = now != {} ? now : time.now(),
	})
}

emit_session_opened :: proc(s: ^Open_Session) {
	if s == nil || replica_process || s.machine != 0 do return
	emit_event(Session_Opened_Event{
		session_id = s.id,
		project_id = s.project_id,
		harness    = event_session_harness(s),
		is_chat    = open_session_is_chat(s),
		ts         = time.now(),
	})
}

emit_session_closed :: proc(session_id, project_id: u64, harness: string, is_chat: bool, reason: string) {
	if replica_process do return
	emit_event(Session_Closed_Event{
		session_id = session_id,
		project_id = project_id,
		harness    = harness,
		is_chat    = is_chat,
		reason     = reason,
		ts         = time.now(),
	})
}

// Redacted, single-line, tightly capped preview of a submitted prompt.
// Never emits raw multi-line prompts, API keys, tokens, credentials, or secret assignments.
prompt_preview :: proc(raw: string, allocator := context.temp_allocator) -> string {
	s := raw
	if i := strings.index_any(s, "\r\n"); i >= 0 do s = s[:i]
	clean := strings.trim_space(one_line(s, context.temp_allocator))
	if clean == "" do return ""
	// Baseline secret redaction from jobs_note.odin (known token patterns, PEM headers, etc.).
	clean = redact_secrets(clean)
	for marker in ([]string{"[REDACTED PRIVATE KEY]", "[REDACTED JWT]", "[REDACTED]"}) {
		clean, _ = strings.replace_all(clean, marker, "<redacted>", context.temp_allocator)
	}
	// Redact token-by-token on whitespace boundaries.
	fields := strings.fields(clean, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	redact_next := false
	for tok, i in fields {
		if i > 0 do strings.write_byte(&b, ' ')
		if redact_next {
			// "Authorization: Bearer <token>" or "my password is <secret>" or "secret = <val>":
			// keep the scheme/connector word and keep redact_next active for the actual credential.
			low := strings.to_lower(tok, context.temp_allocator)
			if prompt_is_auth_scheme(tok) || low == "is" || tok == "=" || tok == ":" {
				strings.write_string(&b, tok)
				continue
			}
			strings.write_string(&b, "<redacted>")
			redact_next = false
			continue
		}
		if prompt_is_auth_scheme(tok) {
			strings.write_string(&b, tok)
			redact_next = true
			continue
		}
		if prompt_is_secret_label(tok) || prompt_is_secret_flag(tok) {
			strings.write_string(&b, tok)
			redact_next = true
			continue
		}
		// Natural-language "<secret-noun> is <val>" (e.g. "my password is hunter2").
		if i + 2 < len(fields) && strings.to_lower(fields[i + 1], context.temp_allocator) == "is" && prompt_is_secret_noun(tok) {
			strings.write_string(&b, tok)
			redact_next = true
			continue
		}
		strings.write_string(&b, prompt_redact_token(tok))
	}
	out := strings.to_string(b)
	if len(out) > PROMPT_PREVIEW_MAX {
		// Reserve 3 bytes for UTF-8 ellipsis "…" so total stays <= PROMPT_PREVIEW_MAX.
		out = strings.concatenate({strings.trim_right_space(cut_utf8(out, PROMPT_PREVIEW_MAX - 3)), "…"}, context.temp_allocator)
	}
	return strings.clone(out, allocator)
}

@(private = "file")
prompt_is_auth_scheme :: proc(tok: string) -> bool {
	low := strings.to_lower(tok, context.temp_allocator)
	return low == "bearer" || low == "basic" || low == "token" || low == "digest" || low == "authorization:"
}

@(private = "file")
prompt_is_secret_label :: proc(tok: string) -> bool {
	if !strings.has_suffix(tok, ":") do return false
	return prompt_key_sensitive(tok[:len(tok) - 1])
}

@(private = "file")
prompt_is_secret_flag :: proc(tok: string) -> bool {
	if !strings.has_prefix(tok, "--") || strings.index_byte(tok, '=') >= 0 do return false
	return prompt_key_sensitive(tok[2:])
}

@(private = "file")
prompt_is_secret_noun :: proc(tok: string) -> bool {
	low := strings.to_lower(strings.trim(tok, "\"'`,;()[]{}<>"), context.temp_allocator)
	switch low {
	case "password", "passwd", "pwd", "secret", "token", "apikey", "api_key", "api-key", "passphrase", "credential", "key":
		return true
	}
	return false
}

@(private = "file")
prompt_key_sensitive :: proc(k: string) -> bool {
	low := strings.to_lower(k, context.temp_allocator)
	for needle in ([]string{"key", "token", "secret", "password", "passwd", "pwd", "auth", "credential", "cookie", "session"}) {
		if strings.contains(low, needle) do return true
	}
	return false
}

// Redacts user:pass@ credentials, query parameters, and key=val fragments from any
// scheme://... URI (including wrapped forms like [text](https://...) or (postgres://...)).
@(private = "file")
prompt_redact_uri :: proc(tok: string) -> string {
	sep := strings.index(tok, "://")
	if sep <= 0 do return tok
	prefix := tok[:sep + 3]
	rest := tok[sep + 3:]
	// Preserve trailing wrapper punctuation (e.g. ')', ']', '>', '"', '\'', ',', ';').
	end := len(rest)
	trim_loop: for end > 0 {
		switch rest[end - 1] {
		case ')', ']', '>', '"', '\'', ',', ';': end -= 1
		case: break trim_loop
		}
	}
	suffix := rest[end:]
	body := rest[:end]
	// Authority ends at first '/', '?', or '#'.
	auth_end := len(body)
	if i := strings.index_any(body, "/?#"); i >= 0 do auth_end = i
	auth := body[:auth_end]
	tail := body[auth_end:]
	if at := strings.last_index_byte(auth, '@'); at >= 0 {
		auth = strings.concatenate({"<redacted>@", auth[at + 1:]}, context.temp_allocator)
	}
	// Separate path, query (?...), and fragment (#...).
	frag := ""
	if hi := strings.index_byte(tail, '#'); hi >= 0 {
		f := tail[hi + 1:]
		frag = strings.index_byte(f, '=') >= 0 ? "#<redacted>" : tail[hi:]
		tail = tail[:hi]
	}
	query := ""
	if qi := strings.index_byte(tail, '?'); qi >= 0 {
		query = "?<redacted>"
		tail = tail[:qi]
	}
	return strings.concatenate({prefix, auth, tail, query, frag, suffix}, context.temp_allocator)
}

@(private = "file")
prompt_redact_token :: proc(tok: string) -> string {
	// Any URI with scheme:// (http, https, postgres, redis, mysql, mongodb+srv, amqp, ftp, ...).
	if strings.index(tok, "://") > 0 {
		return prompt_redact_uri(tok)
	}
	// KEY=VALUE or --flag=VALUE assignments where KEY or VALUE looks sensitive.
	if eq := strings.index_byte(tok, '='); eq > 0 && eq < len(tok) - 1 {
		if prompt_key_sensitive(tok[:eq]) do return strings.concatenate({tok[:eq + 1], "<redacted>"}, context.temp_allocator)
		if prompt_looks_like_secret(tok[eq + 1:]) do return strings.concatenate({tok[:eq + 1], "<redacted>"}, context.temp_allocator)
	}
	if prompt_looks_like_secret(tok) do return "<redacted>"
	return tok
}

@(private = "file")
prompt_looks_like_secret :: proc(raw: string) -> bool {
	t := strings.trim(raw, "\"'`,;()[]{}<>")
	if len(t) < 8 do return false
	for prefix in ([]string{
		"sk-", "pk_", "rk_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_",
		"xoxb-", "xoxp-", "xoxa-", "xoxr-", "AKIA", "ASIA", "AIza", "glpat-", "npm_", "pypi-",
	}) {
		if strings.has_prefix(t, prefix) do return true
	}
	// JWT: eyJ... with at least one dot.
	if strings.has_prefix(t, "eyJ") && strings.index_byte(t, '.') >= 0 do return true
	// Long opaque hex/base64/AWS-style secret (>= 24 chars).
	// Tokens containing '/' are allowed when they don't look like filesystem paths
	// (not starting with '/', './', '../', '~/' and containing upper + lower + digit).
	if len(t) >= 24 {
		has_slash := strings.index_byte(t, '/') >= 0
		if has_slash && (strings.has_prefix(t, "/") || strings.has_prefix(t, "./") || strings.has_prefix(t, "../") || strings.has_prefix(t, "~/")) {
			return false
		}
		has_digit, has_lower, has_upper, all_tok := false, false, false, true
		for c in transmute([]u8)t {
			switch c {
			case '0' ..= '9': has_digit = true
			case 'a' ..= 'z': has_lower = true
			case 'A' ..= 'Z': has_upper = true
			case '-', '_', '+', '=', '/':
			case: all_tok = false
			}
		}
		if all_tok && has_digit {
			if has_slash do return has_lower && has_upper
			if has_lower || has_upper do return true
		}
	}
	return false
}

emit_event :: proc(ev: Event) {
	e := ev
	if event_seq_of(e) == 0 {
		event_next_seq += 1
		event_set_seq(&e, event_next_seq)
	}
	line := event_json(e)
	log_write(line)
	if hook_env(.Log_Commands) != "" do fmt.println("[event]", line)
	window_test_event(e) // test mode's script (autotest.odin)
	persist_on_event(e)
	socket_publish(e, line)
	window_link_finished(e) // a separate window's own pending command (window_link.odin)
}

// A subscriber never receives events it caused itself (an agent reacting to
// its own commands would loop), and a caller bound to a tab (a pi tab's
// bridge, Home's control connection) never receives events about its own tab
// or session: its own status, panels, exit. Main thread.
event_visible_to :: proc(ev: Event, subscriber: Caller) -> bool {
	// a command's output: the mod whose token ran it, never other mods, controls or the window
	if e, ok := ev.(Mod_Exec_Done_Event); ok do return subscriber.kind == .Mod && e.mod_token_id != 0 && subscriber.mod_token_id == e.mod_token_id
	if _, ok := ev.(Service_Changed_Event); ok do return !subscriber.hub // this Mac's services: never another machine's core (§4.11)
	if subscriber.tab_id == 0 do return true
	switch e in ev {
	case Command_Event:
		if e.caller.tab_id == subscriber.tab_id do return false
		if t := command_tab(e.command); t != 0 && owns_tab(subscriber, t) do return false
		if s := command_session(e.command); s != 0 && owns_session(subscriber, s) do return false
		return true
	case Tab_Status_Event:
		if e.tab_id != 0 && owns_tab(subscriber, e.tab_id) do return false
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Turn_Finished_Event:
		if e.tab_id != 0 && owns_tab(subscriber, e.tab_id) do return false
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Tab_Exited_Event:
		if e.tab_id != 0 && owns_tab(subscriber, e.tab_id) do return false
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Prompt_Submitted_Event:
		if e.tab_id != 0 && owns_tab(subscriber, e.tab_id) do return false
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Session_Opened_Event:
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Session_Closed_Event:
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Session_Focused_Event:
		if e.session_id != 0 && owns_session(subscriber, e.session_id) do return false
		return true
	case Finished_Event, Job_Event, Mod_Action_Event, Core_Tick_Event:
		return true
	case Service_Changed_Event:
		return false // above
	case Mod_Exec_Done_Event:
		return false // above
	}
	return true
}
