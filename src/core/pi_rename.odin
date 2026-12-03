package core

// Rename a pi session (pi_rename; the sidebar row's Rename…, as a Claude row's claude_rename).
// Deckhand never writes pi's session files: it asks the session's running pi, through its tab's
// bridge (`pi.name`, docs/PROTOCOL.md §4), to name it with pi's own setSessionName, which is what
// `/name` does (a `session_info` entry pi appends; titles.odin reads the name from it). So only a
// session open on this Mac whose pi runs and whose bridge reported can be renamed; the bridge
// refuses while pi is busy, and a pi without setSessionName says to type /name instead.
// Long-running: `pending`, then a `finished` event with pi's answer.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:time"
import "core:unicode/utf8"

PI_NAME_MAX :: 80 // characters, as a Claude row's title (CLAUDE_TITLE_MAX)
PI_RENAME_NOT_OPEN :: "this pi session is not open in a running pi tab here: open it, then rename it (or type /name in pi)"
PI_RENAME_BUSY :: "pi is busy: rename it once it is idle"

Pi_Rename :: struct {
	pi_session_id: string,
	name:          string `cmd:"red=bytes"`, // trimmed; one line
}

@(private = "file")
Pi_Rename_Pending :: struct {
	pi_session_id: string, // heap
	name:          string, // heap (already validated/trimmed)
	session_file:  string, // heap (snapshot at send time)
}

@(private = "file")
pi_rename_pending: map[u64]Pi_Rename_Pending

// The pi tab that can rename session id now: its open session on this Mac (not Home), its pi
// running and its bridge reporting (nil = none).
pi_rename_tab :: proc(id: string) -> ^Tab {
	if id == "" do return nil
	for &s in state.open_sessions {
		if s.home || s.machine != 0 || s.agent != .Pi || s.pi_session_id != id do continue
		t := session_pi_tab(&s)
		if t != nil && t.status == .Running && t.agent != .Unknown do return t
	}
	return nil
}

// Whether a session row offers Rename… for pi (the window's menu; a replica's state says it too).
pi_rename_offered :: proc(id: string) -> bool {return pi_rename_tab(id) != nil}

// The name as it goes to pi: trimmed, one line, no control characters, at most PI_NAME_MAX.
pi_rename_name :: proc(name: string) -> (clean, err: string) {
	n := strings.trim_space(name)
	if !utf8.valid_string(n) do return "", "the name must be valid UTF-8"
	for r in n do if r < 0x20 || r == 0x7f || (r >= 0x80 && r < 0xa0) || r == 0x2028 || r == 0x2029 {
		return "", "the name must be one line, without control characters"
	}
	if utf8.rune_count_in_string(n) > PI_NAME_MAX do return "", fmt.tprintf("the name is too long (at most %d characters)", PI_NAME_MAX)
	if n == "" do return "", "the name is empty"
	return n, ""
}

pi_rename_apply :: proc(c: Pi_Rename, caller: Caller, request_id: u64) -> (r: Result, changed: bool) {
	name, err := pi_rename_name(c.name)
	if err != "" do return fail(err), false
	tab := pi_rename_tab(c.pi_session_id)
	if tab == nil do return fail(PI_RENAME_NOT_OPEN), false
	if owns_tab(caller, tab.id) do return fail("a caller cannot act on its own tab"), false
	// as pi.reload: only while pi is idle with nothing open or running (the bridge checks again)
	if tab.agent != .Idle || tab.waiting || len(tab.blockers) > 0 do return fail(PI_RENAME_BUSY), false
	if !socket_bridge_send(tab.id, request_id, Pi_Rename{pi_session_id = c.pi_session_id, name = name}) do return fail("no bridge connected for this tab"), false
	if request_id != 0 {
		heap := runtime.heap_allocator()
		if pi_rename_pending.allocator.procedure == nil do pi_rename_pending = make(map[u64]Pi_Rename_Pending, heap)
		if old, had := pi_rename_pending[request_id]; had {
			delete(old.pi_session_id, heap)
			delete(old.name, heap)
			delete(old.session_file, heap)
		}
		sf := ""
		for &s in state.open_sessions {
			if !s.home && s.machine == 0 && s.agent == .Pi && s.pi_session_id == c.pi_session_id && s.session_file != "" {
				sf = s.session_file
				break
			}
		}
		pi_rename_pending[request_id] = {
			pi_session_id = strings.clone(c.pi_session_id, heap),
			name          = strings.clone(name, heap),
			session_file  = strings.clone(sf, heap),
		}
	}
	return {ok = true, pending = true}, false
}

// A bridge answered a Pi_Rename request (Bridge_Done): on success, immediately update
// the in-memory title cache, session-titles.tsv, open sessions, and listed sessions so
// the sidebar and web views show the new name without waiting for a background rescan.
// Returns true if state changed.
pi_rename_bridge_done :: proc(request_id: u64, ok: bool) -> bool {
	if request_id == 0 do return false
	p, had := pi_rename_pending[request_id]
	if !had do return false
	delete_key(&pi_rename_pending, request_id)
	heap := runtime.heap_allocator()
	defer {
		delete(p.pi_session_id, heap)
		delete(p.name, heap)
		delete(p.session_file, heap)
	}
	if !ok do return false

	clean := clean_title(p.name, context.temp_allocator)
	if p.session_file != "" do titles_set_name(p.session_file, clean)

	for &s in state.open_sessions {
		if s.home || s.machine != 0 || s.agent != .Pi || s.pi_session_id != p.pi_session_id do continue
		if s.session_file != "" && s.session_file != p.session_file do titles_set_name(s.session_file, clean)
		delete(s.title)
		s.title = strings.clone(clean, heap)
		if s.session_file != "" {
			if fi, err := os.stat(s.session_file, context.temp_allocator); err == nil {
				s.title_size = fi.size
				s.mtime = fi.modification_time
				s.checked = time.tick_now()
			}
		}
	}

	if id_machine(state.selected_project) == 0 {
		for &s in state.sessions {
			if s.id == p.pi_session_id && s.path != "" && s.path != p.session_file do titles_set_name(s.path, clean)
		}
	}
	for &s in state.chats {
		if s.id == p.pi_session_id && s.path != "" && s.path != p.session_file do titles_set_name(s.path, clean)
	}
	for &w in web_watch {
		for &s in w.list {
			if s.id == p.pi_session_id && s.path != "" && s.path != p.session_file do titles_set_name(s.path, clean)
		}
	}

	refresh_listed_titles()
	web_watch_refresh_titles()
	titles_save()
	return true
}
