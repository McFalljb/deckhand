package main

// The live Window UI Bridge (docs/programmable-ide/W01-ARCHITECTURE.md §4.1 "Window-local
// trusted VM", §5; Release-Plan W05/W06): the window's own uilua.Host composing the Lua package
// (the bundled ui/, the user's <data_dir>/ui overrides and one-file components, approved mods'
// ui/ files) over deck.view selectors projected from the window's State (core.ui_view_json), and
// its committed tree laid out natively by ui_tree.odin into the Surface & Layer Registry.
//
// A frame: ui_bridge_sync_views (selectors whose JSON changed go to the host; host_update
// recomposes only the units that read them), ui_bridge_frame (surface_registry_begin, Clay
// BeginLayout, ui_tree_frame_begin, ui_tree_build, the caller's own overlays, EndLayout,
// ui_tree_commit, surface_registry_check). The tree the frame laid out (shown, a clone of the
// host's committed one) is the one input is routed against until the next frame builds: a
// recompose between frames never leaves the hand's item indices pointing into another tree.
//
// Input (ui_bridge_pointer / _key / _text) goes to ui_tree first; the activations it makes are
// queued (copied: the event's strings are the tree's) and run by ui_bridge_dispatch after it
// returns, never inside the walk:
//   .Command  a bundled provider's .Core action: the user's own command (cfg.run, client_call);
//   .Event    any other: uilua.host_event (an intent in its component's VM, or a "deck.actions.
//             dispatch" effect); effects then run by the provider's trust (never elevated: the
//             rest is refused and counted, with a diagnostic):
//               bundled  the user's command;
//               user     (the user's own <data_dir>/ui files on this Mac) the user's command only
//                        when anyone may send it (never User_Here, User or internal ones), it asks
//                        no confirmation and is not long running;
//               mod      never the user's command: a mod acts as itself (mod_caller.odin). Its
//                        dispatch only ever raises mod.action{mod_id, action_id} (no args), while
//                        the mod runs approved and the id is well formed (core.mod_id_ok); the mod
//                        host acts on the event under the mod's own token and approved caps. An id
//                        naming a core command (send_text...) runs nothing as the user; a mod not
//                        running approved (revoked, held, drifted) is refused;
//             other effects (except local job validation) belong to the mod host and are refused here;
//   .Host     the host's own: the recovery notice's reload, safe mode on and off.
//
// Reload is resilient (uilua.host_load): a user or mod file that does not load, render or validate
// is left out (its diagnostic names the file and line; the bundled component stands in) and the
// rest loads; each trial is transactional, so a package that still fails keeps the last good tree;
// with no good generation at all the pre-Lua recovery tree shows (a Recovery native and the focused
// terminal). The user's conflict-chooser pins (deck.ui.choose) are saved to <data_dir>/ui/
// winners.json (atomic, 0600) whenever they change and loaded before the first load; the
// headless host serving web and phone gets the same pins (core/ui_supervisor.odin).
//
// The window's native actions (a bundled provider's kind "native" dispatch only): ui_edit_copy
// copies the stock component to <data_dir>/ui/overrides (uilua.host_user_copy, never over an
// existing file) and opens it (open_file), ui_reload reads the package again, ui_safe_mode_off
// lets user and mod code load again and reloads. Any other id naming a window action (ACTIONS:
// Settings' "Open…" rows, the palette's window actions) runs it as the user's click (action_run);
// an unknown id, or any native dispatch from a user or mod provider, is refused.
// ui_bridge_watch reads the package again every UI_BRIDGE_WATCH and reloads when its hash moved.
// The mods' files come from cfg.mods_of at every read (live: core.mods_running_ui, the approved
// bytes of each mod that runs and whose folder, ui/ included, is still exactly what the user
// approved): a mod approved since loads, one revoked, held, disabled or drifted is dropped.
//
// The live window always lays out through it (ui_bridge_live, started at the end of init).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core:path/filepath"
import "core"
import jg "jsonguard"
import lua "lua_sandbox"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import sgl "../vendor/sokol-odin/sokol/gl"
import "uiir"
import "uilua"

UI_BRIDGE_WATCH :: 500 * time.Millisecond
UI_BRIDGE_PENDING_MAX :: 64 // activations queued by one input event at most

// Host-route action ids (UI_Tree_Route.Host).
UI_BRIDGE_RECOVER :: "deckhand.ui.recover"
UI_BRIDGE_SAFE_ON :: "deckhand.ui.safe_mode_on"
UI_BRIDGE_SAFE_OFF :: "deckhand.ui.safe_mode_off"

// A running mod's UI (temp, from cfg.mods_of): its id, approved caps and approved ui/ files.
UI_Bridge_Mod :: struct {
	id:    string,
	caps:  core.Mod_Caps,
	files: [][2]string, // {path under ui/, source}
}

UI_Bridge_Config :: struct {
	ui_dir:   string, // the bundled ui/ folder ("": none: the recovery tree)
	data_dir: string, // the user's data dir: <data_dir>/ui overrides and components ("": none)
	// the running mods' UIs now (temp; nil: none): called at every package read (the core's
	// mod policy decides; live: ui_bridge_live_mods)
	mods_of:  proc() -> []UI_Bridge_Mod,
	profile:  u8, // uilua.PROFILE_DESKTOP or PROFILE_COMPACT
	platform: string, // "macos" (default), "linux", "web"
	// runs the user's command (nil: client_call, the window's own path to the core)
	run:      proc(cmd: core.Command) -> core.Result,
}

UI_Bridge_Counters :: struct {
	commands, events, host_actions, effects_run, effects_refused, refused: int,
	reloads, reload_failures, pkg_reads, view_pushes, views_projected, frames, wrap_retries, check_failures: int,
}

@(private = "file")
UI_Bridge_Sync_Ctx :: struct {
	s:     ^core.State,
	scope: core.Ui_View_Scope,
	cp:    ^core.Ui_Control_Plane,
}

// An activation, its strings copied (heap: an activation queued during a frame, a field's Change
// when it left the focus order, outlives the frame's free_all; freed when it runs or the bridge goes).
UI_Bridge_Event :: struct {
	gen:       u64,
	node:      uiir.Node_Id,
	event:     uiir.Event_Kind,
	action_id: string,
	kind:      UI_Tree_Action_Kind,
	args:      string, // the action's preset args (JSON object or "")
	value:     string,
	provider:  string,
	trust:     uiir.Trust,
	route:     UI_Tree_Route,
}

UI_Host_Bridge :: struct {
	host:        uilua.Host,
	tree_state:  UI_Tree_State,
	shown:       uiir.Tree, // the tree the last frame laid out (input is routed against it)
	has_shown:   bool,
	shown_gen:   u64,
	intent_gen:  u64, // latest generation reached from shown by local intents alone
	shown_rec:   bool,
	views:       core.Ui_View_Cache,
	view_hashes: map[string]u64, // selector -> the hash the host has
	stale_views: [len(core.UI_VIEW_SELECTORS)]bool, // unmounted selectors deferred until read
	sync_ctx:    ^UI_Bridge_Sync_Ctx, // non-nil only during ui_bridge_sync_views -> host_update
	cfg:         UI_Bridge_Config, // strings owned
	pkg_hash:    [32]u8,
	pkg_stamp:   u64,
	watch_at:    time.Tick,
	reload_want: bool,
	pending:     [dynamic]UI_Bridge_Event,
	list_key: bool, // J/K moved focus: consume its following CHAR, even if focus moved into a field
	save_after_change: uiir.Node_Id, // modal button waiting for the last field Change to render
	mod_caps:    map[string]core.Mod_Caps, // the running mods' approved caps (keys owned), as of the last package read
	synced:      u64, // the State.version the views were last projected from (0: never)
	synced_cp, synced_ledger, synced_editor, synced_syntax, synced_files_gen: u64,
	synced_centre: core.Pane_Centre,
	synced_width: string,
	synced_short: bool,
	synced_focus: string, // heap: state.focus_widget when synced (a focus moves without State.version)
	files_at: time.Tick,
	changes_menu_session: u64,
	changes_menu_count: Maybe(int),
	synced_window: u64, // ui_bridge_window_gen then
	synced_machines: u64, // replica generation while mirroring other machines
	palette_open: bool,
	inbox_args: [3]string, // the reviewed card's bundled actions when the palette opened
	setup_serial: u64, // first result number reserved for this opening
	chat_timer: core.Chat_Search_Timer,
	filter_timer: core.Files_Filter_Timer,
	chat_async: Client_Async,
	tail: struct {async: Client_Async, id, log: string, next: i64, at: time.Tick, seq: u64}, // the Services log drawer (ui_bridge_tail_tick)
	chat_request: u64,
	chat_sock: rawptr,
	job_detail: string, // selected note, redacted for display; never a source for Save
	job_detail_stamp: u64,
	job_validate: uiir.Node_Id, // last field edited; validation waits for a pause
	job_validate_at: time.Tick,
	job_validate_delay: time.Duration,
	checking_harnesses: bool, // refresh on opening Setup or Settings, not every frame
	search: core.Ui_Search,
	quick: core.Quick_Open,
	library: core.Ui_Library,
	quick_query: string, // the latest requested query, owned
	explorer_page: int,
	explorer_key:  u64,
	explorer_undo: core.Files_Undo_Stack,
	copies: UI_Bridge_Copies,
	result_json: string, // last bundled query only, owned by this window
	result_seq: u64,
	pair_until: i64,
	pair_seen: bool,
	query_request: u64,
	query_type: string, // static command id
	query_sock: rawptr,
	last_check:  string, // the last surface_registry_check failure (owned; "" none)
	winners:     string, // the pins as last saved or loaded (owned; host_winners_json's)
	counters:    UI_Bridge_Counters,
}

// The live window's bridge (nil before init started it and after cleanup).
ui_bridge_live: ^UI_Host_Bridge

ui_bridge_init :: proc(b: ^UI_Host_Bridge, cfg: UI_Bridge_Config) -> bool {
	b^ = {}
	uilua.host_init(&b.host)
	b.cfg = cfg
	b.cfg.ui_dir = strings.clone(cfg.ui_dir)
	b.cfg.data_dir = strings.clone(cfg.data_dir)
	b.cfg.platform = strings.clone(cfg.platform != "" ? cfg.platform : "macos")
	delete(b.host.platform)
	b.host.platform = strings.clone(b.cfg.platform)
	b.host.local_window = b.cfg.platform == "macos"
	b.host.light = core.theme_is_light()
	// the profile the window shows, only it composed
	for &p in b.host.profiles do p.active = false
	b.host.profiles[cfg.profile].active = true
	ui_tree_state_init(&b.tree_state)
	b.tree_state.on_event = ui_bridge_on_event
	b.tree_state.user = b
	b.view_hashes = make(map[string]u64)
	b.pending = make([dynamic]UI_Bridge_Event)
	b.mod_caps = make(map[string]core.Mod_Caps)
	uilua.host_set_paths(&b.host, b.cfg.ui_dir, b.cfg.data_dir, b.cfg.data_dir != "" ? fmt.tprintf("%s/mods", strings.trim_right(b.cfg.data_dir, "/")) : "")
	ui_bridge_winners_load(b)
	ok := ui_bridge_reload(b)
	b.watch_at = time.tick_now()
	return ok
}

ui_bridge_destroy :: proc(b: ^UI_Host_Bridge) {
	if b == ui_bridge_live do core.ui_window_view_free()
	ui_tree_state_destroy(&b.tree_state)
	if b.has_shown do uiir.tree_destroy(&b.shown)
	uilua.host_destroy(&b.host)
	core.ui_view_cache_free(&b.views)
	for k in b.view_hashes do delete(k)
	delete(b.view_hashes)
	for &ev in b.pending do ui_bridge_event_free(&ev, b.pending.allocator)
	core.chat_search_delay(&b.chat_timer)
	core.files_filter_delay(&b.filter_timer)
	client_async_drop(&b.chat_async)
	client_async_drop(&b.tail.async)
	delete(b.tail.id)
	delete(b.tail.log)
	core.ui_library_free(&b.library)
	delete(b.job_detail, b.pending.allocator)
	delete(b.quick_query, b.pending.allocator)
	delete(b.pending)
	for k in b.mod_caps do delete(k)
	delete(b.mod_caps)
	delete(b.cfg.ui_dir)
	delete(b.cfg.data_dir)
	delete(b.cfg.platform)
	delete(b.last_check)
	delete(b.winners)
	core.ui_search_free(&b.search)
	core.quick_open_clear(&b.quick)
	ui_bridge_copies_clear(&b.copies)
	core.files_undo_clear(&b.explorer_undo, "")
	delete(b.explorer_undo.ops)
	delete(b.result_json)
	delete(b.synced_focus, runtime.heap_allocator())
	for args in b.inbox_args do delete(args)
	b^ = {}
}

// <data_dir>/ui/winners.json ("": no data dir).
ui_bridge_winners_path :: proc(b: ^UI_Host_Bridge) -> string {
	if b.cfg.data_dir == "" do return ""
	return fmt.tprintf("%s/ui/winners.json", strings.trim_right(b.cfg.data_dir, "/"))
}

// The saved pins into the host (before a load: resolution follows them, never load order). A file
// that is not a map of strings loads nothing (and is left for the user as it is); a link, a FIFO
// or a file over the limit is refused before it is read (core.ui_host_read_file, as the headless
// host's supervisor reads it).
@(private = "file")
ui_bridge_winners_load :: proc(b: ^UI_Host_Bridge) {
	path := ui_bridge_winners_path(b)
	if path == "" do return
	data, err := core.ui_host_read_file(path, uilua.PACKAGE_FILE_MAX)
	if err != "" do return
	if uilua.host_winners_load(&b.host, data) {
		delete(b.winners)
		b.winners = uilua.host_winners_json(&b.host)
	}
}

// The pins saved when they moved since the last save or load (atomic, 0600: core.write_atomic).
// True: written.
ui_bridge_winners_save :: proc(b: ^UI_Host_Bridge) -> bool {
	path := ui_bridge_winners_path(b)
	if path == "" do return false
	now := uilua.host_winners_json(&b.host, context.temp_allocator)
	if now == b.winners || (b.winners == "" && now == "{}") do return false
	if err := core.write_atomic(path, now); err != "" {
		uilua.host_diag(&b.host.diags, uilua.BUNDLED_PROVIDER, "", "", 0, uilua.DIAG_WARN, fmt.tprintf("the UI choices were not saved: %s", err))
		return false
	}
	delete(b.winners)
	b.winners = strings.clone(now)
	return true
}

// The package as it is on disk now (the caller's: package_destroy): the bundled ui/, then the
// user's files and the approved mods' (each one that does not read is left out with a
// diagnostic: the rest still loads). A bundled package that does not read is an empty package:
// host_reload refuses it and the recovery tree shows.
ui_bridge_package :: proc(b: ^UI_Host_Bridge) -> (pkg: uilua.Package) {
	pkg, _ = ui_bridge_package_read(b, nil, false)
	return
}

@(private = "file")
ui_bridge_package_read :: proc(b: ^UI_Host_Bridge, mods_in: []UI_Bridge_Mod, has_mods: bool) -> (pkg: uilua.Package, read_err: bool) {
	if b.cfg.ui_dir == "" {
		uilua.host_diag(&b.host.diags, uilua.BUNDLED_PROVIDER, "", "", 0, uilua.DIAG_ERROR, "no bundled ui/ folder")
		return {}, true
	}
	if err := uilua.package_read_bundled(&pkg, b.cfg.ui_dir); err != "" {
		uilua.host_diag(&b.host.diags, uilua.BUNDLED_PROVIDER, "", "", 0, uilua.DIAG_ERROR, fmt.tprintf("the bundled package does not read: %s", err))
		uilua.package_destroy(&pkg)
		return {}, true
	}
	extra :: proc(b: ^UI_Host_Bridge, pkg: ^uilua.Package, what: string, read: proc(p: ^uilua.Package, a, b: string) -> string, x, y: string) -> bool {
		cand := uilua.package_clone(pkg)
		if err := read(&cand, x, y); err != "" {
			uilua.host_diag(&b.host.diags, what, "", "", 0, uilua.DIAG_ERROR, fmt.tprintf("%s: left out: %s", what, err))
			uilua.package_destroy(&cand)
			return false
		}
		uilua.package_destroy(pkg)
		pkg^ = cand
		return true
	}
	if b.cfg.data_dir != "" {
		if !extra(b, &pkg, uilua.USER_PROVIDER, proc(p: ^uilua.Package, dir, _: string) -> string {return uilua.package_read_user(p, dir)}, b.cfg.data_dir, "") {
			read_err = true
		}
	}
	// the running mods now: their approved files, their approved caps for their dispatches
	for k in b.mod_caps do delete(k)
	clear(&b.mod_caps)
	mods := mods_in
	if !has_mods && b.cfg.mods_of != nil do mods = b.cfg.mods_of()
	for m in mods {
		if m.id in b.mod_caps do continue
		b.mod_caps[strings.clone(m.id)] = m.caps
		cand := uilua.package_clone(&pkg)
		if err := uilua.package_add_mod(&cand, m.id, m.files); err != "" {
			uilua.host_diag(&b.host.diags, m.id, "", "", 0, uilua.DIAG_ERROR, fmt.tprintf("%s: left out: %s", m.id, err))
			uilua.package_destroy(&cand)
			read_err = true
			continue
		}
		uilua.package_destroy(&pkg)
		pkg = cand
	}
	return
}

// Loads the package again (resilient: uilua.host_load). True: a new generation committed.
ui_bridge_reload :: proc(b: ^UI_Host_Bridge) -> bool {
	mods := b.cfg.mods_of != nil ? b.cfg.mods_of() : nil
	stamp := ui_bridge_pkg_stamp(b, mods)
	b.counters.pkg_reads += 1
	pkg, read_err := ui_bridge_package_read(b, mods, true)
	defer uilua.package_destroy(&pkg)
	b.pkg_stamp = read_err ? 0 : stamp
	return ui_bridge_reload_pkg(b, &pkg)
}

// Stat-only stamp of the package's files and running mods: avoids reading and SHA-256
// hashing every Lua file on the frame thread when nothing on disk changed.
@(private = "file")
ui_bridge_pkg_stamp :: proc(b: ^UI_Host_Bridge, mods: []UI_Bridge_Mod) -> u64 {
	h := core.ui_package_dir_stamp(b.cfg.ui_dir, b.cfg.data_dir)
	mix :: proc(h: ^u64, v: u64) {h^ = (h^ ~ v) * 0x100000001b3}
	if len(mods) > 0 {
		mix(&h, u64(len(mods)))
		for m in mods {
			mix(&h, core.ui_view_hash(m.id))
			mix(&h, u64(transmute(u16)m.caps))
			mix(&h, u64(len(m.files)))
			for f in m.files {
				mix(&h, core.ui_view_hash(f[0]))
				mix(&h, core.ui_view_hash(f[1]))
			}
		}
	}
	return h
}

@(private = "file")
ui_bridge_reload_pkg :: proc(b: ^UI_Host_Bridge, pkg: ^uilua.Package) -> bool {
	b.pkg_hash = pkg.hash
	b.reload_want = false
	b.counters.reloads += 1
	ok := uilua.host_load(&b.host, pkg) // a broken user or mod file left out, the rest loads
	if !ok {
		b.counters.reload_failures += 1
		// nothing loaded ever: the pre-Lua recovery tree (host_reload committed it for the
		// profiles active; make sure the window's has one)
		if b.host.cur == nil && !b.host.profiles[b.cfg.profile].has do uilua.host_recovery_commit(&b.host)
	}
	return ok
}

// A reload at the next ui_bridge_watch (a file saved, the user's Reload).
ui_bridge_request_reload :: proc(b: ^UI_Host_Bridge) {b.reload_want = true}

// Every UI_BRIDGE_WATCH (or at once when asked): stat-only stamp first; the package is read
// and hashed only when the stamp moved (or reload_want is set). True: it reloaded.
ui_bridge_watch :: proc(b: ^UI_Host_Bridge, now := time.Tick{}) -> bool {
	now := now
	if now == {} do now = time.tick_now()
	if !b.reload_want && time.tick_diff(b.watch_at, now) < UI_BRIDGE_WATCH do return false
	b.watch_at = now
	mods := b.cfg.mods_of != nil ? b.cfg.mods_of() : nil
	stamp := ui_bridge_pkg_stamp(b, mods)
	if !b.reload_want && stamp == b.pkg_stamp {
		// Keep mod_caps in sync with the running approved mods even without re-reading files.
		if b.cfg.mods_of != nil {
			for k in b.mod_caps do delete(k)
			clear(&b.mod_caps)
			for m in mods {
				if m.id not_in b.mod_caps do b.mod_caps[strings.clone(m.id)] = m.caps
			}
		}
		return false
	}
	b.counters.pkg_reads += 1
	pkg, read_err := ui_bridge_package_read(b, mods, true)
	defer uilua.package_destroy(&pkg)
	if !read_err do b.pkg_stamp = stamp
	if !b.reload_want && pkg.hash == b.pkg_hash do return false
	ui_bridge_reload_pkg(b, &pkg)
	return true
}

@(private = "file")
ui_bridge_any_stale_used :: proc(b: ^UI_Host_Bridge) -> bool {
	for sel, idx in core.UI_VIEW_SELECTORS {
		if b.stale_views[idx] && uilua.host_selector_used(&b.host, sel) do return true
	}
	return false
}

job_form_validation_due :: proc(b: ^UI_Host_Bridge) -> bool {
	return b != nil && b.job_validate != 0 && time.tick_since(b.job_validate_at) >= b.job_validate_delay
}

// The selectors whose JSON changed since the host had them, pushed (core.ui_view_json over s,
// paths included: this is the window's own view), then host_update. True: the window's profile
// has a new tree.
ui_bridge_sync_views :: proc(b: ^UI_Host_Bridge, s: ^core.State, cp: ^core.Ui_Control_Plane = nil, timed := false) -> bool {
	if job_form_validation_due(b) {
		node := b.job_validate
		b.job_validate = 0
		uilua.host_effects_clear(&b.host)
		if uilua.host_window_intent(&b.host, node, "validate") do ui_bridge_effects(b, "deckhand", .Bundled, node)
	}
	if b.pair_until > 0 && s.live.web.pairing == b.pair_until do b.pair_seen = true
	if b.pair_until > 0 && (time.to_unix_seconds(time.now()) >= b.pair_until || (b.pair_seen && s.live.web.pairing != b.pair_until)) {
		delete(b.result_json)
		b.result_json, b.pair_until = "", 0
		ui_bridge_window_gen += 1
	}
	if s.focus_widget != "setup" {
		b.setup_serial = 0
	} else if b.setup_serial == 0 {
		b.result_seq += 1
		b.setup_serial = b.result_seq
	}
	checking := b.cfg.platform == "macos" && (s.focus_widget == "setup" || core.ui_focus_widget(s.focus_widget) == "settings")
	if checking {
		before := core.settings_gen
		if !b.checking_harnesses || len(core.harness_items) == 0 do core.harness_checklist_refresh(passive = true)
		else do core.harness_checklist_tick(passive = true)
		if before != core.settings_gen do ui_bridge_window_gen += 1 // the login shell answered without a command
	}
	b.checking_harnesses = checking
	// A picker result is window-local. Advancing the replica's version here can
	// make the next core change (e.g. opening a folder) look unchanged.
	if core.ui_library_poll(&b.library) do ui_bridge_window_gen += 1
	// nothing changed since (a frame with no command): no projection at all, unless a local
	// intent or viewport class change mounted a component whose selector was deferred while unmounted.
	any_stale_used := ui_bridge_any_stale_used(b)
	unchanged := !any_stale_used && cp == nil && b.synced != 0 && b.synced == s.version && b.synced_window == ui_bridge_window_gen && b.synced_centre == core.pane_centre && b.synced_width == b.host.width_class && b.synced_short == b.host.short && b.synced_focus == s.focus_widget
	// Link drops and mirrored tabs change the replica without a local command (State.version).
	machines := client.machines_gen
	unchanged = unchanged && b.synced_machines == machines
	// Refining the palette's file matches invalidates only the private window selector,
	// not every action's enablement and the entire desk on every slice.
	quick_changed := false
	if (b.quick_query != "" || b.quick.query != "") && (!unchanged || !b.quick.done || b.quick_query != b.quick.query) {
		context.allocator = b.pending.allocator
		if core.ui_focus_widget(s.focus_widget) != "palette" {
			delete(b.quick_query)
			b.quick_query = ""
		}
		root := core.uv_files_root(s)
		quick_changed = core.quick_open_step(&b.quick, root, b.quick_query)
		if b.quick.query != "" && !b.quick.done && !core.fs_list_loading(root) do app.redraw = true
	}
	push_view :: proc(b: ^UI_Host_Bridge, sel, source: string, source_hash: u64) {
		text, hash := source, source_hash
		canonical := true
		when core.TEST_HOOKS {
			if fixture, ok := scene_views[sel]; ok && b == ui_bridge_live {
				text, hash, canonical = fixture, core.ui_view_hash(fixture), false
			}
		}
		if old, has := b.view_hashes[sel]; has && old == hash do return
		if !uilua.host_set_view(&b.host, sel, text, canonical = canonical) do return
		if sel in b.view_hashes do b.view_hashes[sel] = hash
		else do b.view_hashes[strings.clone(sel)] = hash
		b.counters.view_pushes += 1
	}
	quick_updated := false
	if quick_changed && unchanged {
		win := ui_bridge_window_json(s, b.result_json, &b.quick, b.setup_serial, b.job_detail)
		push_view(b, "window", win, core.ui_view_hash(win))
		quick_updated = uilua.host_update(&b.host)[b.cfg.profile]
		if !ui_bridge_any_stale_used(b) do return quick_updated
		unchanged = false
	}
	cp := cp
	local: core.Ui_Control_Plane
	files_only := false
	if b == ui_bridge_live && cp == nil && client.attached && s == state {
		core.frame_io_scope("the window's frame") // never the disk (#635; core/frame_io.odin)
		filter_changed := false
		if s.layout.left_tab == .Files && (s.files.filter != "" || core.files_ui.filter.query != "") {
			root := core.uv_files_root(s)
			filter_changed = core.files_filter_step(&core.files_ui, root, s.files.filter)
			if core.files_ui.filter.query != "" && !core.files_ui.filter.done && !core.fs_list_loading(root) do app.redraw = true
		}
		ed, sx: u64
		e := active_editor()
		if e != nil do ed, sx = e.gen, e.sx.gen
		// The window's git caches are asynchronous and do not bump the core's State.
		cp_same := b.synced_cp == core.ui_control_plane_rev && b.synced_ledger == core.ledger_generation() && !core.ui_cp_snapshot_due()
		if unchanged && cp_same && !filter_changed &&
		   b.synced_editor == ed && b.synced_syntax == sx && b.synced_files_gen == core.files_cache_gen && time.tick_since(b.files_at) < UI_BRIDGE_WATCH {return false}
		files_only = unchanged && cp_same
		b.synced_cp, b.synced_ledger = core.ui_control_plane_rev, core.ledger_generation()
		b.synced_editor, b.synced_syntax, b.synced_files_gen, b.files_at = ed, sx, core.files_cache_gen, time.tick_now()
		if files_only {
			core.fsnap_scope() // as ui_window_view's: the gather's part, from the snapshot (core/fsnap.odin)
			core.frame_io_part("worktrees, changes")
			root := core.uv_files_root(s)
			if root != "" do local.worktrees = core.wt_repo_for(root)
			if t := core.active_tab(); t != nil do if changes, ok := t.kind.(core.Changes_Tab); ok {
				local.changes = core.changes_repo(changes.root)
				core.changes_ask(local.changes)
			}
		} else {
			started := desk_stamp()
			local = core.ui_window_view()
			desk_measure(.ControlPlane, started)
			core.ui_library_request(&b.library, s, &local, false)
		}
		if local.changes != nil {
			if t := core.active_tab(); t != nil do local.changes_view = core.changes_view(t.id)
		}
		// The menu targets the session checkout even when a different worktree's tab is active.
		if b.changes_menu_session != 0 && b.changes_menu_session == s.current_session {
			if b.changes_menu_count == nil {
				if cs := core.cur(); cs != nil {
					root := core.wt_where(cs.cwd).top
					for r in core.changes_repos do if r.root == root && r.loaded && !r.loading && !r.stale {
						if r.err == "" do b.changes_menu_count = core.changes_count(r)
						else do b.changes_menu_session = 0
					}
				}
			}
			local.changes_count = b.changes_menu_count
		}
		root := core.uv_files_root(s)
		if len(b.explorer_undo.ops) > 0 && b.explorer_undo.root != root do core.files_undo_clear(&b.explorer_undo, "")
		if b.search.root == root do local.search = b.search.hits[:]
		if s.layout.left_tab == .Files && b.cfg.platform == "macos" {
			key := core.ui_view_hash(fmt.tprintf("%s\x00%s\x00%v", root, s.files.filter, s.files.hide_ignored))
			if b.explorer_key != key do b.explorer_key, b.explorer_page = key, 0
			local.explorer, local.explorer_page = true, b.explorer_page
		}
		syms := editor_symbols(e)
		local.outline = make([]core.Ui_Outline_Symbol, len(syms), context.temp_allocator)
		for x, i in syms do local.outline[i] = {x.name, SYMBOL_KIND_LABELS[x.kind], x.line, x.end_line, x.depth}
		cp = &local
	} else if unchanged do return false
	b.synced = s.version
	if b.synced_focus != s.focus_widget {
		delete(b.synced_focus, runtime.heap_allocator())
		b.synced_focus = strings.clone(s.focus_widget, runtime.heap_allocator())
	}
	b.synced_machines = machines
	b.synced_centre = core.pane_centre
	b.synced_width, b.synced_short = b.host.width_class, b.host.short
	b.synced_window = ui_bridge_window_gen
	ui_bridge_sync_look(b, s)
	scope := core.Ui_View_Scope{cache = &b.views, timed = timed, library = &b.library, web = b.cfg.platform == "web", profile = uiir.PROFILE_NAMES[b.cfg.profile], platform = b.cfg.platform}
	b.host.view_rev = s.version
	if files_only {
		text, hash := core.ui_view_json(s, "files", scope, cp)
		b.counters.views_projected += 1
		push_view(b, "files", text, hash)
		// No on_view_miss here: files_only built a partial cp (no control-plane tools/settings/atlas).
		// If this update mounts a deferred-selector reader, re-run as a full sync with a complete cp.
		updated := uilua.host_update(&b.host)[b.cfg.profile]
		if ui_bridge_any_stale_used(b) {
			return ui_bridge_sync_views(b, s, nil, timed) || updated || quick_updated
		}
		return updated || quick_updated
	} else {
		if !scope.web && len(s.usage) > 0 do scope.usage_as_of = time.to_unix_seconds(time.now())
		for sel, idx in core.UI_VIEW_SELECTORS {
			if sel == "client" || sel == "actions" do continue // the window supplies these itself
			if !uilua.host_selector_used(&b.host, sel) {
				b.stale_views[idx] = true
				continue
			}
			b.stale_views[idx] = false
			text, hash := core.ui_view_json(s, sel, scope, cp)
			b.counters.views_projected += 1
			push_view(b, sel, text, hash)
		}
		// the window's own (never the headless host's: web and phone have no window action table)
		if opening := core.ui_focus_widget(s.focus_widget) == "palette"; opening != b.palette_open {
			b.palette_open = opening
			for &args in b.inbox_args {
				delete(args)
				args = ""
			}
			// Opening the palette can replace focus "atlas". Bind to the exact
			// reviewed card from the previous frame, never an index in a new list.
			if opening && b.has_shown && !scope.web && b.tree_state.top_modal == 0 {
				t := &b.shown
				for &n in t.nodes {
					if n.kind != .Button || n.focus.shortcut == 0 || .Disabled in n.flags || !uit_trusted(t, &n) do continue
					a := t.actions[n.events[.Press]]
					for key, i in INBOX_KEYS do if key == uiir.SHORTCUT_NAMES[n.focus.shortcut] && uiir.str_get(t, a.id) == INBOX_COMMANDS[i] {
						b.inbox_args[i] = strings.clone(uiir.str_get(t, a.args_json), b.pending.allocator)
					}
				}
			}
		}
		actions := ui_bridge_actions_json(s)
		push_view(b, "actions", actions, core.ui_view_hash(actions))
		if !scope.web {
			win := ui_bridge_window_json(s, b.result_json, &b.quick, b.setup_serial, b.job_detail)
			push_view(b, "window", win, core.ui_view_hash(win))
		}
	}
	sync_ctx := UI_Bridge_Sync_Ctx{s = s, scope = scope, cp = cp}
	b.sync_ctx = &sync_ctx
	b.host.on_view_miss = ui_bridge_on_view_miss
	b.host.view_miss_ud = b
	defer {
		b.sync_ctx = nil
		b.host.on_view_miss = nil
		b.host.view_miss_ud = nil
	}
	compose_at := desk_stamp()
	updated := uilua.host_update(&b.host)[b.cfg.profile]
	desk_measure(.Compose, compose_at)
	return updated || quick_updated
}

@(private = "file")
ui_bridge_on_view_miss :: proc(ud: rawptr, sel: string) {
	b := (^UI_Host_Bridge)(ud)
	ctx := b.sync_ctx
	if ctx == nil do return
	idx := -1
	for name, i in core.UI_VIEW_SELECTORS do if name == sel {idx = i; break}
	if idx < 0 || !b.stale_views[idx] do return
	b.stale_views[idx] = false
	text, hash := core.ui_view_json(ctx.s, sel, ctx.scope, ctx.cp)
	b.counters.views_projected += 1
	canonical := true
	when core.TEST_HOOKS {
		if fixture, ok := scene_views[sel]; ok && b == ui_bridge_live {
			text, hash, canonical = fixture, core.ui_view_hash(fixture), false
		}
	}
	if old, has := b.view_hashes[sel]; has && old == hash do return
	if !uilua.host_set_view(&b.host, sel, text, canonical = canonical) do return
	// Lua's C callback starts with the default context, not the bridge's allocator.
	if sel in b.view_hashes do b.view_hashes[sel] = hash
	else do b.view_hashes[strings.clone(sel, b.host.allocator)] = hash
	b.counters.view_pushes += 1
}

// The window's look and appearance are the user's (Settings › Look, View › Look), as the headless
// host's are (core's ui_supervisor_look: "deckhand.<theme>", light or dark): a change resolves the
// theme again (host_reload), so the Lua chrome follows the terminals and the editor.
@(private = "file")
ui_bridge_sync_look :: proc(b: ^UI_Host_Bridge, s: ^core.State) {
	look := fmt.tprintf("deckhand.%s", core.enum_wire_name(s.settings.theme))
	light := s.settings.appearance == .Light || (s.settings.appearance == .System && s.system_light)
	if look == b.host.look && light == b.host.light do return
	delete(b.host.look, b.host.allocator)
	b.host.look = strings.clone(look, b.host.allocator)
	b.host.light = light
	if b.host.has_pkg do uilua.host_reload(&b.host, nil)
}

// Moves when a window-side selector ("window") changes with no State change.
ui_bridge_window_gen: u64
ui_bridge_boot: i64 // request and result counters restart with this window process
ui_bridge_requested: struct {id: string, serial, tab, target: u64}

ui_bridge_request :: proc(id: string, tab: u64 = 0, target: u64 = 0) {
	ui_bridge_window_gen += 1
	ui_bridge_requested = {id, ui_bridge_window_gen, tab, target}
}

INBOX_KEYS :: [?]string{"a", "d", "x"}
INBOX_COMMANDS := [?]string{"proposal_approve", "proposal_dismiss", "proposal_dismiss"}

inbox_command :: proc(key: string) -> (core.Command, bool) {
	b := ui_bridge_live
	if b == nil || !b.palette_open do return nil, false
	for k, i in INBOX_KEYS do if k == key && b.inbox_args[i] != "" {
		cmd, why := ui_bridge_command(INBOX_COMMANDS[i], b.inbox_args[i], "", .Press)
		return cmd, why == ""
	}
	return nil, false
}

// Prefer the legacy pi-desk directory only when no Deckhand directory exists.
setup_create_path :: proc(home: string) -> string {
	if !os.is_dir(fmt.tprintf("%s/Deckhand", home)) && os.is_dir(fmt.tprintf("%s/pi-desk", home)) do return "~/pi-desk"
	return "~/Deckhand"
}

setup_can_pick :: proc() -> (core.Command, bool) {
	return nil, ui_bridge_live != nil && state.focus_widget == "setup" && !core.harness_run_holds_sheet()
}

setup_picked :: proc(kind: string) {
	if action_folder == "" do return
	out := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&out, `{{"field":"%s","path":`, kind)
	core.json_quote(&out, action_folder)
	strings.write_byte(&out, '}')
	ui_bridge_result(ui_bridge_live, "setup_pick", {ok = true, data = strings.to_string(out)})
}

// The Atlas section an Atlas action asked for (atlas_tab_*): deckhand.atlas opens on it once
// (serial: a request newer than the one the page last applied).
ui_bridge_atlas_want: struct {
	section: string, // a literal
	serial:  i64,
}

// Select the Lua page without taking focus from a terminal command (e.g. Model).
atlas_want_section :: proc(section: string) {
	ui_bridge_atlas_want.section = section
	ui_bridge_atlas_want.serial = max(time.to_unix_nanoseconds(time.now()) / 1_000_000, ui_bridge_atlas_want.serial + 1)
	ui_bridge_window_gen += 1
}

atlas_open_section :: proc(section: string) {
	atlas_want_section(section)
	ui_do(core.Set_Focus{"atlas"}) // clear any shared section target before following the window request
}

// Atlas's Chat (Ask Atlas…, Atlas: Chat): its Home session on screen as ⌘J shows it (Set_Home,
// the actions' make: the keys go to its terminal), Atlas's page on Chat.
atlas_chat_open :: proc() {
	ui_do(core.Set_Home{open = true})
	atlas_want_section("chat")
}

// deck.view.window: the window's own: navigation requests, and while Set up Deckhand is open
// (focus "setup") what it shows: the agents found (looked for, never run), the main folder set and
// the one found (core.setup_detect). Never a browser's (web and phone set up no Mac).
ui_bridge_window_json :: proc(s: ^core.State, result := "", quick: ^core.Quick_Open = nil, setup_serial: u64 = 0, job_detail := "") -> string {
	b := strings.builder_make(context.temp_allocator)
	if ui_bridge_boot == 0 do ui_bridge_boot = time.now()._nsec
	fmt.sbprintf(&b, `{{"boot":"%d","atlas_section":`, ui_bridge_boot)
	core.json_quote(&b, ui_bridge_atlas_want.section)
	if job_detail != "" && s.layout.left_tab == .All_Jobs {
		strings.write_string(&b, `,"job_detail":`)
		strings.write_string(&b, job_detail)
	}
	fmt.sbprintf(&b, `,"atlas_serial":%d`, ui_bridge_atlas_want.serial)
	if core.ui_focus_widget(s.focus_widget) == "picker" && (s.focus_widget == "picker:rename_project" || ui_bridge_requested.id == "rename_project") {
		for &p in s.projects do if p.id == s.selected_project && p.group != .Chats {
			strings.write_string(&b, `,"rename_name":`)
			core.json_quote(&b, core.project_name(p))
			break
		}
	}
	if ui_bridge_requested.id != "" {
		fmt.sbprintf(&b, `,"request":{{"id":"%s","serial":%d,"tab":%d,"target":%d}}`, ui_bridge_requested.id, ui_bridge_requested.serial, ui_bridge_requested.tab, ui_bridge_requested.target)
	}
	// A queued reply is the user's own text. Keep it in the bundled window
	// selector, not the agents list shared with overrides, mods and browsers.
	strings.write_string(&b, `,"queued_answers":{`)
	has_reply := false
	for &session in s.open_sessions do if session.id == s.current_session && session.machine == 0 {
		for &tab in session.tabs do if tab.machine == 0 {
			for &q in tab.action_items do if q.status == .Answered_Pending {
				if has_reply do strings.write_byte(&b, ',')
				has_reply = true
				core.json_quote(&b, fmt.tprintf("%d:%s:%d", tab.id, q.id, q.rev))
				strings.write_string(&b, `:{"text":`)
				core.json_quote(&b, q.answer_text)
				strings.write_string(&b, `,"selected":[`)
				for idx, j in q.answer_selected {
					if j > 0 do strings.write_byte(&b, ',')
					fmt.sbprintf(&b, "%d", idx)
				}
				strings.write_string(&b, "]}")
			}
		}
	}
	strings.write_byte(&b, '}')
	// Explanations can include text supplied by terminal programs. Only the
	// bundled local desk can read them, never a web client or an edited copy.
	if s == state {
		if live := ui_bridge_live; live != nil && len(live.explorer_undo.ops) > 0 && s.layout.left_tab == .Files {
			if u := core.files_undo_top(&live.explorer_undo, core.uv_files_root(s)); u != nil {
				fmt.sbprintf(&b, `,"explorer_undo":%d,"explorer_undo_trash":%v`, u.serial, u.kind == .Trash)
			}
		}
		strings.write_string(&b, `,"status_tips":{`)
		comma := false
		for &session in s.open_sessions {
			tip := core.session_explain(&session)
			if pi := core.session_pi_tab(&session); core.tab_is_dead(pi) do tip = fmt.tprintf("%s — open it again to restart", core.dead_tab_tip(pi))
			if tip != "" {
				if comma do strings.write_byte(&b, ',')
				fmt.sbprintf(&b, `"session:%d":`, session.id)
				core.json_quote(&b, tip)
				comma = true
			}
			if session.id != s.current_session do continue
			for &tab in session.tabs {
				if core.tab_status_view(tab).source != .Osc7501 do continue
				tip := core.status_explain(tab)
				if tip == "" do continue
				if comma do strings.write_byte(&b, ',')
				fmt.sbprintf(&b, `"tab:%d":`, tab.id)
				core.json_quote(&b, tip)
				comma = true
			}
		}
		strings.write_byte(&b, '}')
	}
	// Page runtimes and activity belong to this window, not to a remote desk.
	if s == state && (len(act_ops) > 0 || len(act_linger) > 0) {
		strings.write_string(&b, `,"page_activity":{`)
		comma := false
		for &session in s.open_sessions {
			text := browser_act_session_text(&session)
			if text == "" do continue
			if comma do strings.write_byte(&b, ',')
			fmt.sbprintf(&b, `"%d":`, session.id)
			core.json_quote(&b, text)
			comma = true
		}
		strings.write_byte(&b, '}')
	}
	if s == state do if tab := core.active_tab(); tab != nil {
		if page := browser_of(tab.id); page != nil && page.closed_by_page {
			fmt.sbprintf(&b, `,"closed_pages":{{"%d":`, tab.id)
			core.json_quote(&b, page.message)
			strings.write_byte(&b, '}')
		}
	}
	if core.ui_focus_widget(s.focus_widget) == "palette" && quick != nil && quick.query != "" {
		strings.write_string(&b, `,"quick":{"query":`)
		core.json_quote(&b, quick.query)
		strings.write_string(&b, `,"root":`)
		core.json_quote(&b, quick.root)
		fmt.sbprintf(&b, `,"done":%v,"hits":[`, quick.done)
		for h, i in quick.hits {
			if i > 0 do strings.write_byte(&b, ',')
			fmt.sbprintf(&b, `{{"score":%d,"rel":`, h.score)
			core.json_quote(&b, h.rel)
			strings.write_byte(&b, '}')
		}
		strings.write_string(&b, "]}")
	}
	if result != "" {
		strings.write_string(&b, `,"last_result":`)
		strings.write_string(&b, result)
	}
	strings.write_string(&b, `,"default_flags":{`)
	for h, i in core.Harness {
		if i > 0 do strings.write_byte(&b, ',')
		core.json_quote(&b, core.enum_wire_name(h))
		strings.write_byte(&b, ':')
		core.json_quote(&b, s.settings.harness_flags[h])
	}
	strings.write_byte(&b, '}')
	if core.ui_focus_widget(s.focus_widget) == "settings" || s.layout.left_tab == .Project_Settings {
		strings.write_string(&b, `,"flag_defaults":{`)
		for h, i in core.Harness {
			if i > 0 do strings.write_byte(&b, ',')
			_, model, thinking := core.harness_flag_summary(h, core.harness_default_args(h, &s.settings))
			fmt.sbprintf(&b, `"%s":{{"model":`, core.enum_wire_name(h))
			core.json_quote(&b, model)
			strings.write_string(&b, `,"thinking":`)
			core.json_quote(&b, thinking)
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, '}')
	}
	if s.focus_widget == "setup" || core.ui_focus_widget(s.focus_widget) == "settings" {
		field :: proc(b: ^strings.Builder, key, value: string) {
			strings.write_string(b, key)
			core.json_quote(b, value)
		}
		strings.write_string(&b, `,"setup":{"agents":[`)
		for it, i in core.harness_items {
			if i > 0 do strings.write_byte(&b, ',')
			r := core.HARNESS_MANIFEST[it.row]
			field(&b, `{"id":`, r.id)
			field(&b, `,"name":`, r.name)
			field(&b, `,"harness":`, core.enum_wire_name(r.harness))
			field(&b, `,"kind":`, core.enum_wire_name(r.kind))
			field(&b, `,"state":`, core.enum_wire_name(it.state))
			if it.version != "" do field(&b, `,"version":`, it.version)
			detail := core.harness_item_text(it)
			if r.detect == .Agy {
				offer, text := core.agy_settings_row(it)
				if offer != "" do field(&b, `,"offer":`, offer)
				detail = text
			}
			field(&b, `,"detail":`, detail)
			field(&b, `,"why":`, r.why)
			if it.note != "" && it.note != detail do field(&b, `,"note":`, it.note)
			if r.kind == .Harness && it.where_ != "" && r.detect != .Agy do field(&b, `,"layout":`, core.INSTALL_LAYOUT_NAMES[it.layout])
			if it.action != .None {
				field(&b, `,"action":`, core.enum_wire_name(it.action))
				if it.command != "" do field(&b, `,"command":`, it.command)
				fmt.sbprintf(&b, `,"runnable":%v`, it.runnable)
			}
			strings.write_byte(&b, '}')
		}
		strings.write_byte(&b, ']')
		if s.focus_widget == "setup" {
			found, why := core.setup_detect()
			fmt.sbprintf(&b, `,"serial":%d`, setup_serial)
			field(&b, `,"home_dir":`, s.settings.home_dir)
			field(&b, `,"chats":`, s.settings.folders[.Chats])
			for k in core.Folder_Kind do if k != .Chats && s.settings.folders[k] != "" {
				field(&b, fmt.tprintf(`,"%s":`, core.enum_wire_name(k)), s.settings.folders[k])
			}
			field(&b, `,"suggested":`, found != "" ? found : setup_create_path(os.get_env("HOME", context.temp_allocator)))
			field(&b, `,"why":`, why)
			if run := core.harness_run_now(); run.status != .None {
				field(&b, `,"run":{"item":`, run.item)
				fmt.sbprintf(&b, `,"term_id":%d`, run.term_id)
				field(&b, `,"status":`, core.enum_wire_name(run.status))
				if run.exit.known do field(&b, `,"exit":`, core.exit_text(run.exit))
				strings.write_byte(&b, '}')
			}
		}
		strings.write_byte(&b, '}')
	}
	// Settings' folder controls are local. Only existing folders can be revealed;
	// a missing override can still be reset. Never enumerate the config file tree here.
	if core.ui_focus_widget(s.focus_widget) == "settings" {
		folder :: proc(b: ^strings.Builder, id, path: string, custom: bool) {
			fmt.sbprintf(b, `{{"id":"%s","path":`, id)
			core.json_quote(b, path)
			fmt.sbprintf(b, `,"custom":%v,"reveal":%v}}`, custom, path != "" && core.path_kind(path) == .Dir)
		}
		strings.write_string(&b, `,"folders":[`)
		folder(&b, "main", s.settings.home_dir, false)
		for k in core.Folder_Kind {
			strings.write_byte(&b, ',')
			folder(&b, core.enum_wire_name(k), core.folder_path(s.settings, k), s.settings.folders[k] != "")
		}
		if s.home_dir_prev != "" {
			strings.write_byte(&b, ',')
			folder(&b, "previous", s.home_dir_prev, false)
		}
		strings.write_byte(&b, ']')
	}
	// Settings' Keyboard & Menus (⌘/): each menu's items that have a shortcut, as the menu bar
	// shows them (menubar.odin: one source for both)
	if s.focus_widget == "shortcuts" || core.settings_focus(s.focus_widget) {
		strings.write_string(&b, `,"menus":[`)
		for &top, i in MENUBAR {
			if i > 0 do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"title":`)
			core.json_quote(&b, top.title)
			strings.write_string(&b, `,"items":[`)
			n := 0
			keyed :: proc(b: ^strings.Builder, items: []Bar_Item, n: ^int) {
				for &it in items {
					if it.sub != nil {
						keyed(b, it.sub, n)
						continue
					}
					keys := menubar_keys(&it)
					if it.sep || keys == "" do continue
					if n^ > 0 do strings.write_byte(b, ',')
					n^ += 1
					strings.write_string(b, `{"title":`)
					core.json_quote(b, menubar_item_title(&it))
					strings.write_string(b, `,"keys":`)
					core.json_quote(b, keys)
					strings.write_byte(b, '}')
				}
			}
			keyed(&b, top.sub, &n)
			strings.write_string(&b, "]}")
		}
		for x, i in SHORTCUTS_EXTRA {
			if i == 0 || SHORTCUTS_EXTRA[i-1].group != x.group {
				if i > 0 do strings.write_string(&b, "]}")
				strings.write_string(&b, `,{"title":`)
				core.json_quote(&b, x.group)
				strings.write_string(&b, `,"items":[`)
			} else do strings.write_byte(&b, ',')
			strings.write_string(&b, `{"title":`)
			core.json_quote(&b, x.label)
			strings.write_string(&b, `,"keys":`)
			core.json_quote(&b, x.keys)
			strings.write_byte(&b, '}')
		}
		if len(SHORTCUTS_EXTRA) > 0 do strings.write_string(&b, "]}")
		strings.write_byte(&b, ']')
	}
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// deck.view.actions: the window's action table (actions.odin) for the palette (⌘K): every action
// but a no_palette one. File and repository checks belong to activation, never the opening frame.
ui_bridge_actions_json :: proc(s: ^core.State) -> string {
	if core.ui_focus_widget(s.focus_widget) != "palette" do return `{"live":false,"items":[]}`
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"live":true,"items":[`)
	n := 0
	cs := core.cur()
	// Capture the two orders once. The visible Bridge (including folds) owns the
	// numbered shortcuts; session_step uses the Open section's filtered order.
	ids := ui_bridge_sessions()
	open := core.sidebar_open(refresh = false)
	for &a in ACTIONS {
		if a.no_palette do continue
		if n > 0 do strings.write_byte(&b, ',')
		n += 1
		title := action_palette_title(&a)
		numbered := len(a.id) == 9 && strings.has_prefix(a.id, "session_") && a.id[8] >= '1' && a.id[8] <= '6'
		ok := false
		switch {
		case a.id == "restart_updated_pi": _, ok = core.ui_palette_pi_state(state)
		case a.id == "prev_session" || a.id == "next_session": ok = len(open) > 1 || len(open) == 1 && open[0].id != state.current_session
		case numbered: ok = ids[a.id[8]-'1'] != 0
		case settings_file_edit(a.id): ok = cs != nil || state.home != 0
		case a.id == "chat_instructions": ok = cs != nil
		case a.id == "user_guide": ok = cs != nil && core.agent_guide_path() != ""
		case a.id == "changes_open": ok = core.ui_palette_repo(cs)
		case a.id == "files_collapse_all" || a.id == "files_refresh" || a.id == "files_reveal_finder" || a.id == "search_project":
			ok = core.uv_files_root(s, resolve = false) != ""
		case: _, ok = a.make()
		}
		strings.write_string(&b, `{"id":`)
		core.json_quote(&b, a.id)
		strings.write_string(&b, `,"title":`)
		core.json_quote(&b, title)
		strings.write_string(&b, `,"detail":`)
		detail := ""
		if numbered {
			if row := core.find_session(ids[a.id[8]-'1']); row != nil do detail = core.open_session_title(row, refresh = false)
		} else if a.detail != nil && a.id != "changes_open" do detail = a.detail()
		core.json_quote(&b, detail)
		strings.write_string(&b, `,"shortcut":`)
		core.json_quote(&b, a.keys)
		strings.write_string(&b, ok ? `,"enabled":true}` : `,"enabled":false}`)
	}
	strings.write_string(&b, "]}")
	return strings.to_string(b)
}

// The tree the window's profile has committed (nil: none yet).
ui_bridge_tree :: proc(b: ^UI_Host_Bridge) -> ^uiir.Tree {
	pr := &b.host.profiles[b.cfg.profile]
	return pr.has ? &pr.tree : nil
}

// The frame's tree (shown) caught up with the committed one, by generation.
@(private = "file")
ui_bridge_show :: proc(b: ^UI_Host_Bridge) -> ^uiir.Tree {
	pr := &b.host.profiles[b.cfg.profile]
	if !pr.has do return nil
	if !b.has_shown || b.shown_gen != pr.gen || b.shown_rec != pr.recovery {
		if b.has_shown do uiir.tree_destroy(&b.shown)
		b.shown = uiir.tree_clone(&pr.tree)
		b.has_shown, b.shown_gen, b.shown_rec = true, pr.gen, pr.recovery
		if b == ui_bridge_live && b.cfg.platform == "macos" && (state.layout.left_tab == .All_Jobs || b.job_detail_stamp != 0) do job_panel_read(b)
	}
	return &b.shown
}

// One frame of the tree in bounds (framebuffer px): the registry begun, Clay's layout around
// ui_tree_build (extra: the host's own overlays, in the same layout), the commit, the registry's
// invariants. err: why nothing was built, or the invariant that broke (also kept in last_check).
// The registry's window is the whole window, from its origin to bounds' far corner: the window
// lays the tree out below its own bars (ui_bridge_live_layout), and their points stay theirs.
ui_bridge_frame :: proc(b: ^UI_Host_Bridge, frame: u64, bounds: [4]f32, extra: proc() = nil) -> (cmds: clay.ClayArray(clay.RenderCommand), ok: bool, err: string) {
	b.counters.frames += 1
	if g := b.host.cur; g != nil && g.number != b.tree_state.editor_gen {
		uit_editors_clear(&b.tree_state)
		b.tree_state.editor_gen = g.number
	}
	t := ui_bridge_show(b)
	clay.SetLayoutDimensions({bounds.x + bounds.z, bounds.y + bounds.w})
	// Usually one correction: an old slot's width → the current one. In a
	// narrow window wrapping can also shrink a fit parent, then redistribute
	// its children's widths (Welcome). Bound the work even for cyclic layouts.
	MAX_PASSES :: 4
	for pass in 0 ..< MAX_PASSES {
		surface_registry_begin(frame)
		surface_registry.win = {0, 0, bounds.x + bounds.z, bounds.y + bounds.w}
		// Clay retains every clipped element until this sweep. Give it no input:
		// the tree owns the offsets, but retired menus and fields must release their slots.
		clay.UpdateScrollContainers(false, {}, 0)
		clay.BeginLayout()
		ui_tree_frame_begin()
		if pass > 0 {
			b.counters.wrap_retries += 1
			ui_tree_layout(&b.tree_state, false)
		} else if t != nil {
			ok, err = ui_tree_build(&b.tree_state, t, &surface_registry, bounds)
		} else {
			err = "no tree"
		}
		if extra != nil do extra()
		cmds = clay.EndLayout(0)
		if !ok || !ui_tree_wrap_changed(&b.tree_state) do break
		if pass == MAX_PASSES - 1 do b.tree_state.reflow = true
	}
	if ok do ui_tree_commit(&b.tree_state, cmds) // (may queue a Change: a dirty field that left the focus order)
	else do surface_registry_commit(cmds)
	if check := surface_registry_check(); check != "" {
		b.counters.check_failures += 1
		delete(b.last_check)
		b.last_check = strings.clone(check)
		if err == "" do err = check
		ok = false
	}
	return
}

// ---- input ----

@(private = "file")
ui_bridge_on_event :: proc(ev: UI_Tree_Event, user: rawptr) {
	b := (^UI_Host_Bridge)(user)
	if len(b.pending) >= UI_BRIDGE_PENDING_MAX {
		b.counters.refused += 1
		return
	}
	a := b.pending.allocator
	append(&b.pending, UI_Bridge_Event{ev.gen, ev.node_id, ev.event, strings.clone(ev.action_id, a), ev.action_kind, strings.clone(ev.preset_args_json, a), strings.clone(ev.value, a), strings.clone(ev.provider, a), ev.provider_trust, ev.route})
}

@(private = "file")
ui_bridge_event_free :: proc(ev: ^UI_Bridge_Event, a := context.allocator) {
	delete(ev.action_id, a)
	delete(ev.args, a)
	delete(ev.value, a)
	delete(ev.provider, a)
	ev^ = {}
}

// The queued activations, run in order (after the input or the frame that made them).
ui_bridge_drain :: proc(b: ^UI_Host_Bridge) {
	for len(b.pending) > 0 {
		ev := b.pending[0]
		ordered_remove(&b.pending, 0)
		started := desk_stamp()
		ok, _ := ui_bridge_dispatch(b, ev)
		desk_measure(.Dispatch, started)
		if !ok do desk_error("dispatch_refused")
		ui_bridge_event_free(&ev, b.pending.allocator)
	}
}

// A pointer event (framebuffer px). True: the tree took it.
ui_bridge_pointer :: proc(b: ^UI_Host_Bridge, kind: UI_Tree_Pointer, x, y: f32, button := 0, dx: f32 = 0, dy: f32 = 0, mods: u32 = 0) -> bool {
	start := len(b.pending)
	took := ui_tree_pointer(&b.tree_state, kind, x, y, button, dx, dy, mods)
	if kind == .Up && mods & sapp.MODIFIER_ALT != 0 {
		for &ev in b.pending[start:] do if ev.event == .Drop && ev.action_id == "drop_row" && strings.has_prefix(ev.value, `{"row":`) {
			old := ev.value
			ev.value = strings.concatenate({`{"alt":true,`, old[1:]}, b.pending.allocator)
			delete(old, b.pending.allocator)
		}
	}
	ui_bridge_drain(b)
	return took
}

// Layout and pointer targets stay on shown. A second key may use the intent
// presets the first just composed, never an unrelated view update or reload.
@(private = "file")
ui_bridge_key_tree :: proc(b: ^UI_Host_Bridge) -> ^uiir.Tree {
	t := ui_bridge_tree(b)
	return t != nil && t.generation != b.shown_gen && t.generation == b.intent_gen ? t : nil
}

ui_bridge_key :: proc(b: ^UI_Host_Bridge, e: ^sapp.Event) -> bool {
	b.tree_state.key_tree = ui_bridge_key_tree(b)
	defer b.tree_state.key_tree = nil
	took := ui_tree_key(&b.tree_state, e)
	ui_bridge_drain(b)
	return took
}

ui_bridge_text :: proc(b: ^UI_Host_Bridge, text: string) -> bool {
	took := ui_tree_text_input(&b.tree_state, text)
	ui_bridge_drain(b)
	return took
}

// The command an action names, with its preset args (never replaced by the hand's value; a
// field's value goes as "text" where the preset has none). nil and why when it does not parse.
// ratio: the value is a split's ratio (a ui.split's Change): it goes as "ratio", a number.
ui_bridge_command :: proc(action_id, args, value: string, ev: uiir.Event_Kind, ratio := false, bundled_mac := false) -> (core.Command, string) {
	obj := make(json.Object, 8, context.temp_allocator)
	if ratio && ev == .Change {
		r, rok := strconv.parse_f64(value)
		if !rok do return nil, "a split's ratio is not a number"
		obj["ratio"] = json.Float(r)
	} else if (ev == .Change || ev == .Submit) && value != "" do obj["text"] = json.String(value)
	if args != "" {
		v, err := jg.parse_string(args, .JSON, true, context.temp_allocator)
		o, isobj := v.(json.Object)
		if err != nil || !isobj do return nil, "the action's args are not a JSON object"
		for k, x in o do obj[k] = x
	}
	obj["type"] = json.String(action_id)
	text, merr := json.marshal(obj, {sort_maps_by_key = true}, context.temp_allocator)
	if merr != nil do return nil, "the command does not encode"
	cmd, why := core.parse_command(string(text), context.temp_allocator)
	// The normal decoder ignores UI-only fields. Only a bundled Mac row may
	// opt into restarting an exited agent; navigating to a session never does.
	if c, ok := cmd.(core.Focus_Session); ok && bundled_mac && bool(obj["reopen"].(json.Boolean) or_else false) {
		c.reopen = true
		cmd = c
	}
	return cmd, why
}

// May mod mod_id raise mod.action{mod_id, action_id} from the window? Only while it runs approved
// (its caps as of the last package read), with a well-formed action id (core.mod_id_ok). The
// window never runs the command an id may name: the mod host acts on the event under the mod's
// own token and approved caps. "" or why not.
ui_bridge_mod_may :: proc(b: ^UI_Host_Bridge, mod_id, action_id: string) -> string {
	if mod_id not_in b.mod_caps do return fmt.tprintf("%s is not a running approved mod", mod_id)
	if !core.mod_id_ok(action_id) do return fmt.tprintf("%q is not a mod action id", action_id)
	return ""
}

@(private = "file")
ui_bridge_run :: proc(b: ^UI_Host_Bridge, cmd: core.Command) -> core.Result {
	if b.cfg.run != nil do return b.cfg.run(cmd)
	return client_call(cmd)
}

@(private = "file")
ui_bridge_refuse :: proc(b: ^UI_Host_Bridge, provider, why: string) -> string {
	b.counters.refused += 1
	uilua.host_diag(&b.host.diags, provider, "", "", 0, uilua.DIAG_WARN, why)
	return why
}

// Both direct actions and intent effects use this path. Copy only Result.data and the
// outcome, never a confirmation token. A successful no-data command (e.g. set_focus)
// doesn't overwrite a preview before its consumer has rendered it.
@(private = "file")
ui_bridge_bundled :: proc(b: ^UI_Host_Bridge, cmd: core.Command, delay := true) -> core.Result {
	if c, ok := cmd.(core.Set_Files_Filter); ok && delay {
		core.files_filter_delay(&b.filter_timer, c.text)
		if c.text != "" do return {ok = true}
	}
	if c, ok := cmd.(core.Search_Chats); ok {
		core.chat_search_delay(&b.chat_timer, c)
		return {ok = true}
	}
	id := core.command_type(cmd)
	trash, deleting := cmd.(core.Delete_Path)
	batch := deleting && trash.undoable && len(trash.paths) > 1 && b == ui_bridge_live && b.cfg.run == nil
	root := ""
	if b == ui_bridge_live && b.cfg.platform == "macos" && state.layout.left_tab == .Files {
		#partial switch c in cmd {
		case core.Create_File, core.Create_Dir, core.Rename_Path, core.Delete_Path:
			root = strings.clone(core.uv_files_root(state), context.temp_allocator)
		case core.Fs_Copy:
			// Follow even a single paste/duplicate to its exact Finished event.
			if b.cfg.run == nil && !b.copies.in_call {
				root = core.uv_files_root(state)
				if why := ui_bridge_copies_start(b, root, {{c.from, c.to, c.unique}}); why != "" {
					toast_show(why, err = true)
					return core.fail(why)
				}
				return {ok = true, pending = true}
			}
		}
	}
	if batch {
		if trash.path != "" || trash.confirm != "" || b.cfg.platform != "macos" || state.layout.left_tab != .Files || !core.files_batch_paths(root, trash.paths, b.explorer_page) {
			toast_show("Selection changed. Select the items again.", err = true)
			return core.fail("selection changed")
		}
	}
	res: core.Result
	spec := core.command_spec(id)
	if b.cfg.run == nil && b == ui_bridge_live && spec != nil && spec.long_running {
		if client_lost_refuse() do return core.fail(LOST_NOTE)
		request: u64
		if client.sock != nil do res, request = client_call_wait(cmd, CLIENT_WAIT)
		else do res, request = client_run_with_req_id(cmd)
		if res.pending && request != 0 && res.remote == 0 {
			b.query_request, b.query_type, b.query_sock = request, id, rawptr(client.sock)
		}
	} else do res = ui_bridge_run(b, cmd)
	// Dismissing New tab returns to +. Choosing a terminal gives it the keyboard instead.
	if res.ok && (id == "new_claude_tab" || id == "new_shell_tab") && b.tree_state.menu_focus != 0 {
		b.tree_state.menu_return = 0
		ui_tree_focus(&b.tree_state, 0)
	}
	if res.ok && core.replica_process && b == ui_bridge_live do core.ui_control_plane_note(cmd, res)
	// Remember only a successful local session launch, never a resume, a tab or a refused choice.
	if res.ok && b == ui_bridge_live && b.cfg.platform != "web" && (id == "new_chat" || id == "new_claude_session") {
		if h, ok := core.harness_of(cmd); ok do client_internal(core.Set_Last_Harness{harness = h})
	}
	ui_bridge_result(b, id, res)
	if root != "" && res.ok && !res.pending && res.remote == 0 {
		#partial switch c in cmd {
		case core.Create_File: ui_bridge_explorer_record(b, root, .Create, {c.path})
		case core.Create_Dir:  ui_bridge_explorer_record(b, root, .Create, {c.path})
		case core.Rename_Path: ui_bridge_explorer_record(b, root, .Move, {c.to}, {c.from})
		}
	}
	if deleting && trash.undoable && root != "" && res.data != "" && res.remote == 0 {
		context.allocator = b.pending.allocator
		n, restore := core.files_trash_result(res.data)
		if len(restore) > 0 && root == core.uv_files_root(state) && core.files_batch_trash(&b.explorer_undo, root, restore) != 0 {
			ui_bridge_window_gen += 1
			ui_bridge_focus_want("file_ops", "undo_batch")
		}
		if batch && n > 0 {
			msg := fmt.tprintf("Moved %d items to the Trash", n)
			if !res.ok do msg = fmt.tprintf("%s; stopped: %s", msg, res.error)
			if len(restore) < n do msg = fmt.tprintf("%s; %d cannot be undone", msg, n - len(restore))
			toast_show(msg, err = !res.ok || len(restore) < n)
			return res
		}
	}
	if b == ui_bridge_live && b.cfg.run == nil && !res.ok && !res.pending && res.error != "" && res.error != "needs_confirmation" && res.error != "pending_comments" {
		toast_show(res.error, err = true)
	}
	return res
}

// Never wait on the frame for the core's acknowledgement, even when the
// core is in a separate process. Read its private request id before take.
@(private = "file")
ui_bridge_chat_poll :: proc(b: ^UI_Host_Bridge) {
	id := client.pending[b.chat_async.req_id] or_else 0
	status, res := client_async_poll(&b.chat_async)
	if status != .Done do return
	if res.pending && id != 0 {
		b.chat_request, b.chat_sock = id, rawptr(client.sock)
	} else if state.focus_widget == "picker:chats" do ui_bridge_result(b, "search_chats", res)
}

// The Services page's log drawer (ui/deckhand/components/services.lua): while this window shows a
// service's log (the Services page with view.page_detail {services, id}), that log's end once a
// second (service_logs{id}: the last 64 KiB, whole lines), never blocking the frame. The reply is
// the window's service_log view (bundled-only), which the drawer shows as it is; it is published
// only when its (next, log) differ from the last one's, the tick's only state (a UI reload keeps
// the view, so the drawer shows it again). Logs are Mac-only (service_logs is User_Here): a paired
// browser's drawer reads none. true: a reply was published.
ui_bridge_tail_tick :: proc(b: ^UI_Host_Bridge) -> bool {
	if b == nil || b.cfg.platform == "web" do return false
	t := &b.tail
	want := ""
	if state.layout.left_tab == .Services && state.page_detail.page == "services" do want = state.page_detail.id
	if want != t.id {
		client_async_drop(&t.async)
		delete(t.id)
		delete(t.log)
		t.id, t.log = strings.clone(want), ""
		t.next, t.at = -1, {} // none published yet
	}
	if t.id == "" do return false
	res: core.Result
	ready := false
	if t.async.active {
		status, r := client_async_poll(&t.async)
		switch status {
		case .Idle, .Pending: return false
		case .Lost, .Timed_Out: return false // asked again at the next second
		case .Done: res, ready = r, true
		}
	} else {
		if t.at != {} && time.tick_since(t.at) < core.SERVICE_TAIL_EVERY do return false
		t.at = time.tick_now()
		cmd := core.Service_Logs{id = t.id} // the end of the log
		if b.cfg.run != nil {
			res, ready = b.cfg.run(cmd), true
		} else {
			err: string
			res, ready, err = client_async_start(&t.async, cmd)
			if err != "" do return false
		}
	}
	if !ready || res.pending || res.remote != 0 do return false
	if res.ok {
		cur: struct {id, log: string, next: i64}
		if ok, _ := core.atlas_wire_decode(res.data, &cur); ok && cur.id == t.id {
			if cur.next == t.next && cur.log == t.log do return false // nothing new
			t.next = cur.next
			delete(t.log)
			t.log = strings.clone(cur.log)
		}
	}
	// Its own selector, never last_result: a read once a second must not replace another
	// command's answer that the UI has yet to see (a save's error, say).
	t.seq += 1
	out := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&out, `{{"seq":%d,"command":"service_logs","ok":%v,"error":`, t.seq, res.ok)
	core.json_quote(&out, res.error)
	data := "null"
	if res.data != "" do if canon, valid := uiir.canonical_json(res.data, context.temp_allocator); valid do data = canon
	fmt.sbprintf(&out, `,"data":%s}}`, data)
	return uilua.host_set_view(&b.host, "service_log", strings.to_string(out), canonical = true)
}

ui_bridge_filter_tick :: proc(b: ^UI_Host_Bridge) {
	if b == nil do return
	if cmd, due := core.files_filter_take(&b.filter_timer); due do ui_bridge_bundled(b, cmd, delay = false)
	if b.filter_timer.submit_root != 0 {
		if path := core.files_filter_first(&b.filter_timer, core.uv_files_root(state)); path != "" {
			ui_bridge_bundled(b, core.Open_File{path = path, preview = true})
		}
	}
}

ui_bridge_chat_tick :: proc(b: ^UI_Host_Bridge) {
	if b == nil do return
	if b.chat_async.active do ui_bridge_chat_poll(b)
	if b.chat_request != 0 && (client.lost || b.chat_sock != rawptr(client.sock)) do b.chat_request = 0
	if b.chat_async.active || b.chat_request != 0 || !core.chat_search_due(&b.chat_timer) do return
	cmd := core.chat_search_take(&b.chat_timer)
	if b.cfg.run != nil {
		ui_bridge_result(b, "search_chats", b.cfg.run(cmd))
		return
	}
	if state.focus_widget != "picker:chats" do return
	b.chat_sock = rawptr(client.sock)
	res, ready, err := client_async_start(&b.chat_async, cmd, out_req_id = &b.chat_request)
	if err != "" do res = core.fail(err)
	if ready || err != "" do ui_bridge_result(b, "search_chats", res)
}

// Only the pending request issued by this window can supply a private result.
// Finished also carries other callers' events in process, so never capture by type.
ui_bridge_finished :: proc(ev: core.Event) {
	b := ui_bridge_live
	if b == nil do return
	f, ok := ev.(core.Finished_Event)
	if !ok do return
	// The pending reply and private completion may arrive in the same read.
	if inspect.on {
		inspect_poll()
		if inspect.request != 0 && inspect.request == f.request_id do inspect_result(f.result)
	}
	if b.chat_async.active do ui_bridge_chat_poll(b)
	if b.chat_request != 0 && b.chat_request == f.request_id && b.chat_sock == rawptr(client.sock) {
		b.chat_request = 0
		if state.focus_widget == "picker:chats" && b.chat_timer.cmd.query == "" do ui_bridge_result(b, "search_chats", f.result)
		app.redraw = true
		return
	}
	c := &b.copies
	// The socket can deliver both the pending reply and its completion in
	// one read. Keep only non-private replies for this call, matched by id below.
	if c.in_call && !f.private && c.sock == rawptr(client.sock) {
		c.early[f.request_id] = core.result_clone(f.result, context.temp_allocator)
	}
	if c.request != 0 && c.request == f.request_id && c.sock == rawptr(client.sock) {
		c.request = 0
		if !f.result.ok {
			toast_show(fmt.tprintf("Copied %d of %d: %s", c.done, len(c.items), f.result.error), err = true)
			ui_bridge_copies_finish(b)
		} else {
			path, skipped := core.files_copy_result(f.result.data)
			context.allocator = runtime.heap_allocator()
			if path != "" && core.within(path, c.root) && path != c.root {
				if it, ok := core.files_undo_capture(.Copy, path); ok do append(&c.completed, it)
			}
			c.skipped += len(skipped)
			c.done += 1
		}
		app.redraw = true // the next layout starts the next item, never re-enter client_io
	}
	if b.query_request == 0 || f.request_id != b.query_request || rawptr(client.sock) != b.query_sock do return
	b.query_request = 0
	ui_bridge_result(b, b.query_type, f.result)
	app.redraw = true
}

@(private = "file")
ui_bridge_result :: proc(b: ^UI_Host_Bridge, id: string, res: core.Result, save_serial := u64(0)) {
	if b.cfg.platform == "web" || res.remote != 0 || res.pending do return
	if id == "app_declared" && res.ok && b == ui_bridge_live do ui_bridge_focus_want("app_form", "app_command")
	if res.ok && res.data == "" && save_serial == 0 {
		// These forms need an acknowledgement even when the saved value was unchanged.
		switch id {
		case "changes_commit", "action_item_answer", "rename_claude_account", "rename_antigravity_account", "add_claude_account", "add_antigravity_account":
		case: return
		}
	}
	if id != "search_chats" do b.query_request = 0
	out := strings.builder_make(context.temp_allocator)
	b.result_seq += 1
	b.pair_until, b.pair_seen = 0, false
	fmt.sbprintf(&out, `{{"seq":%d,"command":`, b.result_seq)
	core.json_quote(&out, id)
	if save_serial != 0 do fmt.sbprintf(&out, `,"save_serial":%d`, save_serial)
	fmt.sbprintf(&out, `,"ok":%v,"error":`, res.ok)
	core.json_quote(&out, res.error)
	strings.write_string(&out, `,"data":`)
	data := "null"
	if res.data != "" {
		if canon, valid := uiir.canonical_json(res.data, context.temp_allocator); valid {
			data = canon
			if id == "web_pair" {
				expiry: struct {until: i64}
				if ok, _ := core.atlas_wire_decode(data, &expiry); ok do b.pair_until = expiry.until
			}
		}
	}
	strings.write_string(&out, data)
	strings.write_byte(&out, '}')
	delete(b.result_json)
	b.result_json = strings.clone(strings.to_string(out), b.pending.allocator)
	ui_bridge_window_gen += 1
}

// Runs one activation by its route (see the top of the file). ok: it ran; why: what refused it.
ui_bridge_dispatch :: proc(b: ^UI_Host_Bridge, ev: UI_Bridge_Event) -> (ok: bool, why: string) {
	switch ev.route {
	case .Command:
		// ui_tree routes only a bundled provider's .Core action here; anything else is refused
		if ev.trust != .Bundled || ev.kind != .Core do return false, ui_bridge_refuse(b, ev.provider, fmt.tprintf("%s: only a bundled provider's core action runs as a command", ev.action_id))
		split := false
		if b.has_shown do if i := uit_index(&b.shown, ev.node); i != 0 do split = b.shown.nodes[i].kind == .Split
		cmd, err := ui_bridge_command(ev.action_id, ev.args, ev.value, ev.event, split, bundled_mac = b.cfg.platform == "macos")
		if err != "" do return false, ui_bridge_refuse(b, ev.provider, fmt.tprintf("%s: %s", ev.action_id, err))
		b.counters.commands += 1
		res := ui_bridge_bundled(b, cmd)
		return res.ok, res.error
	case .Event:
		b.counters.events += 1
		args, local_drop := "", ""
		switch {
		case ev.event == .Drop:
			if ev.trust != .Bundled || ev.kind != .Intent || b.cfg.platform == "web" do return false, ui_bridge_refuse(b, ev.provider, "not a local drop target")
			local_drop = ev.value
		case ev.event == .Toggle:
			args = ev.value == "true" ? `{"value":true}` : `{"value":false}`
		case ev.value != "":
			sb := strings.builder_make(context.temp_allocator)
			strings.write_string(&sb, `{"value":`)
			uilua.json_str(&sb, ev.value)
			// A split intent can persist a logical width without knowing the
			// window's size or scale. Other changes still carry just their value.
			if ev.event == .Change && b.has_shown {
				s := &b.tree_state
				if i := uit_index(s.tree, ev.node); i != 0 && s.tree.nodes[i].kind == .Split {
					box := clay.GetElementData(ui_tree_elem(s, ev.node))
					ratio, numeric := strconv.parse_f64(ev.value)
					if box.found && numeric {
						span := s.tree.nodes[i].layout.dir == .Row ? box.boundingBox.width : box.boundingBox.height
						delta := (f32(ratio) - uit_grow_ratio(s.tree, i, span)) * span / px(1)
						fmt.sbprintf(&sb, `,"delta":%.2f,"first":%.2f,"second":%.2f`, delta, f32(ratio)*span/px(1), (1-f32(ratio))*span/px(1) - UIT_SPLIT_HANDLE)
					}
				}
			}
			strings.write_byte(&sb, '}')
			args = strings.to_string(sb)
		}
		uilua.host_effects_clear(&b.host)
		pr := &b.host.profiles[b.cfg.profile]
		pkg := b.host.cur
		local := ev.kind == .Intent && ev.gen == pr.gen && (ev.gen == b.shown_gen || ev.gen == b.intent_gen)
		ver0 := state.version
		wgen0 := ui_bridge_window_gen
		hok, herr := uilua.host_event(&b.host, b.cfg.profile, ev.node, uiir.EVENT_NAMES[ev.event], args, ev.gen, local_drop)
		ui_bridge_effects(b, ev.provider, ev.trust, ev.node)
		// When this event itself bumped state.version or ui_bridge_window_gen on the live
		// bridge and no further events are queued, skip the intermediate compose here:
		// ui_bridge_sync_views in this frame's layout pass will push the updated views and
		// compose once. Otherwise update now so queued local keyboard intents see the latest
		// local state (b.intent_gen).
		if !(b == ui_bridge_live && len(b.pending) == 0 && (state.version != ver0 || ui_bridge_window_gen != wgen0)) {
			uilua.host_update(&b.host)
			if hok && local && pkg == b.host.cur do b.intent_gen = pr.gen
		}
		ui_bridge_winners_save(b) // a deck.ui.choose the intent made
		return hok, herr
	case .Host:
		b.counters.host_actions += 1
		switch ev.action_id {
		case UI_BRIDGE_RECOVER:
			ui_bridge_reload(b)
		case UI_BRIDGE_SAFE_ON:
			b.host.safe_mode = true
			ui_bridge_reload(b)
		case UI_BRIDGE_SAFE_OFF:
			uilua.host_clear_safe_mode(&b.host)
			ui_bridge_reload(b)
		case:
			return false, ui_bridge_refuse(b, ev.provider, fmt.tprintf("%s: not a host action", ev.action_id))
		}
		return true, ""
	}
	return false, "no route"
}

// The effects an event's code made, run by its provider's trust; the rest refused (counted).
@(private = "file")
ui_bridge_effects :: proc(b: ^UI_Host_Bridge, provider: string, trust: uiir.Trust, node: uiir.Node_Id) {
	effects := slice.clone(b.host.effects[:], context.temp_allocator)
	for &e in effects {
		e.kind = strings.clone(e.kind, context.temp_allocator)
		e.json = strings.clone(e.json, context.temp_allocator)
	}
	uilua.host_effects_clear(&b.host)
	for e in effects {
		if e.kind == "timer" && trust == .Bundled {
			// Only the mounted sheet's validation intent can run at expiry.
			timer: struct {ms: int, intent: string}
			if ok, _ := core.atlas_wire_decode(e.json, &timer); ok && timer.intent == "validate" && timer.ms > 0 && timer.ms <= 1000 {
				b.job_validate, b.job_validate_at = node, time.tick_now()
				b.job_validate_delay = time.Duration(timer.ms) * time.Millisecond
				continue
			}
		}
		if e.kind != "deck.actions.dispatch" {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, fmt.tprintf("%s: the window runs no %s (the mod host does)", provider, e.kind))
			continue
		}
		v, err := jg.parse_string(e.json, .JSON, true, context.temp_allocator)
		o, isobj := v.(json.Object)
		id, _ := o["action"].(json.String)
		if err != nil || !isobj || id == "" {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, "a dispatch without an action")
			continue
		}
		args := ""
		if a, has := o["args"]; has {
			if _, aobj := a.(json.Object); aobj {
				text, merr := json.marshal(a, {sort_maps_by_key = true}, context.temp_allocator)
				if merr == nil do args = string(text)
			}
		}
		if kind, _ := o["kind"].(json.String); kind == "native" {
			// the window's own (Edit UI, its actions): a bundled provider's only
			if trust != .Bundled {
				b.counters.effects_refused += 1
				ui_bridge_refuse(b, provider, fmt.tprintf("%s may not run the window's %s", provider, id))
				continue
			}
			if why := ui_bridge_native(b, string(id), o["args"], node); why != "" {
				b.counters.effects_refused += 1
				ui_bridge_refuse(b, provider, fmt.tprintf("%s: %s", id, why))
				continue
			}
			b.counters.effects_run += 1
			continue
		}
		if trust == .Mod {
			// a mod acts as itself: only ever mod.action{mod_id, action_id}, never client_call
			// (.UI) with a command it names (its args stay the mod's: the event carries none)
			if why := ui_bridge_mod_may(b, provider, string(id)); why != "" {
				b.counters.effects_refused += 1
				ui_bridge_refuse(b, provider, fmt.tprintf("%s may not raise %s from the window: %s", provider, id, why))
				continue
			}
			b.counters.effects_run += 1
			ui_bridge_run(b, core.Mod_Action{mod_id = provider, action_id = string(id)})
			continue
		}
		if trust != .Bundled && (trust != .User || !core.ui_bridge_untrusted_may(string(id))) {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, fmt.tprintf("%s may not run %s from the window (it needs the user or a confirmation)", provider, id))
			continue
		}
		cmd, cerr := ui_bridge_command(string(id), args, "", .Press, bundled_mac = trust == .Bundled && b.cfg.platform == "macos")
		if cerr != "" {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, fmt.tprintf("%s: %s", id, cerr))
			continue
		}
		b.counters.effects_run += 1
		if trust == .Bundled {
			res := ui_bridge_bundled(b, cmd)
			// machine_add is synchronous. Only the originating Settings form
			// can clear its draft and return to the desk on acceptance.
			if id == "machine_add" && !res.pending {
				reply := struct {ok: bool, error: string}{res.ok, res.error}
				if data, err := json.marshal(reply, allocator = context.temp_allocator); err == nil && uilua.host_window_intent(&b.host, node, "machine_result", string(data)) {
					ui_bridge_effects(b, provider, trust, node)
				}
			}
		} else do ui_bridge_run(b, cmd)
	}
}

// The window's native actions (see the top of the file). "" or why not.
ui_bridge_native :: proc(b: ^UI_Host_Bridge, id: string, args: json.Value, node: uiir.Node_Id = 0) -> string {
	switch id {
	case "explorer_filter_submit":
		if b != ui_bridge_live || b.cfg.platform != "macos" || state.layout.left_tab != .Files do return "Explorer is not active"
		o, _ := args.(json.Object)
		text := string(o["text"].(json.String) or_else "")
		root := core.uv_files_root(state)
		core.files_filter_delay(&b.filter_timer)
		if root == "" || strings.trim_space(text) == "" do return ""
		r := ui_bridge_bundled(b, core.Set_Files_Filter{text = text}, delay = false)
		if r.ok do core.files_filter_delay(&b.filter_timer, text, root)
		return r.error
	case "drop_open":
		if b != ui_bridge_live || b.cfg.platform != "macos" do return "only in the local window"
		o, _ := args.(json.Object)
		path := string(o["path"].(json.String) or_else "")
		pane := u64(o["pane"].(json.Integer) or_else 0)
		if os.is_dir(path) do return ""
		s := core.cur()
		if pane != 0 && (s == nil || core.session_pane(s, pane) == nil) do return "the pane closed"
		if s != nil && core.tree_for_pane(s, pane) != &s.ide do pane = 0
		before := s != nil ? s.active_tab : 0
		// Open in the file's owning session first. Move_Tab follows the open
		// tab with the keyboard; a failed open never focuses the drop target.
		r := ui_bridge_bundled(b, core.Open_File{path = path})
		if !r.ok || r.pending || r.created_id == 0 do return r.error
		if r.data != "" {
			// A binary/oversized file opens a refusal tab rather than failing.
			data: struct {refused: string}
			if ok, _ := core.atlas_wire_decode(r.data, &data); ok && data.refused != "" {
				if before != 0 do ui_bridge_bundled(b, core.Focus_Tab{tab_id = before})
				return ""
			}
		}
		if pane == 0 do return ""
		// Don't collapse another pane by moving its only tab. A new tab may
		// not yet be in the replica; the core checks pane ownership too.
		if owner, tab, _ := find_tab(r.created_id); tab != nil {
			if core.session_pane(owner, pane) == nil || tab.pane == pane || core.pane_tab_count(owner, tab.pane) <= 1 do return ""
		}
		return ui_bridge_bundled(b, core.Move_Tab{tab_id = r.created_id, pane = pane, index = -1}).error
	case "worktree_copy":
		if b.cfg.platform == "web" || b != ui_bridge_live do return "only in the local window"
		if win_os.set_clipboard == nil do return "Clipboard unavailable"
		o, _ := args.(json.Object)
		text := core.ui_worktree_copy_text(core.uv_files_root(state), o, web = false)
		if text == "" do return "Worktree or branch changed"
		win_os.set_clipboard(text)
	case "claude_status_dismiss", "claude_status_copy", "claude_status_settings":
		if b.cfg.platform == "web" || b != ui_bridge_live do return "only in the local window"
		o, _ := args.(json.Object)
		tab := core.active_tab()
		if tab == nil || tab.machine != 0 || tab.id != u64(o["tab_id"].(json.Integer) or_else 0) || core.claude_status_message(tab) == "" do return "the warning changed"
		if id == "claude_status_dismiss" {
			core.claude_status_dismiss(tab)
		} else if id == "claude_status_settings" {
			if !core.claude_hooks_silent(tab) do return "the warning changed"
			ui_bridge_request("claude_status_settings")
			if res := ui_bridge_run(b, core.Set_Focus{widget = "settings"}); !res.ok do return res.error
		} else {
			// Never take clipboard text from an effect. Recheck the warning and use the local installation.
			if !core.harness_is_claude(core.tab_harness(tab^)) || core.claude_hooks_silent(tab) do return "not a version warning"
			cmd := core.claude_update_command_now()
			if cmd == "" || win_os.set_clipboard == nil do return "no update command"
			win_os.set_clipboard(cmd)
			toast_show(fmt.tprintf("Copied: %s", cmd))
		}
	case "ui_edit_copy":
		o, _ := args.(json.Object)
		comp, _ := o["component"].(json.String)
		if comp == "" do return "no component"
		path, _, err := uilua.host_user_copy(&b.host, string(comp))
		if err != "" do return err
		ui_bridge_request_reload(b) // the copy loads (an existing copy is the user's, opened as it is)
		sb := strings.builder_make(context.temp_allocator)
		strings.write_string(&sb, `{"path":`)
		uilua.json_str(&sb, path)
		strings.write_byte(&sb, '}')
		cmd, cerr := ui_bridge_command("open_file", strings.to_string(sb), "", .Press)
		if cerr != "" do return cerr
		if res := ui_bridge_run(b, cmd); !res.ok do return res.error
	case "ui_reload":
		ui_bridge_request_reload(b)
	case "ui_safe_mode_off":
		uilua.host_clear_safe_mode(&b.host)
		ui_bridge_request_reload(b)
	case "instructions_finish":
		// Use the same flush, revision and refusal handling as the editor's Save.
		// A failed operation must not dismiss Settings or mark the document clean.
		if b.cfg.platform == "web" || !ui_bridge_instructions_modal(b) do return "not the local Instructions editor"
		o, _ := args.(json.Object)
		doc := u64(o["doc_id"].(json.Integer) or_else 0)
		path, _ := o["path"].(json.String)
		discard, _ := o["discard"].(json.Boolean)
		close, _ := o["close"].(json.Boolean)
		e := instructions_editor(doc)
		why := ""
		if e == nil || e.path != string(path) {
			why = "The instruction document is no longer open."
		} else if discard {
			why = doc_win_reload(e)
		} else {
			why = doc_win_save(e)
		}
		if why == "" {
			if current := instructions_editor(doc); current == nil || editor_dirty(current) do why = "The document changed again. Review it before leaving."
		}
		if why == "" && close {
			if r := ui_bridge_run(b, core.Set_Focus{""}); !r.ok do why = r.error
		}
		ui_bridge_result(b, id, {ok = why == "", error = why, data = fmt.tprintf(`{{"doc_id":%d}}`, doc)})
	case "create_and_open":
		// Keep the two existing guarded calls ordered: a failed exclusive create
		// must never open (or replace) the file that was already there.
		if b != ui_bridge_live || b.cfg.platform != "macos" || state.layout.left_tab != .Files do return "not the local Explorer"
		o, ok := args.(json.Object)
		if !ok do return "missing path"
		path := string(o["path"].(json.String) or_else "")
		root := strings.clone(core.uv_files_root(state), context.temp_allocator)
		if root == "" || !core.within(path, root) do return "not in the current checkout"
		res := ui_bridge_run(b, core.Create_File{path = path})
		ui_bridge_result(b, id, res)
		if !res.ok || res.pending do return ""
		if res.remote == 0 do ui_bridge_explorer_record(b, root, .Create, {path})
		if opened := ui_bridge_run(b, core.Open_File{path = path}); !opened.ok do return opened.error
	case "explorer_insert", "explorer_undo", "explorer_move", "explorer_copy", "explorer_copy_paths", "explorer_import", "explorer_open_side", "explorer_open_terminal":
		if b != ui_bridge_live || b.cfg.platform != "macos" || state.layout.left_tab != .Files do return "not the local Explorer"
		o, ok := args.(json.Object)
		if !ok do return "missing selection"
		if why := ui_bridge_explorer_batch(b, id, o); why != "" {
			toast_show(why, err = true)
			return why
		}
	case "explorer_page":
		if b != ui_bridge_live || b.cfg.platform != "macos" || state.layout.left_tab != .Files do return "not the local Explorer"
		o, ok := args.(json.Object)
		if !ok do return "missing page"
		page, valid := o["page"].(json.Integer)
		if !valid || page < 0 || page > core.FILES_ROWS_MAX do return "invalid page"
		b.explorer_page = int(page)
		ui_bridge_window_gen += 1
	case "job_form_new":
		if b.cfg.platform != "macos" || state.layout.left_tab != .All_Jobs || job_sheet_modal() do return "not the local All jobs page"
		ui_bridge_result(b, id, {ok = true, data = `{"for_project":"none","folder":""}`})
	case "job_form_close":
		if b.cfg.platform != "macos" do return "not the local Jobs page"
		b.job_validate = 0
		// The Lua form already confirmed discard. Whatever the last result was, retire it: a
		// different placement cannot replay a load after a reload, and the form always hears the close.
		ui_bridge_result(b, "job_form_close", {ok = true, data = `{}`})
	case "job_form_load", "job_form_save", "job_form_preview", "job_form_parse", "job_form_validate", "job_schedule":
		o, _ := args.(json.Object)
		if b.cfg.platform != "macos" do return "not the local Jobs page"
		serial := u64(0)
		if id == "job_form_save" {
			b.job_validate = 0
			serial = u64(o["save_serial"].(json.Integer) or_else 0)
		}
		if state.layout.left_tab != .Jobs && state.layout.left_tab != .All_Jobs {
			// Project menus are Lua placements, not necessarily focus overlays.
			place := string(o["place"].(json.String) or_else "")
			if id == "job_form_load" || "job" in o || "based_on" in o || !job_project_placement(b, node, place) {
				why := "Open Jobs or the project's New job menu and try again."
				ui_bridge_result(b, id, core.fail(why), serial)
				return why
			}
		}
		ui_bridge_result(b, id, job_sheet_result(b, id, o), serial)
	case "service_logs_copy":
		// the Services log drawer's Copy (services.lua): the end of the log it shows, read again for
		// this click (service_logs, at most 256 KiB), onto the clipboard
		o, _ := args.(json.Object)
		sid := string(o["id"].(json.String) or_else "")
		if b.cfg.platform == "web" || state.page_detail.page != "services" || sid == "" || sid != state.page_detail.id do return "not the log on screen"
		res := ui_bridge_run(b, core.Service_Logs{id = sid, max_bytes = core.SERVICE_LOGS_MAX})
		if !res.ok do return res.error
		tail: struct {text: string}
		if ok, _ := core.atlas_wire_decode(res.data, &tail); !ok do return "no log"
		if win_os.set_clipboard == nil do return "clipboard unavailable"
		clipboard_set(tail.text)
		toast_show("Log copied")
	case "agy_login_copy":
		if b != ui_bridge_live || b.cfg.platform != "macos" || core.ui_focus_widget(state.focus_widget) != "settings" do return "not the local Settings window"
		o, _ := args.(json.Object)
		name := string(o["account"].(json.String) or_else "")
		for a in core.agy_accounts() do if a.name == name && len(o) == 1 {
			if win_os.set_clipboard == nil do return "clipboard unavailable"
			clipboard_set(fmt.tprintf("/antigravity login %s", a.name))
			toast_show("Command copied")
			return ""
		}
		return "unknown account"
	case "account_reveal":
		if b != ui_bridge_live || b.cfg.platform != "macos" || (!core.settings_focus(state.focus_widget) && state.focus_widget != "shortcuts") do return "not the local Settings window"
		o, _ := args.(json.Object)
		harness: core.Harness
		switch string(o["harness"].(json.String) or_else "") {
		case "claude": harness = .Claude
		case "codex":  harness = .Codex
		case "agy":    harness = .Agy
		case: return "unknown account harness"
		}
		// Resolve the current account just as Rename and Remove do. Never take a path from Lua.
		dir, why := core.claude_account_resolve(string(o["account"].(json.String) or_else ""), harness)
		if why != "" || dir == "" do return "unknown account"
		if !os.is_dir(dir) do return "account folder missing"
		if win_os.reveal == nil do return "Finder unavailable"
		win_os.reveal(dir)
	case "settings_files":
		if b.cfg.platform != "macos" || (!core.settings_focus(state.focus_widget) && state.focus_widget != "shortcuts") do return "not the local Settings window"
		o, _ := args.(json.Object)
		ui_bridge_result(b, id, ui_bridge_settings_files(b, o))
	case "folder_change":
		o, _ := args.(json.Object)
		folder, _ := o["folder"].(json.String)
		for k in core.Folder_Kind {
			if core.enum_wire_name(k) != string(folder) do continue
			prev := folder_pick_kind
			defer folder_pick_kind = prev
			folder_pick_kind = k
			ui_bridge_action_run(id)
			return ""
		}
		return "unknown subfolder"
	case "changes_count":
		// Ask the existing cache once per opening. changes_tick schedules any git work.
		if b.cfg.platform == "web" do return "only in the local window"
		b.changes_menu_session, b.changes_menu_count = 0, nil
		if cs := core.cur(); cs != nil {
			if root, err := core.changes_root_check(cs.cwd); err == "" {
				core.changes_ask(core.changes_repo(root))
				b.changes_menu_session = cs.id
			}
		}
		ui_bridge_window_gen += 1
	case "changes_select", "changes_open_hunk":
		o, _ := args.(json.Object)
		tab := core.active_tab()
		if b.cfg.platform == "web" || tab == nil || tab.id != u64(o["tab_id"].(json.Integer) or_else 0) do return "not the active local tab"
		if _, ok := tab.kind.(core.Changes_Tab); !ok do return "not a Changes tab"
		v := core.changes_view(tab.id)
		if v == nil do return "no Changes view"
		path := string(o["path"].(json.String) or_else "")
		status := core.change_status_of_wire(string(o["status"].(json.String) or_else ""))
		scope := string(o["scope"].(json.String) or_else "")
		if status == 0 || (scope != "committed" && scope != "uncommitted") do return "invalid change"
		f := core.changes_find(core.changes_repo(v.root), path, scope == "committed" ? .Committed : .Uncommitted, status)
		if f == nil do return "change no longer listed"
		if id == "changes_select" {
			staged := bool(o["staged"].(json.Boolean) or_else false)
			core.changes_select(v, f.path, f.scope, f.status, staged && f.staged == .Partly)
			ui_bridge_window_gen += 1
		} else {
			e := editor_of(tab.id)
			if !core.changes_is_selected(v, f^) || v.diff_loading || e == nil || f.credential || f.binary || f.status == 'D' do return "cannot open this change"
			abs := core.fs_real(strings.concatenate({v.root, "/", f.path}, context.temp_allocator))
			if !core.within(abs, v.root) || core.changes_credential(abs) do return "cannot open this path"
			line := core.diff_new_line(v.diff, tb_line_of(&e.buf, e.cursor))
			if r := ui_bridge_run(b, core.Open_File{session = state.current_session, path = abs, line = line}); !r.ok do return r.error
		}
	case "palette_files":
		if b.cfg.platform != "macos" || core.ui_focus_widget(state.focus_widget) != "palette" do return "not the local palette"
		o, _ := args.(json.Object)
		text, _ := o["text"].(json.String)
		delete(b.quick_query, b.pending.allocator)
		b.quick_query = strings.clone(string(text), b.pending.allocator)
		app.redraw = true
	case "search_project":
		o, _ := args.(json.Object)
		text, ok := o["text"].(json.String)
		if !ok {
			ui_bridge_action_run(id)
			return ""
		}
		if b.cfg.platform == "web" do return "only in the local window"
		ui_bridge_window_gen += 1
		if why := core.ui_search_start(&b.search, core.uv_files_root(state), string(text), b.pending.allocator); why != "" do return why
		app.redraw = true
	case "setup_run", "setup_close":
		// Only bundled native actions reach here. The local window supplies the
		// command it projected; the core checks its own current plan again.
		settings := id == "setup_run" && core.ui_focus_widget(state.focus_widget) == "settings"
		if b != ui_bridge_live || b.cfg.platform != "macos" || (!settings && state.focus_widget != "setup") || !core.fs_user_here({kind = .UI}) do return "not the local setup sheet"
		if core.harness_run_holds_sheet() do return "an install is running"
		if id == "setup_close" {
			client_internal(core.Harness_Install{dismiss = true})
			return ""
		}
		o, _ := args.(json.Object)
		item := string(o["item"].(json.String) or_else "")
		it := core.harness_item(item)
		if it == nil || len(o) != 1 do return "no such item"
		if !it.runnable || it.command == "" do return "not a runnable item"
		// Opening Setup can refresh the checklist. Preserve the exact validated
		// command for the core's stale-click check; never borrow across the call.
		command := strings.clone(it.command, context.temp_allocator)
		if settings {
			if result := ui_bridge_run(b, core.Setup_Sheet{open = true}); !result.ok do return result.error
		}
		client_internal(core.Harness_Install{item = item, command = command})
	case "setup_copy", "setup_refresh":
		// A bundled local click only. The preview is a stale-click guard, never
		// clipboard input or a command to execute. Harness_Install stays internal.
		if b.cfg.platform != "macos" || (state.focus_widget != "setup" && core.ui_focus_widget(state.focus_widget) != "settings") do return "not the local setup sheet"
		if core.harness_run_holds_sheet() do return "an install is running"
		core.harness_checklist_refresh(passive = true)
		if core.replica_cp_fed do client_send(core.Set_Focus{state.focus_widget}) // the rows shown are the core's: it looks again (core_live.odin)
		ui_bridge_window_gen += 1
		if id == "setup_refresh" do return ""
		o, _ := args.(json.Object)
		item, _ := o["item"].(json.String)
		preview, _ := o["preview"].(json.String)
		it := core.harness_item(string(item))
		if it == nil || it.action == .None || it.command == "" || it.command != string(preview) {
			toast_show("The checklist changed. Review the command again.", err = true)
			return "the checklist changed"
		}
		if win_os.set_clipboard == nil do return "clipboard unavailable"
		clipboard_set(it.command)
		toast_show("Command copied")
	case "setup_done":
		if b.cfg.platform != "macos" || state.focus_widget != "setup" do return "not the local setup sheet"
		if core.harness_run_holds_sheet() do return "an install is running"
		// Set up Deckhand's Finish (deckhand.setup): the main folder, and the sheet closed when it
		// is set (set_home_dir's UI-only setup: never a field a dispatch's JSON may carry)
		o, _ := args.(json.Object)
		path, _ := o["path"].(json.String)
		main, why := core.folder_arg(string(path))
		if main == "" || why != "" {
			res := core.fail(why != "" ? why : "Choose a main folder")
			ui_bridge_result(b, id, res)
			return res.error
		}
		chats, supplied := o["chats"].(json.String)
		choice := string(chats)
		if supplied && strings.trim_space(choice) == "" do choice = fmt.tprintf("%s/chats", main)
		default_path, _ := core.folder_arg(setup_create_path(os.get_env("HOME", context.temp_allocator)))
		create := main == default_path
		if res := ui_bridge_run(b, core.Set_Home_Dir{path = string(path), create = create, setup = true, setup_chats = choice}); !res.ok {
			ui_bridge_result(b, id, res)
			return res.error
		}
	case:
		// a window action (actions.odin: Settings' "Open…" rows, the palette's actions), run as the
		// user's click on it; the caller is bundled (ui_bridge_effects refuses any other)
		if action_by_id(id) == nil do return "not a native action of this window"
		if id == "files_collapse_all" || id == "files_refresh" || id == "files_reveal_finder" {
			if o, supplied := args.(json.Object); supplied {
				root := core.uv_files_root(state)
				if root == "" || root != string(o["root"].(json.String) or_else "") || !os.is_dir(root) {
					toast_show("The Files checkout changed. Reopen Quick switch and try again.", err = true)
					return ""
				}
			}
		}
		ui_bridge_action_run(id)
	}
	return ""
}

// Use the dispatching node's committed tree, not the placement string alone.
// The same picker is placed by the project library and by the sidebar menu.
@(private = "file")
job_project_placement :: proc(b: ^UI_Host_Bridge, node: uiir.Node_Id, place: string) -> bool {
	t := ui_bridge_tree(b)
	if t == nil || b.host.cur == nil || node == 0 do return false
	parts := strings.split(place, ":", context.temp_allocator)
	if len(parts) != 3 || parts[0] != "for" do return false
	project, ok := strconv.parse_u64(parts[1], 10)
	_, serial := strconv.parse_u64(parts[2], 10)
	if !ok || project == 0 || !serial do return false
	found := false
	for i := uit_index(t, node); i != 0; i = t.nodes[i].parent {
		n := &t.nodes[i]
		if !uit_trusted(t, n) do return false
		if n.component == 0 || int(n.component) > len(b.host.cur.components) do continue
		owner := b.host.cur.components[n.component - 1].id
		if n.id == node && owner != "deckhand.job_sheet" do return false
		if n.kind != .Slot do continue
		key := uiir.str_get(t, n.key)
		if owner == "deckhand.picker" && key == place && uiir.str_get(t, n.text) == "use:deckhand.job_sheet" do found = true
		if owner == "deckhand.sidebar" && strings.has_prefix(key, "project:") && !strings.has_prefix(key, fmt.tprintf("project:%d:", project)) do return false
	}
	return found
}

// The window replies only with success or failure; note contents never leave
// the local bundled VM through job_sheet's caller-visible result.
job_sheet_request :: proc(c: core.Job_Sheet) -> (core.Result, bool) {
	b := ui_bridge_live
	if b == nil || b.cfg.platform != "macos" do return core.fail("no local job sheet"), false
	if !c.open {
		if job_sheet_modal(dirty_only = true) do return core.fail("Save or discard your job changes first"), false
		ui_bridge_result(b, "job_form_close", {ok = true, data = `{}`})
	} else {
		if job_sheet_modal() do return core.fail("the job sheet is open (save or cancel it first)"), false
		if core.harness_run_holds_sheet() do return core.fail("an install is running"), false
		if core.folder_of(.Jobs) == "" do return core.fail("Set up a main folder first"), false
		if c.job != "" {
			args := make(json.Object, context.temp_allocator)
			args["job"] = json.String(c.job)
			res := job_sheet_result(b, "job_form_load", args)
			if !res.ok do return core.fail(res.error), false
			ui_bridge_result(b, "job_form_load", res)
		} else {
			owner, folder, why := core.job_owner_for_create(c.for_project != "" ? c.for_project : "none")
			if why != "" do return core.fail(why), false
			data, _ := json.marshal(struct {for_project, folder: string}{owner, folder}, allocator = context.temp_allocator)
			ui_bridge_result(b, "job_form_new", {ok = true, data = string(data)})
		}
	}
	return {ok = true}, true
}

// Read just the selected local note when its identity or revision changes.
// The window view is bundled-only. Keep this separate from last_result: a
// passive selection must never open a draft or overwrite a pending save.
@(private = "file")
job_panel_read :: proc(b: ^UI_Host_Bridge) {
	t := &b.shown
	id, path := "", ""
	if state.layout.left_tab == .All_Jobs {
		for &n in t.nodes {
			if n.kind != .Scroll || !uit_trusted(t, &n) do continue
			key := uiir.str_get(t, n.key)
			if !strings.has_prefix(key, "job_details:") do continue
			id = key[len("job_details:"):]
			for &row in state.jobs do if row.machine == 0 && row.id == id do path = row.path
			break
		}
	}
	stamp := u64(0)
	if path != "" do if info, err := os.stat(path, context.temp_allocator); err == nil && info.size <= core.JOB_NOTE_MAX {
		stamp = core.ui_view_hash(fmt.tprintf("%s\x00%s\x00%d:%d", id, path, time.time_to_unix_nano(info.modification_time), info.size))
	}
	if stamp == b.job_detail_stamp do return
	b.job_detail_stamp = stamp
	delete(b.job_detail, b.pending.allocator)
	b.job_detail = ""
	ui_bridge_window_gen += 1
	app.redraw = true
	if stamp == 0 do return
	bytes, err := os.read_entire_file(path, context.temp_allocator)
	if err != nil || len(bytes) > core.JOB_NOTE_MAX do return
	form, why := job_form_from_note(string(bytes))
	if why != "" do return
	form = core.job_form_steps(form, string(bytes))
	steps := form.steps[:form.n_steps]
	for &step in steps {
		if len(step.text) > uiir.MAX_TEXT do return
		step.text, step.name = core.redact_secrets(step.text), core.redact_secrets(step.name)
	}
	data, merr := json.marshal(struct {
		job, model, access, notify, timeout, max_turns: string,
		steps: []core.Job_Form_Step,
	}{id, core.redact_secrets(form.model), form.access, form.notify, form.timeout, form.max_turns, steps}, allocator = context.temp_allocator)
	if merr == nil do b.job_detail = strings.clone(string(data), b.pending.allocator)
}

// Only the bundled local sheet gets a full form, on demand. The jobs selector
// intentionally has a shortened, redacted prompt and is never a save source.
job_sheet_result :: proc(b: ^UI_Host_Bridge, action: string, args: json.Object) -> core.Result {
	if action == "job_schedule" {
		schedule := string(args["schedule"].(json.String) or_else "")
		line, ok := sched_next_text(schedule)
		data, _ := json.marshal(struct {schedule, line: string}{schedule, line}, allocator = context.temp_allocator)
		return {ok = ok, data = string(data)}
	}
	job := string(args["job"].(json.String) or_else "")
	path, base := "", ""
	hash := string(args["based_on"].(json.String) or_else "")
	if job != "" {
		for &row in state.jobs do if row.id == job && row.machine == 0 do path = row.path
		if path == "" do return core.fail("No such local job")
		// Live validation runs on every edit. Read the disk only on Load,
		// Preview and Save, never per keystroke.
		if action != "job_form_validate" && action != "job_form_parse" {
			bytes, err := os.read_entire_file(path, context.temp_allocator)
			if err != nil || len(bytes) > core.JOB_NOTE_MAX do return core.fail("Cannot read this job note")
			base = string(bytes)
			if action == "job_form_load" do hash = core.job_note_hash(base)
			else if core.job_note_hash(base) != hash do return core.fail(core.JOB_NOTE_STALE)
		}
	}
	note, raw := args["note"].(json.String)
	if action == "job_form_load" || action == "job_form_parse" {
		if action == "job_form_parse" do base = string(note)
		form, why := job_form_from_note(base)
		if why != "" do return core.fail(fmt.tprintf("%s: use Open in IDE", why))
		form = core.job_form_steps(form, base)
		for step in form.steps[:form.n_steps] do if len(step.text) > uiir.MAX_TEXT do return core.fail("This step is too long for the form. Use Open in IDE.")
		form.prompt, form.check, form.handoff = "", "", ""
		data, merr := json.marshal(struct {job, based_on: string, form: Job_Form}{job, hash, form}, allocator = context.temp_allocator)
		if merr != nil do return core.fail("Cannot open this job as a form")
		return {ok = true, data = string(data)}
	}
	if raw {
		if action == "job_form_validate" {
			d := core.job_parse(string(note), path != "" ? path : "/new.md", context.temp_allocator)
			return {ok = d.err == "", error = d.err, data = `{}`}
		}
		if action != "job_form_save" do return core.fail("Return to the form before previewing")
		return job_sheet_save(b, path, hash, string(note))
	}
	// Back to form adopts the edited text as the formatting base. The disk
	// revision above (and Job_Save's final check) is still the original one.
	if edited, ok := args["base_note"].(json.String); ok do base = string(edited)
	o, valid := args["form"].(json.Object)
	if !valid do return core.fail("Missing job form")
	steps, has := o["steps"].(json.Array)
	if !has || len(steps) == 0 || len(steps) > core.JOB_STEPS_MAX do return core.fail("A job needs 1 to 12 steps")
	data, merr := json.marshal(o, allocator = context.temp_allocator)
	f: Job_Form
	if merr != nil do return core.fail("Cannot read this form")
	if ok, why := core.atlas_wire_decode(string(data), &f); !ok do return core.fail(why)
	f.stepped, f.n_steps = true, len(steps)
	for step in f.steps[:f.n_steps] {
		if step.kind > .Handoff || step.from < 0 || step.from > core.JOB_STEPS_MAX do return core.fail("Invalid step")
	}
	if project := args["project_id"].(json.Integer) or_else 0; project > 0 {
		owner, ok := core.owner_project_value(u64(project))
		if !ok do return core.fail("No such project")
		f.for_project = owner
	}
	if f.folder == "" && job == "" {
		_, folder, err := core.job_owner_for_create(f.for_project)
		if err != "" do return core.fail(err)
		f.folder = folder != "" ? folder : "~"
	}
	text, why := "", ""
	as_note := bool(args["as_note"].(json.Boolean) or_else false)
	if base != "" {
		text, why = job_note_apply_form(base, f, check = !as_note)
	} else {
		id, date := core.job_new_id_date()
		if job == "" do f.disabled = false
		for &step in f.steps[:f.n_steps] do step.from = 0
		text, why = job_form_new_note(f, id, date, check = !as_note)
	}
	if action == "job_form_validate" {
		line, ok := sched_next_text(f.schedule)
		if why == "" do why = core.job_parse(text, path != "" ? path : "/new.md", context.temp_allocator).err
		hints := make([]string, f.n_steps, context.temp_allocator)
		for &hint, i in hints do hint = core.job_form_step_hint(f, i)
		data, _ := json.marshal(struct {schedule, line: string, valid: bool, hints: []string}{f.schedule, line, ok, hints}, allocator = context.temp_allocator)
		return {ok = why == "", error = why, data = string(data)}
	}
	if why != "" do return core.fail(why)
	if action == "job_form_preview" {
		if len(text) > uiir.MAX_TEXT do return core.fail("This note is too long for a preview")
		if !as_note {
			if d := core.job_parse(text, path != "" ? path : "/new.md", context.temp_allocator); d.err != "" do return core.fail(d.err)
		}
		out := strings.builder_make(context.temp_allocator)
		strings.write_string(&out, `{"note":`)
		core.json_quote(&out, text)
		strings.write_byte(&out, '}')
		return {ok = true, data = strings.to_string(out)}
	}
	if action != "job_form_save" do return core.fail("Unknown job form operation")
	return job_sheet_save(b, path, hash, text)
}

@(private = "file")
job_sheet_save :: proc(b: ^UI_Host_Bridge, path, hash, text: string) -> core.Result {
	cmd := core.Job_Save{path = path, based_on = hash, text = text}
	r := ui_bridge_run(b, cmd)
	if r.ok && core.replica_process && b == ui_bridge_live do core.ui_control_plane_note(cmd, r)
	return r
}

// A bundled Settings click, never a selector read. Only metadata goes to Lua;
// resolve a click again against this session's allowlist, never a supplied root.
@(private = "file")
ui_bridge_settings_files :: proc(b: ^UI_Host_Bridge, o: json.Object) -> core.Result {
	cs := core.cur()
	needs_session := cs == nil || cs.machine != 0 || cs.home
	session := state.current_session
	op := string(o["op"].(json.String) or_else "")
	path := string(o["path"].(json.String) or_else "")
	query := string(o["query"].(json.String) or_else "")
	page := int(o["page"].(json.Integer) or_else 0)
	if op != "" && u64(o["session"].(json.Integer) or_else 0) != session do return core.fail("Session changed. Browse configuration files again.")
	if len(query) > 512 || page < 0 || page > core.SETTINGS_FILTER_SCAN do return core.fail("Try a shorter search.")
	cwd := core.settings_project_cwd()
	rows := make([dynamic]core.Settings_File_Row, context.temp_allocator)
	for r in core.settings_file_rows() do if !core.settings_setting_row(r.path) do append(&rows, r)
	if dir := core.settings_project_pi(cwd); dir != "" {
		append(&rows, core.Settings_File_Row{group = "project", label = ".pi", path = dir, kind = .Folder, exists = true})
	}
	// A harness link narrows this same allowlist, including folder paging
	// and subsequent opens. Resolve account labels exactly, never as paths.
	if "group" in o || "account" in o {
		group := string(o["group"].(json.String) or_else "")
		h, ok := core.harness_from_id(group)
		if !ok || (group != "pi" && core.harness_spec(h).accounts.settings == nil) do return core.fail("Unknown harness file group.")
		if query != "" do return core.fail("Choose a harness or search files, not both.")
		all := !("account" in o)
		if !all {
			account := string(o["account"].(json.String) or_else "")
			if group == "pi" || account == "" do return core.fail("Unknown account.")
			accounts := core.claude_accounts(h)
			known := false
			for a in accounts do if a.label == account {known = true; break}
			if !known do return core.fail("Unknown account.")
			if len(accounts) > 1 do group = fmt.tprintf("%s:%s", group, account)
		}
		prefix := fmt.tprintf("%s:", group)
		filtered := make([dynamic]core.Settings_File_Row, context.temp_allocator)
		for r in rows do if r.group == group || all && strings.has_prefix(r.group, prefix) do append(&filtered, r)
		rows = filtered
	}
	files := make([dynamic]core.Settings_File_Row, context.temp_allocator)
	folder := ""
	switch op {
	case "open", "create":
		if needs_session do return core.fail("Open a session on this Mac to edit configuration files.")
		allowed := false
		for r in rows do if r.path == path && r.kind == .File {
			allowed = op == "create" ? r.create && !r.exists : r.exists
			break
		}
		if !allowed && op == "open" {
			for r in rows do if r.kind == .Folder && core.within(path, r.path) {
				if slice.contains(core.settings_scan_files({r}, ""), path) { allowed = true; break }
			}
		}
		if !allowed || core.settings_credential(path) do return core.fail("File no longer available. Refresh the list.")
		if op == "create" && !core.settings_create(path, open = false) do return core.fail(core.sf_error != "" ? core.sf_error : "Could not create this file.")
		if res := ui_bridge_run(b, core.Open_File{session = session, path = path}); !res.ok do return res
		if res := ui_bridge_run(b, core.Set_Focus{""}); !res.ok do return res
		return {ok = true, data = `{}`}
	case "folder":
		for r in rows do if r.kind == .Folder && r.path == path {
			folder = r.path
			for f in core.settings_scan_files({r}, "") {
				append(&files, core.Settings_File_Row{group = r.group, label = f[len(folder) + 1:], path = f, exists = true})
			}
			break
		}
		if folder == "" do return core.fail("Folder no longer available. Refresh the list.")
	case "":
		if query == "" do files = rows
		else do for h in core.settings_search(query, rows[:], deep = true) do if h.kind == .File do append(&files, h.row)
	case: return core.fail("Unknown configuration file request.")
	}
	Item :: struct {group, label, detail, path, display_path, op: string}
	PAGE :: 40
	data: struct {
		session: u64,
		query, folder: string,
		page, total: int,
		more, needs_session: bool,
		items: [dynamic]Item,
	}
	data.session, data.query, data.folder, data.total = session, query, folder, len(files)
	data.needs_session = needs_session
	data.page = min(page, max(0, len(files) - 1) / PAGE)
	data.items = make([dynamic]Item, context.temp_allocator)
	start := data.page * PAGE
	data.more = start + PAGE < len(files)
	for r in files[start:min(start + PAGE, len(files))] {
		verb := r.kind == .Folder ? "folder" : r.exists ? "open" : "create"
		append(&data.items, Item{core.settings_group_label(r.group, cwd), r.label, r.detail, r.path, core.path_tilde(r.path), verb})
	}
	text, err := json.marshal(data, allocator = context.temp_allocator)
	if err != nil do return core.fail("Could not list configuration files.")
	return {ok = true, data = string(text)}
}

@(private = "file")
ui_bridge_explorer_record :: proc(b: ^UI_Host_Bridge, root: string, kind: core.Files_Undo_Kind, paths: []string, froms: []string = nil) {
	if root == "" || len(paths) == 0 || root != core.uv_files_root(state) do return
	for path in paths do if path == root || !core.within(path, root) do return
	context.allocator = b.pending.allocator
	if core.files_undo_push(&b.explorer_undo, root, core.files_undo_make(kind, root, paths, froms)) != 0 do ui_bridge_window_gen += 1
}

// Resolve a bundled selection against the current checkout and page. Client text
// is never clipboard input, a destination outside the tree, or an undo handle.
@(private = "file")
ui_bridge_explorer_batch :: proc(b: ^UI_Host_Bridge, id: string, o: json.Object) -> string {
	context.allocator = b.pending.allocator
	root := strings.clone(core.uv_files_root(state), context.temp_allocator)
	session := state.current_session
	if id == "explorer_open_terminal" || id == "explorer_open_side" {
		path := string(o["path"].(json.String) or_else "")
		if !core.files_batch_paths(root, {path}, b.explorer_page) do return "Select the visible item again"
		if id == "explorer_open_terminal" {
			if !core.files_terminal_here(root) do return "Open the session's own checkout to start a terminal"
			dir := core.files_paste_target(root, path, core.path_kind(path) == .Dir)
			return ui_bridge_run(b, core.New_Shell_Tab{session = session, cwd = dir}).error
		}
		r := ui_bridge_run(b, core.Open_File{path = path})
		if !r.ok || r.pending || r.created_id == 0 do return r.error
		if s, tab, _ := find_tab(r.created_id); s != nil && core.pane_tab_count(s, tab.pane) > 1 {
			return ui_bridge_run(b, core.Split_Pane{pane = tab.pane, direction = .Right, tab_id = tab.id}).error
		}
		return ""
	}
	if id == "explorer_undo" {
		if b.copies.root != "" do return core.FS_COPY_RUNNING
		u := core.files_undo_top(&b.explorer_undo, root)
		if u == nil || u.serial != u64(o["serial"].(json.Integer) or_else 0) do return "Nothing to undo here"
		defer ui_bridge_window_gen += 1
		if why := core.files_undo_check(u^, root); why != "" {
			core.files_undo_pop(&b.explorer_undo)
			return fmt.tprintf("Not undone: %s", why)
		}
		for cmd, i in core.files_undo_commands(u^) {
			if state.current_session != session || root != core.uv_files_root(state) || state.layout.left_tab != .Files {
				core.files_undo_keep_rest(&b.explorer_undo, i)
				return fmt.tprintf("Put back %d; checkout changed", i)
			}
			r := ui_bridge_run(b, cmd)
			if !r.ok || r.pending {
				if i == 0 do core.files_undo_pop(&b.explorer_undo)
				else do core.files_undo_keep_rest(&b.explorer_undo, i)
				if r.error == "needs_confirmation" do return "" // the core's bar owns this request
				return fmt.tprintf("Undone %d; stopped: %s", i, r.error)
			}
		}
		toast_show(core.files_undo_done_text(u^))
		core.files_undo_pop(&b.explorer_undo)
		return ""
	}
	a, _ := o["paths"].(json.Array)
	if len(a) < (id == "explorer_copy_paths" || id == "explorer_insert" ? 1 : 2) || len(a) > core.UI_VIEW_FILES_MAX do return "Invalid selection"
	paths := make([]string, len(a), context.temp_allocator)
	for x, i in a do paths[i] = string(x.(json.String) or_else "")
	dir := string(o["dir"].(json.String) or_else "")
	if id == "explorer_import" {
		if root == "" || !core.within(dir, root) || !os.is_dir(dir) do return "Not in this checkout"
		for path in paths do if !filepath.is_abs(path) || core.within(dir, path) do return "Invalid drop"
		copies := core.files_finder_drop_copies(paths, dir)
		items := make([]core.Files_Copy_Item, len(copies), context.temp_allocator)
		for it, i in copies do items[i] = {it.from, it.to, true}
		return ui_bridge_copies_start(b, root, items)
	}
	if !core.files_batch_paths(root, paths, b.explorer_page) do return "Selection changed. Select the items again."
	if id == "explorer_insert" {
		cmd, why := core.files_insert_paths(root, paths, o)
		if why != "" do return why
		return ui_bridge_run(b, cmd).error
	}
	if id == "explorer_copy_paths" {
		if win_os.set_clipboard == nil do return "Clipboard unavailable"
		quote := bool(o["quote"].(json.Boolean) or_else false)
		rel := bool(o["relative"].(json.Boolean) or_else false)
		for &p in paths {
			if rel do p = p[len(root)+1:]
			if quote do p = core.drop_shell_quote(p)
		}
		win_os.set_clipboard(strings.join(paths, quote ? " " : "\n", context.temp_allocator))
		return ""
	}
	items, err := core.files_batch_plan(root, dir, paths, id == "explorer_move")
	if err != "" do return err
	if id == "explorer_move" {
		paths, froms := make([]string, len(items), context.temp_allocator), make([]string, len(items), context.temp_allocator)
		done := 0
		defer {ui_bridge_explorer_record(b, root, .Move, paths[:done], froms[:done])}
		for m, i in items {
			if state.current_session != session || root != core.uv_files_root(state) || state.layout.left_tab != .Files do return fmt.tprintf("Moved %d; checkout changed", i)
			r := ui_bridge_run(b, core.Rename_Path{from = m.from, to = m.to})
			if !r.ok || r.pending do return fmt.tprintf("Moved %d of %d: %s", i, len(items), r.error)
			paths[i], froms[i] = m.to, m.from
			done += 1
		}
		toast_show(fmt.tprintf("Moved %d items", len(items)))
		return ""
	}
	return ui_bridge_copies_start(b, root, items)
}

@(private = "file")
ui_bridge_copies_start :: proc(b: ^UI_Host_Bridge, root: string, items: []core.Files_Copy_Item) -> string {
	if root == "" || len(items) == 0 do return "No destination"
	for it in items do if !core.within(it.to, root) || it.to == root do return "Not in this checkout"
	c := &b.copies
	if c.root != "" do return core.FS_COPY_RUNNING
	alloc := runtime.heap_allocator()
	c.root, c.sock, c.session = strings.clone(root, alloc), rawptr(client.sock), state.current_session
	c.items = make([]core.Files_Copy_Item, len(items), alloc)
	for it, i in items do c.items[i] = {strings.clone(it.from, alloc), strings.clone(it.to, alloc), it.unique}
	app.redraw = true
	return ""
}

// fs_copy runs one worker at a time. Continue only on this window's exact
// Finished event in this checkout; never answer a confirmation on its behalf.
UI_Bridge_Copies :: struct {
	root: string,
	sock: rawptr,
	session, request: u64,
	in_call: bool, // submitting the queued item; even an initialized empty map compares equal to nil
	early: map[u64]core.Result,
	items: []core.Files_Copy_Item,
	completed: [dynamic]core.Files_Undo_Item,
	done, skipped: int,
}

@(private = "file")
ui_bridge_copies_clear :: proc(c: ^UI_Bridge_Copies) {
	if c.root == "" do return
	context.allocator = runtime.heap_allocator()
	for it in c.items {
		delete(it.from)
		delete(it.to)
	}
	delete(c.items)
	core.files_undo_free({items = c.completed[:]})
	delete(c.root)
	c^ = {}
}

@(private = "file")
ui_bridge_copies_step :: proc(b: ^UI_Host_Bridge) {
	c := &b.copies
	if c.root == "" do return
	if c.session != state.current_session || c.sock != rawptr(client.sock) || state.layout.left_tab != .Files || c.root != core.uv_files_root(state) {
		toast_show(fmt.tprintf("Copy stopped: changed checkout or view (%d of %d completed)", c.done, len(c.items)), err = true)
	} else if c.request != 0 {
		return
	} else if c.done == len(c.items) {
		if c.done > 1 || c.skipped > 0 {
			msg := c.done == 1 ? "Copied 1 item" : fmt.tprintf("Copied %d items", c.done)
			if c.skipped > 0 do msg = fmt.tprintf("%s; %d skipped", msg, c.skipped)
			toast_show(msg)
		}
	} else {
		it := c.items[c.done]
		previous := b.query_request
		c.in_call = true
		c.early = make(map[u64]core.Result, context.temp_allocator)
		r := ui_bridge_bundled(b, core.Fs_Copy{from = it.from, to = it.to, unique = it.unique})
		early := c.early
		c.early = nil
		c.in_call = false
		if r.pending && r.remote == 0 && b.query_request != 0 && b.query_request != previous && b.query_type == "fs_copy" {
			c.request = b.query_request
			if result, ok := early[c.request]; ok do ui_bridge_finished(core.Finished_Event{request_id = c.request, result = result})
			return
		}
		toast_show(fmt.tprintf("Copied %d of %d; stopped: %s", c.done, len(c.items), r.error), err = true)
	}
	ui_bridge_copies_finish(b)
}

@(private = "file")
ui_bridge_copies_finish :: proc(b: ^UI_Host_Bridge) {
	c := &b.copies
	if len(c.completed) > 0 && c.root == core.uv_files_root(state) {
		context.allocator = b.pending.allocator
		core.files_undo_push(&b.explorer_undo, c.root, {kind = .Copy, root = strings.clone(c.root), items = c.completed[:]})
		c.completed = nil // the stack owns the stamped items now
		ui_bridge_window_gen += 1
	}
	ui_bridge_copies_clear(c)
}

// Runs a window action for the bridge (action_run; a test replaces it to see what ran).
ui_bridge_action_run: proc(id: string) = proc(id: string) {action_run(id)}

ui_bridge_search_step :: proc(s: ^core.Ui_Search) {
	if s.root == "" || s.next < 0 do return
	if core.ui_search_step(s, core.uv_files_root(state)) do ui_bridge_window_gen += 1
	if s.root != "" && s.next >= 0 do app.redraw = true
}

// ---- the live window ----

// Starts the live bridge at the end of init, once the data dir is migrated and chosen
// (core.home_root: test mode's build/test-data too), the core is up (in process or attached) and
// its mod host has scanned. It lives as long as the window: the heap's, whoever calls (a first
// ui_layout before it, as in a test, starts it).
ui_bridge_live_start :: proc() {
	if ui_bridge_live != nil do return
	context.allocator = runtime.heap_allocator()
	b := new(UI_Host_Bridge)
	desk_log_open()
	ui_bridge_init(b, {ui_dir = core.ui_host_ui_dir_find(), data_dir = core.home_root, mods_of = ui_bridge_live_mods, profile = uilua.PROFILE_DESKTOP})
	ui_bridge_live = b
}

// The live window's running mods, read again at every watch tick (core.mods_running_ui: approved,
// running, not drifted, their folder on disk still the approved bytes). With a separate core the
// mod host is that process's: none here (fail closed) until the core sends them over the link.
ui_bridge_live_mods :: proc() -> []UI_Bridge_Mod {
	if client_separate() do return nil
	running := core.mods_running_ui()
	out := make([]UI_Bridge_Mod, len(running), context.temp_allocator)
	for m, i in running do out[i] = {m.id, m.caps, m.files}
	return out
}

ui_bridge_live_stop :: proc() {
	if ui_bridge_live == nil do return
	desk_flush(force = true)
	uilua.diag_observer = nil
	core.log_file_close(&desk_log)
	ui_bridge_destroy(ui_bridge_live)
	free(ui_bridge_live)
	ui_bridge_live = nil
}

// The live window's layout (ui_layout in tree mode): the views, a reload the watch found, the
// tree, and the host's own overlays and confirmation bar over it. The tree, its dialogs and menus
// included, is laid out below the confirmation bar (host_bars_h: none, no room), so the bar never
// covers a node of it: host_bars_check.
ui_bridge_live_layout :: proc(w, h: f32) -> clay.ClayArray(clay.RenderCommand) {
	if ui_bridge_live == nil do ui_bridge_live_start()
	b := ui_bridge_live
	ui_bridge_watch(b)
	ui_bridge_search_step(&b.search)
	ui_bridge_copies_step(b)
	point := px(1) * max(1, font_config.ui_pt / 13)
	started := desk_stamp()
	top := min(host_bars_h(), h)
	resized := uilua.host_set_width(&b.host, int(w / point), int((h - top) / point))
	if !ui_bridge_sync_views(b, state) && resized {
		uilua.host_update(&b.host)
		if ui_bridge_any_stale_used(b) do ui_bridge_sync_views(b, state)
	}
	desk_measure(.ViewSync, started)
	started = desk_stamp()
	cmds, _, err := ui_bridge_frame(b, ui_layout_pass, {0, top, w, h - top}, ui_bridge_host_overlays) // (ui.odin)
	desk_measure(.Layout, started)
	if err != "" do desk_error("layout_failed")
	when core.TEST_HOOKS do if err != "" do surface_registry_report(fmt.tprintf("ui bridge: %s", err))
	when core.TEST_HOOKS do surface_registry_report(host_bars_check(&b.tree_state, w))
	ui_bridge_drain(b) // what the commit queued runs now, never after the frame's free_all
	if id := b.save_after_change; id != 0 {
		b.save_after_change = 0
		s := &b.tree_state
		if it, ok := s.items[id]; ok && s.tree != nil && s.top_modal != 0 && it.modal == s.top_modal {
			n := &s.tree.nodes[it.index]
			if .Save_Key in n.flags && .Disabled not_in n.flags && uit_trusted(s.tree, n) {
				uit_activate(s, id, &it)
				ui_bridge_drain(b)
				app.redraw = true
			}
		}
	}
	// an overlay opened by any way (⌘K, a menu, an action, a command): its first field takes the
	// keyboard once laid out; one closed wants nothing any more
	// (Settings and its keyboard section, ⌘/, are one overlay: a section clicked there keeps the keyboard where it is)
	settings_pane :: proc(w: string) -> bool {return core.settings_focus(w) || w == "shortcuts"}
	if state.focus_widget != ui_bridge_overlay_seen {
		if core.ui_focus_widget(ui_bridge_overlay_seen) == "settings" && (ui_bridge_requested.id == "claude_status_settings" || strings.has_prefix(ui_bridge_requested.id, "settings:")) do ui_bridge_request("")
		if core.ui_focus_widget(ui_bridge_overlay_seen) == "palette" && ui_bridge_requested.id == "open_file" do ui_bridge_request("")
		same := settings_pane(state.focus_widget) && settings_pane(ui_bridge_overlay_seen)
		delete(ui_bridge_overlay_seen, runtime.heap_allocator())
		ui_bridge_overlay_seen = strings.clone(state.focus_widget, runtime.heap_allocator())
		if !same do ui_bridge_field_want = lua_overlay_focused()
	}
	if ui_bridge_field_want && ui_bridge_field_focus_first(b) do ui_bridge_field_want = false
	ui_bridge_focus_try(b)
	return cmds
}

// Number the open-session rows in the committed navigator, not a second sort
// of State. Pinned/Recent shortcuts and a machine group can show the same id.
ui_bridge_sessions :: proc() -> (ids: [6]u64) {
	b := ui_bridge_live
	if b == nil || !b.has_shown do return core.sidebar_session_keys()
	t := &b.shown
	// The filter belongs only to the expanded navigator. A collapsed Bridge
	// still draws waiting rows, but shouldn't assign shortcuts to those alone.
	expanded := false
	count := 0
	for node in b.tree_state.order {
		it := b.tree_state.items[node]
		if !it.focus || it.role != .Node do continue
		n := &t.nodes[it.index]
		if !uit_trusted(t, n) do continue
		key := uiir.str_get(t, n.key)
		if n.kind == .Field && key == "filter" {
			for p := n.parent; p != 0; p = t.nodes[p].parent do if uiir.str_get(t, t.nodes[p].key) == "deckhand.sidebar" do expanded = true
		}
		if n.kind != .Button || !strings.has_prefix(key, "session:") do continue
		id, ok := strconv.parse_u64(key[len("session:"):])
		if !ok || id == 0 || slice.contains(ids[:count], id) do continue
		for p := n.parent; p != 0; p = t.nodes[p].parent {
			if uiir.str_get(t, t.nodes[p].key) != "deckhand.sidebar" do continue
			ids[count] = id
			count += 1
			if count == len(ids) do return expanded ? ids : core.sidebar_session_keys()
			break
		}
	}
	return expanded ? ids : core.sidebar_session_keys()
}

// A field of the tree an action gives the keyboard to (⌥⇧⌘F: the Bridge's session filter), by
// its key under a component's node; done once it is laid out, dropped when it is still not there
// after UI_BRIDGE_FOCUS_LAYOUTS layouts (the sidebar collapsed, no sidebar in the slot): it never
// takes the keyboard later (Show clicked while typing in a terminal).
ui_bridge_focus_req: struct {
	under, key: string, // literals
	layouts:    int, // the layouts that did not find it
	select_all: bool,
}

UI_BRIDGE_FOCUS_LAYOUTS :: 2

ui_bridge_focus_want :: proc(under, key: string, select_all := false) {
	ui_bridge_focus_req = {under, key, 0, select_all}
	app.redraw = true
}

// After a layout: the requested field takes the focus, or the request ages (and expires).
ui_bridge_focus_try :: proc(b: ^UI_Host_Bridge) {
	r := &ui_bridge_focus_req
	if r.key == "" do return
	r.layouts += 1
	if ui_bridge_focus_key(b, r.under, r.key) {
		if r.select_all do if f, ok := &b.tree_state.fields[b.tree_state.focused]; ok do tf_select_all(&f.field)
		r^ = {}
	} else if r.layouts >= UI_BRIDGE_FOCUS_LAYOUTS do r^ = {}
}

// Focus the requested field or bundled button below a component's placement.
ui_bridge_focus_key :: proc(b: ^UI_Host_Bridge, under, key: string) -> bool {
	if b == nil || !b.has_shown do return false
	t := &b.shown
	for &n, i in t.nodes {
		if i == 0 || uiir.str_get(t, n.key) != key do continue
		if n.kind != .Field && !(n.kind == .Button && uit_trusted(t, &n)) do continue
		inside := false
		for p := n.parent; p != 0 && !inside; p = t.nodes[p].parent do inside = uiir.str_get(t, t.nodes[p].key) == under
		if !inside do continue
		it, ok := b.tree_state.items[n.id]
		if !ok || !it.focus do continue
		ui_tree_focus(&b.tree_state, n.id)
		app.redraw = true
		return b.tree_state.focused == n.id
	}
	return false
}

// A Lua overlay just opened by its focus (lua_overlay_toggle: ⌘K, the menus): its first field
// takes the keyboard once it is laid out.
ui_bridge_field_want: bool
@(private = "file")
ui_bridge_overlay_seen: string // the focus widget at the last layout (owned, the process's heap: it outlives any one caller's allocator)

ui_bridge_focus_field_want :: proc() {ui_bridge_field_want = true}

// The first field in a modal dialog of the tree, in focus order, gets the focus. True: one did.
@(private = "file")
ui_bridge_field_focus_first :: proc(b: ^UI_Host_Bridge) -> bool {
	if b == nil do return false
	for id in b.tree_state.order {
		it, ok := b.tree_state.items[id]
		if !ok || it.modal == 0 || !it.focus || b.tree_state.tree == nil do continue
		// a field (its draft is made as it takes the focus: none is kept before)
		if it.role != .Node || int(it.index) >= len(b.tree_state.tree.nodes) || b.tree_state.tree.nodes[it.index].kind != .Field do continue
		ui_tree_focus(&b.tree_state, id)
		app.redraw = true
		return true
	}
	return false
}

ui_bridge_interactive_rect :: proc(view: u64) -> ([4]f32, bool) {
	idx, ok := surface_registry.by_view[view]
	if !ok || !surface_registry.surfaces[idx].interactive do return {}, false
	return surface_rect(view)
}

// Each pane's rect from where the tree placed its tab's surface (the terminals fit to them). No
// session yet: the work area (ui_bridge_work_area), so a launch's first session
// (app.pending_start) still starts.
ui_bridge_live_panes :: proc() {
	app.pane = {}
	// the panes' area: the room and ratio checks' (panes_commands.odin), a pane not placed yet's (tab_rect)
	app.centre = ui_bridge_work_area(ui_bridge_live)
	core.pane_centre_set(app.centre.z, app.centre.w, app.dpi)
	// Drawing and fitting the relayed terminal use the visible session, not just a local one.
	cs := core.cur_view()
	if cs == nil {
		app.pane = app.centre
		return
	}
	// p.frame: its surface; p.rect: below its bars there, where its tab's content draws (pane_chrome.odin);
	// a pane whose tab is not on screen (Atlas's page stands in for the panes, a zoom hides it) has
	// none: no press or wheel falls through to a terminal the user cannot see (pane_at, in_pane)
	for &p in core.visible_tree(cs).panes {
		if r, vis := ui_bridge_interactive_rect(p.active); vis {
			p.frame = r
			p.rect = r
			if c, ok := pane_content_rect(&p); ok do p.rect = c
			if app.pane.z == 0 do app.pane = p.rect
		} else {
			p.frame, p.rect = {}, {}
		}
	}
	if t := core.active_tab_view(); t != nil {
		if r, vis := ui_bridge_interactive_rect(t.id); vis {
			app.pane = r
			if p := core.session_focused_pane(cs); p != nil {
				if len(core.visible_tree(cs).panes) == 0 do p.rect, p.frame = r, r
				if c, ok := pane_content_rect(p); ok do app.pane = c
			}
		}
	}
	if app.pane.z > 0 do panes_fit_terms()
}

// Where a session's panes go, from what the tree laid out (no key names: any root): the surfaces
// the registry has (visible now, else their last placed rect), else the box of the tree's
// role = "main" landmark node (the desk's work row). {} when there is none.
ui_bridge_work_area :: proc(b: ^UI_Host_Bridge) -> (r: [4]f32) {
	join :: proc(a, b: [4]f32) -> [4]f32 {
		if a.z <= 0 do return b
		x, y := min(a.x, b.x), min(a.y, b.y)
		return {x, y, max(a.x + a.z, b.x + b.z) - x, max(a.y + a.w, b.y + b.w) - y}
	}
	for s in surface_registry.surfaces do if s.visible && s.interactive do r = join(r, s.rect)
	if r.z > 0 do return
	for s in surface_registry.surfaces do if s.last_rect.z > 0 do r = join(r, s.last_rect)
	if r.z > 0 || !b.has_shown do return
	main_role := u8(0)
	for name, i in lua.UI_ROLE_NAMES do if name == "main" do main_role = u8(i)
	for n, i in b.shown.nodes do if i > 0 && main_role != 0 && n.sem.role == main_role {
		d := clay.GetElementData(ui_tree_elem(&b.tree_state, n.id))
		if d.found do return {d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}
	}
	return
}

// A background open_file with no explicit session goes to Atlas. Never fall back to
// the active workspace, a matching basename, or a tab whose number happens to match.
instructions_editor :: proc(doc: u64) -> ^Editor {
	if doc == 0 || state == nil || state.home == 0 do return nil
	if home := core.find_session(state.home); home != nil do for &tab in home.tabs {
		if e := editor_of(tab.id); e != nil && u64(e.doc) == doc do return e
	}
	return nil
}

@(private = "file")
ui_bridge_instructions_modal :: proc(b: ^UI_Host_Bridge) -> bool {
	s := &b.tree_state
	if s.top_modal == 0 || s.tree == nil do return false
	i := uit_index(s.tree, s.top_modal)
	return i != 0 && uit_trusted(s.tree, &s.tree.nodes[i]) && .Replace_Parent in s.tree.nodes[i].flags
}

// A bar field borrows the modal's keyboard, never State.focus_widget. The
// visible top layer and its bundled provider are checked again at input time.
ui_bridge_modal_editor :: proc(b: ^UI_Host_Bridge, ev: ^sapp.Event = nil) -> ^Editor {
	if b == nil || b.cfg.platform != "macos" do return nil
	s := &b.tree_state
	if s.top_modal == 0 || s.tree == nil || s.popup != 0 do return nil
	pointer := ev != nil && (ev.type == .MOUSE_DOWN || ev.type == .MOUSE_UP || ev.type == .MOUSE_MOVE || ev.type == .MOUSE_SCROLL)
	shortcut := ev != nil && ev.type == .KEY_DOWN && ev.modifiers & sapp.MODIFIER_SUPER != 0 && (ev.key_code == .F || ev.key_code == .G || ev.key_code == .L)
	for id, m in s.embedded {
		it, ok := s.items[id]
		if !ok || !m.seen || m.clip.z <= 0 || m.clip.w <= 0 || it.modal != s.top_modal || !uit_trusted(s.tree, &s.tree.nodes[it.index]) do continue
		e := uit_editor_get(m)
		if e == nil || e.modal_node != u64(id) do continue
		if pointer {
			r := m.clip
			if !e.dragging && !app.field_drag && (ev.mouse_x < r.x || ev.mouse_x >= r.x+r.z || ev.mouse_y < r.y || ev.mouse_y >= r.y+r.w) do continue
		} else if s.focused != id && (s.focused in s.embedded || s.focused in s.fields && !shortcut) do continue
		return e
	}
	return nil
}

editor_modal_active :: proc(e: ^Editor) -> bool {
	return e != nil && ui_bridge_modal_editor(ui_bridge_live) == e
}

// The same Change intent as a plain field. Use the latest local generation
// when several keystrokes land between two frames (including Undo and IME).
ui_bridge_editor_changed :: proc(e: ^Editor, before: u64) {
	if e.gen == before || e.tab_id != 0 || !editor_modal_active(e) do return
	b := ui_bridge_live
	s := &b.tree_state
	s.key_tree = ui_bridge_key_tree(b)
	defer s.key_tree = nil
	uit_dispatch(s, s.items[uiir.Node_Id(e.modal_node)].index, .Change, tb_text(&e.buf, context.temp_allocator))
	ui_bridge_drain(b)
}

@(private = "file")
ui_bridge_editor_event :: proc(b: ^UI_Host_Bridge, e: ^Editor, ev: ^sapp.Event) -> bool {
	context.allocator = runtime.heap_allocator()
	before := e.gen
	defer ui_bridge_editor_changed(e, before)
	if ev.type == .MOUSE_DOWN || ev.type == .KEY_DOWN && b.tree_state.focused in b.tree_state.fields {
		ui_tree_focus(&b.tree_state, uiir.Node_Id(e.modal_node))
		ui_bridge_drain(b)
	}
	#partial switch ev.type {
	case .MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL:
		if ev.type == .MOUSE_DOWN {
			if ev.mouse_button == .LEFT && editor_bar_click(e, ev.mouse_x, ev.mouse_y) {
				if _, _, box := editor_focused_field(e); e.modal_focus != "" && inside(box, ev.mouse_x, ev.mouse_y) do surface_field_event(ev)
				return true
			}
			if !inside(ed_cid(e, "ed_body"), ev.mouse_x, ev.mouse_y) do return true
			e.modal_focus = ""
		}
		if app.field_drag && e.modal_focus != "" && surface_field_event(ev) do return true
		if v := e.modal_preview; v != nil {
			if ev.type == .MOUSE_SCROLL do md_preview_scroll(v, ev, scroll_info_current())
			return true
		}
	case .KEY_DOWN, .KEY_UP, .CHAR, .CLIPBOARD_PASTED:
		if ev.key_code == .ESCAPE && e.bar == .None do return false
		if ev.modifiers & sapp.MODIFIER_SUPER != 0 && ev.key_code == .S do return false // Lua's Save
		if e.bar != .None && ev.key_code == .ESCAPE && ev.type == .KEY_DOWN do return editor_bar_key(e, ev)
		if e.modal_focus != "" do return editor_bar_key(e, ev) || surface_field_event(ev)
		if v := e.modal_preview; v != nil do return md_preview_event(v, e, ev) || ev.type != .KEY_DOWN
	case: return false
	}
	return editor_event(e, ev, settings = true)
}

// Setup has one non-tab terminal. While it runs, the sheet contains only
// this terminal and a disabled Close. A covering modal never lends it keys.
@(private = "file")
ui_bridge_install_surface :: proc(b: ^UI_Host_Bridge) -> uiir.Node_Id {
	id := core.harness_run.term_id
	s := &b.tree_state
	if id == 0 || state.focus_widget != "setup" || b.cfg.platform != "macos" || s.top_modal == 0 || s.tree == nil do return 0
	for &entry in surface_registry.surfaces {
		if entry.view != id || !entry.visible || entry.interactive || entry.kind != .Terminal || entry.layer != .Modal || entry.clip.z < 1 || entry.clip.w < 1 do continue
		it, ok := s.items[entry.node]
		if !ok || it.modal != s.top_modal do continue
		n := &s.tree.nodes[it.index]
		if uit_trusted(s.tree, n) && .Mirror in n.flags && n.surface.view_kind == 1 && uiir.str_get(s.tree, n.key) == "install-terminal" do return entry.node
	}
	return 0
}

// The live window's surfaces, after the tree's chrome: the panes' tabs where the tree placed them.
ui_bridge_draw_surfaces :: proc(layer: Layer, owner: uiir.Node_Id) {
	if b := ui_bridge_live; b != nil && b.tree_state.tree != nil {
		if layer == .Modal && owner == b.tree_state.top_modal {
			s := &b.tree_state
			for id, m in s.embedded {
				if s.items[id].modal != owner do continue
				e := uit_editor_get(m)
				if e == nil do continue
				body, ok := uit_box(ed_cid(e, "ed_body"))
				r := uit_meet(body, m.clip)
				if !ok || r.z <= 0 || r.w <= 0 do continue
				if v := e.modal_preview; v != nil do md_draw(v, e, r.x, r.y, r.z, r.w)
				else do editor_draw(e, r.x, r.y, r.z, r.w, settings = true)
			}
		}
		for &entry in surface_registry.surfaces {
			if !entry.visible || entry.interactive || entry.kind != .Terminal || entry.layer != layer do continue
			it, ok := b.tree_state.items[entry.node]
			if !ok || (layer != .Surfaces && it.owner != owner) do continue
			n := &b.tree_state.tree.nodes[it.index]
			if !uit_trusted(b.tree_state.tree, n) || .Mirror not_in n.flags || n.surface.view_kind != 1 do continue
			install := entry.view == core.harness_run.term_id && entry.node == ui_bridge_install_surface(b)
			if _, tab, _ := find_tab(entry.view); tab == nil && !install do continue
			clip := entry.clip
			if clip.z < 1 || clip.w < 1 do continue
			if v := term_view_of(entry.view); v != nil && v.gt != nil {
				// Setup owns its PTY; an ordinary mirror only borrows a tab's grid.
				if install do term_fit_rect(entry.view, entry.rect.x, entry.rect.y, entry.rect.z, entry.rect.w)
				// Never fit the PTY to Peek, even when its real pane is off screen.
				mirror := v^
				mirror.x, mirror.y, mirror.w, mirror.h = entry.rect.x, entry.rect.y, entry.rect.z, entry.rect.w
				mirror.focused = install && core.harness_run.status == .Running
				sgl.end()
				sgl.scissor_rect(i32(clip.x), i32(clip.y), i32(clip.z), i32(clip.w), true)
				sgl.begin_quads()
				term_draw(&mirror)
				sgl.end()
				sgl.scissor_rect(0, 0, 1 << 15, 1 << 15, true)
				sgl.begin_quads()
			}
		}
	}
	if layer != .Surfaces do return
	t := active_view()
	typing := state.focus_widget == "" && !ui_bridge_field_focused()
	cs := core.cur_view()
	if cs != nil && len(core.visible_tree(cs).panes) > 1 {
		panes_draw(cs, t, typing)
	} else if p := core.session_focused_pane(cs); p != nil {
		pane_draw(p, t, typing)
	}
}

// A host overlay with the input (ahead of the tree, keys and pointer alike): the palette, a menu,
// the picker, a mod's prompt, the confirmation bar with the keyboard. (Its layer also blocks the
// tree's regions: ui_bridge_host_overlays.)
ui_bridge_overlay_active :: proc() -> bool {
	return menu.open || ed_outline.open || mod_prompt_open() || confirm_bar_is_focused()
}

// A local file drop goes only to the hit target's bundled intent. Elsewhere
// the window keeps its normal Open in IDE behavior.
ui_bridge_drop_files :: proc(x, y: f32, paths: []string) -> bool {
	b := ui_bridge_live
	if b == nil do return false
	s := &b.tree_state
	if ui_bridge_overlay_active() || s.top_modal != 0 || s.popup != 0 do return true
	i := ui_tree_drop_target(s, x, y, finder = true)
	if i == 0 do return false
	// A row may participate in local drags without taking Finder paths.
	n := &s.tree.nodes[i]
	a := s.tree.actions[n.events[.Drop]]
	v, err := jg.parse_string(uiir.str_get(s.tree, a.args_json), .JSON, true, context.temp_allocator)
	o, ok := v.(json.Object)
	if err != nil || !ok do return false
	if bool(o["ignore_files"].(json.Boolean) or_else false) do return true // Inspector: no window fallback
	if !bool(o["accept_files"].(json.Boolean) or_else false) do return false
	folders := n.kind == .Slot && bool(o["folders_only"].(json.Boolean) or_else false)
	terminal := n.kind == .Surface && n.surface.kind == .Terminal
	tree := uiir.str_get(s.tree, a.id) == "drop_row"
	if len(paths) == 0 do return true
	if tree && len(paths) > core.UI_VIEW_FILES_MAX {
		toast_show("Too many items for one drop", err = true)
		return true
	}
	if !folders && !terminal && !tree && len(paths) != 1 {
		toast_show("Drop a single file to open it", err = true)
		return true
	}
	cleaned := make([]string, len(paths), context.temp_allocator)
	for p, j in paths {
		path := strings.trim_right(p, "/")
		clean, _ := filepath.clean(path, context.temp_allocator)
		if !filepath.is_abs(path) || clean != path || !utf8.valid_string(path) || core.one_line(path, context.temp_allocator) != path {
			toast_show("Not dropped: invalid path", err = true)
			return true
		}
		cleaned[j] = path
	}
	payload := strings.builder_make(context.temp_allocator)
	switch {
	case folders:
		strings.write_string(&payload, `{"folders":[`)
		first := true
		for path in cleaned do if os.is_dir(path) {
			if !first do strings.write_byte(&payload, ',')
			uilua.json_str(&payload, path)
			first = false
		}
		if first do return true
		strings.write_byte(&payload, ']')
	case terminal:
		// Only this exact interactive surface, still showing a live local tab.
		// Never fall back to the focused tab, or to a mirror or last-known rect.
		idx, placed := surface_registry.by_view[n.surface.view]
		if !placed do return true
		entry := &surface_registry.surfaces[idx]
		tab := core.pane_tab(core.cur(), pane_at(x, y))
		if !entry.visible || !entry.interactive || entry.node != n.id || tab == nil || tab.machine != 0 ||
		   tab.id != n.surface.view || tab.id != u64(o["tab_id"].(json.Integer) or_else 0) || !tab.has_term || tab.status != .Running {
			return true
		}
		text, why := core.pane_drop_text(.Paste_Path, .Terminal, cleaned)
		if why != "" {
			toast_show(fmt.tprintf("Not dropped: %s", why), err = true)
			return true
		}
		strings.write_string(&payload, `{"text":`)
		uilua.json_str(&payload, text)
	case tree && len(cleaned) > 1:
		strings.write_string(&payload, `{"files":[`)
		for path, j in cleaned {
			if j > 0 do strings.write_byte(&payload, ',')
			uilua.json_str(&payload, path)
		}
		strings.write_byte(&payload, ']')
	case:
		strings.write_string(&payload, `{"file":`)
		uilua.json_str(&payload, cleaned[0])
	}
	strings.write_byte(&payload, '}')
	uit_dispatch(s, i, .Drop, strings.to_string(payload))
	ui_bridge_drain(b)
	app.redraw = true
	return true
}

// A split handle of the tree is being dragged (the terminals' resize is throttled meanwhile).
ui_bridge_split_dragging :: proc() -> bool {
	b := ui_bridge_live
	return b != nil && b.tree_state.drag != 0
}

// A native widget has the keyboard: a surface bar's field that surface_focused_field serves
// (pane_chrome.odin: a browser's address, find and prompt, a terminal's find, a page comment, the
// editor's find, replace and go-to). Never another focus name (a Lua dialog's, or one no native
// widget draws any more: the tree's fields keep the keys then).
native_widget_focused :: proc() -> bool {
	switch state.focus_widget {
	case "browser_url", "browser_find", "browser_prompt", "term_find", "comment_new", "editor_find", "editor_replace", "editor_goto":
		return true
	}
	return false
}

// Answer is an Inspector dialog, not a focus_widget. Only the top bundled
// dialog can claim its shortcuts or contain the terminal's keys.
@(private = "file")
ui_bridge_answer_dialog :: proc(b: ^UI_Host_Bridge) -> ^uiir.Node {
	if b == nil do return nil
	s := &b.tree_state
	if s.top_modal == 0 || s.tree == nil do return nil
	n := &s.tree.nodes[uit_index(s.tree, s.top_modal)]
	if n.kind != .Dialog || !uit_trusted(s.tree, n) || uiir.str_get(s.tree, n.key) != "answer_dialog" do return nil
	return n
}

// New-tab shortcuts can leave plain Settings but never a form or a covering dialog.
ui_bridge_can_leave_settings :: proc(b: ^UI_Host_Bridge) -> bool {
	if b == nil do return true
	s := &b.tree_state
	if s.tree == nil || s.top_modal == 0 || s.popup != 0 || len(s.marked) != 0 do return false
	n := &s.tree.nodes[uit_index(s.tree, s.top_modal)]
	if !uit_trusted(s.tree, n) || uiir.str_get(s.tree, n.key) != "deckhand.settings" || .No_Dismiss in n.flags do return false
	for id, it in s.items do if it.modal == s.top_modal {
		field := &s.tree.nodes[it.index]
		if field.kind == .Field && uiir.str_get(s.tree, field.key) != "search" {
			// The renderer owns edits until the next frame; after that Lua protects the draft.
			_, _, dirty := ui_tree_field(s, id)
			if dirty do return false
		}
	}
	return true
}

// The keys the tree leaves stay out of the panes: a Lua dialog covers them (by its focus: the
// palette, New Session, Fleet, Usage, the bell, Settings…), or Atlas's page stands in for them
// (ui/deckhand/root.lua) and the terminal the keys would go to (ui_bridge_key_tab) is not on
// screen (Atlas on its Inbox, Memory…). No key, text or paste then reaches a terminal the user
// cannot see.
ui_bridge_keys_contained :: proc() -> bool {
	if ui_bridge_answer_dialog(ui_bridge_live) != nil do return true
	if lua_overlay_focused() && core.ui_focus_widget(state.focus_widget) != "atlas" do return true
	// A live desk can replace the panes with IDE, Jobs, Tools or a custom canvas.
	// Consult what was actually placed, including Atlas's visible Chat exception.
	if !ui_bridge_atlas_up() && (ui_bridge_live == nil || core.key_tab_view() == nil) do return false
	kt := ui_bridge_key_tab()
	if kt == nil do return true
	_, vis := surface_rect(kt.id)
	return !vis
}

// Atlas's page stands in for the panes (root.lua: focus "atlas", the Home session shown, an
// Atlas view tab).
@(private = "file")
ui_bridge_atlas_up :: proc() -> bool {
	if core.ui_focus_widget(state.focus_widget) == "atlas" || state.home_open do return true
	t := core.active_tab()
	return t != nil && core.tab_kind_name(t.kind) == "atlas_view"
}

// The tab the keys go to: the focused pane's (core.key_tab_view), except while Atlas's page
// stands in for the panes with its Chat on screen (the Home tab's terminal) and the focused
// pane's tab is not: then the Home tab, the terminal the user sees (Atlas opened by its focus
// over a project session).
ui_bridge_key_tab :: proc() -> ^core.Tab {
	kt := core.key_tab_view()
	if !ui_bridge_atlas_up() do return kt
	if kt != nil {
		if _, vis := surface_rect(kt.id); vis do return kt
	}
	if ht := core.home_tab(); ht != nil {
		if _, vis := surface_rect(ht.id); vis do return ht
	}
	return kt
}

// A field of the live tree has the keyboard: typed text, a paste and the input method's text go to
// it (never to the terminal under it), and the panes' keys are left alone.
ui_bridge_field_focused :: proc() -> bool {
	b := ui_bridge_live
	return b != nil && (b.tree_state.focused in b.tree_state.fields || ui_bridge_modal_editor(b) != nil)
}

// Only a visible bundled action may take a workspace key. Text input and
// modal layers always win; file shortcuts are scoped to the focused tree row.
@(private = "file")
ui_bridge_shortcut :: proc(b: ^UI_Host_Bridge, e: ^sapp.Event) -> bool {
	s := &b.tree_state
	t := s.tree
	if t == nil || s.top_modal != 0 || ui_bridge_field_focused() || len(s.marked) > 0 do return false
	mods := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT)
	key := ""
	#partial switch e.key_code {
	case .F2: if mods == 0 do key = "f2"
	case .BACKSPACE: if mods == sapp.MODIFIER_SUPER do key = "cmd+backspace"
	case .Z: if mods == sapp.MODIFIER_SUPER do key = "cmd+z"
	case .C: if mods == sapp.MODIFIER_SUPER do key = "cmd+c"
	case .V: if mods == sapp.MODIFIER_SUPER do key = "cmd+v"
	case .SPACE: if mods == 0 do key = "space"
	case .A, .D, .X:
		if mods == sapp.MODIFIER_SUPER {
			key = e.key_code == .A ? "cmd+a" : e.key_code == .D ? "cmd+d" : "cmd+x"
			break
		}
		if e.key_repeat || !ui_bridge_atlas_up() do return false
		if e.key_code == .D && mods == sapp.MODIFIER_SHIFT do key = "x"
		else if mods == 0 do key = e.key_code == .A ? "a" : e.key_code == .D ? "d" : "x"
	case .J, .K:
		if mods != 0 || s.items[s.focused].nav == 1 do return false
		tab := ui_bridge_key_tab()
		if tab == nil do return false
		if _, ok := tab.kind.(core.Changes_Tab); !ok do return false
		key = e.key_code == .J ? "j" : "k"
	}
	if key == "" do return false
	selection := u32(0)
	reserved := false
	if key == "f2" || key == "space" || mods == sapp.MODIFIER_SUPER {
		i := s.items[s.focused].index
		if i != 0 && t.nodes[i].kind == .Tree_Item && uit_trusted(t, &t.nodes[i]) {
			selection = i
			reserved = mods == sapp.MODIFIER_SUPER && key != "cmd+backspace" && uit_file_keys(t, &t.nodes[i])
			if s.popup != 0 do return reserved
			if key != "cmd+a" && key != "cmd+v" && key != "cmd+z" && .Selected not_in t.nodes[i].flags do return reserved
		} else if key != "cmd+z" do return false // a focused Undo button can still take ⌘Z
	}
	for &n in t.nodes {
		if n.kind != .Button || n.focus.shortcut == 0 || int(n.focus.shortcut) >= len(uiir.SHORTCUT_NAMES) do continue
		if uiir.SHORTCUT_NAMES[n.focus.shortcut] != key || .Disabled in n.flags || !uit_trusted(t, &n) do continue
		if selection != 0 && n.component != t.nodes[selection].component do continue
		if e.key_code == .Z && selection == 0 && s.focused != n.id do continue
		if it, ok := s.items[n.id]; ok && it.hit && it.modal == 0 {
			// Consume the repeat (including the following paste) without acting again.
			if e.key_repeat && selection != 0 && key != "f2" && key != "cmd+backspace" do return true
			if !uit_activate(s, n.id, &it) do return reserved
			ui_bridge_drain(b)
			return true
		}
	}
	return reserved
}

// job_sheet.lua's job form (the sheet, or All jobs' form drawn in place: both modal).
@(private = "file")
job_form_node :: proc(t: ^uiir.Tree, n: ^uiir.Node) -> bool {
	if n.kind != .Dialog || !uit_trusted(t, n) || uiir.str_get(t, n.key) != "form" do return false
	label := uiir.str_get(t, n.sem.label)
	return label == "New job" || label == "Edit job"
}

// A local job sheet is a Lua modal, not a focus_widget. Check the modal that
// actually owns input, including an unsent field change before the next frame.
job_sheet_modal :: proc(dirty_only := false) -> bool {
	b := ui_bridge_live
	if b == nil do return false
	s := &b.tree_state
	t := s.tree
	if t == nil || s.top_modal == 0 do return false
	i := uit_index(t, s.top_modal)
	if i == 0 || !job_form_node(t, &t.nodes[i]) do return false
	if !dirty_only || uiir.str_get(t, t.nodes[i].sem.desc) != "" do return true
	if f, ok := s.fields[s.focused]; ok && f.dirty do return true
	return false
}

job_sheet_holds_quit :: proc() -> bool {
	if !job_sheet_modal(dirty_only = true) do return false
	toast_show("Unsaved job changes. Save or discard them before quitting.", err = true)
	return true
}

// An OS event for the live tree: pointer events, keys without ⌘/Ctrl, typed text, a paste into a
// focused tree field. Tab is the tree's only while it has the keyboard (ui_tree_key). Nothing
// while a host overlay has the input; no key, text or paste while a native widget has the
// keyboard (state.focus_widget: find, rename, a filter). True: taken.
ui_bridge_live_event :: proc(e: ^sapp.Event) -> bool {
	b := ui_bridge_live
	if b != nil && (e.type == .MOUSE_LEAVE || e.type == .UNFOCUSED) do ui_tree_pointer_leave(&b.tree_state) // no row stays hovered
	if b == nil || ui_bridge_overlay_active() do return false
	#partial switch e.type {
	case .KEY_DOWN, .CHAR, .CLIPBOARD_PASTED:
		if native_widget_focused() do return false
	}
	if v := harness_view(); v != nil && v.gt != nil && ui_bridge_install_surface(b) != 0 {
		if e.type == .MOUSE_SCROLL && e.mouse_x >= v.x && e.mouse_x < v.x+v.w && e.mouse_y >= v.y && e.mouse_y < v.y+v.h {
			term_scroll(v, e)
			return true
		}
		if core.harness_run.status == .Running && b.tree_state.popup == 0 && !ui_bridge_field_focused() && e.modifiers & sapp.MODIFIER_SUPER == 0 {
			#partial switch e.type {
			case .KEY_DOWN, .KEY_UP:
				if (e.key_code == .ENTER || e.key_code == .KP_ENTER) && time.tick_since(core.harness_run.started) < core.HARNESS_ENTER_GRACE do return true
				if e.type == .KEY_DOWN do term_key_down(v, e)
				else do term_key_up(v, e)
				return true
			case .CHAR: term_char(v, e); return true
			}
		}
	}
	if ed := ui_bridge_modal_editor(b, e); ed != nil && ui_bridge_editor_event(b, ed, e) do return true
	#partial switch e.type {
	case .MOUSE_MOVE:
		return ui_bridge_pointer(b, .Move, e.mouse_x, e.mouse_y, mods = e.modifiers)
	case .MOUSE_DOWN:
		return ui_bridge_pointer(b, .Down, e.mouse_x, e.mouse_y, e.mouse_button == .RIGHT ? 1 : e.mouse_button == .LEFT ? 0 : 2)
	case .MOUSE_UP:
		return ui_bridge_pointer(b, .Up, e.mouse_x, e.mouse_y, e.mouse_button == .RIGHT ? 1 : e.mouse_button == .LEFT ? 0 : 2, mods = e.modifiers)
	case .MOUSE_SCROLL:
		return ui_bridge_pointer(b, .Wheel, e.mouse_x, e.mouse_y, 0, e.scroll_x, e.scroll_y)
	case .KEY_DOWN:
		b.list_key, b.tree_state.paste_taken = false, false
		// Numbered replies and ⌘Return address only the front bundled answer
		// dialog. The multiline field owns digits, Return and its pending Change.
		s := &b.tree_state
		s.key_tree = ui_bridge_key_tree(b)
		defer s.key_tree = nil
		digit := e.modifiers == 0 && e.key_code >= ._1 && e.key_code <= ._9
		submit := e.modifiers == sapp.MODIFIER_SUPER && (e.key_code == .ENTER || e.key_code == .KP_ENTER)
		if (digit || submit) && !ui_bridge_field_focused() {
			if dialog := ui_bridge_answer_dialog(b); dialog != nil {
				t := s.tree
				key := submit ? "submit" : fmt.tprintf("choice:%d", int(e.key_code)-int(sapp.Keycode._1)+1)
				for &n in t.nodes {
					if n.kind != .Button || n.component != dialog.component || !uit_trusted(t, &n) || uiir.str_get(t, n.key) != key do continue
					if it, ok := s.items[n.id]; ok && it.modal == s.top_modal && !e.key_repeat {
						if digit && .Disabled not_in n.flags do ui_tree_focus(s, n.id)
						uit_activate(s, n.id, &it)
						ui_bridge_drain(b)
						break
					}
				}
				return true
			}
		}
		if e.modifiers == 0 && (e.key_code == .J || e.key_code == .K) {
			b.list_key = ui_bridge_shortcut(b, e) || ui_bridge_key(b, e)
			return b.list_key
		}
		if ui_bridge_shortcut(b, e) {
			b.list_key = e.key_code == .SPACE
			s.paste_taken = e.key_code == .V
			return true
		}
		if e.modifiers & sapp.MODIFIER_SUPER != 0 && job_sheet_modal() {
			#partial switch e.key_code {
			case .S, .A, .C, .X, .V, .Z, .LEFT, .RIGHT, .BACKSPACE: // editor and sheet keys below
			case .Q: return job_sheet_holds_quit()
			case: return true
			}
		}
		// Lua chooses the modal's Save action. Never save the workspace behind it.
		if e.modifiers == sapp.MODIFIER_SUPER && e.key_code == .S {
			s := &b.tree_state
			if t := s.tree; t != nil && s.top_modal != 0 do for &n in t.nodes {
				if n.kind != .Button || .Save_Key not_in n.flags || !uit_trusted(t, &n) do continue
				if it, ok := s.items[n.id]; ok && it.modal == s.top_modal {
					// A keystroke and ⌘S can arrive before the next layout. Like
					// Enter, flush Change first; never save the preceding snapshot.
					if s.key_tree != nil && ui_bridge_modal_editor(b) != nil {
						b.save_after_change = n.id
					} else if f, has := &s.fields[s.focused]; has && f.dirty {
						if len(s.marked) > 0 do return true
						if field, found := s.items[s.focused]; found && field.modal == s.top_modal {
							if f.live {
								f.live = false
								f.sent = uit_dispatch(s, field.index, .Change, tf_text(&f.field))
							}
							if f.sent do b.save_after_change = n.id
						}
					} else if .Disabled not_in n.flags do uit_activate(s, n.id, &it)
					ui_bridge_drain(b)
					return true
				}
			}
		}
		// In Quick switch and New…, ⌘1…9 select a result, not a tab behind the dialog.
		if (core.ui_focus_widget(state.focus_widget) == "palette" || state.focus_widget == "picker:new") && e.modifiers == sapp.MODIFIER_SUPER && e.key_code >= ._1 && e.key_code <= ._9 {
			s := &b.tree_state
			nth := int(e.key_code) - int(sapp.Keycode._1)
			if t := s.tree; t != nil && s.top_modal != 0 do for &n in t.nodes {
				// New uses menu items; Quick switch uses buttons with two-line copy.
				if (n.kind != .Menu_Item && n.kind != .Button) || n.parent == 0 || uiir.str_get(t, t.nodes[n.parent].key) != "results" || !uit_trusted(t, &n) do continue
				it, ok := s.items[n.id]
				if !ok || it.modal != s.top_modal do continue
				if nth == 0 {
					if .Disabled not_in n.flags do uit_activate(s, n.id, &it)
					ui_bridge_drain(b)
					break
				}
				nth -= 1
			}
			return true
		}
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL) != 0 && e.key_code != .ENTER {
			// a focused field's own ⌘ keys (tf_edit_key: Edit › Select All, Copy, Cut; ⌘← ⌘→ ⌘⌫);
			// every other chord is the menus' and the window's
			if e.modifiers & (sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT) != 0 || !ui_bridge_field_focused() do return false
			#partial switch e.key_code {
			case .A, .C, .X, .LEFT, .RIGHT, .BACKSPACE:
				return ui_bridge_key(b, e)
			}
			return false
		}
		return ui_bridge_key(b, e)
	case .CHAR:
		if b.list_key {b.list_key = false; return true}
		if e.char_code < 0x20 || e.char_code == 0x7f do return false
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL) != 0 do return false
		return ui_bridge_text(b, utf8_string(rune(e.char_code)))
	case .CLIPBOARD_PASTED: // ⌘V
		if b.tree_state.paste_taken {
			b.tree_state.paste_taken = false
			return true
		}
		if !ui_bridge_field_focused() do return false
		ui_bridge_text(b, clipboard_text())
		return true
	}
	return false
}

// The input method's committed text for a focused tree field (ime_commit). True: it took it.
ui_bridge_ime_commit :: proc(text: string) -> bool {
	if ui_bridge_overlay_active() || native_widget_focused() do return false
	if ed := ui_bridge_modal_editor(ui_bridge_live); ed != nil {
		if ed.modal_focus != "" do return false // the focused native bar field
		if ed.modal_preview != nil do return true
		context.allocator = runtime.heap_allocator()
		before := ed.gen
		editor_ime_commit(ed, text)
		ui_bridge_editor_changed(ed, before)
		return true
	}
	if !ui_bridge_field_focused() do return false
	ui_bridge_text(ui_bridge_live, text)
	return true
}

// The input method's composition (ime_set_marked): shown in a focused tree field; "" (or an
// overlay with the input) ends the one it had.
ui_bridge_ime_marked :: proc(text: string, caret: int) -> bool {
	b := ui_bridge_live
	if b == nil do return false
	if ui_bridge_overlay_active() || native_widget_focused() || !ui_bridge_field_focused() || ui_bridge_modal_editor(b) != nil {
		if len(b.tree_state.marked) > 0 do ui_tree_ime(&b.tree_state, "")
		return false
	}
	ui_tree_ime(&b.tree_state, text, caret)
	return true
}
