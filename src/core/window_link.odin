package core

// The window's connection to its core (docs/plans/background-core.md §10.2, M3-F; §5.8): the
// in-memory transport (src/corewire) carrying the framed wire's JSON channel, in process. M4
// carries the same messages over core.sock.
//
// The `ui` caller has one door, this one: core_attach_window(), which no socket line, token or
// `--ctl` path reaches (socket.odin never mints a ui or internal token, and its request parser
// has no state.subscribe). What only the window may do rides on it:
//   - its commands run as `ui`, parsed with parse_command_ui (the UI-only fields: Close_Session.ask,
//     Focus_Session.reopen, Set_Home_Dir.setup), so it confirms for agents and replays Claude's flags;
//   - state.subscribe: the state stream (state_wire.odin) carries what get_state keeps from agents
//     (confirmation tokens, transcript paths, account folders);
//   - window.command: the few internal commands the window reports (an app's status, a comment,
//     the keyboard taken or let go, a git HEAD read, the OS appearance...), from a closed list.
//
// Window -> core (each a JSON object, "v":1):
//   {"type":"state.subscribe"}                      the core answers with state.full, then deltas
//   {"type":"command","id":"7","command":{...},"menu":"…","now":true}
//       a ui command (command_wire_json). id "": no reply. now: run at once (as a direct call
//       did), else queued in the inbox (as ui_do / ui_run did). menu: a menu row's label
//       (menu_result shows its outcome).
//   {"type":"window.command","id":"8","now":true,"command":{"focus_take":{"widget":"…"}}}
//       one of WINDOW_COMMANDS, encoded by its fields (state_wire.odin's encoding), run as internal
//   finished, tab_host.event: the tab host's (tabhost_route.odin)
//   {"type":"window.reply","id":"q3","reply":{...}}  the answer to a window.request that asked for one
//   {"type":"window.facts","facts":{...}}             what only the window knows (Window_Facts)
//   {"type":"window.tab_facts","tab_id":T,"facts":{...}|null}   ...of one tab (Tab_Facts)
// Core -> window:
//   state.full / state.delta (state_wire.odin)
//   {"type":"doc.patch","doc_id":D,"rev":R,...}   another client's batch on a document it shows (doc_wire.odin)
//   {"type":"result","id":"7","request_id":N,"result":{...}}   the socket's reply (reply_json)
//   {"type":"toast","text":"…","err":false}
//   {"type":"window.request","id":"q3","request":{"op":"open_url",...}}   id "": no reply wanted
//   {"type":"confirmation.parked","summary":"…","by_user":true}   one waits in the confirmation bar
//   tab_host.call: a browser, app, Markdown or editor command for the window's part (tabhost_route.odin)
// The window's messages are read with a decode budget far below state's (wire_read_budget_window),
// and at most WINDOW_COMMANDS_PER_PUMP of its commands run per pump.
// Terminal streams (channels ≥ 1, term.* messages): term_stream.odin.
//
// Order (design Q9): a command's state.delta is sent before its result, so the window, which waits
// for its own result, has the new state when it reads it. In process the wait is nil: the window
// sends, then calls window_link_pump (and inbox_drain for a queued one), and the core's frames are
// read at once (on_frames).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:reflect"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"
import cw "../corewire"
import jg "../jsonguard"
import "../trust"

// The internal commands the window may send (window.command), run with the internal caller.
// Nothing else is decoded from window.command; a socket never sees this list.
// (A tab's page, app and workers report as tab_host.event instead: TAB_HOST_COMMANDS, tabhost_route.odin.)
WINDOW_COMMANDS := [?]typeid {
	Comment_Add, // a comment the user made on a page or an app (ui_comments.odin, browser_annotate.odin)
	Focus_Take, // a window widget took the keyboard (sheets, browser fields)
	Focus_Release, // ...and let it go
	Set_Last_Harness, // a New session picker row was chosen (harness_used)
	Git_Head_Done, // an editor's git HEAD read (editor_git.odin's worker)
	System_Appearance, // the OS switched light or dark
	Notifications_Mark_Read, // the window came to the front: the session on screen is seen
	Set_Unread, // ...and its tabs' finished marks
	Claude_Typed, // a separate core: the user typed in a Claude tab's prompt (claude_note_typed)
	Claude_Status_Dismiss, // and closed a Claude tab's status banner (claude_status_dismiss)
	App_Socket, // a separate core: an app tab's token, a line to its program, its connection forgotten
	Harness_Install, // a separate core: the setup sheet's Install, Update or Close (harness_install.odin)
	Fs_Changed, // a separate core: what the window's file watcher saw (fs_model.odin)
	Holder_Restart, // a separate core: the palette's Restart session holder (holder_restart.odin)
	Doc_Reload, // an editor's Reload the user chose (its banner, or reload_file the core confirmed): no second ask (doc_client.odin)
}

// What a frame from the core is (window_msg_parse).
Window_Msg_Kind :: enum u8 {
	Unknown, // a newer core's: ignored
	Case_Reject, // native socket only; never establishes availability
	Case_Offer, Case_Snapshot, // private to a mounted native Insights view
	State, // state.full or state.delta: replica_apply takes the text
	Result,
	Toast,
	Tab_Host_Call, // tab_host_call_parse takes the text (tabhost_route.odin)
	Term, // term.attached, term.scroll: the window's terminal streams take the text (term_view.odin)
	Window_Request, // window_request_parse takes the text
	Confirmation_Parked, // text (its summary), by_user (err)
	Finished, // a pending command of its own ended: request_id, result (window_link_finished)
	Doc_Patch, // another client's batch on a document it shows: doc_patch_parse takes the text (doc_wire.odin)
}

Window_Msg :: struct {
	kind:   Window_Msg_Kind,
	case_reject_ns: i64,
	case_watch, case_nonce: i64,
	id:     string, // Result: the command's id
	request_id: u64, // Result, Finished: the core's id for it
	result: Result, // Result, Finished (temp allocator)
	text:   string, // Toast; Confirmation_Parked: its summary
	err:    bool, // Toast; Confirmation_Parked: only the user can confirm it
}

Window_Link :: struct {
	t:          ^cw.Mem_Transport, // heap: a window closed for overflowing keeps its end (link_close_overflowed); nil over core.sock
	sock:       ^cw.Sock_Transport, // a separate core: the window's connection on core.sock (window_sock.odin); nil in process
	sock_peer:  trust.Peer, // ...its peer as read at accept (sock_open's peer_check)
	core_end:   cw.Mem_End,
	win_end:    cw.Mem_End,
	on_frames:  proc(), // in process: the window reads what the core just sent
	on_drain:   proc(), // in process: a top-level inbox drain starts (the window frees what its replica retired)
	subscribed: bool,
	held_off:   bool, // test mode over core.sock: detach_window's window plays gone, its link kept for the script (script_core_line)
	case_reject_sent: Maybe(i64), // nil until the first explicit native request
	fix_offers: [dynamic]^Investigate_Fix_Offer, // core thread only; owned by the current watch
	case_watch: struct {
		visible_serial: u64, // only after this window explicitly reported hidden:false
		nonce: i64, // belongs to the connection; replacing or cancelling a watch never resets it
		id, capture: i64, // one replaceable offer; capture stays on this end
		insights_tab: u64, // the native tab visible when this watch was registered
		fix_revision: u64, // rejection snapshot of the latest completed native projection
		available: bool,
	},
	sent:       State_Sent, // what the window's replica holds
	dirty:      bool, // window_state_changed since the last delta
	replies:    [dynamic]^Link_Reply, // queued commands' replies, freed once delivered
	pumping:    int,
	need_full:  bool, // a state message was refused: the next flush sends state.full
	too_large_said: bool,
	too_large:  bool, // the last state.full was over the frame limit, at State.version too_large_version
	too_large_version: u64,
	full_builds: int, // state.full texts built (tests)
	untracked:  [dynamic]string, // test mode: writes no trigger announced (window_link_check; heap)
	// what the window sent while the core sent it a terminal's frames (link_send reads its CREDITs
	// at once, in process): the rest waits here, in order, for the next pump. Capped as the
	// transport is (cw.Backlog): past it the window is closed (overflowed)
	backlog:    cw.Backlog,
	overflowed: bool, // the backlog was full: the link closes at the next pump or flush (not mid-stream)
	// what the window last reported (window.facts, window.tab_facts; heap): has_facts false until
	// it first did
	facts:      Window_Facts,
	has_facts:  bool,
	tab_facts:  map[u64]Tab_Facts,
	next_ask:   u64,
	asking:     [dynamic]Link_Ask, // requests waiting for their reply (nested: one inside another's answer)
	web_result_seq: u64,
	web_results: map[u64]Web_Outcome, // pending request -> outcome owned by this link
	following:  map[u64]bool, // over core.sock: its commands answered pending, true: send finished; false: toast an intent failure
	hub:        bool, // another machine's core, not a window (window_sock.odin's hub door; §10.4 M6-A)
	hub_from:   string, // heap: that machine's name
	web:        bool, // a paired browser over web access (web.odin): the user's window with a hub's caps
	web_device: string, // heap: its device id (web_revoke closes it)
	web_name:   string, // heap: what it calls itself
	serial:     u64, // this connection's number in this run (link_serials): a hub's pi_handoff copy is bound to it
}

@(private = "file")
Link_Ask :: struct {
	id:    string, // temp
	got:   bool,
	reply: Window_Reply, // temp allocator
}

@(private = "file")
Link_Reply :: struct {
	using reply: Reply,
	id:          string, // heap
	delivered:   bool,
}

@(private = "file")
link: ^Window_Link

// Tests: stands in another attached link (a hub's, a browser's); returns the one before.
when TEST_HOOKS {
	window_link_swap_for_test :: proc(l: ^Window_Link) -> ^Window_Link {
		old := link
		link = l
		return old
	}
}

// The window is attached (test mode over core.sock: not while detach_window holds it off).
window_attached :: proc() -> bool {return link != nil && !link.held_off}

// A window is attached, not a hub (another machine's core) nor a paired browser.
window_link_is_window :: proc() -> bool {return window_attached() && !link.hub && !link.web}

@(private = "package")
atlas_case_window :: proc() -> bool {
	return core_separate && window_link_is_sock() && window_link_is_window() && link.subscribed
}

// Only a local window can register a watch or pull an offer. In particular
// a forwarded command's UI caller is not the native window.
@(private = "file")
link_case_native :: proc(obj: json.Object, caller: Caller) -> bool {
	if !atlas_case_window() || "as" in obj || "on_behalf" in obj || "menu" in obj do return false
	return caller.kind == .UI && caller.tab_id == 0 && !caller_from_hub(caller) && !caller_from_web(caller)
}

@(private = "file")
link_case_visible :: proc() -> bool {
	when ODIN_OS != .Darwin do return false
	return link.has_facts && !link.facts.hidden && link.serial != 0 && link.case_watch.visible_serial == link.serial
}

@(private = "package")
Atlas_Fix_Request :: struct {
	mount, serial: u64,
	watch, capture: i64,
}

@(private = "package")
atlas_fix_mount: u64 // atomic: worker checks revocation without dereferencing a window

// Like link.following, these offers are accessed only on the core thread.
// At most one per Case, and only for this native connection and mount.
@(private = "package")
investigate_fix_forget :: proc(cid := "") {
	if link == nil do return
	if cid == "" {
		for p in link.fix_offers do investigate_fix_offer_free(p)
		delete(link.fix_offers)
		link.fix_offers = nil
		return
	}
	for p, i in link.fix_offers do if p.candidate.case_id == cid {
		unordered_remove(&link.fix_offers, i)
		investigate_fix_offer_free(p)
		return
	}
}

@(private = "package")
link_fix_offer :: proc(p: ^Investigate_Fix_Offer, id: u64) -> u64 {
	if !atlas_fix_native_current(p.check.fix) || id not_in link.following || len(link.fix_offers) >= ATLAS_CASES_MAX_CASES {
		investigate_fix_offer_free(p)
		return 0
	}
	if link.fix_offers == nil do link.fix_offers = make([dynamic]^Investigate_Fix_Offer, runtime.heap_allocator())
	append(&link.fix_offers, p)
	return p.token
}

@(private = "package")
link_take_fix_offer :: proc(cid: string, fix: Atlas_Fix_Request, token: u64) -> ^Investigate_Fix_Offer {
	if !atlas_fix_native_current(fix) || link.case_watch.fix_revision == 0 do return nil
	for p, i in link.fix_offers {
		if p.token != token || p.candidate.case_id != cid || p.check.fix != fix do continue
		unordered_remove(&link.fix_offers, i) // consume before any blocking work, even on refusal
		return p
	}
	return nil
}

@(private = "file")
atlas_fix_mount_bump :: proc() -> u64 {
	investigate_fix_forget()
	return sync.atomic_add(&atlas_fix_mount, 1) + 1
}

@(private = "package")
atlas_fix_insights_tab :: proc() -> u64 {
	s := cur_view()
	if s == nil || !s.home || s.machine != 0 do return 0
	for t in s.tabs {
		if v, ok := t.kind.(Atlas_View_Tab); ok && v.view == .Insights && session_tab_shown(s, t.id) do return t.id
	}
	return 0
}

@(private = "package")
atlas_fix_native_current :: proc(req: Atlas_Fix_Request) -> bool {
	return atlas_case_window() && link_case_visible() && link.serial == req.serial &&
	       link.case_watch.insights_tab != 0 && link.case_watch.insights_tab == atlas_fix_insights_tab() &&
	       req.mount == sync.atomic_load(&atlas_fix_mount) && req.watch > 0 &&
	       link.case_watch.id == req.watch && req.capture > 0 && link.case_watch.capture == req.capture
}

@(private = "package")
atlas_fix_native_bind :: proc(req: Atlas_Fix_Request, revision: u64) -> bool {
	if !atlas_fix_native_current(req) || revision == 0 do return false
	link.case_watch.fix_revision = revision
	return true
}

@(private = "package")
atlas_fix_native_revision :: proc(req: Atlas_Fix_Request) -> u64 {
	return atlas_fix_native_current(req) ? link.case_watch.fix_revision : 0
}

// A read is never a command, even to an old peer. Consume the exact offer
// once. A superseded request still gets an empty answer to release the slot.
@(private = "file")
link_case_read :: proc(caller: Caller, watch, nonce: i64) {
	w := &link.case_watch
	if watch <= 0 || w.id != watch || !link_case_visible() || nonce <= 0 || nonce > w.nonce do return
	data := "null"
	if nonce == w.nonce && w.available {
		w.available = false
		capture := w.capture
		if atlas_learning_active() && !atlas_case_fallback_active() &&
		   capture == sync.atomic_load(&atlas_case_synced_ns) && capture > atlas_case_rejected_through() {
			native := caller
			native.case_fix = {sync.atomic_load(&atlas_fix_mount), link.serial, watch, capture}
			r := atlas_cases_project({include_muted = true, evidence = true}, native, "", "", capture)
			if !r.ok || len(r.data) > ATLAS_CASE_SNAPSHOT_MAX_BYTES {
				atlas_case_reject(capture)
			} else if capture == sync.atomic_load(&atlas_case_synced_ns) && capture > atlas_case_rejected_through() {
				data = r.data
			}
		}
	}
	if !atlas_case_window() || !link_case_visible() || w.id != watch do return
	if !link_send(fmt.tprintf(`{{"v":%d,"type":"case.snapshot","watch":%d,"nonce":%d,"data":%s}}`, PROTOCOL_VERSION, watch, nonce, data)) {
		cw.sock_close(link.sock)
	}
}

// Attaches the window: the only way to get the ui caller (main.odin's client, at init). Returns
// the window's end of the transport. on_frames is called after the core sends it anything.
// Main thread.
core_attach_window :: proc(on_frames: proc(), on_drain: proc() = nil) -> (end: cw.Mem_End, ok: bool) {
	if link != nil {
		log_ln("Deckhand: a second window may not attach while one is attached")
		return {}, false // one window at a time, in a release build too
	}
	heap := runtime.heap_allocator()
	link = new(Window_Link, heap)
	link_serials += 1
	link.serial = link_serials
	link.t = new(cw.Mem_Transport, heap)
	link.core_end, link.win_end = cw.mem_open(link.t, allocator = heap)
	link.on_frames = on_frames
	link.on_drain = on_drain
	link.replies = make([dynamic]^Link_Reply, heap)
	link.untracked = make([dynamic]string, heap)
	cw.backlog_init(&link.backlog, allocator = heap)
	link.sent.sections = make(map[string]string, heap)
	link.tab_facts = make(map[u64]Tab_Facts, heap)
	link.asking = make([dynamic]Link_Ask, heap)
	return link.win_end, true
}

// Replies of a window that went while the inbox still held them (core_detach_window): they live
// until the inbox answered (delivered), then go at the next pump. Main thread.
@(private = "file")
link_orphans: [dynamic]^Link_Reply

@(private = "file")
link_orphan_deliver :: proc(r: ^Reply, request_id: u64) {(^Link_Reply)(r).delivered = true}

@(private = "file")
link_orphans_free :: proc() {
	heap := runtime.heap_allocator()
	keep := 0
	for r in link_orphans {
		if r.delivered {
			result_free(r.result)
			delete(r.id, heap)
			free(r, heap)
			continue
		}
		link_orphans[keep] = r
		keep += 1
	}
	resize(&link_orphans, keep)
}

window_link_orphans_for_test :: proc() -> int {return len(link_orphans)}

// The window went (tests; M3-G's detach). Main thread. keep_transport: the window still holds its
// end (link_close_overflowed): the transport is closed, not freed, so its sends fail instead.
core_detach_window :: proc(keep_transport := false) {
	if link == nil do return
	if core_separate && link.sock != nil && !link.hub && !link.web {
		atlas_fix_mount_bump()
		atlas_case_reject()
	}
	heap := runtime.heap_allocator()
	term_streams_window_gone() // its terminal streams end (term_stream.odin)
	link_free_replies() // the delivered ones; the inbox may still hold the others
	if len(link.replies) > 0 && link_orphans == nil do link_orphans = make([dynamic]^Link_Reply, heap)
	for r in link.replies {
		r.deliver = link_orphan_deliver
		append(&link_orphans, r)
	}
	delete(link.replies)
	for u in link.untracked do delete(u, heap)
	delete(link.untracked)
	cw.backlog_destroy(&link.backlog)
	link_facts_free()
	delete(link.asking)
	gone_following := make([dynamic]u64, 0, len(link.following), context.temp_allocator)
	for req_id in link.following do append(&gone_following, req_id)
	delete(link.following)
	delete(link.web_results)
	state_sent_free(&link.sent)
	if link.sock != nil {
		cw.sock_flush(link.sock) // what is queued (a last toast) goes if the socket takes it now
		cw.sock_destroy(link.sock)
		free(link.sock, heap)
	} else {
		cw.mem_close(link.core_end)
		if !keep_transport {
			cw.mem_destroy(link.t)
			free(link.t, heap)
		}
	}
	if link.hub do pi_handoff_link_gone(link.serial) // a copy it was sending goes (pi_handoff.odin)
	delete(link.hub_from, heap)
	delete(link.web_device, heap)
	delete(link.web_name, heap)
	free(link, heap)
	link = nil
	for req_id in gone_following {
		atlas_problems_cancel(req_id, "the requester's connection closed")
		memory_query_cancel(req_id, "the requester's connection closed")
		loop_rpc_cancel(req_id, "the requester's connection closed")
	}
	tab_host_detached() // what the window owed ends: no_window (tabhost_route.odin)
}

// A top-level inbox drain starts (inbox_drain): the window's hook, if it set one.
window_link_drain_starts :: proc() {if link != nil && link.on_drain != nil do link.on_drain()}

// Something the window shows changed (window_state_changed): the next flush looks.
window_link_dirty :: proc() {
	if link == nil do return
	link.dirty = true
	if link.case_watch.insights_tab != 0 && link.case_watch.insights_tab != atlas_fix_insights_tab() {
		link.case_watch.insights_tab, link.case_watch.fix_revision = 0, 0
		atlas_fix_mount_bump()
	}
}

Waiting_Toast :: struct {
	text: string, // heap
	err:  bool,
}

// Toasts that wait for the next window to subscribe while none is (window_toast_shown).
@(private = "file")
toasts_waiting: [dynamic]Waiting_Toast

// A toast the user must see even when it happens before a window attached (a core's start: #202's
// replaced holder): sent now to a subscribed window, else at the next one's state.subscribe.
window_toast_shown :: proc(text: string, err := false) {
	if link != nil && link.subscribed && !link.web {
		_ = window_link_toast(text, err)
		return
	}
	heap := runtime.heap_allocator()
	if toasts_waiting.allocator.procedure == nil do toasts_waiting = make([dynamic]Waiting_Toast, heap)
	if len(toasts_waiting) < 8 do append(&toasts_waiting, Waiting_Toast{strings.clone(text, heap), err})
}

@(private = "file")
toasts_waiting_send :: proc() {
	for t in toasts_waiting {
		_ = window_link_toast(t.text, t.err)
		delete(t.text, runtime.heap_allocator())
	}
	clear(&toasts_waiting)
}

// A short line at the bottom of the window. False: no window attached.
window_link_toast :: proc(text: string, err: bool) -> bool {
	if link == nil do return false
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"toast","text":`, PROTOCOL_VERSION)
	json_quote(&b, text)
	fmt.sbprintf(&b, `,"err":%v}}`, err)
	link_send(strings.to_string(b))
	return true
}

// The state delta, if anything changed since the window's replica was sent: a command bumped
// State.version, or window_state_changed was called. Main thread; at every inbox_drain's end
// and before each of the window's results. sweep: compare every section whatever the triggers
// said (before each of the window's results, after a drain that ran a ui command, and a few
// times a second from the window's frames), so the replica never stays behind a write that
// signalled nothing. Test mode records each such write (link.untracked), and
// window_link_check fails the scene on one that UNTRACKED_OK does not list.
window_link_flush :: proc(sweep := false) {
	if link != nil && link.overflowed do link_close_overflowed()
	if link == nil || !link.subscribed do return
	tab_term_facts_tick(time.tick_now()) // a terminal made or gone this tick goes with this delta
	core_live_tick() // over core.sock: what a command did to the runtime goes with its delta (core_live.odin)
	tab_live_tick() // ...and to each tab's (core_loop.odin)
	// A revocation is not a State delta: it must get through even when State
	// cannot fit. No disk reads or Case lock here. A refused control frame
	// means the socket is unusable; leave its teardown to the regular pump.
	if atlas_case_window() {
		if snap := atlas_case_inputs; snap != nil && snap.observed_tick._nsec > atlas_case_rejected_through() &&
		   (snap.accounts_gen != claude_accounts_gen || !atlas_learning_active()) {
			atlas_case_reject()
		}
		ns := atlas_case_rejected_through()
		if sent, active := link.case_reject_sent.(i64); active && ns > sent {
			if !link_send(fmt.tprintf(`{{"v":%d,"type":"case.reject","through_ns":%d}}`, PROTOCOL_VERSION, ns)) {
				cw.sock_close(link.sock)
				return
			}
			link.case_reject_sent = ns
		}
		w := &link.case_watch
		if w.id > 0 && link_case_visible() && atlas_learning_active() && !atlas_case_fallback_active() {
			if capture := sync.atomic_load(&atlas_case_synced_ns); capture > max(w.capture, ns) {
				investigate_fix_forget()
				w.nonce += 1
				w.capture, w.available, w.fix_revision = capture, true, 0
				if !link_send(fmt.tprintf(`{{"v":%d,"type":"case.offer","watch":%d,"nonce":%d}}`, PROTOCOL_VERSION, w.id, w.nonce)) {
					cw.sock_close(link.sock)
					return
				}
			}
		}
	}
	link_free_replies()
	// an over-limit state.full is built again only once State changed (not on every frame's sweep)
	if link.need_full && link.too_large && !link.dirty && state.version == link.too_large_version do return
	triggered := link.dirty || link.sent.version != state.version
	if !triggered && !sweep && !link.need_full do return
	when TEST_HOOKS {
		if !triggered do link_note_untracked()
	}
	link.dirty = false
	if link.need_full {
		link.full_builds += 1
		link_send_state(state_full_json(&state, &link.sent))
		return
	}
	text, ok := state_delta_json(&state, &link.sent)
	if !ok do return
	link_send_state(text)
}

// Sends a state message. A refused one (too large, or the link failed) leaves the replica behind
// what link.sent says it holds, so the next flush sends state.full instead. A state.full over the
// frame limit is not retried until State changes: it is said once, and the window keeps the last
// state it got (test mode: the check fails).
@(private = "file")
link_send_state :: proc(text: string) {
	if len(text) > link_max_payload {
		if !link.too_large_said {
			log_fln("Deckhand: the window's state message is %d bytes, over the link's %d: the window keeps the state it has until State shrinks", len(text), link_max_payload)
			link.too_large_said = true
		}
		link.need_full = true
		link.too_large, link.too_large_version = true, state.version
		when TEST_HOOKS do if len(link.untracked) < 64 do append(&link.untracked, strings.clone("<state over the frame limit>", runtime.heap_allocator()))
		return
	}
	link.too_large = false
	if !link_send(text) {
		link.need_full = true
		return
	}
	link.need_full, link.too_large_said = false, false
}

// The largest state message the link sends (tests lower it).
link_max_payload := cw.MAX_PAYLOAD

// ---- test mode: writes to State that no trigger announced ----

// Writes the core makes outside commands with no version bump and no window_state_changed,
// that the check lets through: each a path (section with "*" for ids, "[*]" for list positions)
// and the site that makes it. This list is meant to shrink: give such a write a trigger instead.
// The check is best-effort: triggers are not per section, so an untracked write that shares a
// flush with any trigger is sent along with it and not flagged (per-section triggers: a follow-up).
UNTRACKED_OK := [?]struct {
	path, site: string,
}{}

// Each section that differs from what the window was sent, as the first differing path in it
// ("tabs:*[*].reload.started"), recorded in link.untracked.
@(private = "file")
link_note_untracked :: proc() {
	heap := runtime.heap_allocator()
	secs := state_sections(&state)
	now := make(map[string]bool, len(secs), context.temp_allocator)
	for x in secs {
		now[x[0]] = true
		old, had := link.sent.sections[x[0]]
		if had && old == x[1] do continue
		path := had ? json_diff_path(old, x[1]) : " (new)"
		if len(link.untracked) < 64 do append(&link.untracked, strings.concatenate({section_pattern(x[0]), path}, heap))
	}
	for k in link.sent.sections do if !now[k] && len(link.untracked) < 64 do append(&link.untracked, strings.concatenate({section_pattern(k), " (gone)"}, heap))
}

// "tabs:12" -> "tabs:*"
@(private = "file")
section_pattern :: proc(name: string) -> string {
	if c := strings.index_byte(name, ':'); c >= 0 do return strings.concatenate({name[:c + 1], "*"}, context.temp_allocator)
	return name
}

// The first path where two JSON texts differ: ".a.b", "[*].c", "" if equal (temp allocator).
json_diff_path :: proc(a, b: string) -> string {
	va, ea := jg.parse_string(a, .JSON, true, context.temp_allocator)
	vb, eb := jg.parse_string(b, .JSON, true, context.temp_allocator)
	if ea != nil || eb != nil do return " (unparsed)"
	return json_value_diff(va, vb, "")
}

@(private = "file")
json_value_diff :: proc(a, b: json.Value, path: string) -> string {
	#partial switch x in a {
	case json.Object:
		y, ok := b.(json.Object)
		if !ok do return path
		for k, v in x {
			w, has := y[k]
			if !has do return strings.concatenate({path, ".", k}, context.temp_allocator)
			if d := json_value_diff(v, w, strings.concatenate({path, ".", k}, context.temp_allocator)); d != "" do return d
		}
		for k in y do if k not_in x do return strings.concatenate({path, ".", k}, context.temp_allocator)
		return ""
	case json.Array:
		y, ok := b.(json.Array)
		if !ok do return path
		if len(x) != len(y) do return strings.concatenate({path, "[#]"}, context.temp_allocator)
		for i in 0 ..< len(x) do if d := json_value_diff(x[i], y[i], strings.concatenate({path, "[*]"}, context.temp_allocator)); d != "" do return d
		return ""
	case json.String:
		y, ok := b.(json.String)
		return ok && x == y ? "" : path
	case json.Integer:
		y, ok := b.(json.Integer)
		return ok && x == y ? "" : path
	case json.Float:
		y, ok := b.(json.Float)
		return ok && x == y ? "" : path
	case json.Boolean:
		y, ok := b.(json.Boolean)
		return ok && x == y ? "" : path
	case json.Null:
		_, ok := b.(json.Null)
		return ok ? "" : path
	}
	return path
}

// Test mode, after every script step (autotest.odin through client.odin): "" or why the scene
// fails. First a flush that only the triggers drive: what still differs from what the window was
// sent is a write that signalled nothing, as are those the sweeps since the last check recorded;
// each fails unless UNTRACKED_OK lists it. Then a sweep, and the replica must equal State: a
// difference left is a write by the window into its replica (one that bypassed commands), and
// the window gets the whole state again.
window_link_check :: proc(replica: ^State) -> string {
	if link == nil || !link.subscribed do return ""
	window_link_flush()
	when TEST_HOOKS do link_note_untracked()
	b := strings.builder_make(context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	for u in link.untracked {
		if seen[u] || untracked_ok(u) do continue
		seen[u] = true
		if len(seen) == 1 do strings.write_string(&b, "a write to State with no version bump and no window_state_changed (give it a trigger, or list it in UNTRACKED_OK): ")
		else do strings.write_string(&b, ", ")
		strings.write_string(&b, u)
	}
	for u in link.untracked do delete(u, runtime.heap_allocator())
	clear(&link.untracked)
	window_link_flush(sweep = true)
	clear(&link.untracked) // what that sweep found is in the report already
	if d := window_link_diverged(replica); d != "" {
		if len(seen) > 0 do strings.write_string(&b, "; ")
		strings.write_string(&b, "the window's replica differs from State (a write that bypassed commands): ")
		strings.write_string(&b, d)
		window_link_resync()
	}
	return strings.to_string(b)
}

@(private = "file")
untracked_ok :: proc(u: string) -> bool {
	for ok in UNTRACKED_OK do if u == ok.path do return true
	return false
}

// The most of the window's commands (command, window.command, tab_host.event) one pump takes: the
// rest wait in the transport for the next (inbox_drain pumps once a tick when one stops here), so
// a burst cannot hold the core loop.
WINDOW_COMMANDS_PER_PUMP := 512

// Reads the frames the window sent and acts on them: a queued command goes into the inbox (it
// runs at the next inbox_drain, in order), a "now" one runs here. capped: it stopped after
// WINDOW_COMMANDS_PER_PUMP commands, and more may wait. Main thread.
window_link_pump :: proc() -> (capped: bool) {
	if len(link_orphans) > 0 do link_orphans_free()
	if link != nil && link.overflowed do link_close_overflowed()
	if link == nil do return
	link.pumping += 1
	defer if link != nil do link.pumping -= 1
	ran := 0
	for link != nil {
		if ran >= WINDOW_COMMANDS_PER_PUMP do return true
		f: cw.Frame
		if bf, ok := cw.backlog_pop(&link.backlog); ok { // read early by link_send: before anything still in the transport
			f = bf
			f.payload = make([]u8, len(bf.payload), context.temp_allocator)
			copy(f.payload, bf.payload)
			delete(bf.payload, runtime.heap_allocator())
		} else if link.sock != nil {
			err: cw.Recv_Error
			f, err = cw.sock_recv(link.sock, context.temp_allocator)
			if err == .Closed {
				log_ln(link_end_text(link_who(), cw.sock_reason(link.sock), link_refused_detail()))
				core_detach_window() // the window went (or its peer changed): what it owed ends
				break
			}
			if err != .None do break
		} else {
			err: cw.Recv_Error
			f, err = cw.mem_recv(link.core_end, context.temp_allocator)
			if err != .None do break
		}
		if f.channel != cw.JSON_CHANNEL {
			term_stream_frame(f) // a terminal stream's input, credit or focus (term_stream.odin)
			continue
		}
		if f.kind != u8(cw.Kind.Data) do continue
		if link_message(string(f.payload)) do ran += 1
	}
	return false
}

// A JSON message for the window (term_stream.odin). False: no window.
window_link_send_text :: proc(text: string) -> bool {
	if link == nil do return false
	link_send(text)
	return true
}

// A frame on a terminal channel (term_stream.odin). In process the window takes it at once; the
// CREDIT it sends back is read here, so the stream can go on in the same tick.
window_link_send_frame :: proc(channel: u32, kind: cw.Kind, payload: []u8) -> cw.Send_Error {
	if link == nil || link.overflowed do return .Closed
	if link.sock != nil {
		e := cw.sock_send(link.sock, channel, kind, payload)
		if e == .None do cw.sock_flush(link.sock)
		return e // its CREDITs come back on the socket: the pump reads them
	}
	if e := cw.mem_send(link.core_end, channel, kind, payload); e != .None do return e
	if link.on_frames != nil do link.on_frames()
	link_take_credits()
	return .None
}

// Everything the window has sent: its CREDITs count now, the rest waits in the backlog, in order.
@(private = "file")
link_take_credits :: proc() {
	heap := runtime.heap_allocator()
	for link != nil {
		f, err := cw.mem_recv(link.core_end, heap)
		if err != .None do return
		if f.channel != cw.JSON_CHANNEL && f.kind == u8(cw.Kind.Credit) && len(link.backlog.frames) == 0 {
			term_stream_frame(f)
			delete(f.payload, heap)
			continue
		}
		if !cw.backlog_push(&link.backlog, f) { // over its cap (the payload is freed): the window goes
			link.overflowed = true
			return
		}
	}
}

// The window sent more than the backlog holds (link_take_credits): it is closed, as the socket
// transport closes a peer past its cap. Called where nothing iterates the streams (pump, flush).
@(private = "file")
link_close_overflowed :: proc() {
	log_ln("Deckhand:", link_who(), "sent more than its link holds: the core closed it")
	core_detach_window(keep_transport = true) // in process the window keeps its end: its sends now fail (a few KiB kept)
}

// Whether the replica equals the core's State (test mode, after every script step, autotest.odin):
// "" or which sections differ. Run window_link_flush(sweep = true) first: a section that still
// differs is a write by the window into its replica (one that bypassed commands), or a section
// the replica decodes differently from how the core encodes it.
window_link_diverged :: proc(replica: ^State) -> string {
	if link == nil || !link.subscribed do return ""
	mine := state_sections(&state)
	theirs := state_sections(replica)
	b := strings.builder_make(context.temp_allocator)
	n := 0
	note :: proc(b: ^strings.Builder, n: ^int, name, a, c: string) {
		if n^ >= 4 do return
		if n^ > 0 do strings.write_string(b, "; ")
		n^ += 1
		at := 0
		for at < len(a) && at < len(c) && a[at] == c[at] do at += 1
		from := max(at - 40, 0)
		fmt.sbprintf(b, "%s: core %q, window %q", name, a[from:min(at + 60, len(a))], c[from:min(at + 60, len(c))])
	}
	seen := make(map[string]bool, context.temp_allocator)
	for x in theirs do seen[x[0]] = true
	for x in mine {
		found := false
		for y in theirs do if y[0] == x[0] {
			found = true
			if y[1] != x[1] do note(&b, &n, x[0], x[1], y[1])
		}
		if !found do note(&b, &n, x[0], x[1], "<missing>")
		delete_key(&seen, x[0])
	}
	for k in seen do note(&b, &n, k, "<missing>", "…")
	if n == 0 do return ""
	return strings.to_string(b)
}

// Sends the window a fresh state.full (after a divergence, so one failure does not repeat).
window_link_resync :: proc() {
	if link == nil || !link.subscribed do return
	link_send_state(state_full_json(&state, &link.sent))
}

// ---- the window's side of the encoding (client.odin calls these; the window has no codec) ----

// A ui command as the window sends it. id "": no reply.
window_msg_command :: proc(cmd: Command, id: string, now := false, menu := "", as: Caller = {}, case_watch: i64 = 0) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"command","id":`, PROTOCOL_VERSION)
	json_quote(&b, id)
	if now do strings.write_string(&b, `,"now":true`)
	if case_watch > 0 do fmt.sbprintf(&b, `,"case_watch":%d`, case_watch)
	// test mode's script: its line's caller (script, control, panel); the core honours it only in test mode
	if name := SCRIPT_AS_NAMES[as.kind]; name != "" do fmt.sbprintf(&b, `,"as":{{"kind":"%s","tab_id":%d}}`, name, as.tab_id)
	if menu != "" {
		strings.write_string(&b, `,"menu":`)
		json_quote(&b, menu)
	}
	strings.write_string(&b, `,"command":`)
	strings.write_string(&b, command_wire_json(cmd))
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// One of WINDOW_COMMANDS as the window sends it; ok false: not one of them.
window_msg_internal :: proc(cmd: Command, id: string, now := false) -> (text: string, ok: bool) {
	vt := reflect.union_variant_typeid(cmd)
	if !window_command_ok(vt) do return "", false
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"window.command","id":`, PROTOCOL_VERSION)
	json_quote(&b, id)
	if now do strings.write_string(&b, `,"now":true`)
	strings.write_string(&b, `,"command":{`)
	c := cmd
	ti := type_info_of(vt)
	wire_write_lower(&b, wire_variant_name(ti))
	strings.write_byte(&b, ':')
	wire_write(&b, &c, ti) // a union's variant sits at its start
	strings.write_string(&b, "}}")
	return strings.to_string(b), true
}

// What only the window knows, as it sends it (client.odin, whenever it changed).
window_msg_facts :: proc(f: ^Window_Facts) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"window.facts","facts":`, PROTOCOL_VERSION)
	wire_write(&b, f, type_info_of(Window_Facts))
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// ...of one tab (nil: it has none any more).
window_msg_tab_facts :: proc(tab_id: u64, f: ^Tab_Facts) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"window.tab_facts","tab_id":%d,"facts":`, PROTOCOL_VERSION, tab_id)
	if f == nil do strings.write_string(&b, "null")
	else do wire_write(&b, f, type_info_of(Tab_Facts))
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// The window's answer to a window.request.
window_msg_reply :: proc(id: string, r: ^Window_Reply) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"window.reply","id":`, PROTOCOL_VERSION)
	json_quote(&b, id)
	strings.write_string(&b, `,"reply":`)
	wire_write(&b, r, type_info_of(Window_Reply))
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// A window.request, for the window (temp allocator). id "": it wants no reply.
window_request_parse :: proc(text: string) -> (id: string, r: Window_Request, err: string) {
	v, jerr := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if jerr != nil do return "", {}, "invalid JSON"
	obj, ok := v.(json.Object)
	if !ok do return "", {}, "not an object"
	id = string(obj["id"].(json.String) or_else "")
	wire_read_budget(text) // from the core: the window trusts it
	if e := wire_read(obj["request"], &r, type_info_of(Window_Request), context.temp_allocator); e != "" do return id, {}, fmt.tprintf("window.request%s", e)
	return id, r, ""
}

window_msg_case_fix :: proc(id, case_id: string, watch, capture: i64) -> string {
	return window_msg_case_action("case.investigate", id, case_id, watch, capture, 0)
}

window_msg_case_admit :: proc(id, case_id: string, watch, capture: i64, token: u64) -> string {
	return window_msg_case_action("case.admit", id, case_id, watch, capture, token)
}

@(private = "file")
window_msg_case_action :: proc(kind, id, case_id: string, watch, capture: i64, token: u64) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"%s","watch":%d,"capture":%d,`, PROTOCOL_VERSION, kind, watch, capture)
	if kind == "case.admit" do fmt.sbprintf(&b, `"token":%d,`, token)
	strings.write_string(&b, `"id":`)
	json_quote(&b, id)
	strings.write_string(&b, `,"case_id":`); json_quote(&b, case_id)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// Nonce zero ends the watch; positive acknowledges one offer with a pull.
window_msg_case :: proc(watch, nonce: i64) -> string {
	return fmt.tprintf(`{{"v":%d,"type":"case.read","watch":%d,"nonce":%d}}`, PROTOCOL_VERSION, watch, nonce)
}

window_msg_subscribe :: proc() -> string {
	return fmt.tprintf(`{{"v":%d,"type":"state.subscribe"}}`, PROTOCOL_VERSION)
}

// A frame from the core, for the window (temp allocator).
window_msg_parse :: proc(text: string) -> (m: Window_Msg, err: string) {
	v, jerr := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if jerr != nil do return {}, "invalid JSON"
	obj, ok := v.(json.Object)
	if !ok do return {}, "not an object"
	type, _ := obj["type"].(json.String)
	switch type {
	case "case.offer", "case.snapshot":
		m.kind = type == "case.offer" ? .Case_Offer : .Case_Snapshot
		m.case_watch = i64(obj["watch"].(json.Integer) or_else 0)
		m.case_nonce = i64(obj["nonce"].(json.Integer) or_else 0)
		if m.kind == .Case_Snapshot {
			if members, ok := json_members_raw(strings.trim_space(text)); ok {
				for member in members do if member.key == "data" do m.text = member.raw
			}
		}
	case "case.reject":
		m.kind = .Case_Reject
		m.case_reject_ns = i64(obj["through_ns"].(json.Integer) or_else 0)
	case STATE_FULL, STATE_DELTA:
		m.kind = .State
	case "term.attached", "term.scroll":
		m.kind = .Term
	case "result", "finished", "case.result", "case.finished":
		m.kind = (type == "result" || type == "case.result") ? .Result : .Finished
		if type == "case.finished" || type == "case.result" {
			m.case_watch = i64(obj["watch"].(json.Integer) or_else 0)
			if m.case_watch <= 0 do return {}, "missing watch"
		}
		m.id, _ = obj["id"].(json.String)
		if n, is := obj["request_id"].(json.Integer); is && n >= 0 do m.request_id = u64(n)
		ro, rok := obj["result"].(json.Object)
		if !rok do return m, "result: missing result"
		m.result.ok = bool(ro["ok"].(json.Boolean) or_else false)
		m.result.error = string(ro["error"].(json.String) or_else "")
		m.result.pending = bool(ro["pending"].(json.Boolean) or_else false)
		if n, is := ro["created_id"].(json.Integer); is && n >= 0 do m.result.created_id = u64(n)
		if nc, is := ro["needs_confirmation"].(json.Object); is {
			m.result.confirm_token = string(nc["token"].(json.String) or_else "")
			m.result.confirm_summary = string(nc["summary"].(json.String) or_else "")
			m.result.confirm_by_user = string(nc["by"].(json.String) or_else "") == "user"
			if id, iok := nc["id"].(json.Integer); iok && id > 0 do m.result.confirm_id = u64(id)
		}
		if _, has := ro["data"]; has {
			// the data as the core wrote it (raw JSON), not re-marshalled
			members, mok := json_members_raw(strings.trim_space(text))
			if mok do for mm in members do if mm.key == "result" {
				inner, iok := json_members_raw(mm.raw)
				if iok do for im in inner do if im.key == "data" do m.result.data = im.raw
			}
		}
	case "tab_host.call":
		m.kind = .Tab_Host_Call
	case "toast":
		m.kind = .Toast
		m.text = string(obj["text"].(json.String) or_else "")
		m.err = bool(obj["err"].(json.Boolean) or_else false)
	case "window.request":
		m.kind = .Window_Request
	case "confirmation.parked":
		m.kind = .Confirmation_Parked
		m.text = string(obj["summary"].(json.String) or_else "")
		m.err = bool(obj["by_user"].(json.Boolean) or_else false)
	case "doc.patch":
		m.kind = .Doc_Patch
	}
	return m, ""
}

// ---- the core's side ----

@(private = "file")
window_command_ok :: proc(id: typeid) -> bool {
	for w in WINDOW_COMMANDS do if w == id do return true
	return false
}

// Asks the window (window_hooks.odin's wrappers). want_reply: its window.reply, which in process
// comes while the request is sent (the pump reads it). answered false: no window, the link refused
// it, or no reply came (M4 over core.sock: the core never waits for one; a late reply is dropped).
// Main thread.
window_link_request :: proc(r: Window_Request, want_reply: bool) -> (reply: Window_Reply, answered: bool) {
	if replica_process && replica_request != nil do return replica_request(r), true // the window's own (window_hooks.odin)
	if link == nil || link.held_off do return
	if link.web && !web_request_ok(r.op) do return // a browser hosts no views or sheets (web_request_ok)
	id := ""
	if want_reply {
		link.next_ask += 1
		id = fmt.tprintf("q%d", link.next_ask)
	}
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"window.request","id":`, PROTOCOL_VERSION)
	json_quote(&b, id)
	strings.write_string(&b, `,"request":`)
	req := r
	wire_write(&b, &req, type_info_of(Window_Request))
	strings.write_byte(&b, '}')
	if !want_reply do return {}, link_send(strings.to_string(b))
	append(&link.asking, Link_Ask{id = id})
	at := len(link.asking) - 1
	sent := link_send(strings.to_string(b))
	if sent && link.sock != nil do link_sock_wait(at) // over core.sock: a bounded wait (WINDOW_REPLY_WAIT)
	// in process the window answered while it was sent: pump past the per-pump cap until its reply
	else if sent do for window_link_pump() && link != nil && !link.asking[at].got {}
	if link == nil do return // it went meanwhile
	a := link.asking[at]
	resize(&link.asking, at)
	return a.reply, sent && a.got
}

// A window.reply: for the request waiting on it, else dropped.
@(private = "file")
link_reply_in :: proc(obj: json.Object) {
	id := string(obj["id"].(json.String) or_else "")
	for &a in link.asking do if a.id == id && !a.got {
		if e := wire_read(obj["reply"], &a.reply, type_info_of(Window_Reply), context.temp_allocator); e != "" {
			log_ln("Deckhand: a window.reply refused:", e)
			a.reply = {}
		}
		a.got = true
		return
	}
}

// What the window last reported (nil: no window, or it has not said yet).
window_facts :: proc() -> ^Window_Facts {
	if replica_process && replica_facts_text != nil {
		@(static) own: Window_Facts
		@(static) own_text: string
		@(static) own_ok: bool
		return replica_facts_read(replica_facts_text(), &own_text, &own, &own_ok)
	}
	if link == nil || !link.has_facts do return nil
	return &link.facts
}

// A window whose core is another process: what it last sent of its own facts (window.facts and
// window.tab_facts messages; the window sets it), so its own snapshot (state_json: test mode's
// asserts) says what the core's does.
replica_facts_text: proc() -> string
replica_tab_facts_text: proc(tab_id: u64) -> string

// The facts a message (text) carries, decoded into out once per new text (heap). nil: none.
@(private = "file")
replica_facts_read :: proc(text: string, last: ^string, out: ^$T, ok: ^bool) -> ^T {
	if text == "" do return nil
	if text != last^ {
		ok^ = false
		heap := runtime.heap_allocator()
		wire_free(out, type_info_of(T), heap)
		out^ = {}
		delete(last^, heap)
		last^ = strings.clone(text, heap)
		v, err := jg.parse_string(text, .JSON, true, context.temp_allocator) // as the core reads it (link_message)
		obj, _ := v.(json.Object)
		fv := obj["facts"]
		if _, null := fv.(json.Null); err != nil || null || fv == nil do return nil
		wire_read_budget_window(text)
		if wire_read(fv, out, type_info_of(T), heap) != "" {
			wire_free(out, type_info_of(T), heap)
			out^ = {}
		} else do ok^ = true
	}
	return ok^ ? out : nil
}

// ...of one tab (nil: nothing, or no window).
window_tab_facts :: proc(tab_id: u64) -> ^Tab_Facts {
	if replica_process && replica_tab_facts_text != nil {
		@(static) own: Tab_Facts
		@(static) own_text: string
		@(static) own_ok: bool
		return replica_facts_read(replica_tab_facts_text(tab_id), &own_text, &own, &own_ok)
	}
	if link == nil do return nil
	return &link.tab_facts[tab_id] or_else nil
}

// The tab closed (drop_term): what the window said of it goes.
window_tab_facts_drop :: proc(tab_id: u64) {
	hello_key_set(tab_id, "")
	if link == nil do return
	if old, had := link.tab_facts[tab_id]; had {
		o := old
		wire_free(&o, type_info_of(Tab_Facts), runtime.heap_allocator())
		delete_key(&link.tab_facts, tab_id)
	}
}

@(private = "file")
link_facts_free :: proc() {
	hello_set(nil)
	heap := runtime.heap_allocator()
	wire_free(&link.facts, type_info_of(Window_Facts), heap)
	for id in link.tab_facts {
		f := link.tab_facts[id]
		wire_free(&f, type_info_of(Tab_Facts), heap)
	}
	delete(link.tab_facts)
}

// A confirmation was parked (confirm_gate): the window hears it at once; its record comes with
// the next delta (window_state_changed).
window_confirmation_parked :: proc(summary: string, by_user: bool) {
	window_state_changed()
	if link == nil do return
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"confirmation.parked","summary":`, PROTOCOL_VERSION)
	json_quote(&b, summary)
	fmt.sbprintf(&b, `,"by_user":%v}}`, by_user)
	link_send(strings.to_string(b))
}

// Sends the window a message (tabhost_route.odin's calls). False: no window attached, or the
// link refused it (closed, over its limit): the caller answers no_window at once.
window_link_send :: proc(text: string) -> bool {
	return link_send(text)
}

@(private = "file")
link_send :: proc(text: string) -> bool {
	if link == nil do return false
	if link.sock != nil {
		if e := cw.sock_send(link.sock, cw.JSON_CHANNEL, .Data, transmute([]u8)text); e != .None {
			log_ln("Deckhand: the window's connection refused a message:", e)
			return false
		}
		cw.sock_flush(link.sock) // never blocks: the rest goes when the socket takes it (window_link_io)
		return true
	}
	if e := cw.mem_send(link.core_end, cw.JSON_CHANNEL, .Data, transmute([]u8)text); e != .None {
		// a window that does not read (in process it always does): its state starts again from a full
		log_ln("Deckhand: the window's link refused a message:", e)
		return false
	}
	if link.on_frames != nil do link.on_frames()
	return true
}

// Frees the replies the inbox has delivered (and signalled: it signals right after deliver).
@(private = "file")
link_free_replies :: proc(all := false) {
	heap := runtime.heap_allocator()
	keep := 0
	for r in link.replies {
		if r.delivered || all {
			result_free(r.result)
			delete(r.id, heap)
			free(r, heap)
			continue
		}
		link.replies[keep] = r
		keep += 1
	}
	resize(&link.replies, keep)
}

// A queued command's reply: its delta first, then the result (Q9).
// The flush before a result compares every section: a command may change State without a
// version bump (one that parks a confirmation answers "not changed").
@(private = "file")
link_deliver :: proc(r: ^Reply, request_id: u64) {
	lr := (^Link_Reply)(r)
	window_link_flush(sweep = true)
	link_follow(r.result, request_id)
	link_send(reply_json(lr.id, r.result, request_id))
	lr.delivered = true
}

@(private = "file")
link_reply_now :: proc(id: string, r: Result, request_id: u64) {
	window_link_flush(sweep = true)
	if id == "" do return
	link_follow(r, request_id)
	link_send(reply_json(id, r, request_id))
}

// A separate window's command answered pending (a tab host's call, a rescan): its finished goes
// to the window too (window_link_finished), as a socket's own pending request's does. In process
// the window's script sees every event already (window_test_event).
@(private = "file")
link_follow :: proc(r: Result, request_id: u64, send_finished := true) {
	if link.sock == nil || !r.pending || request_id == 0 do return
	if link.following == nil do link.following = make(map[u64]bool, runtime.heap_allocator())
	link.following[request_id] = send_finished
}

@(private = "file")
link_fix_frame :: proc(id: u64, watch: i64, result: Result, request := "") -> string {
	b := strings.builder_make(context.temp_allocator)
	kind := request == "" ? "case.finished" : "case.result"
	fmt.sbprintf(&b, `{{"v":%d,"type":"%s","watch":%d,"request_id":%d,"id":`, PROTOCOL_VERSION, kind, watch, id)
	json_quote(&b, request)
	strings.write_string(&b, `,"result":`)
	write_result(&b, result)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// Scoped diagnoses and failures are not events. Only the native connection
// that requested this investigation can receive its single terminal frame.
@(private = "package")
window_link_fix_finished :: proc(ctx: ^Investigate_Async_Context, id: u64, res: Result) {
	if !atlas_case_window() || link.serial != ctx.fix.serial do return
	if _, had := delete_key(&link.following, id); !had do return
	text := link_fix_frame(id, ctx.fix.watch, res)
	if res.ok {
		if why := investigate_fix_check(ctx, final_use = true); why != "" {
			investigate_fix_forget(ctx.case_id)
			text = link_fix_frame(id, ctx.fix.watch, fail(ATLAS_FIX_STALE))
		}
	}
	if !atlas_case_window() || link.serial != ctx.fix.serial do return
	if !link_send(text) do cw.sock_close(link.sock)
}

// Every event (emit_event): a finished the window follows, as
// {"type":"finished","request_id":N,"result":{...}}. Main thread.
window_link_finished :: proc(ev: Event) {
	f, ok := ev.(Finished_Event)
	if !ok || link == nil || link.sock == nil do return
	send_finished := link.following[f.request_id]
	if _, had := delete_key(&link.following, f.request_id); !had do return
	if outcome, pending := link.web_results[f.request_id]; pending {
		delete_key(&link.web_results, f.request_id)
		link_web_result(outcome.name, f.result, 0, save_serial = outcome.save_serial)
	}
	if !send_finished {
		link_effect_result(f.result)
		return
	}
	window_link_flush(sweep = true) // what it changed first (Q9)
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"finished","request_id":%d,"result":`, PROTOCOL_VERSION, f.request_id)
	write_result(&b, f.result)
	strings.write_byte(&b, '}')
	link_send(strings.to_string(b))
}

// One message from the window. True: it was a command (run or queued), for the pump's cap.
@(private = "file")
link_message :: proc(text: string) -> (command: bool) {
	if !json_depth_ok(text) {
		log_ln("Deckhand: a window message nested too deeply")
		return
	}
	v, jerr := jg.parse_string(text, .JSON, true, context.temp_allocator)
	obj, ok := v.(json.Object)
	wire_read_budget_window(text) // wire_read's limit for this message, a window's (state_read.odin)
	if jerr != nil || !ok {
		log_ln("Deckhand: a window message that is not a JSON object")
		return
	}
	type, _ := obj["type"].(json.String)
	id := string(obj["id"].(json.String) or_else "")
	now := bool(obj["now"].(json.Boolean) or_else false)
	if link.hub do switch type {
	case "window.facts", "window.tab_facts", "window.command", "script.core", "tab_host.event", "finished", "window.reply":
		// a window's own (its facts, the internal caller, test mode, the tab_host caller, a call's
		// answer, a request's reply): never another machine's core's
		log_ln("Deckhand: a hub sent", type, "(refused)")
		link_reply_now(id, fail(fmt.tprintf("%s is a window's, not a hub's", type)), 0)
		return
	}
	if link.web do switch type {
	case "window.facts", "window.tab_facts", "window.command", "script.core", "tab_host.event", "finished":
		// the native window's own (its facts and exe, the internal caller, test mode, the tab host):
		// never a browser's. window.reply stays: it answers the requests a browser is sent
		log_ln("Deckhand: a browser sent", type, "(refused)")
		link_reply_now(id, fail(fmt.tprintf("%s is the native window's, not a browser's", type)), 0)
		return
	}
	switch type {
	case "hello":
		// a browser's first message (its cookie was checked at the upgrade): the hello reply's facts
		if !link.web {
			log_ln("Deckhand: an unknown window message:", type)
			return
		}
		link_send(reply_json(id, {ok = true, data = web_hello_data(link.web_name)}, 0))
	case "ui.subscribe", "ui.unsubscribe", "ui.event", "ui.ack":
		// a browser's Lua UI tree, composed by the headless UI host (ui_supervisor.odin); the
		// native window composes its own
		if !link.web {
			log_ln("Deckhand: a", type, "from a link that is not a browser (refused)")
			return
		}
		ui_supervisor_client_message(obj, type)
	case "state.subscribe":
		link.subscribed = true
		link.dirty = false
		link_send_state(state_full_json(&state, &link.sent))
		if !link.web do toasts_waiting_send() // after the state.full: the window shows toasts once attached
		// a window that attached to a running core (after another window quit) gets the views of
		// the tabs that have one, as start_restored_tabs gives them: a page loads when shown, a
		// buffer reads its file. A view the window already has stays (view_open is a no-op then).
		if link.sock != nil do for &os in state.open_sessions do for &t in os.tabs do if t.status == .Running && t.machine == 0 {
			#partial switch _ in t.kind {
			case Editor_Tab, Markdown_Tab, Browser_Tab: window_view_open(t.id, t.kind)
			}
		}
	case "case.investigate", "case.admit":
		// Never encode this as a command: an older peer must not accidentally
		// start the ordinary all-account investigation. Keep its authority gate.
		command = true
		caller := link_command_caller(obj)
		cid := string(obj["case_id"].(json.String) or_else "")
		if id == "" || cid == "" || len(cid) > 64 || !link_case_native(obj, caller) {
			link_reply_now(id, fail(ATLAS_FIX_STALE), 0)
			return
		}
		caller.case_fix = {sync.atomic_load(&atlas_fix_mount), link.serial, i64(obj["watch"].(json.Integer) or_else 0), i64(obj["capture"].(json.Integer) or_else 0)}
		if !atlas_fix_native_current(caller.case_fix) || link.case_watch.fix_revision == 0 {
			link_reply_now(id, fail(ATLAS_FIX_STALE), 0)
			return
		}
		if type == "case.admit" {
			token := u64(obj["token"].(json.Integer) or_else 0)
			res := fail(ATLAS_FIX_STALE)
			if p := link_take_fix_offer(cid, caller.case_fix, token); p != nil {
				res = investigate_fix_admit(p)
			}
			if atlas_case_window() && link.serial == caller.case_fix.serial && !link_send(link_fix_frame(0, caller.case_fix.watch, res, id)) do cw.sock_close(link.sock)
			return
		}
		investigate_fix_forget(cid)
		res, rid := inbox_run_now(Atlas_Investigate{case_id = cid}, caller)
		if !atlas_case_window() || link.serial != caller.case_fix.serial do return
		link_follow(res, rid)
		if !link_send(link_fix_frame(rid, caller.case_fix.watch, res, id)) do cw.sock_close(link.sock)
	case "case.read":
		caller := link_command_caller(obj)
		if !link_case_native(obj, caller) do return
		watch := i64(obj["watch"].(json.Integer) or_else 0)
		nonce := i64(obj["nonce"].(json.Integer) or_else -1)
		if nonce == 0 && watch == link.case_watch.id {
			atlas_fix_mount_bump()
			link.case_watch.id, link.case_watch.available = 0, false
		} else if nonce > 0 {
			link_case_read(caller, watch, nonce)
			command = true // counts against the pump budget
		}
	case "command":
		command = true
		menu := string(obj["menu"].(json.String) or_else "")
		raw := ""
		if members, mok := json_members_raw(strings.trim_space(text)); mok {
			for m in members do if m.key == "command" do raw = m.raw
		}
		caller := link_command_caller(obj)
		if link.hub {
			// another machine's core: it says whose command this is (on_behalf), never more than ui
			ok: bool
			if caller, ok = hub_on_behalf(obj); !ok {
				link_reply_now(id, fail("a hub's command needs on_behalf: ui or control"), 0)
				return
			}
		}
		cmd, err := link_parse_command(raw, caller)
		if err != "" {
			if caller.web {
				data, _ := obj["command"].(json.Object)
				link_web_result(string(data["type"].(json.String) or_else ""), fail(err), 0)
			}
			link_reply_now(id, fail(err), 0)
			return
		}
		if c, ok := cmd.(Atlas_Cases_List); ok && c.evidence && atlas_case_window() {
			// Only an explicit native list may opt in. A refused watch cannot
			// acquire evidence in its initial reply either. Older windows omit it.
			watch := i64(obj["case_watch"].(json.Integer) or_else 0)
			if !link_case_native(obj, caller) || ("case_watch" in obj && (watch <= 0 || id == "" || !link_case_visible() ||
			   !c.include_muted || c.status != "" || c.source_kind != "" || c.limit != 0)) {
				c.evidence = false
				cmd = c
			} else {
				// Register BEFORE dispatch: a worker may finish during this read.
				if watch > 0 {
					w := &link.case_watch
					w.id, w.capture, w.available, w.fix_revision = watch, sync.atomic_load(&atlas_case_synced_ns), false, 0
					w.insights_tab = atlas_fix_insights_tab()
					caller.case_fix = {atlas_fix_mount_bump(), link.serial, watch, w.capture}
				}
				if link.case_reject_sent == nil do link.case_reject_sent = atlas_case_rejected_through()
			}
		}
		link_run(cmd, caller, id, now, menu)
	case "window.reply":
		link_reply_in(obj)
	case "window.facts":
		heap := runtime.heap_allocator()
		f: Window_Facts
		if e := wire_read(obj["facts"], &f, type_info_of(Window_Facts), heap); e != "" {
			wire_free(&f, type_info_of(Window_Facts), heap)
			log_ln("Deckhand: window.facts refused:", e)
			return
		}
		was_active := link.has_facts && link.facts.active
		wire_free(&link.facts, type_info_of(Window_Facts), heap)
		link.facts, link.has_facts = f, true
		if atlas_case_window() {
			atlas_case_reject(f.case_reject_ns)
			// Missing facts (including an omitted hidden field) grant nothing.
			facts := obj["facts"].(json.Object)
			if "hidden" in facts && !f.hidden && link_case_native(obj, link_command_caller(obj)) {
				link.case_watch.visible_serial = link.serial
			} else {
				if link.case_watch.id > 0 do atlas_fix_mount_bump()
				link.case_watch = {nonce = link.case_watch.nonce}
			}
		}
		hello_set(&f)
		if f.active && !was_active do rescan_when_active() // sessions started outside Deckhand (commands.odin)
		if link.sock != nil do link_layout_apply(&link.facts) // in process the layout writes them itself
		if link.sock != nil do update_window_exe_set(f.exe) // the bundle a separate core's updates replace (update.odin)
	case "window.tab_facts":
		n, nok := obj["tab_id"].(json.Integer)
		if !nok || n <= 0 {
			log_ln("Deckhand: window.tab_facts without a tab_id")
			return
		}
		window_tab_facts_drop(u64(n))
		fv := obj["facts"]
		if _, null := fv.(json.Null); null || fv == nil do return
		heap := runtime.heap_allocator()
		f: Tab_Facts
		if e := wire_read(fv, &f, type_info_of(Tab_Facts), heap); e != "" {
			wire_free(&f, type_info_of(Tab_Facts), heap)
			log_ln("Deckhand: window.tab_facts refused:", e)
			return
		}
		link.tab_facts[u64(n)] = f
		hello_key_set(u64(n), f.frames_key)
	case "term.attach", "term.detach", "term.resize":
		term_stream_message(type, obj, id) // term_stream.odin
	case "window.command":
		command = true
		cmd, err := window_command_decode(obj["command"])
		if err != "" {
			log_ln("Deckhand: a window.command refused:", err)
			link_reply_now(id, fail(err), 0)
			return
		}
		link_run(cmd, {kind = .Internal}, id, now, "")
	case "tab_host.event":
		command = true
		// a page's, an app's or a window worker's report: the tab_host caller, never ui
		cmd, err := command_variant_read(obj["command"], TAB_HOST_COMMANDS[:])
		if err != "" {
			log_ln("Deckhand: a tab_host.event refused:", err)
			link_reply_now(id, fail(fmt.tprintf("tab_host.event: %s", err)), 0)
			return
		}
		link_run(cmd, {kind = .Tab_Host}, id, now, "")
	case "finished":
		tab_host_finished_msg(obj, text) // a call's answer, or a pending request's end (tabhost_route.odin)
	case "script.core":
		// test mode over core.sock: a script line's core half (autotest.odin's script_on_core)
		when TEST_HOOKS {
			if autotest_active {
				link_reply_now(id, script_core_line(string(obj["line"].(json.String) or_else "")), 0)
				return
			}
		}
		log_ln("Deckhand: an unknown window message:", type)
	case:
		log_ln("Deckhand: an unknown window message:", type)
	}
	return
}

// Test mode over core.sock: what a script line does in the core's process (in process the script
// calls it itself): `jobs_clock SECONDS`; detach_window and attach_window, which in process close
// and open the link: here the core plays windowless (no_window, no requests) while the link
// stays, for the script's own lines.
when TEST_HOOKS {
	@(private = "file")
	script_core_line :: proc(line: string) -> Result {
		cmd, _, rest := strings.partition(strings.trim_space(line), " ")
		switch cmd {
		case "detach_window":
			link.held_off = true
			tab_host_detached() // what the window owed ends: no_window (tabhost_route.odin)
			return {ok = true}
		case "attach_window":
			link.held_off = false
			return {ok = true}
		case "jobs_clock":
			n, ok := strconv.parse_i64(strings.trim_space(rest))
			if !ok do return fail("jobs_clock: not a number")
			jobs_clock_advance(n)
			return {ok = true}
		}
		return fail(fmt.tprintf("not a core script line: %s", cmd))
	}
}

// A script line for the core's process (test mode over core.sock: script_core_line).
window_msg_script_core :: proc(line, id: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"script.core","id":`, PROTOCOL_VERSION)
	json_quote(&b, id)
	strings.write_string(&b, `,"line":`)
	json_quote(&b, line)
	strings.write_string(&b, "}")
	return strings.to_string(b)
}

// The callers test mode's script may run a line as (window_msg_command's "as").
SCRIPT_AS_NAMES := #partial [Caller_Kind]string{.Script = "script", .Control = "control", .Panel = "panel"}

// A hub's command's caller (§8.3): its on_behalf {"kind"}, which the hub checked with caller_may
// first; this core applies that kind's rules again. Only ui or control: never above ui, never
// internal; not script (it may send a Claude tab's claude.* reports, who = .Claude) nor a panel's
// (bound to a tab of the hub's). False: none, or another kind (refused).
hub_on_behalf :: proc(obj: json.Object) -> (Caller, bool) {
	ob, ok := obj["on_behalf"].(json.Object)
	if !ok do return {}, false
	switch string(ob["kind"].(json.String) or_else "") {
	case "ui":      return {kind = .UI, hub = true}, true
	case "control": return {kind = .Control, hub = true}, true
	}
	return {}, false
}

// A window command's caller: ui; in test mode a script line's own (its "as"), as in process. A
// browser's stays a browser's.
@(private = "file")
link_command_caller :: proc(obj: json.Object) -> Caller {
	c := Caller{kind = .UI, web = link.web, web_device = link.web ? web_device_key(link.web_device) : 0}
	when TEST_HOOKS {
		as, ok := obj["as"].(json.Object)
		if ok && autotest_active {
			name := string(as["kind"].(json.String) or_else "")
			tab, _ := as["tab_id"].(json.Integer)
			for n, k in SCRIPT_AS_NAMES do if n != "" && n == name {
				c.kind, c.tab_id = k, u64(max(tab, 0))
				return c
			}
		}
	}
	return c
}

// Direct commands and bundled intent dispatches get the same UI fields and picker history.
@(private = "file")
link_parse_command :: proc(raw: string, caller: Caller, user_file := false) -> (cmd: Command, err: string) {
	if caller.kind == .UI && !user_file do cmd, err = parse_command_ui(raw, context.temp_allocator)
	else do cmd, err = parse_command(raw, context.temp_allocator)
	if err == "" do web_note_harness(cmd, caller)
	return
}

// The supervisor supplies only a command, never caller fields, menu, watch or reply id.
@(private)
link_web_effect :: proc(raw: string, user_file: bool, save_serial := u64(0)) -> string {
	if !window_link_web() do return "No browser attached"
	caller := link_command_caller(nil)
	cmd, err := link_parse_command(raw, caller, user_file)
	if err != "" do return err
	link_run(cmd, caller, "", true, "", effect = true, save_serial = save_serial)
	return ""
}

@(private)
Web_Outcome :: struct {name: string, save_serial: u64}

// Mirror only outcomes consumed by the bundled web controls. Never send a confirmation,
// arbitrary Result.data, or the native window selector to the headless host.
@(private)
link_web_result :: proc(name: string, r: Result, request: u64, query := "", save_serial := u64(0)) {
	if !ui_supervisor_running() || ui_supervisor_client_id() not_in ui_sup.subscribers do return
	switch name {
	case "memory_search", "changes_commit", "create_file", "create_dir", "rename_path", "fs_copy", "delete_path", "restore_path", "job_create", "job_runs", "find_files":
	case "rescan", "refresh_shell_env", "pi_reload_all", "claude_restart_changed":
		if r.ok {
			switch name {
			case "rescan": window_link_toast(r.pending ? "Rescanning sessions…" : "Session scan complete", false)
			case "refresh_shell_env": window_link_toast(r.pending ? "Refreshing shell environment…" : "Shell environment refreshed", false)
			case "pi_reload_all": window_link_toast("Reload requested for pi tabs", false)
			case "claude_restart_changed": window_link_toast("Restart requested for Claude tabs", false)
			}
		}
		return
	case: return
	}
	if r.pending {
		// link_follow owns the lifetime. An id-less command is not followed.
		if request in link.following {
			if link.web_results == nil do link.web_results = make(map[u64]Web_Outcome, runtime.heap_allocator())
			link.web_results[request] = {name, save_serial}
		}
		return
	}
	if r.error == "needs_confirmation" do return
	link.web_result_seq += 1
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"type":"view.delta","views":{{"web_result":{{"last_result":{{"seq":%d,"command":"%s","ok":%v,"error":`, link.web_result_seq, name, r.ok)
	json_quote(&b, uv_red(cut_utf8(r.error, 2048), false))
	if name == "job_create" && save_serial != 0 do fmt.sbprintf(&b, `,"save_serial":%d`, save_serial)
	if name == "job_runs" && r.ok {
		// Only the fields shown by the history list. The original result also
		// names absolute summary paths and sessions opened by the agent.
		history: struct {
			job: string,
			runs: []struct {run: string, meta: struct {status, headline: string, turns: int, cost: f64}},
		}
		if decoded, _ := atlas_wire_decode(r.data, &history); decoded {
			history.job = uv_red(history.job, false)
			history.runs = history.runs[:min(30, len(history.runs))]
			for &row in history.runs {
				row.run = uv_red(row.run, false)
				row.meta.status = uv_red(row.meta.status, false)
				row.meta.headline = uv_red(cut_utf8(row.meta.headline, 2048), false)
			}
			if data, err := json.marshal(history, allocator = context.temp_allocator); err == nil {
				strings.write_string(&b, `,"data":`)
				strings.write_string(&b, string(data))
			}
		}
	}
	if name == "find_files" && r.ok && query != "" {
		// find_files returns an absolute root. Recheck the checkout and each hit,
		// projecting only the opaque handle, the matching query and relative names.
		hits: struct {root: string, paths: []string, more: bool}
		root := ui_web_files_root()
		if decoded, _ := atlas_wire_decode(r.data, &hits); decoded && root != "" && hits.root == root && ui_view_hash(root) == ui_sup.explorer_hash {
			handle := ui_web_root_id(root)
			strings.write_string(&b, `,"data":{"root":`)
			json_quote(&b, handle)
			strings.write_string(&b, `,"query":`)
			json_quote(&b, query)
			strings.write_string(&b, `,"paths":[`)
			first := true
			for path in hits.paths {
				if ui_web_file_path(root, fmt.tprintf("%s/%s", handle, path)) == "" do continue
				if !first do strings.write_byte(&b, ',')
				json_quote(&b, path)
				first = false
			}
			strings.write_string(&b, `]}`)
		}
	}
	if name == "memory_search" && r.ok {
		// Chats intersects handles with this device's rows. No excerpts, account
		// labels, project paths or raw memory replies go to the UI host.
		hits: struct {hits: []struct {session_id: string}}
		if decoded, _ := atlas_wire_decode(r.data, &hits); decoded {
			strings.write_string(&b, `,"data":{"hits":[`)
			n := 0
			for h in hits.hits {
				if !memory_session_id_valid(h.session_id) do continue
				if n > 0 do strings.write_byte(&b, ',')
				uv_s(&b, `{"session_id":`, h.session_id)
				strings.write_byte(&b, '}')
				n += 1
			}
			strings.write_string(&b, `]}`)
		}
	}
	if name == "delete_path" && r.ok {
		// Only a single-item undo for this checkout, never a Trash path or raw data.
		deleted: struct {trashed: int, restore: []struct {path, id: string}}
		root := ui_web_files_root()
		decoded, _ := atlas_wire_decode(r.data, &deleted)
		if decoded && deleted.trashed > 0 {
			window_link_toast(fmt.tprintf("Moved %d %s to the Trash", deleted.trashed, deleted.trashed == 1 ? "item" : "items"), false)
		}
		if decoded && deleted.trashed == 1 && len(deleted.restore) == 1 && root != "" && ui_view_hash(root) == ui_sup.explorer_hash {
			x := deleted.restore[0]
			if within(x.path, root) && x.path != root {
				strings.write_string(&b, `,"data":{"restore":[{"path":`)
				json_quote(&b, fmt.tprintf("%s%s", ui_web_root_id(root), x.path[len(root):]))
				strings.write_string(&b, `,"id":`)
				json_quote(&b, x.id)
				strings.write_string(&b, `}]}`)
			}
		}
	}
	strings.write_string(&b, `}}}}`)
	ui_supervisor_write(strings.to_string(b))
}

// A browser intent has no page-side promise. Flush confirmations as usual and show failures
// on this link only, including a command that answered pending and failed later.
@(private = "file")
link_effect_result :: proc(r: Result) {
	window_link_flush(sweep = true)
	if !r.ok && !r.pending && r.error != "needs_confirmation" {
		ui_sup.effects_refused += 1
		window_link_toast(r.error != "" ? r.error : "That did not work", true)
	}
}

@(private = "file")
link_run :: proc(cmd: Command, caller: Caller, id: string, now: bool, menu: string, effect := false, save_serial := u64(0)) {
	if now {
		serial := link.serial
		cancelled := ""
		if c, ok := cmd.(Cancel_Confirmation); ok && caller.web {
			for p in state.pending_confirmations do if p.token == c.token && p.caller.web && p.caller.web_device == caller.web_device {
				cancelled = command_type(p.command)
			}
		}
		r, rid := inbox_run_now(cmd, caller, menu)
		if effect {
			if !window_link_web() || link.serial != serial do return
			link_follow(r, rid, send_finished = false)
			link_effect_result(r)
		} else do link_reply_now(id, r, rid)
		if !caller.web || !window_link_web() || link.serial != serial do return
		if cancelled != "" && r.ok do link_web_result(cancelled, fail("Cancelled"), 0)
		query := ""
		if c, ok := cmd.(Find_Files); ok && effect do query = c.query
		link_web_result(command_type(cmd), r, rid, query, save_serial)
		// The explorer's exclusive create opens only the file it actually created.
		if c, ok := cmd.(Create_File); ok && effect && r.ok && !r.pending && window_link_serial() == serial {
			link_run(Show_File{path = c.path}, caller, "", true, "", effect = true)
		}
		return
	}
	if id == "" {
		inbox_submit(cmd, caller, menu = menu)
		return
	}
	heap := runtime.heap_allocator()
	lr := new(Link_Reply, heap)
	lr.id = strings.clone(id, heap)
	lr.deliver = link_deliver
	append(&link.replies, lr)
	inbox_submit(cmd, caller, &lr.reply, menu)
}

// window.command's {"<type, lowercased>": {fields}} into the command, only for WINDOW_COMMANDS.
@(private = "file")
window_command_decode :: proc(v: json.Value) -> (cmd: Command, err: string) {
	obj, ok := v.(json.Object)
	if !ok || len(obj) != 1 do return nil, "window.command: wants {\"<command>\": {...}}"
	for name, fields in obj {
		for id in WINDOW_COMMANDS {
			ti := type_info_of(id)
			b := strings.builder_make(context.temp_allocator)
			wire_write_lower(&b, wire_variant_name(ti))
			if strings.trim(strings.to_string(b), `"`) != name do continue
			reflect.set_union_variant_typeid(any{&cmd, typeid_of(Command)}, id)
			if e := wire_read(fields, &cmd, ti, context.temp_allocator); e != "" do return nil, fmt.tprintf("window.command %s%s", name, e)
			return cmd, ""
		}
		return nil, fmt.tprintf("window.command: %s is not one the window sends", name)
	}
	return nil, "window.command: empty"
}

// The command a window.command message carries (tests).
@(private)
window_command_decode_for_test :: proc(text: string) -> (Command, string) {
	v, jerr := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if jerr != nil do return nil, "invalid JSON"
	obj, _ := v.(json.Object)
	wire_read_budget_window(text)
	return window_command_decode(obj["command"])
}

// The link itself (tests).
@(private)
window_link_for_test :: proc() -> ^Window_Link {return link}

// ---- what an app tab's hello says of the window (socket.odin's welcome_json, on a connection's
// reader thread): a copy of those facts under a lock, set on the main thread as they arrive ----

@(private = "file")
hello_mu: sync.Mutex
@(private = "file")
hello: struct {
	known:   bool, // the window reported its facts (display: fps, scale)
	service: string, // heap
	device:  u64,
	fps:     int,
	scale:   f32,
	keys:    map[u64]string, // each app tab's frame channel key, hex (heap)
}

@(private = "file")
hello_set :: proc(f: ^Window_Facts) {
	sync.guard(&hello_mu)
	heap := runtime.heap_allocator()
	delete(hello.service, heap)
	if f == nil {
		for _, k in hello.keys do delete(k, heap)
		delete(hello.keys)
		hello = {}
		return
	}
	hello.known, hello.service, hello.device, hello.fps, hello.scale = true, strings.clone(f.frames_service, heap), f.frames_device, f.fps, f.scale
}

@(private = "file")
hello_key_set :: proc(tab_id: u64, key: string) {
	sync.guard(&hello_mu)
	heap := runtime.heap_allocator()
	if old, had := hello.keys[tab_id]; had {
		delete(old, heap)
		delete_key(&hello.keys, tab_id)
	}
	if key == "" do return
	if hello.keys == nil do hello.keys = make(map[u64]string, heap)
	hello.keys[tab_id] = strings.clone(key, heap)
}

// An app tab's frame channel (service, its key and the GPU's id; key "": none) and the window's
// display (known false: no window has said). Any thread; strings in the temp allocator.
window_app_hello :: proc(tab_id: u64) -> (service, key: string, device: u64, fps: int, scale: f32, known: bool) {
	sync.guard(&hello_mu)
	key = strings.clone(hello.keys[tab_id] or_else "", context.temp_allocator)
	return strings.clone(hello.service, context.temp_allocator), key, hello.device, hello.fps, hello.scale, hello.known
}

// The window's layout facts into the core's State (a window over core.sock): what it wrote there
// itself in process (the panes' rects and their area). Window-only fields: no delta follows.
@(private = "file")
link_layout_apply :: proc(f: ^Window_Facts) {
	if f.centre.x > 0 do pane_centre_set(f.centre.x, f.centre.y, f.centre.z)
	for pf in f.panes {
		s := find_session(pf.session)
		if s == nil do continue
		for &p in s.panes do if p.id == pf.pane do p.rect, p.frame = pf.rect, pf.frame
	}
}

// ---- a separate core: the window over core.sock (window_sock.odin takes the connection) ----

// How long the core waits for a window.reply over core.sock (design Q9's bound): past it, the
// request answers as if there were no window, and a late reply is dropped (link_reply_in).
WINDOW_REPLY_WAIT := 250 * time.Millisecond

// Attaches the window that said its framed hello on fd (window_sock.odin checked it): the link's
// transport is the socket, leftover the bytes its hello's reader read past the line. A window
// already attached goes first (one window at a time; the newer is the one the user sees), except
// that a browser takes the view from this Mac's window only when its user asked (web_take: its
// hello's "take"; web_viewing_elsewhere). Main thread.
core_attach_window_sock :: proc(fd: Sock_Fd, leftover: []u8, peer: trust.Peer, hub := false, from := "", web := false, web_device := "", web_take := false, web_hello_id := "") -> bool {
	if web && !web_take && window_link_is_window() {
		web_viewing_elsewhere(fd, web_hello_id, from)
		return false
	}
	// the newest connection wins (§10.4, decided 2026-11-09): the one it replaces is told who took
	// it, and waits for its user's Take back rather than reconnecting (they would take turns)
	if link != nil {
		log_ln("Deckhand: a new", link_kind_name(hub, web), "attached,", link_who_text(hub, web, from, web_device, web ? 0 : peer.pid), "- the previous", link_kind_name(link.hub, link.web), "is let go:", link_who())
		if link.web {
			link_web_taken(hub ? "machine" : web ? "browser" : "window", hub || web ? from : "")
		} else if link.hub {
			b := strings.builder_make(context.temp_allocator)
			fmt.sbprintf(&b, `{{"v":%d,"type":"hub.taken","by":`, PROTOCOL_VERSION)
			json_quote(&b, hub ? from : web ? "a browser" : "")
			strings.write_byte(&b, '}')
			link_send(strings.to_string(b))
		} else if hub || web {
			window_viewed_from(from, browser = web) // Viewed from <machine> (in a browser), with Take back
		} else do window_quit("another Deckhand window attached") // it quits, not reconnects
		link_linger_start()
		core_detach_window()
	}
	heap := runtime.heap_allocator()
	link = new(Window_Link, heap)
	link.hub = hub
	link.web = web
	link_serials += 1
	link.serial = link_serials
	link.hub_from = strings.clone(hub ? from : "", heap)
	link.web_name = strings.clone(web ? from : "", heap)
	link.web_device = strings.clone(web_device, heap)
	link.sock = new(cw.Sock_Transport, heap)
	link.sock_peer = peer
	// a browser's end is this process's own socketpair (web_http.odin's relay): no peer to re-read
	if web do cw.sock_open(link.sock, fd, initial = leftover, allocator = heap)
	else do cw.sock_open(link.sock, fd, peer_check = link_sock_peer_ok, peer_data = &link.sock_peer, initial = leftover, allocator = heap)
	link.replies = make([dynamic]^Link_Reply, heap)
	link.untracked = make([dynamic]string, heap)
	cw.backlog_init(&link.backlog, allocator = heap)
	link.sent.sections = make(map[string]string, heap)
	link.tab_facts = make(map[u64]Tab_Facts, heap)
	link.asking = make([dynamic]Link_Ask, heap)
	return true
}

@(private = "file")
link_kind_name :: proc(hub, web: bool) -> string {return hub ? "hub" : web ? "browser" : "window"}

// A browser's link is let go for another: it is told who took it (by: window, machine or
// browser; name: that machine's or browser's), and waits for its user's Take back.
@(private = "file")
link_web_taken :: proc(by, name: string) {link_send(web_taken_json(by, name))}

@(private = "file")
web_taken_json :: proc(by, name: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"type":"web.taken","by":"%s","name":`, PROTOCOL_VERSION, by)
	json_quote(&b, name)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// A browser that connected on its own (its hello without "take": a page load, a reconnect) while
// this Mac's window is attached: it is not attached, the window keeps the view. It gets its hello's
// result (a page from an older core sees the new core's id and loads again) and web.taken by the
// window, the "Your Mac is showing these sessions" screen with View here (a hello with "take").
// fd is the core's end of its relay's socketpair; the caller closes it. Main thread.
web_viewing_elsewhere :: proc(fd: Sock_Fd, hello_id, name: string) {
	log_ln("Deckhand: a browser connected while the window is attached: it views elsewhere until its user takes the view")
	out := make([dynamic]u8, context.temp_allocator)
	hello := reply_json(hello_id, {ok = true, data = web_hello_data(name)}, 0)
	cw.encode(&out, cw.JSON_CHANNEL, .Data, transmute([]u8)hello)
	cw.encode(&out, cw.JSON_CHANNEL, .Data, transmute([]u8)web_taken_json("window", ""))
	sock_write_all(fd, out[:])
}

// The data of the result a browser's hello gets (docs/PROTOCOL.md §5b): what the hello reply
// tells a window, for a browser: the core, its version and features, the commands it may send,
// vt snapshots only.
web_hello_data :: proc(name: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"v":%d,"app":"deckhand","caller":"ui","web":true,"framed":true,"name":`, PROTOCOL_VERSION)
	json_quote(&b, name)
	fmt.sbprintf(&b, `,"generation":%d,"version":`, cw.GENERATION)
	json_quote(&b, core_version())
	strings.write_string(&b, `,"core":`)
	json_quote(&b, window_door_core_id())
	strings.write_string(&b, `,"features":[`)
	for f, i in CORE_FEATURES {
		if i > 0 do strings.write_byte(&b, ',')
		json_quote(&b, f)
	}
	strings.write_string(&b, `],"methods":[`)
	n := 0
	for spec in COMMAND_SPECS {
		if !hello_method({kind = .UI, web = true}, spec) do continue
		if n > 0 do strings.write_byte(&b, ',')
		json_quote(&b, spec.type)
		n += 1
	}
	strings.write_string(&b, `],"machine":{"name":`)
	json_quote(&b, machine_here_name())
	fmt.sbprintf(&b, `,"os":"%s","arch":"%s"}},"snapshot":["%s"],"build":`, ODIN_OS_STRING, ODIN_ARCH_STRING, SNAPSHOT_VT)
	json_quote(&b, core_build())
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// The window.requests a browser is sent; any other answers as if no window were attached.
web_request_ok :: proc(op: Window_Op) -> bool {
	#partial switch op {
	case .Clipboard_Set, .Term_Fit, .Notify, .Open_Url: return true
	}
	return false
}

// The attached link is a paired browser's (web access).
window_link_web :: proc() -> bool {return link != nil && link.web}

// The attached browser's device id ("" = none, or not a browser).
window_link_web_device :: proc() -> string {return link != nil && link.web ? link.web_device : ""}

// A browser was revoked (web_revoke, an unpair): its link, if attached, is told and let go.
window_link_web_revoked :: proc(device: string) {
	if link == nil || !link.web || link.web_device != device do return
	link_send(fmt.tprintf(`{{"v":%d,"type":"web.revoked"}}`, PROTOCOL_VERSION))
	log_ln("Deckhand: a revoked browser's link is let go:", link_who())
	link_linger_start()
	core_detach_window()
}

// Web access went off: the browser's link is let go (why: the log's).
window_link_web_close :: proc(why: string) {
	if link == nil || !link.web do return
	log_ln("Deckhand: the browser's link is let go:", why, "-", link_who())
	link_send(fmt.tprintf(`{{"v":%d,"type":"web.closed"}}`, PROTOCOL_VERSION))
	link_linger_start()
	core_detach_window()
}

// A link let go for a newer one: its last message (quit, viewed_from, hub.taken) must reach it, and
// the peer checks every read against this process (trust.peer_still), which fails once this side
// closed. So its socket is only half-closed (SHUT_WR, through a dup) and kept open until the
// peer closes it or LINGER_FOR passes (window_door_tick: link_linger_tick).
LINGER_FOR :: 2 * time.Second
LINGER_READS :: 16 // a turn reads at most this many times per let-go link (a peer that keeps sending can't hold the main thread)

@(private = "file")
lingering: [dynamic]struct {
	fd:    Sock_Fd,
	until: time.Tick,
}

@(private = "file")
link_linger_start :: proc() {
	if link == nil || link.sock == nil do return
	cw.sock_flush(link.sock)
	fd := posix.dup(link.sock.fd)
	if fd < 0 do return
	posix.fcntl(fd, .SETFD, i32(posix.FD_CLOEXEC))
	posix.shutdown(fd, .WR) // the peer reads what was sent, then its end
	link_linger_add(fd)
}

@(private = "file")
link_linger_add :: proc(fd: Sock_Fd) {
	if lingering == nil do lingering = make([dynamic]type_of(lingering[0]), runtime.heap_allocator())
	append(&lingering, type_of(lingering[0]){fd, time.tick_add(time.tick_now(), LINGER_FOR)})
}

// Tests: an fd (nonblocking) as a let-go link, and how many there are.
link_linger_add_for_test :: proc(fd: Sock_Fd) {link_linger_add(fd)}
link_linger_count :: proc() -> int {return len(lingering)}

// Main thread: a let-go link whose peer closed, or whose time passed, closes. At most max_reads
// reads each (what it still sent is dropped); reads: how many were made in all.
link_linger_tick :: proc(all := false, max_reads := LINGER_READS) -> (reads: int) {
	buf: [4096]u8
	for i := len(lingering) - 1; i >= 0; i -= 1 {
		x := lingering[i]
		done := all || time.tick_diff(x.until, time.tick_now()) >= 0
		for k := 0; !done && k < max_reads; k += 1 {
			n := posix.read(x.fd, &buf[0], len(buf)) // nonblocking: the transport set it on the shared description
			reads += 1
			if n > 0 do continue // whatever it still sent: dropped
			done = n == 0 || (posix.errno() != .EAGAIN && posix.errno() != .EWOULDBLOCK && posix.errno() != .EINTR)
			break
		}
		if done {
			posix.close(x.fd)
			unordered_remove(&lingering, i)
		}
	}
	return
}

// The bytes on the window's socket come from the process checked at accept (§5.3).
@(private = "file")
link_sock_peer_ok :: proc(fd: Sock_Fd, data: rawptr) -> bool {
	now := trust.peer_read(fd)
	if trust.peer_still((^trust.Peer)(data)^, now) == .Allow do return true
	link_peer_refused = now // for the log line when the link ends (link_refused_detail)
	return false
}

@(private = "file")
link_peer_refused: trust.Peer

// Which link is attached, for the log (link_log.odin).
@(private = "file")
link_who :: proc() -> string {
	if link == nil do return "no link"
	return link_who_text(link.hub, link.web, link.hub ? link.hub_from : link.web_name, link.web_device, link.sock != nil && !link.web ? link.sock_peer.pid : 0)
}

// A link closed for its peer (Peer_Changed): what the check saw instead.
@(private = "file")
link_refused_detail :: proc() -> string {
	if link == nil || link.sock == nil || cw.sock_reason(link.sock) != .Peer_Changed do return ""
	return peer_change_text(link.sock_peer, link_peer_refused)
}

// The window's socket for the core loop's poll: fd -1 with no window over core.sock; out: bytes
// wait to be written.
window_link_fd :: proc() -> (fd: Sock_Fd, out: bool) {
	if link == nil || link.sock == nil do return -1, false
	return link.sock.fd, cw.sock_wants_write(link.sock)
}

// The core loop's turn on the window's socket: what is queued goes out as the socket takes it;
// a socket that failed lets the window go. Main thread.
window_link_io :: proc() {
	if link == nil || link.sock == nil do return
	if _, why := cw.sock_flush(link.sock); why != .None {
		log_ln(link_end_text(link_who(), why, link_refused_detail()))
		core_detach_window()
	}
}

// Waits for the reply to link.asking[at] (link_sock_wait's caller sent it), at most
// WINDOW_REPLY_WAIT, reading the window's messages meanwhile as the pump does (what the window
// sends while it answers runs in order, as in process).
@(private = "file")
link_sock_wait :: proc(at: int) {
	deadline := time.tick_add(time.tick_now(), WINDOW_REPLY_WAIT)
	for link != nil && link.sock != nil && !link.asking[at].got {
		if !window_link_wait_once(deadline, &link.asking[at].got) {
			if link != nil && link.sock != nil && !link.asking[at].got do window_link_slow_replies += 1
			return
		}
	}
}

// One round of a bounded wait over core.sock: reads and runs what the window sent, then waits for
// more until deadline. False: the link went, done is set, or the deadline passed.
window_link_wait_once :: proc(deadline: time.Tick, done: ^bool = nil) -> bool {
	if link == nil || link.sock == nil do return false
	window_link_io()
	window_link_pump()
	if link == nil || link.sock == nil || (done != nil && done^) do return false
	left := time.tick_diff(time.tick_now(), deadline)
	if left <= 0 do return false
	cw.sock_wait(link.sock, max(1, int(time.duration_milliseconds(left))))
	return true
}

// Requests whose reply did not come within WINDOW_REPLY_WAIT (tests, logs).
window_link_slow_replies: int

// The link is over core.sock (a separate core).
window_link_is_sock :: proc() -> bool {return link != nil && link.sock != nil}

// The attached link is another machine's core (the hub), not a window: it drops what a window
// would show (notifications among them), so the core keeps its own.
window_link_hub :: proc() -> bool {return link != nil && link.hub}

// The attached hub connection's number in this run (0: none, or a window).
window_link_hub_serial :: proc() -> u64 {return link != nil && link.hub ? link.serial : 0}

// The attached link's number in this run (0: none).
window_link_serial :: proc() -> u64 {return link != nil ? link.serial : 0}

// The caller the attached link's commands run as, so whose document attachments it carries
// (doc_wire.odin): the window's or a paired browser's. ok false: none attached, or a hub (another
// machine's core: its documents are its own).
window_link_doc_caller :: proc() -> (c: Caller, ok: bool) {
	if !window_attached() || link.hub do return {}, false
	return {kind = .UI, web = link.web, web_device = link.web ? web_device_key(link.web_device) : 0}, true
}

// A doc.* message to the attached link (doc_wire.odin). False: none, or it was refused.
window_link_send_doc :: proc(text: string) -> bool {return window_attached() && link_send(text)}

@(private = "file")
link_serials: u64
