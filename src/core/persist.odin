package core

// The saved workspace (docs/PERSISTENCE.md): <data dir>/workspace.json.
// Written whole and atomically (temp file + rename, 0600) at most once a
// second after State changes, and at quit. Read once at startup and turned
// back into State through ordinary commands (caller internal), so a restore
// shows up in the command log like anything else. Restored sessions start
// lazily: their tabs run only once the session is focused.
//
// Only identities and preferences are saved: never runtime ids, tokens,
// pending confirmations, panel contents, pi status or typed text.

import "core:encoding/json"
import jg "../jsonguard"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:time"
import gh "../ghostty"

WORKSPACE_VERSION :: 1
WORKSPACE_FILE :: "workspace.json"
WORKSPACE_MAX :: 4 * 1024 * 1024 // bigger is not ours: treated as corrupt
SAVE_DELAY :: time.Second

Persist :: struct {
	offline_files: map[string]string, // missing recent folder → deferred IDE snapshot, never a filesystem grant
	path:          string, // "" = persistence off
	gen:           u64, // bumped by commands that change saved data (persist_on_event)
	saved_gen:     u64, // gen at the last save check
	lookups:       map[string]Lookup, // session-file lookups by session (session_on_disk)
	dirty_since:   time.Tick,
	last_written:  string, // what the file holds: unchanged content is not rewritten
	done:          bool, // the final save ran at quit: no more writes
	focus_tab:     u64, // restored current tab: focused (started) once the pane has a size
	launch:        time.Tick, // main() started (launch-time log)
	laid_out:      bool,
	checks:        int, // save checks (workspace_json runs) and writes, for the log
	writes:        int,
	dir_lists:     int, // session dir listings by the save check (tests)
	restored_clean: bool, // persist_load restored the saved file (not missing, --fresh, or moved aside)
	focus_machine: string, // the saved current_machine_session: focused once its machine's link merges it, unless the user chose a view first
	no_file:       map[u64]bool, // sessions the last save check wrote with "no_file" (persist_file_appeared)
}

persist: Persist

// Turns persistence on for <dir>/workspace.json.
persist_init :: proc(dir: string) {
	persist.path, _ = filepath.join({dir, WORKSPACE_FILE}, context.allocator)
	persist.saved_gen = persist.gen
}

// Every command event (events.odin): marks the workspace dirty unless the
// command only touched what is never saved. A working pi reports status and
// panels about once a second; those must not cost a save check each.
persist_on_event :: proc(ev: Event) {
	e, ok := ev.(Command_Event)
	if ok && e.result.ok do persist_user_chose(e.command, e.caller)
	if !ok || !e.changed do return
	#partial switch _ in e.command {
	case Browser_Update:
		// the page's address and title are saved; loading and history are not
		// (an empty `what`: a popup's new tab, saved)
		if c := e.command.(Browser_Update); c.what != {} && c.what & {.Url, .Title} == {} do return
	case Pi_Status_Update, Program_Status, Set_Page_Detail, Set_Unread, Mark_All_Read, Show_No_Session, Panel_Set, Panel_Remove, Action_Items_Set, Action_Item_Answer, Panel_Action, Set_Focus, Focus_Take, Focus_Release, Set_Files_Filter, Tab_Exited, Cancel_Confirmation, Bridge_Done, Agent_Model_Picker, Notifications_Mark_Read, Notifications_Clear, Notify_Post, Update_Check, Update_Skip, Update_Later, Update_Download, Update_Install, Set_Update_Check, Update_Env, Update_Tick, Update_Checked, Update_Prepared, Install_Agy, Agy_Install_Step, Agy_Install_Done, Jobs_Sync, Jobs_Tick, Job_Run_Done, Job_Mark_Read, Job_Run_Report, Job_Follow_Up, Job_Run_Now, Job_Stop, Job_Open, App_Update, App_Restart, App_Input, App_Call, App_Call_Done, App_Screenshot, App_Inspect, Browser_Tabs, Browser_Read, Browser_Screenshot, Browser_Page_Wait, Browser_Console, Browser_Network, Browser_Comments, Browser_Agent_Stop, Browser_Click, Browser_Type, Browser_Press, Browser_Scroll, Browser_Select, Browser_Hover, Browser_Upload, Browser_Upload_Answer, Browser_Agent_Take_Over, Request_Cancel, Claude_Comments, Claude_Prompt, Claude_Wait_Idle, Claude_Wait_Tick, Claude_Held_Op, Claude_Deliver, Claude_Todos, Claude_Task, Claude_Subagent, Claude_Background, Mod_Panel_Set, Mod_Panel_Remove, Mod_Panel_Action, Bar_Set, Bar_Remove, Mod_Style_Set, Mod_Style_Clear, Pi_Tab_Status, Pi_Tab_Send:
		return
	}
	persist.gen += 1
}

// The user chose what to show (a session, the Deck view or Settings, a project): another
// machine's session saved as on screen no longer takes the screen when its link comes back.
persist_user_chose :: proc(cmd: Command, caller: Caller) {
	if persist.focus_machine == "" || caller.kind != .UI do return
	#partial switch _ in cmd {
	case Focus_Session, Focus_Tab, Show_No_Session, Select_Project:
		delete(persist.focus_machine)
		persist.focus_machine = ""
	}
}

// A pi turn ended (Pi_Status_Update): a session saved with "no_file" whose file is there now is
// saved again (status reports never mark the workspace dirty), so a crash later does not leave a
// stale "no_file" that would keep it from showing as gone.
persist_file_appeared :: proc(s: ^Open_Session) {
	if s == nil || !persist.no_file[s.id] || s.session_file == "" || !os.exists(s.session_file) do return
	delete_key(&persist.no_file, s.id)
	persist.gen += 1
}

// ---- saving ----

// Something saved changed since the last save check.
persist_dirty :: proc() -> bool {return persist.gen != persist.saved_gen}

// Called every frame: saves SAVE_DELAY after the first unsaved change.
persist_tick :: proc() {
	if persist.path == "" || persist.done do return
	if !persist_dirty() {
		persist.dirty_since = {}
		return
	}
	now := time.tick_now()
	if persist.dirty_since == {} do persist.dirty_since = now
	if time.tick_diff(persist.dirty_since, now) < SAVE_DELAY do return
	persist_save()
}

// Saves now if the content changed.
persist_save :: proc() {
	if persist.path == "" || persist.done do return
	persist.saved_gen = persist.gen
	persist.dirty_since = {}
	persist.checks += 1
	text := workspace_json()
	if text == persist.last_written do return
	persist.writes += 1
	if err := write_atomic(persist.path, text); err != "" {
		log_ln("Deckhand: could not save the workspace:", err)
		return
	}
	delete(persist.last_written)
	persist.last_written = strings.clone(text)
}

// At quit, before the tabs' processes are stopped (shell cwds are read from
// the live processes). Later calls do nothing.
persist_quit :: proc() {
	if persist.done do return
	doc_journal_flush_all() // unsaved documents' recovery copies, synced (doc_journal.odin)
	persist_save()
	persist.done = true
	if persist.path != "" && hook_env(.Script) != "" do log_f("Deckhand: workspace save checks %d, writes %d\n", persist.checks, persist.writes)
}

// Writes `text` to `path` through a temp file in the same dir and a rename,
// so a crash leaves the old file or the new one, never half of one.
write_atomic :: proc(path, text: string) -> string {
	err, errno := fsio_write_atomic_string(path, text, {mkdir = true})
	if err != .None do return fsio_write_error_string(err, errno)
	return ""
}

// A cached session-file lookup: the file found, or the dir and its
// modification time when nothing was found (listed again once it changes).
Lookup :: struct {
	path:  string,
	dir:   string,
	mtime: time.Time,
}

// Whether the session's file exists now. Sessions opened this run without
// one (a new chat pi has not written yet) are not saved unless they have a live tab
// (session_has_live_tab); restored ones always are (a gone session may be on a volume that comes
// back), except one saved without a file ("no_file"), which counts as opened this run. A found file
// costs a stat afterwards; a missing one a stat of its dir.
@(private = "file")
session_on_disk :: proc(s: Open_Session) -> bool {
	if s.session_file != "" && os.exists(s.session_file) do return true
	p := find_project(s.project_id)
	if p == nil do return false
	key := strings.concatenate({s.pi_session_id, "\x00", s.session_dir, "\x00", p.cwd}, context.temp_allocator)
	l, cached := persist.lookups[key]
	if cached && l.path != "" && os.exists(l.path) do return true
	dir := s.session_dir != "" ? s.session_dir : (p.dir != "" ? p.dir : pi_store_dir(p.cwd))
	mtime, _ := os.modification_time_by_path(dir)
	if cached && l.path == "" && l.dir == dir && l.mtime == mtime do return false
	persist.dir_lists += 1
	path := find_session_file(p^, s.pi_session_id, s.session_dir)
	if cached {
		delete(l.path)
		delete(l.dir)
	} else do key = strings.clone(key)
	persist.lookups[key] = {path = strings.clone(path), dir = strings.clone(dir), mtime = mtime}
	return path != ""
}

// Whether a session has a terminal tab other than its pi tab (a shell, Claude or Codex) that runs,
// or waits to start (restored, or held away in the session holder). Editor, browser and other
// view tabs do not count: a session is not kept for them alone.
@(private = "file")
session_has_live_tab :: proc(s: Open_Session) -> bool {
	for tab in s.tabs {
		if tab.status == .Exited do continue
		#partial switch _ in tab.kind {
		case Shell_Tab, Agent_Tab: return true
		}
	}
	return false
}

// The session holder terminal a tab's process runs in, while the holder keeps it at quit
// (holder_keeps_sessions), or still runs in though unreachable (tab_held_away); 0 = none. Saved
// as "held", so the next launch adopts it.
tab_held :: proc(tab_id: u64) -> u32 {
	if _, tab, _ := find_tab(tab_id); tab != nil do if away := tab_held_away(tab); away != 0 do return away
	t := term_of(tab_id)
	if t == nil || !t.running || t.pty.held == 0 || !holder_keeps_sessions() do return 0
	return t.pty.held
}

// A saved "held" (1..max u32), else 0. workspace.json is not MAC'd: a same-user edit can only
// map one of the user's held terminals to another of their tabs (tokens are bound by terminal
// in the MAC'd tokens.json, so it hands no token to another program).
held_of :: proc(o: json.Object) -> u32 {
	n, ok := o["held"].(json.Integer)
	if !ok || n <= 0 || i64(n) > i64(max(u32)) do return 0
	return u32(n)
}

// A shell tab's cwd: the live shell's, else where it started.
@(private = "file")
shell_cwd :: proc(s: Open_Session, tab: Tab) -> string {
	if t := term_of(tab.id); t != nil && t.running {
		if cwd := pty_child_cwd(&t.pty); cwd != "" do return cwd
	}
	return tab.cwd != "" ? tab.cwd : s.cwd
}

@(private = "file")
W :: struct {
	b:     strings.Builder,
	first: bool,
}

@(private = "file")
k :: proc(w: ^W, key: string) {
	if !w.first do strings.write_byte(&w.b, ',')
	w.first = false
	json_quote(&w.b, key)
	strings.write_byte(&w.b, ':')
}
@(private = "file")
ks :: proc(w: ^W, key, v: string) {k(w, key); json_quote(&w.b, v)}
@(private = "file")
kb :: proc(w: ^W, key: string, v: bool) {k(w, key); strings.write_string(&w.b, v ? "true" : "false")}
@(private = "file")
ki :: proc(w: ^W, key: string, v: int) {k(w, key); strings.write_int(&w.b, v)}
@(private = "file")
open_obj :: proc(w: ^W) {strings.write_byte(&w.b, '{'); w.first = true}
@(private = "file")
close_obj :: proc(w: ^W) {strings.write_byte(&w.b, '}'); w.first = false}

// A split session's "panes" (docs/PERSISTENCE.md "Panes"): its tree with the ratios (3
// decimals), per saved tab its pane, per pane the saved tab it shows, the focused pane. Panes
// are numbered in leaf order, tabs by their place in the saved list (every tab is written).
@(private = "file")
write_panes :: proc(w: ^W, os: ^Open_Session, s: ^Pane_Tree, key: string) {
	order := pane_leaf_order(s)
	index :: proc(order: []u64, id: u64) -> int {
		for x, i in order do if x == id do return i
		return 0
	}
	node :: proc(w: ^W, s: ^Pane_Tree, order: []u64, n: int) {
		x := s.nodes[n]
		open_obj(w)
		if x.leaf do ki(w, "pane", index(order, x.pane))
		else {
			ks(w, "split", x.dir == .Right ? "right" : "down")
			k(w, "ratio")
			fmt.sbprintf(&w.b, "%.3f", x.ratio)
			k(w, "a")
			node(w, s, order, x.a)
			k(w, "b")
			node(w, s, order, x.b)
		}
		close_obj(w)
	}
	k(w, key)
	open_obj(w)
	k(w, "tree")
	node(w, s, order, s.root)
	k(w, "tab_pane")
	strings.write_byte(&w.b, '[')
	for t, j in os.tabs {
		if j > 0 do strings.write_byte(&w.b, ',')
		strings.write_int(&w.b, index(order, t.pane))
	}
	strings.write_byte(&w.b, ']')
	k(w, "active")
	strings.write_byte(&w.b, '[')
	for id, i in order {
		if i > 0 do strings.write_byte(&w.b, ',')
		at := 0
		if p := tree_pane(s, id); p != nil do for t, j in os.tabs do if t.id == p.active do at = j
		strings.write_int(&w.b, at)
	}
	strings.write_byte(&w.b, ']')
	ki(w, "focused", index(order, s.focused_pane))
	close_obj(w)
}

// Writes a session's "tabs" array and returns the index of its active tab.
@(private = "file")
write_session_tabs :: proc(w: ^W, s: ^Open_Session) -> (active: int) {
	k(w, "tabs")
	strings.write_byte(&w.b, '[')
	for tab, j in s.tabs {
		if j > 0 do strings.write_byte(&w.b, ',')
		if tab.id == tree_active(&s.session_tree) do active = j
		open_obj(w)
		if av, is_av := tab.kind.(Atlas_View_Tab); is_av {
			ks(w, "kind", "atlas_view")
			ks(w, "view", enum_wire_name(av.view))
			close_obj(w)
			continue
		}
		// a Codex tab (codex.odin) is "codex": an older Deckhand drops it rather than start claude on its id
		kind := enum_wire_name(tab_kind_id(tab.kind))
		if ct, is_cl := tab.kind.(Agent_Tab); is_cl {
			kind = harness_word(ct.harness)
		}
		ks(w, "kind", kind)
		if held := tab_held(tab.id); held != 0 {
			ki(w, "held", int(held)) // its process runs on in the session holder
		}
		if pt, is_pi := tab.kind.(Pi_Tab); is_pi && len(pt.extra) > 0 {
			k(w, "args")
			write_strings(&w.b, pt.extra)
		}
		if _, is_shell := tab.kind.(Shell_Tab); is_shell {
			ks(w, "title", tab.title)
			ks(w, "cwd", shell_cwd(s^, tab))
		}
		if et, is_ed := tab.kind.(Editor_Tab); is_ed && et.view == .File do ks(w, "path", et.path) // diff views are not kept
		if mt, is_md := tab.kind.(Markdown_Tab); is_md {
			ks(w, "path", mt.path)
			if ide_tab(s, tab.kind) && s.agent != .Files do kb(w, "ide", true) // opened in the IDE: its place is in "ide_panes"
		}
		if ct, is_cl := tab.kind.(Agent_Tab); is_cl {
			// Claude Code (claude.odin): its session (resumed on restore), folder and the user's flags
			if ct.session_id != "" do ks(w, "claude_session_id", ct.session_id)
			ks(w, "cwd", tab.cwd != "" ? tab.cwd : s.cwd)

			if ct.account != "" do ks(w, "account", ct.account) // its Claude Code account's folder (claude_accounts.odin)
			if len(ct.args) > 0 {
				k(w, "args")
				write_strings(&w.b, ct.args)
			}
		}
		if bt, is_web := tab.kind.(Browser_Tab); is_web {
			// its address now and its title (browser_nav.odin); the back/forward list is not kept
			ks(w, "url", bt.url)
			ks(w, "title", tab.title)
			if bt.opened_by_mod != "" { // a mod's card opened it: the label stays (mod_open.odin)
				ks(w, "opened_by_mod", bt.opened_by_mod)
				ks(w, "opened_by_name", bt.opened_by_name)
			}
		}
		close_obj(w)
	}
	strings.write_byte(&w.b, ']')
	return active
}

// The workspace file's content (temp allocator). See docs/PERSISTENCE.md.
workspace_json :: proc() -> string {
	w := W{b = strings.builder_make(context.temp_allocator)}
	open_obj(&w)
	ki(&w, "v", WORKSPACE_VERSION)
	// the holder its held ids are in: this run's, or (not attached) the one they were saved with
	if holder_keeps_sessions() && hc.instance != "" do ks(&w, "holder", hc.instance)
	else if held_away_any() && held_holder != "" do ks(&w, "holder", held_holder)

	saved := make([dynamic]^Open_Session, context.temp_allocator)
	unwritten := make(map[u64]bool, context.temp_allocator) // saved without a session file ("no_file")
	for &s in state.open_sessions {
		if s.home || s.machine != 0 || s.agent == .Files do continue // another machine's is its own to save (machine_mirror.odin); Files sessions: files_sessions below
		// a Claude-only session once its Claude session id came (claude.session), a pi session once
		// its file is there, or before that while it has a live tab beside pi (no pi there: its pi
		// tab exited 127, the user works in a shell next to it)
		keep := s.agent == .Claude ? s.pi_session_id != "" : s.restored || session_on_disk(s)
		if !keep && s.agent != .Claude && session_has_live_tab(s) do keep, unwritten[s.id] = true, true
		if keep do append(&saved, &s)
	}
	clear(&persist.no_file)
	for id in unwritten do persist.no_file[id] = true

	// projects: added by hand, renamed, selected, or holding a saved session
	strings.write_string(&w.b, ",\n")
	w.first = true
	k(&w, "projects")
	strings.write_byte(&w.b, '[')
	n := 0
	for p in state.projects {
		if p.group != .Projects || p.machine != 0 do continue // Chats is always there; another machine's is its own
		keep := (p.dir == "" && !(p.claude && p.missing)) || p.name != "" || p.by_hand || p.id == state.selected_project
		for s in saved do if s.project_id == p.id do keep = true
		if files_session_of(p.id) != nil do keep = true
		if !keep do continue
		if n > 0 do strings.write_byte(&w.b, ',')
		n += 1
		open_obj(&w)
		ks(&w, "cwd", p.cwd)
		if p.name != "" do ks(&w, "name", p.name)
		if p.by_hand do kb(&w, "added", true) // its own row (project_tidy.odin)
		if p.claude && p.dir == "" do kb(&w, "claude", true) // only Claude ran there: the next Rescan confirms it
		close_obj(&w)
	}
	strings.write_byte(&w.b, ']')
	if p := find_project(state.selected_project); p != nil && p.machine == 0 do ks(&w, "selected_project", p.cwd)

	strings.write_string(&w.b, ",\n")
	w.first = true
	k(&w, "open_sessions")
	strings.write_byte(&w.b, '[')
	target_saved_cur := state.current_session
	if target_saved_cur == 0 do target_saved_cur = state.shown_before
	else if target_saved_cur == state.home do target_saved_cur = state.last_non_home_session
	current := -1
	for s, i in saved {
		if i > 0 do strings.write_string(&w.b, ",\n")
		if target_saved_cur != 0 && s.id == target_saved_cur do current = i // the Deck view's or Atlas's: the session under it
		p := find_project(s.project_id)
		open_obj(&w)
		if s.agent == .Claude {
			// a Claude-only session (claude.odin): its main tab's Claude session; pi_session_id ""
			// so that an older Deckhand leaves it out
			ks(&w, "agent", "claude")
			ks(&w, "claude_session_id", s.pi_session_id)
			ks(&w, "pi_session_id", "")
		} else do ks(&w, "pi_session_id", s.pi_session_id)
		if unwritten[s.id] do kb(&w, "no_file", true) // pi never wrote it: restored not gone (Restore_Session)
		ks(&w, "cwd", s.cwd)
		ks(&w, "session_dir", s.session_dir)
		ks(&w, "project", p != nil ? p.cwd : s.cwd)
		if p != nil && p.group == .Chats do kb(&w, "chat", true)
		active := write_session_tabs(&w, s)
		ki(&w, "active_tab", active)
		if len(s.panes) > 1 do write_panes(&w, s, &s.session_tree, "panes")
		if len(s.ide.panes) > 0 do write_panes(&w, s, &s.ide, "ide_panes")
		if s.origin_job != "" { 	// a job run opened it (jobs_control.odin): "from job X" after a restart too
			ks(&w, "origin_job", s.origin_job)
			ks(&w, "origin_run", s.origin_run)
		}
		close_obj(&w)
	}
	strings.write_byte(&w.b, ']')
	if current >= 0 do ki(&w, "current_session", current)
	else if s := find_session(state.current_session != 0 ? state.current_session : state.shown_before); s != nil && s.machine != 0 {
		// another machine's on screen: shown again once its link brings it back (persist_machine_merged)
		ks(&w, "current_machine_session", s.pi_session_id)
	}
	write_files_sessions(&w)
	// Home: minimal JSON in default state; full tabs/active_tab/panes when dynamic tabs, split panes, or non-Chat active tab exist.
	if hs := home_session(); hs != nil {
		strings.write_string(&w.b, ",\n")
		w.first = true
		k(&w, "home")
		open_obj(&w)
		ks(&w, "pi_session_id", hs.pi_session_id)
		if len(hs.tabs) > 0 { if held := tab_held(hs.tabs[0].id); held != 0 do ki(&w, "held", int(held)) }
		if state.home_model != "" do ks(&w, "model_applied", state.home_model) // the --model of its last start
		if state.home_fork_from != "" do ks(&w, "fork_from", state.home_fork_from) // a fork pi has not written yet (home.odin)
		non_default := len(hs.tabs) > session_pinned_count(hs) || len(hs.panes) > 1 || (len(hs.tabs) > 0 && hs.active_tab != hs.tabs[0].id)
		if non_default {
			active := write_session_tabs(&w, hs)
			ki(&w, "active_tab", active)
			if len(hs.panes) > 1 do write_panes(&w, hs, &hs.session_tree, "panes")
			if len(hs.ide.panes) > 0 do write_panes(&w, hs, &hs.ide, "ide_panes")
		}
		close_obj(&w)
	}

	strings.write_string(&w.b, ",\n")
	w.first = true
	mac := viewport_mac()
	l := mac.layout
	k(&w, "layout")
	open_obj(&w)
	k(&w, "left_width")
	strings.write_int(&w.b, int(l.left_width))
	k(&w, "right_width")
	strings.write_int(&w.b, int(l.right_width))
	kb(&w, "left_open", l.left_open)
	kb(&w, "right_open", l.right_open)
	if l.drawer_width > 0 {
		k(&w, "drawer_width")
		strings.write_int(&w.b, int(l.drawer_width))
	}
	if l.drawer_pinned do kb(&w, "drawer_pinned", true)
	if state.home_open do kb(&w, "drawer_open", true)
	k(&w, "panels")
	write_strings(&w.b, l.panels[:])
	k(&w, "collapsed")
	write_strings(&w.b, l.collapsed[:])
	if l.left_tab != .Sessions do ks(&w, "left_tab", enum_wire_name(l.left_tab))
	close_obj(&w)

	// the Files tab: expanded folders per tree root, most recent first (the
	// filter is not saved); the checkout each project's tree shows; ignored files hidden
	if len(mac.files.recent_folders) > 0 || len(mac.files.expanded) > 0 || len(state.files.checkouts) > 0 || mac.files.hide_ignored {
		strings.write_string(&w.b, ",\n")
		w.first = true
		k(&w, "files")
		open_obj(&w)
		k(&w, "expanded")
		strings.write_byte(&w.b, '[')
		n := 0
		for fr in mac.files.expanded {
			if len(fr.dirs) == 0 do continue
			if n > 0 do strings.write_byte(&w.b, ',')
			n += 1
			open_obj(&w)
			ks(&w, "root", fr.root)
			k(&w, "dirs")
			write_strings(&w.b, fr.dirs[:])
			close_obj(&w)
		}
		strings.write_byte(&w.b, ']')
		if len(state.files.checkouts) > 0 {
			k(&w, "checkouts")
			strings.write_byte(&w.b, '[')
			for c, i in state.files.checkouts {
				if i > 0 do strings.write_byte(&w.b, ',')
				open_obj(&w)
				ks(&w, "base", c.base)
				ks(&w, "path", c.path)
				close_obj(&w)
			}
			strings.write_byte(&w.b, ']')
		}
		if len(mac.files.recent_folders) > 0 {
			k(&w, "recent_folders")
			write_strings(&w.b, mac.files.recent_folders[:])
			write_files_sessions(&w, standalone = true)
		}
		if mac.files.hide_ignored do kb(&w, "hide_ignored", true)
		close_obj(&w)
	}


	// Claude Code sessions Deckhand ran (claude.odin): Resume in a project's menu
	if len(state.claude_history) > 0 {
		strings.write_string(&w.b, ",\n")
		w.first = true
		k(&w, "claude_sessions")
		strings.write_byte(&w.b, '[')
		written := 0
		copilot_count := 0
		for r in state.claude_history {
			// Antigravity and Copilot conversations never go into claude_sessions: an older
			// Deckhand would read unknown harnesses there as Claude Code's.
			if r.harness == .Agy do continue
			if r.harness == .Copilot {
				copilot_count += 1
				continue
			}
			if written > 0 do strings.write_byte(&w.b, ',')
			written += 1
			open_obj(&w)
			ks(&w, "id", r.id)
			ks(&w, "cwd", r.cwd)
			ks(&w, "project", r.project)
			if r.title != "" do ks(&w, "title", r.title)
			ki(&w, "used", int(r.used))
			if r.named do kb(&w, "named", true)
			if r.transcript != "" do ks(&w, "transcript", r.transcript)
			if r.model != "" do ks(&w, "model", r.model)
			if r.account != "" do ks(&w, "account", r.account)
			if harness_is_codex(r.harness) do kb(&w, "codex", true)
			if len(r.args) > 0 {
				k(&w, "args")
				write_strings(&w.b, r.args)
			}
			close_obj(&w)
		}
		strings.write_byte(&w.b, ']')

		if copilot_count > 0 {
			strings.write_string(&w.b, ",\n")
			w.first = true
			k(&w, "copilot_sessions")
			strings.write_byte(&w.b, '[')
			cwritten := 0
			for r in state.claude_history {
				if r.harness != .Copilot do continue
				if cwritten > 0 do strings.write_byte(&w.b, ',')
				cwritten += 1
				open_obj(&w)
				ks(&w, "id", r.id)
				ks(&w, "cwd", r.cwd)
				ks(&w, "project", r.project)
				if r.title != "" do ks(&w, "title", r.title)
				ki(&w, "used", int(r.used))
				if r.named do kb(&w, "named", true)
				if r.transcript != "" do ks(&w, "transcript", r.transcript)
				if r.model != "" do ks(&w, "model", r.model)
				if r.account != "" do ks(&w, "account", r.account)
				if len(r.args) > 0 {
					k(&w, "args")
					write_strings(&w.b, r.args)
				}
				close_obj(&w)
			}
			strings.write_byte(&w.b, ']')
		}
	}

	// quota and usage last read (usage.odin): numbers and labels, so a restart shows them with their age
	{
		ub := strings.builder_make(context.temp_allocator)
		usage_json(&ub)
		if strings.to_string(ub) != "[]" {
			strings.write_string(&w.b, ",\n")
			w.first = true
			k(&w, "usage")
			strings.write_string(&w.b, strings.to_string(ub))
		}
	}

	// the left column: only what differs from the defaults (the filter is not saved)
	sb := state.sidebar
	sb.folded, sb.view, sb.expanded = mac.folded, mac.view, mac.expanded
	strings.write_string(&w.b, ",\n")
	w.first = true
	k(&w, "sidebar")
	open_obj(&w)
	lists := [4]string{"pinned_projects", "pinned_sessions", "hidden_projects", "hidden_sessions"}
	for l, i in ([4][]string{sb.pinned_projects[:], sb.pinned_sessions[:], sb.hidden_projects[:], sb.hidden_sessions[:]}) {
		keep := l
		if i % 2 == 0 { 	// projects whose folder is gone are not saved
			live := make([dynamic]string, context.temp_allocator)
			for x in l do if os.exists(x) do append(&live, x)
			keep = live[:]
		}
		if len(keep) == 0 do continue
		k(&w, lists[i])
		write_strings(&w.b, keep)
	}
	sorted := false
	for sec in Sort_Section do if sb.sort[sec] != .Recent do sorted = true
	if sorted {
		k(&w, "sort")
		open_obj(&w)
		for sec in Sort_Section do if sb.sort[sec] != .Recent do ks(&w, enum_wire_name(sec), enum_wire_name(sb.sort[sec]))
		close_obj(&w)
	}
	folded := false
	for f in Sidebar_Fold do if sb.folded[f] do folded = true
	if folded {
		k(&w, "folded")
		open_obj(&w)
		for f in Sidebar_Fold do if sb.folded[f] do kb(&w, enum_wire_name(f), true)
		close_obj(&w)
	}
	if sb.view != .Projects do ks(&w, "view", enum_wire_name(sb.view))
	if sb.show_hidden do kb(&w, "show_hidden", true)
	if len(sb.expanded) > 0 {
		k(&w, "expanded")
		strings.write_byte(&w.b, '[')
		for x, i in sb.expanded {
			if i > 0 do strings.write_byte(&w.b, ',')
			json_quote(&w.b, x)
		}
		strings.write_byte(&w.b, ']')
	}
	close_obj(&w)

	// settings: only values that differ from the defaults
	strings.write_string(&w.b, ",\n")
	w.first = true
	st := state.settings
	k(&w, "settings")
	open_obj(&w)
	k(&w, "confirm")
	open_obj(&w)
	for ck in Caller_Kind {
		if ck == .None || ck == .UI || ck == .Internal || ck == .Tab_Host || ck == .Mod do continue
		set := false
		for cl in Command_Class do if st.confirm[ck][cl] != confirm_default_for(st.permission_level, ck, cl) do set = true
		if !set do continue
		k(&w, enum_wire_name(ck))
		open_obj(&w)
		for cl in Command_Class do if st.confirm[ck][cl] != confirm_default_for(st.permission_level, ck, cl) do ks(&w, enum_wire_name(cl), enum_wire_name(st.confirm[ck][cl]))
		close_obj(&w)
	}
	close_obj(&w)
	k(&w, "confirm_close")
	open_obj(&w)
	for tk in Tab_Kind_Id do if st.confirm_close[tk] != .Auto do ks(&w, enum_wire_name(tk), enum_wire_name(st.confirm_close[tk]))
	close_obj(&w)
	// Preserve the wire defaults: old workspaces omitted Graphite and System.
	if st.theme != .Graphite do ks(&w, "theme", enum_wire_name(st.theme))
	if st.reduce_motion do kb(&w, "reduce_motion", true)
	if st.dim_panes_off do kb(&w, "dim_panes", false)
	if st.term_text_pt != 0 do ki(&w, "terminal_text_size", st.term_text_pt)
	if st.appearance != .System do ks(&w, "appearance", enum_wire_name(st.appearance))
	if st.text_size != .Default do ks(&w, "text_size", enum_wire_name(st.text_size))

	if st.claude_skip_permissions do kb(&w, "claude_skip_permissions", true)
	if st.codex_full_access do kb(&w, "codex_full_access", true)
	if st.claude_usage_statusline_off do kb(&w, "claude_usage_statusline", false) // usage_claude.odin: on by default
	if st.claude_usage_background_off do kb(&w, "claude_usage_background", false)
	for h in Harness do if st.harness_flags[h] != "" do ks(&w, strings.concatenate({enum_wire_name(h), "_flags"}, context.temp_allocator), st.harness_flags[h]) // harness_flags.odin
	if len(st.pi_extensions) > 0 {
		k(&w, "pi_extensions")
		open_obj(&w)
		for e in st.pi_extensions do kb(&w, e.name, e.on)
		close_obj(&w)
	}
	if st.agent_name != "" do ks(&w, "agent_name", st.agent_name)
	if st.agent_model != "" do ks(&w, "agent_model", st.agent_model)
	if st.notify_off do kb(&w, "notify", false)
	if st.tidy_off do kb(&w, "tidy_projects", false)
	if len(st.forgotten_projects) > 0 { 	// Remove missing projects (project_tidy.odin): each as a project's entry
		k(&w, "forgotten_projects")
		strings.write_byte(&w.b, '[')
		for f, i in st.forgotten_projects {
			if i > 0 do strings.write_byte(&w.b, ',')
			open_obj(&w)
			ks(&w, "cwd", f.cwd)
			if f.name != "" do ks(&w, "name", f.name)
			if f.by_hand do kb(&w, "added", true)
			close_obj(&w)
		}
		strings.write_byte(&w.b, ']')
	}
	if st.keep_sessions_chosen do kb(&w, "keep_sessions", st.keep_sessions) // only the user's choice: else the default applies (keep_sessions_default)
	if st.separate_core != separate_core_default_on do kb(&w, "separate_core", st.separate_core) // an opt-out (or in): read by the window before it starts (separate_core_wanted)
	if st.remote_machines != remote_machines_default_on do kb(&w, "remote_machines", st.remote_machines) // Machines over SSH (machines.odin): saved when it differs from the default
	if st.machines_reachable != machines_reachable_default_on do kb(&w, "machines_reachable", st.machines_reachable) // the hub door (window_sock.odin)
	if st.web_access do kb(&w, "web_access", true) // web access (web.odin): off by default
	if st.web_listen != "" do ks(&w, "web_listen", st.web_listen)
	if st.last_harness != .Pi do ks(&w, "last_harness", enum_wire_name(st.last_harness)) // the picker's first row (harness.odin)
	if st.bell_off != {} || st.bell_os != {} || st.bell_sound != {} || st.bell_dock_off {
		k(&w, "bell")
		open_obj(&w)
		for g in Bell_Group do if g in st.bell_off do kb(&w, enum_wire_name(g), false)
		if bell_os_all_never(st) do kb(&w, "os", false) // what an older build reads (a rollback keeps banners off)
		// per group, only what differs from its default (notify.odin)
		if st.bell_os != {} {
			k(&w, "macos")
			open_obj(&w)
			for v, g in st.bell_os do if v != .Default do ks(&w, enum_wire_name(g), OS_WHEN_NAMES[v])
			close_obj(&w)
		}
		if st.bell_sound != {} {
			k(&w, "sound")
			open_obj(&w)
			for v, g in st.bell_sound do if v != .Default do ks(&w, enum_wire_name(g), BELL_SOUND_NAMES[v])
			close_obj(&w)
		}
		if st.bell_dock_off do kb(&w, "dock", false)
		close_obj(&w)
	}
	// Claude Code accounts and Codex accounts (claude_accounts.odin): what the user changed, and
	// the last used
	for list, n in ([2][]Claude_Account_Setting{st.claude_accounts[:], st.codex_accounts[:]}) {
		if len(list) == 0 do continue
		k(&w, n == 0 ? "claude_accounts" : "codex_accounts")
		strings.write_byte(&w.b, '[')
		for a, i in list {
			if i > 0 do strings.write_byte(&w.b, ',')
			open_obj(&w)
			ks(&w, "dir", a.dir)
			if a.label != "" do ks(&w, "label", a.label)
			if a.added do kb(&w, "added", true)
			if a.removed do kb(&w, "removed", true)
			close_obj(&w)
		}
		strings.write_byte(&w.b, ']')
	}
	if st.claude_account_last != "" do ks(&w, "claude_account_last", st.claude_account_last)
	if st.claude_account_default != "" do ks(&w, "claude_account_default", st.claude_account_default)
	if st.codex_account_last != "" do ks(&w, "codex_account_last", st.codex_account_last)
	if st.codex_account_default != "" do ks(&w, "codex_account_default", st.codex_account_default)
	if st.agy_account_last != "" do ks(&w, "agy_account_last", st.agy_account_last)
	if st.home_dir != "" do ks(&w, "home_dir", st.home_dir)
	if st.folders != {} {
		k(&w, "folders")
		open_obj(&w)
		for f in Folder_Kind do if st.folders[f] != "" do ks(&w, enum_wire_name(f), st.folders[f])
		close_obj(&w)
	}
	if st.setup_seen do kb(&w, "setup_seen", true)
	if st.pi_path != "" do ks(&w, "pi_path", st.pi_path)
	if st.jobs_path != "" do ks(&w, "jobs_path", st.jobs_path)
	if st.jobs_paused do kb(&w, "jobs_paused", true)
	if l := st.job_limits; l != {} {
		k(&w, "job_limits")
		fmt.sbprintf(&w.b, `{{"max_cost":%v,"timeout":%d,"max_turns":%d,"day":%v,"week":%v,"month":%v,"concurrency":%d,"loop_calls":%d,"stall":%d,"fail_pause":%d}}`, l.max_cost, l.timeout, l.max_turns, l.day, l.week, l.month, l.concurrency, l.loop_calls, l.stall, l.fail_pause)
	}
	if st.permission_level != .Balanced do ks(&w, "permission_level", PERMISSION_LEVEL_NAMES[st.permission_level])
	has_mixed_dials := st.dial_mods != Safety_Dial(st.permission_level) ||
		st.dial_atlas_memory != Safety_Dial(st.permission_level) ||
		st.dial_atlas_skills != Safety_Dial(st.permission_level)
	if has_mixed_dials || st.dial_mods != .Balanced do ks(&w, "dial_mods", SAFETY_DIAL_NAMES[st.dial_mods])
	if has_mixed_dials || st.dial_atlas_memory != .Balanced do ks(&w, "dial_atlas_memory", SAFETY_DIAL_NAMES[st.dial_atlas_memory])
	if has_mixed_dials || st.dial_atlas_skills != .Balanced do ks(&w, "dial_atlas_skills", SAFETY_DIAL_NAMES[st.dial_atlas_skills])
	if st.mods_enabled do kb(&w, "mods_enabled", true)
	if st.mods_paused do kb(&w, "mods_paused", true)
	if st.mods_resumed_ts > 0 do ki(&w, "mods_resumed_ts", int(st.mods_resumed_ts))
	if st.atlas_learns do kb(&w, "atlas_learns", true)
	if st.prompt_recall_enabled do kb(&w, "prompt_recall_enabled", true)
	if len(st.memory_project_links) > 0 {
		k(&w, "memory_project_links")
		memory_write_links_json(&w.b, st.memory_project_links[:])
	}
	if st.memory_fts_retention_chosen do ki(&w, "memory_fts_retention_days", st.memory_fts_retention_days)
	if st.mod_allow_hide_rows do kb(&w, "mod_allow_hide_rows", true)
	close_obj(&w)
	close_obj(&w)
	strings.write_byte(&w.b, '\n')
	return strings.to_string(w.b)
}

// ---- loading ----

// Startup: reads the saved workspace and restores it. A file that cannot be
// read as a workspace (corrupt, too big, another version) is moved aside to
// workspace.json.bad-<unix time> and the app starts empty. fresh (--fresh):
// no restore; an existing file is moved aside to .bak-<unix time>.
persist_load :: proc(fresh := false) {
	if persist.path == "" do return
	if !os.exists(persist.path) do return
	if fresh {
		move_aside("bak")
		return
	}
	start := time.tick_now()
	fi, serr := os.stat(persist.path, context.temp_allocator)
	if serr != nil {
		log_ln("Deckhand: could not read the saved workspace:", serr)
		return
	}
	if fi.type != .Regular || fi.size > WORKSPACE_MAX {
		log_ln("Deckhand: saved workspace not restored:", fi.type != .Regular ? "not a regular file" : "file too big")
		move_aside("bad")
		return
	}
	data, err := fsio_read_bytes(persist.path, {max_bytes = WORKSPACE_MAX, use_fsnap = false})
	if err != .None {
		log_ln("Deckhand: could not read the saved workspace:", err)
		return
	}
	if rerr := workspace_restore(string(data)); rerr != "" {
		log_ln("Deckhand: saved workspace not restored:", rerr)
		move_aside("bad")
		return
	}
	persist.last_written = strings.clone(string(data))
	persist.restored_clean = true
	log_f("Deckhand: workspace restored (%d projects, %d sessions) in %.1f ms\n", len(state.projects), len(state.open_sessions), time.duration_milliseconds(time.tick_since(start)))
}

@(private = "file")
move_aside :: proc(tag: string) {
	to := fmt.tprintf("%s.%s-%d", persist.path, tag, time.time_to_unix(time.now()))
	if err := os.rename(persist.path, to); err != nil do log_ln("Deckhand: could not move", persist.path, "aside:", err)
	else do log_ln("Deckhand: kept the old workspace as", to)
}

// Restores State from a workspace file's text through commands. Returns an
// error, before changing anything, if the file is not a workspace of this
// version; entries that no longer fit (a removed project dir, a deleted
// session) are restored marked missing or skipped, never fatal.
workspace_restore :: proc(text: string) -> string {
	if len(text) > WORKSPACE_MAX do return "file too big"
	if !json_depth_ok(text) do return "JSON nested too deeply"
	v, jerr := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if jerr != nil do return "invalid JSON"
	root, ok := v.(json.Object)
	if !ok do return "not a JSON object"
	ver, has_v := root["v"].(json.Integer)
	if !has_v do return "no version"
	if ver != WORKSPACE_VERSION do return fmt.tprintf("unknown version %d (Deckhand reads %d)", ver, WORKSPACE_VERSION)
	for _, data in persist.offline_files do delete(data)
	clear(&persist.offline_files)
	delete(held_holder)
	held_holder = ""
	if hs, hok := root["holder"].(json.String); hok && len(hs) <= 64 do held_holder = strings.clone(string(hs)) // the held ids' holder (holder_adopt_all)

	run :: proc(c: Command) -> Result {return run_command(c, {kind = .Internal})}
	// keep_sessions: the saved choice below, else the default (files from when it was off by
	// default have it only when the user turned it on)
	settings_defaults() // the saved choices below, else the defaults

	// A workspace without a settings object or link list must revoke old links too.
	old_links := state.settings.memory_project_links
	state.settings.memory_project_links = nil

	// settings first: the look applies before anything is drawn
	if st, is := root["settings"].(json.Object); is {
		// Older workspaces omitted Graphite and System. Keep their appearance on upgrade.
		state.settings.theme = .Graphite
		// Load permission_level (and legacy dials) before confirm so explicit per-class overrides win.
		if pl, pok := enum_of(st, "permission_level", PERMISSION_LEVEL_NAMES); pok do run(Set_Permission_Level{level = pl})
		if dm, dok := enum_of(st, "dial_mods", SAFETY_DIAL_NAMES); dok do run(Set_Safety_Dial{area = .Mods, level = dm})
		if dam, dok := enum_of(st, "dial_atlas_memory", SAFETY_DIAL_NAMES); dok do run(Set_Safety_Dial{area = .Atlas_Memory, level = dam})
		if das, dok := enum_of(st, "dial_atlas_skills", SAFETY_DIAL_NAMES); dok do run(Set_Safety_Dial{area = .Atlas_Skills, level = das})
		if cf, cok := st["confirm"].(json.Object); cok {
			for ck in Caller_Kind {
				if ck == .None || ck == .UI || ck == .Internal do continue
				ko, kok := cf[enum_wire_name(ck)].(json.Object)
				if !kok do continue
				for cl in Command_Class {
					if m, mok := enum_of(ko, enum_wire_name(cl), enum_wire_name([Confirm_Mode]string)^); mok do run(Set_Confirm_Policy{caller = ck, class = cl, mode = m})
				}
			}
		}
		if cc, cok := st["confirm_close"].(json.Object); cok {
			for tk in Tab_Kind_Id do if r, rok := enum_of(cc, enum_wire_name(tk), enum_wire_name([Close_Confirm]string)^); rok do run(Set_Close_Confirm{tab_kind = tk, rule = r})
		}
		if th, tok := enum_of(st, "theme", enum_wire_name([Theme_Id]string)^); tok do run(Set_Theme{name = th})
		if rm, rok := st["reduce_motion"].(json.Boolean); rok do run(Set_Reduce_Motion{on = bool(rm)})
		if dp, dok := st["dim_panes"].(json.Boolean); dok do run(Set_Dim_Panes{on = bool(dp)})
		if pt, pok := num_of(st, "terminal_text_size"); pok do run(Set_Terminal_Text_Size{pt = int(pt)})
		if ap, aok := enum_of(st, "appearance", enum_wire_name([Appearance]string)^); aok {
			run(Set_Appearance{mode = ap})
		} else {
			state.settings.appearance = .System
			window_set_appearance(.System)
		}
		if ts, tok := enum_of(st, "text_size", enum_wire_name([Text_Size]string)^); tok do run(Set_Text_Size{size = ts})
		// chats_readonly (the removed Start chats read-only) in an older file: ignored
		// prompt_rail, pi_inline, codex_inline, claude_inline (0.27.0's prompt rail and Inline mode, removed) in an older file: ignored
		if sp, sok := st["claude_skip_permissions"].(json.Boolean); sok do run(Set_Claude_Default_Flags{skip_permissions = bool(sp), harness = .Claude})
		if fa, fok := st["codex_full_access"].(json.Boolean); fok do run(Set_Claude_Default_Flags{skip_permissions = bool(fa), harness = .Codex})
		if us, uok := st["claude_usage_statusline"].(json.Boolean); uok do run(Set_Claude_Usage{statusline = bool(us)})
		if ub, uok := st["claude_usage_background"].(json.Boolean); uok do run(Set_Claude_Usage{background = bool(ub)})
		for h in Harness do if hf, hok := st[strings.concatenate({enum_wire_name(h), "_flags"}, context.temp_allocator)].(json.String); hok do run(Set_Harness_Flags{harness = h, flags = hf}) // checked as the user's would be
		if pe, pok := st["pi_extensions"].(json.Object); pok {
			names := make([dynamic]string, context.temp_allocator)
			for n in pe do append(&names, n)
			slice.sort(names[:]) // the saved order is not kept by the parsed object
			for n in names do if on, ok := pe[n].(json.Boolean); ok do run(Set_Pi_Extension{name = n, on = bool(on)})
		}
		if an, aok := st["agent_name"].(json.String); aok do run(Set_Agent_Name{name = an})
		if am, aok := st["agent_model"].(json.String); aok do run(Set_Agent_Model{model = am})
		if no, nok := st["notify"].(json.Boolean); nok do run(Set_Notify{on = bool(no)})
		if tp, tok := st["tidy_projects"].(json.Boolean); tok do run(Set_Tidy_Projects{on = bool(tp)})
		{ 	// Remove missing projects (project_tidy.odin): applied to the list after the projects below
			fp := &state.settings.forgotten_projects
			for f in fp do forgotten_project_free(f)
			clear(fp)
			saved, _ := st["forgotten_projects"].(json.Array)
			for v in saved {
				cwd, name: json.String
				by_hand: json.Boolean
				#partial switch x in v {
				case json.String: cwd = x // an earlier build of this list's: a cwd alone
				case json.Object:
					cwd, _ = x["cwd"].(json.String)
					name, _ = x["name"].(json.String)
					by_hand, _ = x["added"].(json.Boolean)
				}
				if !strings.has_prefix(string(cwd), "/") || forgotten_index(string(cwd)) >= 0 do continue
				append(fp, Forgotten_Project{cwd = strings.clone(string(cwd)), name = strings.clone(strings.trim_space(string(name))), by_hand = bool(by_hand)})
			}
		}
		if ks, kok := st["keep_sessions"].(json.Boolean); kok do run(Set_Keep_Sessions{on = bool(ks)})
		// Deckhand 2.0 has no in-process core (docs/plans/gpui-frontend-rewrite.md): a saved opt-out
		// (separate_core false, from before) loads as the separate core, silently; the next save then
		// leaves the key out (the default). The key and set_separate_core stay on the wire meanwhile.
		if _, sok := st["separate_core"].(json.Boolean); sok do state.settings.separate_core = true
		if rm, rok := st["remote_machines"].(json.Boolean); rok do state.settings.remote_machines = bool(rm)
		if mr, mok := st["machines_reachable"].(json.Boolean); mok do state.settings.machines_reachable = bool(mr)
		if wa, wok := st["web_access"].(json.Boolean); wok do state.settings.web_access = bool(wa)
		if wl, wok := st["web_listen"].(json.String); wok do run(Set_Web_Listen{address = wl}) // checked as the user's would be
		claude_accounts_restore(st) // claude_accounts.odin
		if lh, lok := enum_of(st, "last_harness", enum_wire_name([Harness]string)^); lok do state.settings.last_harness = lh // harness.odin
		if bo, bok := st["bell"].(json.Object); bok {
			on :: proc(o: json.Object, k: string) -> Maybe(bool) {
				if v, ok := o[k].(json.Boolean); ok do return bool(v)
				return nil
			}
			// "os": false (saved before per-group settings) = every group's macOS never
			sb := Set_Bell{finished = on(bo, "finished"), waiting = on(bo, "waiting"), errors = on(bo, "errors"), jobs = on(bo, "jobs"), os = on(bo, "os"), dock = on(bo, "dock")}
			mo, _ := bo["macos"].(json.Object)
			so, _ := bo["sound"].(json.Object)
			_, per_group := bo["macos"]
			for g in Bell_Group {
				if v, ok := enum_of(mo, enum_wire_name(g), OS_WHEN_NAMES); ok do sb.macos[g] = v
				if v, ok := enum_of(so, enum_wire_name(g), BELL_SOUND_NAMES); ok do sb.sound[g] = v
				// saved before the columns were independent: a group off in the bell had no
				// banner either, and no sound
				if on, ok := sb_group(sb, g).?; ok && !on && !per_group {
					sb.macos[g] = Os_When.Never
					if _, has := sb.sound[g].?; !has do sb.sound[g] = Bell_Sound.None
				}
			}
			run(sb)
		}
		// the folders (folders.odin): overrides, then the main folder. Older
		// files: notes_dir becomes the main folder, and chats keep running
		// where they did (chats_dir, else ~/Chats) unless that is <main>/chats
		if fo, fok := st["folders"].(json.Object); fok {
			for f in Folder_Kind do if p, pok := fo[enum_wire_name(f)].(json.String); pok && strings.has_prefix(p, "/") do run(Set_Folder{kind = f, path = p})
		}
		hd, has_home := st["home_dir"].(json.String)
		nd, has_notes := st["notes_dir"].(json.String)
		cd, has_chats := st["chats_dir"].(json.String)
		if !has_home && has_notes && nd != "" {
			hd, has_home = nd, true
			if !has_chats || !strings.has_prefix(cd, "/") do cd, has_chats = json.String(fmt.tprintf("%s/Chats", os.get_env("HOME", context.temp_allocator))), true
		}
		if has_chats && strings.has_prefix(cd, "/") && state.settings.folders[.Chats] == "" {
			path := string(cd)
			if has_home && path == fmt.tprintf("%s/chats", strings.trim_right(string(hd), "/")) do path = ""
			if path != "" do run(Set_Folder{kind = .Chats, path = path})
		}
		if has_home && hd != "" do run(Set_Home_Dir{path = string(hd)})
		if ss, sok := st["setup_seen"].(json.Boolean); sok && bool(ss) do state.settings.setup_seen = true
		if pp, pok := st["pi_path"].(json.String); pok do run(Set_Pi_Path{path = pp})
		if jp, jok := st["jobs_path"].(json.String); jok do run(Jobs_Env{path = jp})
		if jp, jok := st["jobs_paused"].(json.Boolean); jok && bool(jp) do run(Jobs_Pause{})
		if lo, lok := st["job_limits"].(json.Object); lok {
			f :: proc(o: json.Object, k: string) -> Maybe(f64) {
				#partial switch n in o[k] {
				case json.Float:   return f64(n)
				case json.Integer: return f64(n)
				}
				return nil
			}
			i :: proc(o: json.Object, k: string) -> Maybe(i64) {if v, ok := f(o, k).?; ok && v > 0 do return i64(v); return nil}
			n :: proc(o: json.Object, k: string) -> Maybe(int) {if v, ok := f(o, k).?; ok && v > 0 do return int(v); return nil}
			run(Set_Job_Limits{max_cost = f(lo, "max_cost"), day = f(lo, "day"), week = f(lo, "week"), month = f(lo, "month"), timeout = i(lo, "timeout"), stall = i(lo, "stall"), max_turns = n(lo, "max_turns"), concurrency = n(lo, "concurrency"), loop_calls = n(lo, "loop_calls"), fail_pause = n(lo, "fail_pause")})
		}
		if me, mok := st["mods_enabled"].(json.Boolean); mok do run(Set_Mods_Enabled{on = bool(me)})
		if mrt, mrok := st["mods_resumed_ts"].(json.Integer); mrok && mrt > 0 {
			state.settings.mods_resumed_ts = i64(mrt)
		} else if mrtf, mrfok := st["mods_resumed_ts"].(json.Float); mrfok && mrtf > 0 {
			state.settings.mods_resumed_ts = i64(mrtf)
		}
		if mp, mok := st["mods_paused"].(json.Boolean); mok && bool(mp) do run(Set_Mods_Paused{paused = true})
		if on, ok := st["atlas_learns"].(json.Boolean); ok do state.settings.atlas_learns = bool(on)
		// A pause in an older workspace must not silently opt the user back in.
		if paused, ok := st["learning_paused"].(json.Boolean); ok && paused do state.settings.atlas_learns = false
		if pr, pok := st["prompt_recall_enabled"].(json.Boolean); pok do run(Set_Prompt_Recall{on = bool(pr)})
		// The former global switch never grants links on upgrade.
		if links, ok := st["memory_project_links"].(json.Array); ok do for item in links {
			o, _ := item.(json.Object)
			a, _ := o["a"].(json.String)
			b, _ := o["b"].(json.String)
			if filepath.is_abs(string(a)) && filepath.is_abs(string(b)) {
				memory_set_link(scope_canonical_project(string(a)), scope_canonical_project(string(b)), true)
			}
		}
		if mrd, mrok := st["memory_fts_retention_days"].(json.Integer); mrok && mrd >= 0 do run(Set_Memory_Fts_Retention{days = int(mrd)})
		else if mrdf, mrfok := st["memory_fts_retention_days"].(json.Float); mrfok && mrdf >= 0 do run(Set_Memory_Fts_Retention{days = int(mrdf)})
		if mh, mhok := st["mod_allow_hide_rows"].(json.Boolean); mhok do run(Set_Mod_Allow_Hide_Rows{on = bool(mh)})
	}

	if !slice.equal(old_links[:], state.settings.memory_project_links[:]) do memory_query_cache_clear(invalidate_auth = true)
	for edge in old_links {
		delete(edge.a)
		delete(edge.b)
	}
	delete(old_links)

	// projects: hand-added ones go back on top in their saved order; names
	projects, _ := root["projects"].(json.Array)
	#reverse for pv in projects {
		po, _ := pv.(json.Object)
		cwd, _ := po["cwd"].(json.String)
		if !strings.has_prefix(cwd, "/") do continue
		p := ensure_project(cwd)
		name, _ := po["name"].(json.String)
		if p != nil && name != "" && name != p.name do run(Rename_Project{project_id = p.id, name = name})
		if p == nil do continue
		added, _ := po["added"].(json.Boolean)
		p.by_hand = bool(added)
		if claude, _ := po["claude"].(json.Boolean); claude && p.dir == "" do p.claude = true
	}
	projects_drop_forgotten(&state.projects) // Remove missing projects (project_tidy.odin)
	projects_tidy() // hand-added ones keep their rows

	// open sessions, not started; the current one starts once the window
	// has a size (persist_after_layout)
	sessions, _ := root["open_sessions"].(json.Array)
	current, _ := root["current_session"].(json.Integer)
	has_current := "current_session" in root
	for sv, i in sessions {
		so, _ := sv.(json.Object)
		id, _ := so["pi_session_id"].(json.String)
		pcwd, _ := so["project"].(json.String)
		if pcwd == "" do pcwd, _ = so["cwd"].(json.String)
		// a Claude-only session (claude.odin): known by its Claude session id (a Claude chat too)
		agent, _ := so["agent"].(json.String)
		claude := agent == "claude"
		if claude do id, _ = so["claude_session_id"].(json.String)
		if id == "" || !strings.has_prefix(pcwd, "/") do continue
		// a chat goes back into Chats while chats still run in its folder;
		// from an earlier Chats folder it belongs to that folder's project
		chat, _ := so["chat"].(json.Boolean)
		p: ^Project
		if c := chats_project(); chat && c != nil && c.cwd == pcwd do p = c
		else do p = ensure_project(pcwd)
		if p == nil do continue
		dir, _ := so["session_dir"].(json.String)
		tabs := make([dynamic]Restore_Tab, context.temp_allocator)
		want_active, _ := so["active_tab"].(json.Integer)
		saved_tabs, _ := so["tabs"].(json.Array)
		// the saved panes: by the saved tab's place, before dropped tabs shift the places (panes_parse)
		layout, ide_layout, tab_pane, pane_active := saved_layouts(so, saved_tabs)
		pi_pane: Maybe(int)
		pi_active := false
		pi_held: u32
		pi_args := make([dynamic]string, context.temp_allocator)
		for tv, j in saved_tabs {
			to, _ := tv.(json.Object)
			kind, _ := to["kind"].(json.String)
			held := held_of(to)
			if j == 0 && kind == "pi" {
				pi_pane, pi_active, pi_held = known(tab_pane[0]), pane_active[0], held
				if a, ok := to["args"].(json.Array); ok do for v in a do if x, ok := v.(json.String); ok do append(&pi_args, string(x))
			}
			if kind == "editor" {
				// a file tab: reopens when its session starts (unsaved edits are not kept)
				if path, _ := to["path"].(json.String); strings.has_prefix(path, "/") do append(&tabs, Restore_Tab{kind = .Editor, cwd = path, active = i64(j) == i64(want_active) || ide_layout.panes == 1 && pane_active[j], pane = known(tab_pane[j]), pane_active = pane_active[j]})
				continue
			}
			if kind == "markdown" {
				ide, _ := to["ide"].(json.Boolean) // opened in the IDE (saved_layouts)
				if path, _ := to["path"].(json.String); strings.has_prefix(path, "/") do append(&tabs, Restore_Tab{kind = .Markdown, cwd = path, active = i64(j) == i64(want_active) || bool(ide) && ide_layout.panes == 1 && pane_active[j], pane = known(tab_pane[j]), pane_active = pane_active[j], ide = bool(ide)})
				continue
			}
			if kind == "browser" {
				// a web page (browser_nav.odin): its URL (in cwd), loaded once its session is focused
				url, _ := to["url"].(json.String)
				title, _ := to["title"].(json.String)
				om, _ := to["opened_by_mod"].(json.String)
				on, _ := to["opened_by_name"].(json.String)
				if url != "" do append(&tabs, Restore_Tab{kind = .Browser, cwd = url, title = one_line(title, context.temp_allocator), active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], origin_mod = string(om), origin_name = string(on)})
				continue
			}
			if kind == "claude" || kind == "codex" || kind == "agy" || kind == "copilot" {
				// Claude Code: resumed with --resume once its session is focused (claude.odin); Codex: codex resume (codex.odin); Antigravity: agy (agy.odin); Copilot: copilot --session-id (copilot.odin)
				id, _ := to["claude_session_id"].(json.String)
				cwd, _ := to["cwd"].(json.String)
				args := make([dynamic]string, context.temp_allocator)
				if a, aok := to["args"].(json.Array); aok do for v in a do if x, xok := v.(json.String); xok do append(&args, string(x))
				acct, _ := to["account"].(json.String) // an older file's "readonly" is ignored: a full agent from its next start
				h := kind == "codex" ? Harness.Codex : kind == "agy" ? Harness.Agy : kind == "copilot" ? Harness.Copilot : Harness.Claude
				append(&tabs, Restore_Tab{kind = .Claude, cwd = cwd, claude_id = id, args = args[:], account = string(acct), harness = h, active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], held = held})
				continue
			}
			if kind != "shell" do continue // the pi tab is always made; unknown kinds are dropped
			title, _ := to["title"].(json.String)
			cwd, _ := to["cwd"].(json.String)
			append(&tabs, Restore_Tab{kind = .Shell, title = one_line(title, context.temp_allocator), cwd = cwd, active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], held = held})
		}
		scwd, _ := so["cwd"].(json.String) // a worktree of the project (Restore_Session checks it)
		no_file, _ := so["no_file"].(json.Boolean) // saved before pi wrote its session file
		r := claude ? run(Restore_Session{project_id = p.id, pi_session_id = id, tabs = tabs[:], agent = .Claude, layout = layout, ide_layout = ide_layout}) : run(Restore_Session{project_id = p.id, pi_session_id = id, session_dir = dir, cwd = scwd != pcwd ? string(scwd) : "", tabs = tabs[:], layout = layout, ide_layout = ide_layout, pi_pane = pi_pane, pi_active = pi_active, pi_held = pi_held, no_file = bool(no_file)})
		if r.ok && !claude && len(pi_args) > 0 && pi_args_check(pi_args[:]) == "" {
			find_session(r.created_id).tabs[0].kind = Pi_Tab{extra = clone_strings(pi_args[:])}
		}
		if r.ok && has_current && i64(i) == i64(current) {
			if s := find_session(r.created_id); s != nil do persist.focus_tab = s.active_tab
		}
		// the job run that opened it (jobs_control.odin): its id and run's name, as written
		if oj, _ := so["origin_job"].(json.String); r.ok && job_id_valid(string(oj)) {
			orun, _ := so["origin_run"].(json.String)
			if s := find_session(r.created_id); s != nil && s.origin_job == "" && len(orun) <= 128 {
				s.origin_job = strings.clone(string(oj))
				s.origin_run = strings.clone(one_line(string(orun), context.temp_allocator))
			}
		}
	}

	read_files_sessions(root, has_current)

	delete(persist.focus_machine)
	persist.focus_machine = ""
	if fm, fok := root["current_machine_session"].(json.String); fok && !has_current && len(fm) <= 256 do persist.focus_machine = strings.clone(string(fm))

	// Home, not started until opened
	if h, is := root["home"].(json.Object); is {
		if id, iok := h["pi_session_id"].(json.String); iok && id != "" {
			tabs := make([dynamic]Restore_Tab, context.temp_allocator)
			want_active, _ := h["active_tab"].(json.Integer)
			saved_tabs, _ := h["tabs"].(json.Array)
			layout, ide_layout, tab_pane, pane_active := saved_layouts(h, saved_tabs, has_ide = false) // Atlas: no IDE view
			pi_pane: Maybe(int)
			pi_active := false
			pi_held := held_of(h)
			for tv, j in saved_tabs {
				to, _ := tv.(json.Object)
				kind, _ := to["kind"].(json.String)
				held := held_of(to)
				if j == 0 && kind == "pi" {
					pi_pane, pi_active = known(tab_pane[0]), pane_active[0]
					if held != 0 do pi_held = held
					continue
				}
				if kind == "atlas_view" {
					if v, vok := enum_of(to, "view", enum_wire_name([Atlas_View]string)^); vok {
						append(&tabs, Restore_Tab{kind = .Atlas_View, atlas_view = v, active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j]})
					}
					continue
				}
				if kind == "editor" {
					if path, _ := to["path"].(json.String); strings.has_prefix(path, "/") do append(&tabs, Restore_Tab{kind = .Editor, cwd = path, active = i64(j) == i64(want_active) || ide_layout.panes == 1 && pane_active[j], pane = known(tab_pane[j]), pane_active = pane_active[j]})
					continue
				}
				if kind == "markdown" {
					ide, _ := to["ide"].(json.Boolean) // opened in the IDE (saved_layouts)
					if path, _ := to["path"].(json.String); strings.has_prefix(path, "/") do append(&tabs, Restore_Tab{kind = .Markdown, cwd = path, active = i64(j) == i64(want_active) || bool(ide) && ide_layout.panes == 1 && pane_active[j], pane = known(tab_pane[j]), pane_active = pane_active[j], ide = bool(ide)})
					continue
				}
				if kind == "browser" {
					url, _ := to["url"].(json.String)
					title, _ := to["title"].(json.String)
					om, _ := to["opened_by_mod"].(json.String)
					on, _ := to["opened_by_name"].(json.String)
					if url != "" do append(&tabs, Restore_Tab{kind = .Browser, cwd = url, title = one_line(title, context.temp_allocator), active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], origin_mod = string(om), origin_name = string(on)})
					continue
				}
				if kind == "claude" || kind == "codex" || kind == "agy" || kind == "copilot" {
					cid, _ := to["claude_session_id"].(json.String)
					cwd, _ := to["cwd"].(json.String)
					args := make([dynamic]string, context.temp_allocator)
					if a, aok := to["args"].(json.Array); aok do for v in a do if x, xok := v.(json.String); xok do append(&args, string(x))
					acct, _ := to["account"].(json.String)
					hr := kind == "codex" ? Harness.Codex : kind == "agy" ? Harness.Agy : kind == "copilot" ? Harness.Copilot : Harness.Claude
					append(&tabs, Restore_Tab{kind = .Claude, cwd = cwd, claude_id = cid, args = args[:], account = string(acct), harness = hr, active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], held = held})
					continue
				}
				if kind != "shell" do continue
				title, _ := to["title"].(json.String)
				cwd, _ := to["cwd"].(json.String)
				append(&tabs, Restore_Tab{kind = .Shell, title = one_line(title, context.temp_allocator), cwd = cwd, active = i64(j) == i64(want_active), pane = known(tab_pane[j]), pane_active = pane_active[j], held = held})
			}
			run(Restore_Session{pi_session_id = id, home = true, tabs = tabs[:], layout = layout, ide_layout = ide_layout, pi_pane = pi_pane, pi_active = pi_active, pi_held = pi_held})
		}
		if m, mok := h["model_applied"].(json.String); mok {
			delete(state.home_model)
			state.home_model = strings.clone(string(m))
		}
		if ff, fok := h["fork_from"].(json.String); fok && strings.has_prefix(string(ff), "/") {
			delete(state.home_fork_from)
			state.home_fork_from = strings.clone(string(ff))
		}
	}

	// layout: panels first (opening one opens the right column)
	if l, is := root["layout"].(json.Object); is {
		panels, _ := l["panels"].(json.Array)
		for pv in panels do if p, pok := pv.(json.String); pok && p != "" do run(Set_Panel{panel = p, open = true})
		collapsed, _ := l["collapsed"].(json.Array)
		for pv in collapsed do if p, pok := pv.(json.String); pok && p != "" do run(Set_Panel_Collapsed{panel = p, collapsed = true})
		if t, tok := enum_of(l, "left_tab", enum_wire_name([Left_Tab]string)^); tok do run(Set_Left_Tab{tab = t})
		sl: Set_Layout
		if n, nok := num_of(l, "left_width"); nok do sl.left_width = n
		if n, nok := num_of(l, "right_width"); nok do sl.right_width = n
		if b, bok := l["left_open"].(json.Boolean); bok do sl.left_open = bool(b)
		if b, bok := l["right_open"].(json.Boolean); bok do sl.right_open = bool(b)
		if n, nok := num_of(l, "drawer_width"); nok do sl.drawer_width = n
		if b, bok := l["drawer_pinned"].(json.Boolean); bok do sl.drawer_pinned = bool(b)
		run(sl)
		// Atlas was open: restore it as current_session and start its tabs (preserving active_tab/panes)
		if b, bok := l["drawer_open"].(json.Boolean); bok && b && state.home != 0 {
			saved_last := u64(0)
			if persist.focus_tab != 0 {
				if ps, _, _ := find_tab(persist.focus_tab); ps != nil && !ps.home do saved_last = ps.id
				persist.focus_tab = 0
			}
			run(Set_Home{open = true})
			if saved_last != 0 do state.last_non_home_session = saved_last
		}
	}

	// the Files tab's expanded folders (ones gone since are dropped); the
	// least recent root first, so the order comes back as it was
	if fo, is := root["files"].(json.Object); is {
		recent, _ := fo["recent_folders"].(json.Array)
		#reverse for v in recent[:min(len(recent), RECENT_FOLDERS_MAX)] {
			path, _ := v.(json.String)
			real, kind, err := workspace_resolve(string(path))
			if err != "" || kind == .File do continue
			root, why := workspace_path(real, kind)
			if (why == "" || why == WORKSPACE_MISSING) && file_project(root) == nil do remember_workspace(root, missing = why == WORKSPACE_MISSING)
		}
		read_folder_sessions(fo)
		if b, bok := fo["hide_ignored"].(json.Boolean); bok do run(Set_Files_Hide_Ignored{hide = bool(b)})
		// first the checkouts the trees show (worktrees: their folders become tree roots); gone ones are dropped
		checkouts, _ := fo["checkouts"].(json.Array)
		#reverse for cv in checkouts {
			co, _ := cv.(json.Object)
			b, _ := co["base"].(json.String)
			p, _ := co["path"].(json.String)
			if strings.has_prefix(b, "/") && strings.has_prefix(p, "/") do run(Files_Set_Root{base = b, path = p})
		}
		roots, _ := fo["expanded"].(json.Array)
		#reverse for rv in roots {
			ro, _ := rv.(json.Object)
			r, _ := ro["root"].(json.String)
			dirs, _ := ro["dirs"].(json.Array)
			if !strings.has_prefix(r, "/") do continue
			for dv in dirs do if d, dok := dv.(json.String); dok && d != "" && !strings.has_prefix(d, "/") {
				path := strings.concatenate({r, "/", d}, context.temp_allocator)
				// A recent folder isn't a filesystem grant. Restore its relative
				// tree state without making it current or adding it to fs_roots.
				if list_index(state.files.recent_folders[:], string(r)) >= 0 {
					clean, _ := filepath.clean(string(d), context.temp_allocator)
					if clean != d || clean == "." || clean == ".." || strings.has_prefix(clean, "../") || fs_in_git(clean) do continue
					if list_index(state.files.missing_folders[:], string(r)) >= 0 || path_kind(path) == .Dir do files_set_expanded(string(r), clean, true)
				} else do run(Files_Expand{path = path, expanded = true})
			}
		}
	}

	// Claude Code sessions Deckhand ran (an older file's "readonly" marks and claude_readonly_ids
	// are ignored)
	recs := make([dynamic]Agent_Record, context.temp_allocator)
	usage_restore(root["usage"]) // usage.odin: the last reads, shown with their age
	if list, is := root["claude_sessions"].(json.Array); is {
		for v in list {
			o, ok := v.(json.Object)
			if !ok do continue
			id, _ := o["id"].(json.String)
			cwd, _ := o["cwd"].(json.String)
			project, _ := o["project"].(json.String)
			title, _ := o["title"].(json.String)
			used, _ := o["used"].(json.Integer)
			named, _ := o["named"].(json.Boolean)
			transcript, _ := o["transcript"].(json.String)
			model, _ := o["model"].(json.String)
			acct, _ := o["account"].(json.String)
			codex, _ := o["codex"].(json.Boolean)
			args := make([dynamic]string, context.temp_allocator)
			if a, aok := o["args"].(json.Array); aok do for x in a do if xs, xok := x.(json.String); xok do append(&args, string(xs))
			if id == "" || !strings.has_prefix(project, "/") || (codex ? codex_args_check(args[:]) : claude_args_check(args[:])) != "" do continue // its harness's rule
			append(&recs, Agent_Record{id = id, cwd = cwd, project = project, title = one_line(title, context.temp_allocator), used = i64(used), args = args[:], named = bool(named), transcript = string(transcript), model = string(model), account = string(acct), harness = codex ? .Codex : .Claude})
		}
	}
	if list, is := root["copilot_sessions"].(json.Array); is {
		for v in list {
			o, ok := v.(json.Object)
			if !ok do continue
			id, _ := o["id"].(json.String)
			cwd, _ := o["cwd"].(json.String)
			project, _ := o["project"].(json.String)
			title, _ := o["title"].(json.String)
			used, _ := o["used"].(json.Integer)
			named, _ := o["named"].(json.Boolean)
			transcript, _ := o["transcript"].(json.String)
			model, _ := o["model"].(json.String)
			acct, _ := o["account"].(json.String)
			args := make([dynamic]string, context.temp_allocator)
			if a, aok := o["args"].(json.Array); aok do for x in a do if xs, xok := x.(json.String); xok do append(&args, string(xs))
			if id == "" || !strings.has_prefix(project, "/") || copilot_args_check(args[:]) != "" do continue
			append(&recs, Agent_Record{id = id, cwd = cwd, project = project, title = one_line(title, context.temp_allocator), used = i64(used), args = args[:], named = bool(named), transcript = string(transcript), model = string(model), account = string(acct), harness = .Copilot})
		}
	}
	if len(recs) > 0 {
		// sort merged history most-recent-first so restored Copilot and Claude/Codex rows interleave cleanly
		for i := 1; i < len(recs); i += 1 {
			key := recs[i]
			j := i - 1
			for j >= 0 && recs[j].used < key.used {
				recs[j + 1] = recs[j]
				j -= 1
			}
			recs[j + 1] = key
		}
		run(Claude_Restore_History{records = recs[:]})
	}

	// the left column: pins and hidden items by identity, sort, folds
	if sb, is := root["sidebar"].(json.Object); is {
		strs :: proc(o: json.Object, key: string) -> []string {
			a, _ := o[key].(json.Array)
			out := make([dynamic]string, context.temp_allocator)
			for v in a do if s, ok := v.(json.String); ok do append(&out, string(s))
			return out[:]
		}
		run(Restore_Sidebar{pinned_projects = strs(sb, "pinned_projects"), pinned_sessions = strs(sb, "pinned_sessions"), hidden_projects = strs(sb, "hidden_projects"), hidden_sessions = strs(sb, "hidden_sessions")})
		if so, sok := sb["sort"].(json.Object); sok {
			for sec in Sort_Section do if by, bok := enum_of(so, enum_wire_name(sec), enum_wire_name([Sort_By]string)^); bok do run(Set_Sort{section = sec, by = by})
		}
		if fo, fok := sb["folded"].(json.Object); fok {
			for f in Sidebar_Fold do if b, bok := fo[enum_wire_name(f)].(json.Boolean); bok do run(Set_Sidebar_Folded{section = f, folded = bool(b)})
		}
		if v, vok := enum_of(sb, "view", enum_wire_name([Sidebar_View]string)^); vok do run(Set_Sidebar_View{view = v})
		if b, bok := sb["show_hidden"].(json.Boolean); bok do run(Set_Filter{show_hidden = bool(b)})
		for x in strs(sb, "expanded") do if strings.has_prefix(x, "/") do run(Set_Row_Expanded{path = x, expanded = true})
	}

	if sel, is := root["selected_project"].(json.String); is {
		for p in state.projects do if p.cwd == sel && p.machine == 0 {
			if p.id != state.selected_project do run(Select_Project{project_id = p.id})
			break
		}
	}
	return ""
}

// Old workspaces used one tree. Restore it independently for each kind,
// dropping empty leaves on each side. New layouts index the same saved tabs.
// has_ide: the session has an IDE view (not Atlas: session_has_ide). An editor's place comes from
// "ide_panes", and a Markdown tab's when it says "ide" (the user opened it in the IDE: ide_kind).
// A Markdown tab without it (an older Deckhand kept every preview in the IDE), and every tab of
// Atlas, comes back in the Session set: its saved place there is its first pane, not shown.
@(private = "file")
saved_layouts :: proc(o: json.Object, tabs: json.Array, has_ide := true) -> (layout, ide: Restore_Layout, pane: []int, active: []bool) {
	layout, pane, active = panes_parse(o["panes"], len(tabs))
	if !has_ide do return layout, {}, pane, active
	if "ide_panes" not_in o do return layout, layout, pane, active
	files, file_pane, file_active := panes_parse(o["ide_panes"], len(tabs))
	for v, i in tabs {
		tab, _ := v.(json.Object)
		kind, _ := tab["kind"].(json.String)
		ide, _ := tab["ide"].(json.Boolean)
		if kind == "editor" || kind == "markdown" && ide do pane[i], active[i] = file_pane[i], file_active[i]
	}
	return layout, files, pane, active
}

// An open session's saved "panes" (write_panes) for a session saved with `ntabs` tabs: its
// layout, and per saved tab its pane (-1 = not known) and whether its pane showed it. The shape
// is checked here: not an object, a tree that is not one (a node neither a pane nor a split of
// "right" or "down" with a numeric ratio and two children, a pane number twice or not below the
// count of panes), more than PANES_MAX panes, or one pane → no layout (one pane, as from a file
// from before panes). A ratio is clamped to [RATIO_MIN, 1 - RATIO_MIN]. A tab's pane that is not
// a pane, or missing → -1; a pane's shown tab that is not one of its tabs → none (its first tab
// then, restore_panes); a focused pane that is not one → the first pane. Which tabs come back is
// the restore's business (restore_panes).
panes_parse :: proc(v: json.Value, ntabs: int) -> (layout: Restore_Layout, tab_pane: []int, pane_active: []bool) {
	tab_pane = make([]int, ntabs, context.temp_allocator)
	pane_active = make([]bool, ntabs, context.temp_allocator)
	for &x in tab_pane do x = -1
	o, is := v.(json.Object)
	if !is do return
	nodes := make([dynamic]Restore_Node, context.temp_allocator)
	// the subtree at v as nodes (pre-order: a node before its children), its index; -1: not a tree
	node :: proc(v: json.Value, nodes: ^[dynamic]Restore_Node) -> int {
		o, is := v.(json.Object)
		if !is || len(nodes) >= 2 * PANES_MAX - 1 do return -1
		if pv, leaf := o["pane"]; leaf {
			n, nok := pv.(json.Integer)
			if !nok || n < 0 || n >= PANES_MAX || "split" in o do return -1
			append(nodes, Restore_Node{leaf = true, pane = int(n)})
			return len(nodes) - 1
		}
		dir: Split_Dir
		switch d, _ := o["split"].(json.String); d {
		case "right": dir = .Right
		case "down":  dir = .Down
		case:         return -1
		}
		ratio, rok := num_of(o, "ratio")
		if !rok || ratio != ratio do return -1
		i := len(nodes)
		append(nodes, Restore_Node{dir = dir, ratio = clamp(ratio, RATIO_MIN, 1 - RATIO_MIN)})
		a := node(o["a"], nodes)
		if a < 0 do return -1
		b := node(o["b"], nodes)
		if b < 0 do return -1
		nodes[i].a, nodes[i].b = a, b
		return i
	}
	if node(o["tree"], &nodes) != 0 do return
	n := 0
	for x in nodes do if x.leaf do n += 1
	if n < 1 || n > PANES_MAX do return
	seen := make([]bool, n, context.temp_allocator)
	for x in nodes do if x.leaf {
		if x.pane >= n || seen[x.pane] do return
		seen[x.pane] = true
	}
	layout = {nodes = nodes[:], panes = n}
	if f, fok := o["focused"].(json.Integer); fok && f >= 0 && f < i64(n) do layout.focused = int(f)
	else {
		at := 0
		for !nodes[at].leaf do at = nodes[at].a
		layout.focused = nodes[at].pane
	}
	tp, _ := o["tab_pane"].(json.Array)
	for x, j in tp {
		if j >= ntabs do break
		if p, pok := x.(json.Integer); pok && p >= 0 && p < i64(n) do tab_pane[j] = int(p)
	}
	act, _ := o["active"].(json.Array)
	for x, k in act {
		if k >= n do break
		if j, jok := x.(json.Integer); jok && j >= 0 && j < i64(ntabs) && tab_pane[j] == k do pane_active[j] = true
	}
	return
}

// A saved pane from panes_parse (-1: not known) as Restore_Tab.pane / Restore_Session.pi_pane.
@(private = "file")
known :: proc(pane: int) -> Maybe(int) {return pane >= 0 ? pane : nil}

// The project with this cwd, listed if the scan did not find it: not as added by hand (the
// saved "added" says that) and not selected (the saved selection is restored after).
@(private = "file")
ensure_project :: proc(cwd: string) -> ^Project {
	for &p in state.projects do if p.cwd == cwd && p.machine == 0 do return &p
	want, _ := filepath.clean(cwd, context.temp_allocator)
	want = real_path(want)
	if c := chats_project(); c != nil && c.cwd == want do return nil
	if p := project_by_cwd(want); p != nil do return p
	if account_holding_why(want) != "" do return nil
	c := strings.clone(want)
	inject_at(&state.projects, 0, Project{id = new_id(), cwd = c, label = short_label(c), missing = !os.exists(c), repo = is_repo_root(c)})
	return &state.projects[0]
}

@(private = "file")
enum_of :: proc(obj: json.Object, key: string, names: [$E]string) -> (E, bool) {
	s, ok := obj[key].(json.String)
	if !ok do return {}, false
	for name, e in names do if name == s do return e, true
	return {}, false
}

@(private = "file")
num_of :: proc(obj: json.Object, key: string) -> (f32, bool) {
	#partial switch n in obj[key] {
	case json.Integer: return f32(n), true
	case json.Float:   return f32(n), true
	}
	return 0, false
}

// After the first layout (the pane has a size): focus the restored current
// tab, which starts its session. Skipped when `deckhand DIR` opens a new chat.
persist_after_layout :: proc(skip: bool) {
	if persist.launch != {} && !persist.laid_out {
		persist.laid_out = true
		log_f("Deckhand: first layout %.1f ms after launch\n", time.duration_milliseconds(time.tick_since(persist.launch)))
	}
	id := persist.focus_tab
	if id == 0 do return
	persist.focus_tab = 0
	if skip do return
	run_command(Focus_Tab{tab_id = id}, {kind = .Internal})
	if persist.launch != {} do log_f("Deckhand: restored session started %.1f ms after launch\n", time.duration_milliseconds(time.tick_since(persist.launch)))
}

// Machine no's open sessions were merged here (machine_mirror.odin): the session of it that was on
// screen when the workspace was saved comes back on screen, once, unless something else is shown
// by then. Only this Mac's view changes (nothing is sent to that machine).
persist_machine_merged :: proc(no: u64) {
	if persist.focus_machine == "" || !strings.has_prefix(persist.focus_machine, fmt.tprintf("m%d:", no)) do return
	want := persist.focus_machine
	persist.focus_machine = ""
	defer delete(want)
	if state.current_session != 0 do return
	for s in state.open_sessions do if s.machine == no && s.pi_session_id == want {
		run_command(Focus_Session{session = s.id}, {kind = .Internal})
		return
	}
}

// A dim line in a terminal before its child starts (restored shells).
term_note :: proc(t: ^Term, text: string) {
	msg := fmt.tprintf("\x1b[2m%s\x1b[0m\r\n", text)
	term_vt_write(t, transmute([]u8)msg)
}

// A Set_Bell's bell on/off for group g.
@(private = "file")
sb_group :: proc(c: Set_Bell, g: Bell_Group) -> Maybe(bool) {
	switch g {
	case .Finished: return c.finished
	case .Waiting:  return c.waiting
	case .Errors:   return c.errors
	case .Jobs:     return c.jobs
	}
	return nil
}

// Separate arrays keep standalone roots out of the project lookup and its
// restore budget. Both layouts index only the document tabs actually saved.
@(private = "file")
write_files_sessions :: proc(w: ^W, standalone := false) {
	mac := viewport_mac_files()
	n := 0
	begin :: proc(w: ^W, standalone: bool, n: int) {
		if n == 0 {
			if !standalone {
				strings.write_string(&w.b, ",\n")
				w.first = true
			}
			k(w, standalone ? "folder_sessions" : "files_sessions")
			strings.write_byte(&w.b, '[')
		} else do strings.write_string(&w.b, ",\n")
	}
	for &source in state.open_sessions {
		if source.agent != .Files || source.machine != 0 || files_ad_hoc(&source) != standalone do continue
		root := source.cwd
		if standalone {
			if list_index(mac.recent_folders[:], root) < 0 do continue
		} else {
			p := find_project(source.project_id)
			if p == nil do continue
			root = p.cwd
		}
		s := source
		s.tabs = make([dynamic]Tab, context.temp_allocator)
		for tab in source.tabs {
			if len(s.tabs) >= FILES_TABS_MAX do break
			#partial switch t in tab.kind {
			case Editor_Tab:   if t.view == .File && t.path != "" do append(&s.tabs, tab)
			case Markdown_Tab: if t.path != "" do append(&s.tabs, tab)
			}
		}
		if len(s.tabs) == 0 do continue
		begin(w, standalone, n)
		n += 1
		open_obj(w)
		ks(w, standalone ? "folder" : "project", root)
		write_session_tabs(w, &s)
		active := 0
		for tab, i in s.tabs do if tab.id == tree_active(&s.ide) do active = i
		ki(w, "active_tab", active)
		if len(s.ide.panes) > 1 do write_panes(w, &s, &s.ide, "ide_panes")
		if !standalone && (s.id == state.current_session || (state.current_session == 0 && s.id == state.shown_before)) do kb(w, "current", true)
		close_obj(w)
	}
	if standalone do for path in mac.missing_folders do if data, ok := persist.offline_files[path]; ok {
		begin(w, standalone, n)
		n += 1
		strings.write_string(&w.b, data)
	}
	if n > 0 do strings.write_byte(&w.b, ']')
}

@(private = "file")
read_file_tabs :: proc(o: json.Object, tabs: ^[dynamic]Restore_Tab, active := true) -> Restore_Layout {
	want, _ := o["active_tab"].(json.Integer)
	saved, _ := o["tabs"].(json.Array)
	layout, pane, shown := panes_parse(o["ide_panes"], min(len(saved), FILES_TABS_MAX))
	for tv, j in saved {
		if j >= FILES_TABS_MAX || len(tabs) >= FILES_TABS_MAX do break
		to, tok := tv.(json.Object)
		if !tok do continue
		kind, _ := to["kind"].(json.String)
		path, _ := to["path"].(json.String)
		if !strings.has_prefix(path, "/") || (kind != "editor" && kind != "markdown") do continue
		tab := Restore_Tab{kind = kind == "editor" ? .Editor : .Markdown, cwd = string(path), active = active && i64(j) == i64(want)}
		if active do tab.pane, tab.pane_active = known(pane[j]), shown[j]
		append(tabs, tab)
	}
	return layout
}

// Multiple folders promoted into one project share a single restored session.
@(private = "file")
read_files_sessions :: proc(root: json.Object, has_current: bool) {
	Group :: struct {project: ^Project, tabs: [dynamic]Restore_Tab, current: bool, layout: Restore_Layout}
	groups := make([dynamic]Group, context.temp_allocator)
	list, _ := root["files_sessions"].(json.Array)
	for v, i in list {
		if i >= FILES_SESSIONS_MAX do break
		o, ok := v.(json.Object)
		if !ok do continue
		pcwd, _ := o["project"].(json.String)
		if !strings.has_prefix(pcwd, "/") do continue
		p := project_by_cwd(string(pcwd))
		if p == nil do continue
		group: ^Group
		for &g in groups do if g.project == p do group = &g
		if group == nil {
			append(&groups, Group{project = p, tabs = make([dynamic]Restore_Tab, context.temp_allocator)})
			group = &groups[len(groups)-1]
		}
		current, _ := o["current"].(json.Boolean)
		active := len(group.tabs) == 0 || current
		if current do group.current = true
		layout := read_file_tabs(o, &group.tabs, active)
		if active do group.layout = layout
	}
	for g in groups {
		s := files_session_restore(g.project, g.tabs[:], g.layout)
		if s != nil && g.current && !has_current do persist.focus_tab = s.active_tab
	}
}

// Only roots admitted by workspace_path during recent-folder restore qualify.
// Keep a disconnected volume's bounded snapshot off the live session list;
// its documents must pass the same file checks when it comes back.
@(private = "file")
read_folder_sessions :: proc(fo: json.Object) {
	list, _ := fo["folder_sessions"].(json.Array)
	for v in list[:min(len(list), RECENT_FOLDERS_MAX)] {
		o, ok := v.(json.Object)
		if !ok do continue
		path, _ := o["folder"].(json.String)
		i := list_index(state.files.recent_folders[:], string(path))
		if i < 0 do continue
		root := state.files.recent_folders[i]
		if list_index(state.files.missing_folders[:], root) >= 0 {
			tabs, _ := o["tabs"].(json.Array)
			if len(tabs) > FILES_TABS_MAX || root in persist.offline_files do continue
			if data, err := json.marshal(o, {sort_maps_by_key = true}); err == nil do persist.offline_files[root] = string(data)
		} else do restore_folder_files(root, o)
	}
}

restore_offline_files :: proc(root, data: string) {
	v, err := jg.parse_string(data, .JSON, true, context.temp_allocator)
	if o, ok := v.(json.Object); err == nil && ok do restore_folder_files(root, o)
}

@(private = "file")
restore_folder_files :: proc(root: string, o: json.Object) {
	tabs := make([dynamic]Restore_Tab, context.temp_allocator)
	layout := read_file_tabs(o, &tabs)
	files_session_restore(&Project{cwd = root}, tabs[:], layout)
}
