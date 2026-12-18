package main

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
import "core:time"
import "core"
import sapp "../vendor/sokol-odin/sokol/app"
import clay "../build/clay-odin"

@(private = "file")
KP_UI :: core.Caller{kind = .UI}

@(private = "file")
kp_reset :: proc() {
	context.allocator = runtime.heap_allocator()
	ids := make([dynamic]u64, context.temp_allocator)
	for id, _ in editors do append(&ids, id)
	for id in ids do editor_drop(id)
	for _, t in core.terms {
		core.reader_stop_and_close(t)
		core.term_free(t)
		free(t)
	}
	clear(&core.terms)
	core.inbox_drain()
	closed_tabs_clear()
	if menu.open do menu_close()
	state^ = core.State{layout = {left_width = core.LEFT_WIDTH_DEFAULT, right_width = core.RIGHT_WIDTH_DEFAULT, left_open = true}}
	toast_clear()
	os.set_env("SHELL", "/bin/sh")
	os.set_env("DECKHAND_CMD", "sleep 30")
}

@(private = "file")
kp_dir :: proc() -> string {
	tmp := os.get_env("TMPDIR", context.temp_allocator)
	if tmp == "" do tmp = "/tmp"
	dir := fmt.aprintf("%s/deckhand-keys-%d", strings.trim_right(tmp, "/"), time.now()._nsec, allocator = runtime.heap_allocator())
	os.make_directory_all(dir)
	return dir
}

// A session of this Mac's: its pi tab (exited: closes ask nothing) and these tabs, in one pane.
@(private = "file")
kp_session :: proc(id: u64, cwd: string, tabs: ..core.Tab) -> ^core.Open_Session {
	context.allocator = runtime.heap_allocator()
	s := core.Open_Session{id = id, project_id = 1, pi_session_id = strings.clone(fmt.tprintf("s%d", id)), cwd = strings.clone(cwd), title = strings.clone(fmt.tprintf("session %d", id))}
	append(&s.tabs, core.Tab{id = id + 1, kind = core.Pi_Tab{}, title = strings.clone("pi"), status = .Exited})
	for t in tabs do append(&s.tabs, t)
	s.active_tab = s.tabs[0].id
	core.session_panes_init(&s)
	append(&state.open_sessions, s)
	return core.find_session(id)
}

// Heap copies (a tab's kind frees them when it closes).
@(private = "file")
kp_strings :: proc(xs: ..string) -> []string {
	out := make([]string, len(xs), runtime.heap_allocator())
	for x, i in xs do out[i] = strings.clone(x, runtime.heap_allocator())
	return out
}

@(private = "file")
kp_tab :: proc(id: u64, kind: core.Tab_Kind, title := "tab", cwd := "") -> core.Tab {
	context.allocator = runtime.heap_allocator()
	return core.Tab{id = id, kind = kind, title = strings.clone(title), cwd = strings.clone(cwd), status = .Exited}
}

// ⌥⌘`: the session shown before this one; again: back. ⌥⇧⌘`: the one shown longest ago.
@(test)
recent_session_toggle :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	kp_session(100, "/tmp")
	state.current_session = 100
	testing.expect(t, !action_ok("recent_session"), "one session: nowhere to go")
	kp_session(200, "/tmp")
	kp_session(300, "/tmp")
	home := kp_session(900, "/tmp")
	home.home = true
	home.shown_at = 1 << 62 // Home never counts
	for id in ([]u64{100, 200, 300}) do core.run_command(core.Focus_Session{session = id}, KP_UI)
	for want in ([]u64{200, 300, 200, 300}) {
		action_run("recent_session")
		core.inbox_drain()
		testing.expect_value(t, state.current_session, want)
	}
	// the least recent: 100, then (100 now most recent) 200, then 300: round them all
	for want in ([]u64{100, 200, 300}) {
		action_run("least_recent_session")
		core.inbox_drain()
		testing.expect_value(t, state.current_session, want)
	}
	// an offline machine's session is left out
	state.machines = make([]core.Machine_View, 1)
	state.machines[0].no, state.machines[0].status = 7, .Offline
	off := kp_session(700, "/tmp")
	off.machine = 7
	off.shown_at = 1 << 61
	cmd, ok := session_recent(false)
	testing.expect(t, ok)
	if fs, is := cmd.(core.Focus_Session); is do testing.expect(t, fs.session != 700)
	// the key: ⌥⌘` (AppKit's equivalent "`")
	k, kok := parse_keys("⌥⌘`")
	testing.expect(t, kok && k.code == .GRAVE_ACCENT && k.equiv == "`" && k.ns_mods == NS_COMMAND | NS_OPTION)
	was := state.current_session
	e := sapp.Event{type = .KEY_DOWN, key_code = .GRAVE_ACCENT, modifiers = u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT)}
	event(&e)
	core.inbox_drain()
	testing.expect(t, state.current_session != was, "⌥⌘` switched")
}

// ⇧⌘U marks the tab you are in; ⌥⇧⌘U clears finished-not-seen on this Mac, never a waiting tab's.
@(test)
mark_unread_and_all_read :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	waiting := kp_tab(12, core.Shell_Tab{})
	waiting.status = .Running
	waiting.prog.state, waiting.prog.kind = .Blocked, .Permission
	waiting.unseen = true
	kp_session(100, "/tmp", kp_tab(11, core.Shell_Tab{}), waiting)
	other := kp_tab(21, core.Shell_Tab{})
	other.unseen = true
	kp_session(200, "/tmp", other)
	remote := kp_tab(31, core.Shell_Tab{})
	remote.unseen = true
	rs := kp_session(300, "/tmp", remote)
	rs.machine = 7
	state.current_session = 100
	core.session_show_tab(core.find_session(100), 11)

	// ⇧⌘U: the focused terminal tab
	action_run("mark_unread")
	core.inbox_drain()
	_, t11, _ := core.find_tab(11)
	testing.expect(t, t11 != nil && t11.unseen)
	testing.expect_value(t, menubar_key_action(.U, u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)), "mark_unread")

	// ⌥⇧⌘U: this Mac's two sessions; the waiting tab exactly as it was; another machine's untouched
	action_run("mark_all_read")
	core.inbox_drain()
	testing.expect_value(t, toast.text, "Marked 2 as read")
	for id in ([]u64{11, 21}) {
		_, x, _ := core.find_tab(id)
		testing.expectf(t, x != nil && !x.unseen, "tab %d still unseen", id)
	}
	_, w, _ := core.find_tab(12)
	testing.expect(t, w != nil && w.unseen && core.tab_status_view(w^).dot == .Waiting, "waiting for you stays as it was")
	_, r, _ := core.find_tab(31)
	testing.expect(t, r != nil && r.unseen, "another machine's: its own")
	action_run("mark_all_read")
	core.inbox_drain()
	testing.expect_value(t, toast.text, "Nothing unread")
	testing.expect_value(t, menubar_key_action(.U, u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT)), "mark_all_read")
}

// An app's declaration rewritten after its tab closed: ⇧⌘T does not run the
// replacement (the closed tab's command and folder are what may reopen, nothing else).
// Mark all sessions as read clears finished-not-seen only: an error not seen yet stays (and its record).
@(test)
mark_all_read_keeps_errors :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	errd := kp_tab(21, core.Shell_Tab{})
	errd.status = .Running
	errd.prog.state = .Error
	errd.unseen = true
	kp_session(200, "/tmp", errd)
	kp_session(100, "/tmp")
	state.current_session = 100
	action_run("mark_all_read")
	core.inbox_drain()
	_, e, _ := core.find_tab(21)
	testing.expect(t, e != nil && e.unseen, "the error is still not seen")
	testing.expect(t, e != nil && core.tab_status_view(e^).dot == .Error)
	testing.expect_value(t, toast.text, "Nothing unread")
}

// An agent's close the user confirmed in the bar records nothing; the user's own ×, confirmed,
// records; cancelled, its entry is skipped at ⇧⌘T (the tab is still there).
@(test)
closed_tabs_confirmations :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	state.settings.confirm_close[.Shell] = .Always
	running :: proc(id: u64) -> core.Tab {
		x := kp_tab(id, core.Shell_Tab{}, cwd = "/tmp")
		x.status = .Running
		return x
	}
	kp_session(100, "/tmp", running(10), running(11), running(12))
	state.current_session = 100
	r := core.run_command(core.Close_Tab{tab_id = 10}, {kind = .Control})
	testing.expect_value(t, r.error, "needs_confirmation")
	if len(state.pending_confirmations) == 1 {
		tok := strings.clone(state.pending_confirmations[0].token, context.temp_allocator)
		confirm_pending(tok) // the bar's Confirm
		core.inbox_drain()
	}
	_, gone, _ := core.find_tab(10)
	testing.expect(t, gone == nil, "confirmed and closed")
	testing.expect_value(t, len(closed_tabs), 0)
	// the user's ×: it asks; not answered yet: nothing to reopen (its entry waits)
	close_tab_click(11)
	core.inbox_drain()
	testing.expect_value(t, len(closed_tabs), 1)
	_, still, _ := core.find_tab(11)
	testing.expect(t, still != nil, "waiting for the answer")
	n := len(core.find_session(100).tabs)
	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, len(core.find_session(100).tabs), n)
	testing.expect_value(t, toast.text, "No closed tab to reopen")
	testing.expect(t, len(closed_tabs) == 1 && closed_tabs[0].pending, "still waiting for the answer")
}

// ⇧⌘T: newest first, in its session (brought to the front): a new shell in its folder (said so),
// then the editor's file; a tab whose session closed since is skipped; nothing left: a toast.
@(test)
closed_tabs_reopen_sends_the_opens :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	dir := kp_dir()
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/a.txt", dir)
	_ = os.write_entire_file(path, transmute([]u8)string("hello\n"))
	kp_session(100, dir)
	kp_session(200, dir, kp_tab(210, core.Shell_Tab{}, cwd = dir))
	state.current_session = 100
	action_run("reopen_closed_tab")
	testing.expect_value(t, toast.text, "No closed tab to reopen")
	toast_clear()
	r := core.run_command(core.Open_File{path = path, session = 100}, KP_UI)
	testing.expect(t, r.ok, r.error)
	close_tab_click(r.created_id)
	core.inbox_drain()
	close_tab_click(210)
	core.inbox_drain()
	testing.expect_value(t, len(closed_tabs), 2)
	state.current_session = 100
	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, state.current_session, u64(200))
	s2 := core.find_session(200)
	focused := core.session_focused_tab(s2)
	if focused != nil {
		_, is_shell := focused.kind.(core.Shell_Tab)
		testing.expect(t, is_shell && focused.id != 210, "a new shell")
	} else do testing.fail_now(t, "no tab")
	testing.expect_value(t, toast.text, fmt.tprintf("Reopened a new terminal in %s", core.path_tilde(dir)))
	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, state.current_session, u64(100))
	ed := core.session_focused_tab(core.find_session(100))
	if ed != nil {
		et, is_ed := ed.kind.(core.Editor_Tab)
		testing.expect(t, is_ed && et.path == path)
	} else do testing.fail_now(t, "no editor tab")
	// a tab whose session closed since: skipped
	core.pane_add_tab(s2, kp_tab(220, core.Editor_Tab{path = strings.clone(path)}))
	close_tab_click(220)
	core.inbox_drain()
	for &s, i in state.open_sessions do if s.id == 200 {
		ordered_remove(&state.open_sessions, i)
		break
	}
	toast_clear()
	action_run("reopen_closed_tab")
	testing.expect_value(t, toast.text, "No closed tab to reopen")
	// the menus and the key
	file: []Bar_Item
	for top in MENUBAR do if top.title == "File" do file = top.sub
	k := -1
	for it, i in file do if it.action == "close_session" do k = i
	testing.expect(t, k >= 0 && k + 1 < len(file) && file[k + 1].action == "reopen_closed_tab")
	testing.expect_value(t, menubar_key_action(.T, u32(sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT)), "reopen_closed_tab")
	testing.expect(t, action_ok("reopen_closed_tab"))
}

// ⇧⌘T reopens a Markdown preview in the set it was closed from: one in the IDE in the IDE (and the
// device in IDE mode), one in Session in Session, whichever mode the device is in when asked.
@(test)
closed_tabs_reopen_keeps_the_preview_set :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	dir := kp_dir()
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/a.md", dir)
	_ = os.write_entire_file(path, transmute([]u8)string("# a\n"))
	kp_session(100, dir)
	state.current_session = 100
	s := core.find_session(100)
	for ide in ([]bool{true, false}) {
		testing.expect(t, core.run_command(core.Set_Left_Tab{tab = ide ? .Files : .Sessions}, KP_UI).ok)
		r := core.run_command(core.Markdown_Open{path = path, session = 100}, KP_UI)
		if !testing.expect(t, r.ok, r.error) do return
		_, tab, _ := find_tab(r.created_id)
		testing.expect_value(t, core.ide_tab(s, tab.kind), ide)
		close_tab_click(r.created_id)
		core.inbox_drain()
		// asked from the other mode
		testing.expect(t, core.run_command(core.Set_Left_Tab{tab = ide ? .Sessions : .Files}, KP_UI).ok)
		action_run("reopen_closed_tab")
		core.inbox_drain()
		again := core.session_focused_tab(s)
		if !testing.expect(t, again != nil && again.id != r.created_id, "reopened") do return
		_, is_md := again.kind.(core.Markdown_Tab)
		testing.expectf(t, is_md && core.ide_tab(s, again.kind) == ide, "ide %v: reopened in its own set", ide)
		testing.expectf(t, (state.layout.left_tab == .Files) == ide, "ide %v: in the mode that shows it", ide)
		testing.expect_value(t, core.workspace_panes_check(), "")
		close_tab_click(again.id)
		core.inbox_drain()
		closed_tabs_clear()
	}
}

// mark_all_read decides in the core as it applies: an error that arrives after the window last saw
// the tab finished (unseen) and before the command applies keeps its unseen flag and its record.
// The user's at this Mac only; its count.
@(test)
mark_all_read_race_and_authority :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	x := kp_tab(21, core.Shell_Tab{})
	x.status = .Running
	x.unseen = true
	kp_session(200, "/tmp", x)
	kp_session(100, "/tmp")
	state.current_session = 100
	_, tab, _ := core.find_tab(21)
	testing.expect(t, core.tab_status_view(tab^).dot == .Unseen, "what the window sees")
	// the error arrives first, then the command
	core.run_command(core.Program_Status{tab_id = 21, summary = {state = .Error}}, {kind = .Internal})
	r := core.run_command(core.Mark_All_Read{}, KP_UI)
	testing.expect(t, r.ok)
	testing.expect_value(t, r.data, `{"count":0}`)
	_, tab, _ = core.find_tab(21)
	testing.expect(t, tab != nil && tab.unseen && core.tab_status_view(tab^).dot == .Error, "the error is kept, not seen")
	testing.expect_value(t, toast.text, "Nothing unread")
	// authority: the user's (#114: a hub's, on behalf of its user, marks this machine's own: that
	// is how another Mac's ⌥⇧⌘U reaches it; it goes no further, machine_route_test's
	// route_mark_all_read); never an agent's or a script's
}

// × → Cancel → an agent closes the tab later: ⇧⌘T does not reopen it. × × → the
// user's Confirm: exactly one entry.
@(test)
closed_tabs_cancel_and_repeat :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	state.settings.confirm_close[.Shell] = .Always
	state.settings.confirm[.Control][.Tab_Close] = .Auto
	running :: proc(id: u64) -> core.Tab {
		x := kp_tab(id, core.Shell_Tab{}, cwd = "/tmp")
		x.status = .Running
		return x
	}
	kp_session(100, "/tmp", running(10), running(11), running(12))
	state.current_session = 100
	close_tab_click(10)
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 do cancel_pending(strings.clone(state.pending_confirmations[0].token, context.temp_allocator))
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect(t, core.run_command(core.Close_Tab{tab_id = 10}, {kind = .Control}).ok)
	closed_tabs_settle()
	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, toast.text, "No closed tab to reopen")

	// × twice, one confirmation, the user's Confirm: one entry
	close_tab_click(11)
	core.inbox_drain()
	close_tab_click(11)
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 do confirm_pending(strings.clone(state.pending_confirmations[0].token, context.temp_allocator))
	core.inbox_drain()
	closed_tabs_settle()
	_, gone, _ := core.find_tab(11)
	testing.expect(t, gone == nil, "closed")
	testing.expect_value(t, len(closed_tabs), 1)
	toast_clear()
	action_run("reopen_closed_tab")
	core.inbox_drain()
	testing.expect_value(t, toast.text, "Reopened a new terminal in /tmp")
	toast_clear()
	action_run("reopen_closed_tab")
	testing.expect_value(t, toast.text, "No closed tab to reopen")

	// the palette's (and the menu bar's) Close tab asks too: Cancel records nothing, Confirm one
	ui_do(core.Focus_Tab{12})
	core.inbox_drain()
	action_run("close_tab")
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 do cancel_pending(strings.clone(state.pending_confirmations[0].token, context.temp_allocator))
	core.inbox_drain()
	closed_tabs_settle()
	_, kept, _ := core.find_tab(12)
	testing.expect(t, kept != nil, "cancelled: the tab stays")
	testing.expect_value(t, len(closed_tabs), 0)
	action_run("close_tab")
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if len(state.pending_confirmations) == 1 do confirm_pending(strings.clone(state.pending_confirmations[0].token, context.temp_allocator))
	core.inbox_drain()
	closed_tabs_settle()
	_, gone12, _ := core.find_tab(12)
	testing.expect(t, gone12 == nil, "confirmed: closed")
	testing.expect(t, len(closed_tabs) == 1 && closed_tabs[0].tab_id == 12 && !closed_tabs[0].pending, "the user's confirmed close is reopenable")
}

// Another machine's page ("Open a machine's web page…") is at 127.0.0.1 through an ssh forward
// that ends with its tab: not kept.
@(test)
closed_tabs_not_machine_pages :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	kp_session(100, "/tmp", kp_tab(10, core.Browser_Tab{url = strings.clone("http://127.0.0.1:50123/app")}), kp_tab(11, core.Browser_Tab{url = strings.clone("http://localhost:3000/")}))
	state.current_session = 100
	close_tab_click(10)
	close_tab_click(11)
	core.inbox_drain()
	closed_tabs_settle()
	testing.expect_value(t, len(closed_tabs), 1)
	if len(closed_tabs) == 1 do testing.expect_value(t, closed_tabs[0].what, "http://localhost:3000/")
}

// The new shell takes the keyboard from plain Settings, not from a pending decision.
@(test)
new_tab_settings_focus :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	kp_reset()
	defer kp_reset()
	kp_session(100, "/tmp")
	state.current_session = 100
	core.run_command(core.Set_Focus{widget = "settings"}, KP_UI)
	append(&state.pending_confirmations, core.Pending_Confirmation{summary = "Confirm"})
	e := sapp.Event{type = .KEY_DOWN, key_code = .T, modifiers = sapp.MODIFIER_SUPER}
	event(&e)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "settings")
	testing.expect(t, toast.err && strings.contains(toast.text, "Settings"), "refused Cmd-T explains why")
	clear(&state.pending_confirmations)
	event(&e)
	core.inbox_drain()
	testing.expect_value(t, state.focus_widget, "")
	testing.expect_value(t, len(core.cur().tabs), 2)
}

// A mod's prompt never traps the confirmation bar: while one is open the bar stays above it, its
// Cancel and Confirm take their clicks (the prompt staying open, its field untouched), a click on
// the bar focuses it and then Enter confirms there; unfocused, a typed key is the prompt's.
@(test)
confirm_bar_over_mod_prompt :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	kp_reset()
	saved_prompt, live := state.mod_prompt, ui_bridge_live
	defer {
		if live == nil do ui_bridge_live_stop() // ui_layout started the window's: the next test starts without it
		kp_reset()
		state.mod_prompt = saved_prompt
		confirm_bar_reset()
	}
	state.settings.confirm_close[.Shell] = .Always
	running :: proc(id: u64) -> core.Tab {
		x := kp_tab(id, core.Shell_Tab{}, cwd = "/tmp")
		x.status = .Running
		return x
	}
	kp_session(100, "/tmp", running(10), running(11))
	state.current_session = 100
	state.mod_prompt = {request_id = 1, mod_id = "m", kind = .Input, prompt = "Name?"}
	lay :: proc() {
		for _ in 0 ..< 2 do _ = ui_layout(1280, 800)
		bar_layout_done()
		bar_clicked = {}
	}
	centre :: proc(name: string) -> (x, y: f32, ok: bool) {
		d := clay.GetElementData(clay.ID(name))
		b := d.boundingBox
		return b.x + b.width / 2, b.y + b.height / 2, d.found
	}
	press :: proc(x, y: f32) {
		e := sapp.Event{type = .MOUSE_DOWN, mouse_button = .LEFT, mouse_x = x, mouse_y = y}
		event(&e)
		core.inbox_drain()
	}
	// Cancel, clicked with the prompt open
	close_tab_click(10)
	core.inbox_drain()
	lay()
	testing.expect_value(t, len(state.pending_confirmations), 1)
	if x, y, ok := centre("confirm_no"); testing.expect(t, ok, "Cancel laid out") do press(x, y)
	testing.expect_value(t, len(state.pending_confirmations), 0)
	testing.expect(t, mod_prompt_open(), "the prompt stays open")
	_, kept, _ := core.find_tab(10)
	testing.expect(t, kept != nil, "cancelled: the tab stays")
	// a click on the bar focuses it; Enter confirms there, not in the prompt
	close_tab_click(11)
	core.inbox_drain()
	lay()
	if x, y, ok := centre("confirm_text"); testing.expect(t, ok, "the bar's summary laid out") do press(x, y)
	testing.expect(t, confirm_bar_is_focused(), "the click focused the bar")
	enter := sapp.Event{type = .KEY_DOWN, key_code = .ENTER}
	event(&enter)
	core.inbox_drain()
	_, gone, _ := core.find_tab(11)
	testing.expect(t, gone == nil, "Enter confirmed: the tab closed")
	testing.expect(t, mod_prompt_open() && tf_text(&mod_prompt_ui.field) == "", "the prompt stays open, its field untouched")
	// unfocused, typing is the prompt's
	ch := sapp.Event{type = .CHAR, char_code = 'x'}
	event(&ch)
	testing.expect_value(t, tf_text(&mod_prompt_ui.field), "x")
}

// A mod's prompt opened while the bar has the keyboard takes it: the bar's focus goes, so the
// prompt's Enter (a pick) or Esc never confirms or cancels the confirmation behind it.
@(test)
mod_prompt_takes_focused_bar_keys :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return
	kp_reset()
	saved_prompt, live := state.mod_prompt, ui_bridge_live
	defer {
		if live == nil do ui_bridge_live_stop()
		kp_reset()
		state.mod_prompt = saved_prompt
		confirm_bar_reset()
	}
	state.settings.confirm_close[.Shell] = .Always
	running :: proc(id: u64) -> core.Tab {
		x := kp_tab(id, core.Shell_Tab{}, cwd = "/tmp")
		x.status = .Running
		return x
	}
	kp_session(100, "/tmp", running(10), running(11))
	state.current_session = 100
	for key, i in ([]sapp.Keycode{.ENTER, .ESCAPE}) {
		id := u64(10 + i)
		close_tab_click(id)
		core.inbox_drain()
		_ = ui_layout(1280, 800)
		confirm_bar_focus_head()
		testing.expectf(t, confirm_bar_is_focused(), "%v: the bar has the keyboard", key)
		items := make([dynamic]string)
		append(&items, "first", "second")
		state.mod_prompt = {request_id = 7, mod_id = "m", kind = .Pick, prompt = "Pick one", items = items}
		app.key_taken = false
		e := sapp.Event{type = .KEY_DOWN, key_code = key}
		event(&e)
		taken := app.key_taken
		core.inbox_drain()
		testing.expectf(t, len(state.pending_confirmations) == 1, "%v: the confirmation still waits (%d)", key, len(state.pending_confirmations))
		_, kept, _ := core.find_tab(id)
		testing.expectf(t, kept != nil, "%v: the tab stays", key)
		testing.expectf(t, !confirm_bar_is_focused(), "%v: the prompt took the bar's keyboard", key)
		testing.expectf(t, taken, "%v: the prompt took the key", key) // the bar did not: the confirmation waits
		delete(items)
		state.mod_prompt = {}
		if len(state.pending_confirmations) == 1 do cancel_pending(strings.clone(state.pending_confirmations[0].token, context.temp_allocator))
		core.inbox_drain()
	}
}
