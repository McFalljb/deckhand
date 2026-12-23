package core

// The keyboard pack: Reopen closed tab (⇧⌘T; closed_tabs.odin, the window's), Recent session
// (⌥⌘` ⌥⇧⌘`), Mark as unread (⇧⌘U), Mark all sessions as read (⌥⇧⌘U; core/mark_read.odin) and Go to open
// session 1–6 (⌥⌘1–⌥⌘6): only the user's three close gestures record (kinds, order, cap, nothing
// secret, no app tabs), reopening, the recent toggle, the unread marks (waiting, errors untouched,
// also when one arrives just before), the Open section's rows, and the menus and keys.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

@(private = "file")
KP_UI :: Caller{kind = .UI}

@(private = "file")
kp_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	for _, t in terms {
		reader_stop_and_close(t)
		term_free(t)
		free(t)
	}
	clear(&terms)
	inbox_drain()
	state = State{layout = {left_width = LEFT_WIDTH_DEFAULT, right_width = RIGHT_WIDTH_DEFAULT, left_open = true}}
	toast_clear()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
}

// A session of this Mac's: its pi tab (exited: closes ask nothing) and these tabs, in one pane.
@(private = "file")
kp_session :: proc(id: u64, cwd: string, tabs: ..Tab) -> ^Open_Session {
	context.allocator = runtime.heap_allocator()
	s := Open_Session{id = id, project_id = 1, pi_session_id = strings.clone(fmt.tprintf("s%d", id)), cwd = strings.clone(cwd), title = strings.clone(fmt.tprintf("session %d", id))}
	append(&s.tabs, Tab{id = id + 1, kind = Pi_Tab{}, title = strings.clone("pi"), status = .Exited})
	for t in tabs do append(&s.tabs, t)
	s.active_tab = s.tabs[0].id
	session_panes_init(&s)
	append(&state.open_sessions, s)
	return find_session(id)
}

@(private = "file")
kp_tab :: proc(id: u64, kind: Tab_Kind, title := "tab", cwd := "") -> Tab {
	context.allocator = runtime.heap_allocator()
	return Tab{id = id, kind = kind, title = strings.clone(title), cwd = strings.clone(cwd), status = .Exited}
}

// ⇧⌘U marks the tab you are in; ⌥⇧⌘U clears finished-not-seen on this Mac, never a waiting tab's.
@(test)
mark_unread_and_all_read :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	waiting := kp_tab(12, Shell_Tab{})
	waiting.status = .Running
	waiting.prog.state, waiting.prog.kind = .Blocked, .Permission
	waiting.unseen = true
	kp_session(100, "/tmp", kp_tab(11, Shell_Tab{}), waiting)
	other := kp_tab(21, Shell_Tab{})
	other.unseen = true
	kp_session(200, "/tmp", other)
	remote := kp_tab(31, Shell_Tab{})
	remote.unseen = true
	rs := kp_session(300, "/tmp", remote)
	rs.machine = 7
	state.current_session = 100
	session_show_tab(find_session(100), 11)

	// ⇧⌘U: the focused terminal tab
	tk_action_run("mark_unread")
	_, t11, _ := find_tab(11)
	testing.expect(t, t11 != nil && t11.unseen)

	// ⌥⇧⌘U: this Mac's two sessions; the waiting tab exactly as it was; another machine's untouched
	tk_action_run("mark_all_read")
	testing.expect_value(t, toast.text, "Marked 2 as read")
	for id in ([]u64{11, 21}) {
		_, x, _ := find_tab(id)
		testing.expectf(t, x != nil && !x.unseen, "tab %d still unseen", id)
	}
	_, w, _ := find_tab(12)
	testing.expect(t, w != nil && w.unseen && tab_status_view(w^).dot == .Waiting, "waiting for you stays as it was")
	_, r, _ := find_tab(31)
	testing.expect(t, r != nil && r.unseen, "another machine's: its own")
	tk_action_run("mark_all_read")
	testing.expect_value(t, toast.text, "Nothing unread")
}

// Mark all sessions as read clears finished-not-seen only: an error not seen yet stays (and its record).
@(test)
mark_all_read_keeps_errors :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	errd := kp_tab(21, Shell_Tab{})
	errd.status = .Running
	errd.prog.state = .Error
	errd.unseen = true
	kp_session(200, "/tmp", errd)
	kp_session(100, "/tmp")
	state.current_session = 100
	tk_action_run("mark_all_read")
	_, e, _ := find_tab(21)
	testing.expect(t, e != nil && e.unseen, "the error is still not seen")
	testing.expect(t, e != nil && tab_status_view(e^).dot == .Error)
	testing.expect_value(t, toast.text, "Nothing unread")
}

// mark_all_read decides in the core as it applies: an error that arrives after the window last saw
// the tab finished (unseen) and before the command applies keeps its unseen flag and its record.
// The user's at this Mac only; its count.
@(test)
mark_all_read_race_and_authority :: proc(t: ^testing.T) {
	tk_window(t)
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	x := kp_tab(21, Shell_Tab{})
	x.status = .Running
	x.unseen = true
	kp_session(200, "/tmp", x)
	kp_session(100, "/tmp")
	state.current_session = 100
	_, tab, _ := find_tab(21)
	testing.expect(t, tab_status_view(tab^).dot == .Unseen, "what the window sees")
	// the error arrives first, then the command
	run_command(Program_Status{tab_id = 21, summary = {state = .Error}}, {kind = .Internal})
	r := run_command(Mark_All_Read{}, KP_UI)
	testing.expect(t, r.ok)
	testing.expect_value(t, r.data, `{"count":0}`)
	_, tab, _ = find_tab(21)
	testing.expect(t, tab != nil && tab.unseen && tab_status_view(tab^).dot == .Error, "the error is kept, not seen")
	testing.expect_value(t, toast.text, "Nothing unread")
	// authority: the user's (#114: a hub's, on behalf of its user, marks this machine's own: that
	// is how another Mac's ⌥⇧⌘U reaches it; it goes no further, machine_route_test's
	// route_mark_all_read); never an agent's or a script's
}
