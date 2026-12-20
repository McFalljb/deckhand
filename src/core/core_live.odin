package core

// What a window in another process shows of the core's runtime that is not State (a separate
// core, docs/plans/background-core.md §10.3 M4-C): the state stream's `live` section, as
// Tab_Live is for one tab. Filled by the core's tick only while a window is attached over
// core.sock (core_live_tick); zero in process, where the window reads the runtime itself.
// The window's helpers (update_view, harness_run_now, wt_cleanup_phase…) read it when
// replica_process is set.

import "base:runtime"
import "core:mem/virtual"
import "core:strings"

Core_Live :: struct {
	update:   Update_Live, // the update bar (ui_update.odin)
	harness:  Harness_Run_Live, // the setup sheet's install run (ui_harness.odin)
	cleanups: []Wt_Cleanup_Live, // the worktree switcher's clean ups in flight or failed
	watch:    []string, // pi's config folders the window's file watcher watches for hot reload (reload_watch_dirs)
	holder_restart: bool, // the palette offers Restart session holder (holder_restart_available)
	checklist: []Harness_Check_Live, // viewed from another machine (a hub) or a browser (web access): this machine's coding agents checklist, which its row shows (M6-E)
	machine:   string, // this machine's name (machine_here_name): the sidebar's and the Jobs tab's header over its own rows
	holder_lost: Holder_Lost_Live, // the session holder is lost: the window's bar and its Restart session holder (holder_recover.odin)
	web:       Web_Live, // Settings › Machines › Web access: the listener and the paired browsers (web.odin)
	agy:       Agy_Install_Live, // Settings › Harnesses & Accounts: Install agy…'s run (agy_install.odin)
}

// One row of the checklist, as another machine's Deckhand shows it (read-only, Copy).
Harness_Check_Live :: struct {
	id:      string, // HARNESS_MANIFEST's
	state:   Harness_Item_State,
	version: string, // what it found ("" = not known) (#135)
	command: string, // what installs or updates it ("" = nothing to do)
}

Update_Live :: struct {
	current:   string, // the running version ("" = a development build)
	phase:     Update_Phase,
	release:   Release, // the latest release seen
	offered:   bool,
	dismissed: bool,
	message:   string,
	checks_off: bool,
	cannot:    string, // update_cannot_install(): why Update cannot go ahead ("" = it can)
	can_install: bool, // ...leaving the release aside (get_state's update.can_install)
	skipped:   string,
	last_ok:   i64, // the last good check (unix seconds)
	effects:   string, // update_restart_effects when it matters (the Ready bar's words; "" = none)
}

Harness_Run_Live :: struct {
	term_id: u64, // its terminal (streamed like a tab's: term.attach by this id)
	item:    string,
	action:  Harness_Action,
	command: string,
	status:  Harness_Run_Status,
	exit:    Exit_Info,
}

Wt_Cleanup_Live :: struct {
	path:  string,
	phase: string, // wt_cleanup_phase ("" = none running)
	error: string, // wt_cleanup_error
}

@(private = "file")
live_arena: virtual.Arena // what state.live points into (the core's; a replica's is the replica's)

// The update bar's facts, from the core's own update state (in a core, or in process).
update_live_now :: proc(allocator := context.temp_allocator) -> Update_Live {
	s :: proc(x: string, a: runtime.Allocator) -> string {return strings.clone(x, a)}
	u := Update_Live {
		current = s(upd.current, allocator), phase = upd.phase, offered = upd.offered, dismissed = upd.dismissed,
		message = s(upd.message, allocator), checks_off = upd.checks_off, cannot = s(update_cannot_install(), allocator),
		can_install = update_cannot_install(release = false) == "", skipped = s(upd.skipped, allocator), last_ok = upd.last_ok,
	}
	u.release = upd.release
	u.release.version, u.release.tag, u.release.notes_url = s(upd.release.version, allocator), s(upd.release.tag, allocator), s(upd.release.notes_url, allocator)
	if upd.phase == .Ready {
		keeps := holder_keeps_sessions()
		if quit_would_stop(keeps) || jobs_any_running() || keeps do u.effects = s(update_restart_effects(keeps), allocator)
	}
	return u
}

// What the window reads of the update: the core's (a replica's live section) or this process's.
update_view :: proc() -> Update_Live {
	if replica_process do return state.live.update
	return update_live_now()
}

// The setup sheet's install run: the core's (a replica's live section) or this process's.
harness_run_now :: proc() -> Harness_Run_Live {
	if replica_process do return state.live.harness
	r := harness_run
	return {term_id = r.term_id, item = r.item, action = r.action, command = r.command, status = r.status, exit = r.exit}
}

// Each tick, while a window is attached (over core.sock or in process): state.live again, if it changed (made
// in the temp allocator to compare, then again in an arena of its own).
core_live_tick :: proc() {
	// any window's link: in process too, the window's replica is what its Lua UI reads
	if !window_attached() do return
	// a hub (another machine's core) shows this machine's checklist on its row: looked at once per
	// hub link, and again when the login shell's answer about pi comes. A window over core.sock
	// shows the core's rows (its control plane) on Settings and the setup sheet: looked at each time
	// it opens one or asks again (ui_control_plane_note), as its own bridge did in process
	rows := window_link_window_apart() && (state.focus_widget == "setup" || ui_focus_widget(state.focus_widget) == "settings")
	if window_link_hub() || window_link_web() || rows { // a browser shows it too: which coding agents are installed here
		if !live_hub_checked {
			live_hub_checked = true
			harness_checklist_refresh(bump = false, passive = rows)
		}
		harness_checklist_tick(passive = rows)
	} else do live_hub_checked = false
	l := live_make(context.temp_allocator)
	if live_same(&l, &state.live) do return
	fresh: virtual.Arena
	if virtual.arena_init_growing(&fresh) != nil do return
	virtual.arena_destroy(&live_arena)
	live_arena = fresh
	state.live = live_make(virtual.arena_allocator(&live_arena))
	ui_control_plane_input_moved({.Harnesses}) // the checklist its harness rows show
	window_state_changed()
}

live_hub_checked: bool // the harness rows were looked at for this link, or for this Settings or setup sheet

// Unified watch-dir source for both in-process mode and separate-core mode (state.live.watch).
core_watch_dirs :: proc() -> []string {
	return reload_watch_dirs()
}

// Single core entry point for FSEvents batches from either in-process editor_watch
// or separate-core Fs_Changed commands. Keeps reload, fs_model, library_store, and
// discovery invalidation identical across both modes without drift.
core_note_fs_events :: proc(paths: []string, flags: []u32) {
	if len(paths) == 0 do return
	lib_paths := make([dynamic]string, 0, len(paths), context.temp_allocator)
	for p, i in paths {
		fl := i < len(flags) ? flags[i] : 0
		if fl & FSE_WATCH_INSTALLED != 0 do continue
		reload_fs_event(p)
		fs_model_changed(p, fl)
		append(&lib_paths, p)
	}
	if len(lib_paths) > 0 {
		library_store_note_fs_changed(lib_paths[:])
	}
	discovery_note_fs_changed(paths, flags)
}

@(private = "file")
live_make :: proc(a: runtime.Allocator) -> Core_Live {
	l: Core_Live
	l.update = update_live_now(a)
	if harness_run.status != .None {
		l.harness = {term_id = harness_run.term_id, item = strings.clone(harness_run.item, a), action = harness_run.action, command = strings.clone(harness_run.command, a), status = harness_run.status, exit = harness_run.exit}
	}
	l.cleanups = wt_cleanups_live(a)
	dirs := core_watch_dirs()
	l.watch = make([]string, len(dirs), a)
	for d, i in dirs do l.watch[i] = strings.clone(d, a)
	l.holder_restart = holder_restart_available()
	l.holder_lost = holder_lost_now()
	l.machine = strings.clone(machine_here_name(), a)
	l.web = web_live(a)
	l.agy = agy_install_live(a)
	if window_link_hub() || window_link_web() {
		l.checklist = make([]Harness_Check_Live, len(harness_items), a)
		for it, i in harness_items do l.checklist[i] = {id = strings.clone(HARNESS_MANIFEST[it.row].id, a), state = it.state, version = strings.clone(it.version, a), command = strings.clone(it.command, a)}
	}
	return l
}

@(private = "file")
live_same :: proc(a, b: ^Core_Live) -> bool {
	x, y := strings.builder_make(context.temp_allocator), strings.builder_make(context.temp_allocator)
	wire_write(&x, a, type_info_of(Core_Live))
	wire_write(&y, b, type_info_of(Core_Live))
	return strings.to_string(x) == strings.to_string(y)
}
