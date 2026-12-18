package main

// Deckhand: a native window (sokol_app + sokol_gfx/gl) whose UI is the Lua UI tree (ui/,
// ui_host_bridge.odin, ui_tree.odin) laid out with Clay, around native surfaces: terminals on
// our own PTY + libghostty-vt, editors, browser pages, app tabs.
//
// Frame loop: read the PTY, then redraw only if something changed (PTY
// output, input, resize). Idle frames do no GPU work.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import "core"
import cw "corewire"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import sg "../vendor/sokol-odin/sokol/gfx"
import sgl "../vendor/sokol-odin/sokol/gl"
import sglue "../vendor/sokol-odin/sokol/glue"
import slog "../vendor/sokol-odin/sokol/log"

OUTPUT_FRAME :: 15 * time.Millisecond

App :: struct {
	dpi:            f32,
	pending_start:  bool, // `deckhand DIR`: open a new chat once the pane has a size
	launch_project: u64, // its project (launch_project)
	pane:           [4]f32, // the focused pane's content rect x, y, w, h (framebuffer px)
	centre:         [4]f32, // the panes' area: every pane and divider of the session on screen (framebuffer px)
	redraw:         bool,
	drag_tab:       u64, // the tab on screen when drags were last checked (drags_follow_focus)
	frames_drawn:   u64,
	last_draw:      time.Tick,
	pointer:        [2]f32,
	ready:          bool, // init done: the inbox may be drained
	wakes:          u64, // platform wakes that ran
	font_theme:     core.Theme_Id, // the look the fonts were opened for
	font_size:      core.Text_Size, // and the text size
	// clicks: count of the current multi-click (1, 2, 3, ...)
	clicks:         int,
	last_click:     time.Tick,
	last_click_at:  [2]f32,
	field_drag:     bool, // a press in the focused field: moves extend its selection
	key_in_widget:  bool, // the last KEY_DOWN went to a widget
	key_taken:      bool, // the last KEY_DOWN was the chrome's: drop its CHAR/KEY_UP
	window_active:  bool, // the window has the keyboard (sokol FOCUSED/UNFOCUSED)
	last_frame_at:  time.Tick, // a separate core: the last frame's start (the timer reads the core only between frames)
	closing:        bool, // a separate core: the window is closing, the core runs on (quit_route)
	close_asked:    time.Tick, // a separate core: app_request_quit asked sokol to close the window ({} = not, or it did)
	window_title:   string,
}

// An input method's composition (dead key, IME), shown at the caret of the
// focused field or the terminal cursor until committed. UI state.
Ime :: struct {
	marked:     string, // "" = none (heap)
	caret:      int, // byte offset in marked
	caret_rect: [4]f32, // last drawn caret (framebuffer px): the candidate window goes under it
	os_cancels: int, // compositions dropped in the platform's input method too (tests)
}
ime: Ime

app: App

init :: proc "c" () {
	context = core.app_context
	sg.setup({environment = sglue.environment(), logger = {func = slog.func}})
	sgl.setup({max_vertices = 1 << 20, max_commands = 1 << 14, logger = {func = slog.func}})
	app.dpi = sapp.dpi_scale()
	font_config = theme_font_config(theme())
	app.font_theme = state.settings.theme
	app.font_size = state.settings.text_size
	if !font_init(app.dpi) {
		fmt.eprintln("Deckhand: could not load a font (", TEXT_BACKEND, ")")
		os.exit(1)
	}
	ui_init()
	core.platform = platform_app()
	win_os = win_os_app() // the window's own (win_os.odin)
	// the saved setting: never the user's own workspace.json in test mode without a data dir
	// (that run's is build/test-data, as home_root below)
	core.data_dir_migrate() // the bundle id flip's move: …/pi-desk to …/Deckhand, with a link back
	mode_data := core.data_dir(context.temp_allocator)
	if core.hook_env(.Script) != "" && core.hook_env(.Data_Dir) == "" {
		cwd, _ := os.get_working_directory(context.temp_allocator)
		mode_data = strings.concatenate({cwd, "/build/test-data"}, context.temp_allocator)
	}
	// the core as another process (client_core.odin): the setting, or (turned off) a core of this
	// data dir that still runs: its sessions and core.lock are there, so this launch is its window.
	// fallback: no core came up and the user chose to run the sessions in Deckhand itself
	fallback := false
	if wanted := separate_core_wanted(mode_data); wanted || separate_core_running(mode_data) {
		if init_separate(wanted ? "" : "Sessions are still running in the background. Quit and Stop All Sessions to switch.") do return
		fallback = true // init_separate set the window up already
	}
	client_connect() // the window's link: the core's requests reach it while the workspace comes back (client.odin)
	if !fallback {
		app.window_active = true
		platform_window_init()
		platform_terminate_hook(on_terminate) // the Dock's Quit and logout (quit_route)
		menubar_install() // the macOS menu bar (menubar.odin)
	}
	// the OS appearance before anything is drawn, then its changes
	client_call(core.System_Appearance{light = platform_system_light()}, .Internal) // before the attach: straight in
	if !fallback {
		platform_watch_appearance()
		autotest_init()
	}
	if core.autotest_active do core.platform.notify = proc(title, body: string) {fmt.println("[autotest] notify:", title, "-", body)}
	if core.autotest_active do core.platform.notify_front = proc(title, body: string) {fmt.println("[autotest] notify (front):", title, "-", body)}
	if core.autotest_active do core.platform.notify_rich = proc(title, body: string, meta: core.Notify_Meta) {
		fmt.println(meta.front ? "[autotest] notify (front):" : "[autotest] notify:", title, "-", body)
	}
	// test mode keeps its log out of the user's data dir
	if core.autotest_active && core.hook_env(.Data_Dir) == "" {
		cwd, _ := os.get_working_directory(context.temp_allocator)
		core.home_root = strings.concatenate({cwd, "/build/test-data"}) // absolute: Home's pi runs elsewhere
	} else do core.home_root = core.data_dir()
	if core.home_root == "" {
		// no home for this account in the user database (a release build never takes $HOME):
		// never a data dir relative to wherever Deckhand was started
		why := "Deckhand can't find your home folder (your account has no entry in the user database), so it has nowhere to keep its files"
		fmt.eprintln("Deckhand:", why)
		platform_alert("Deckhand can't start", why)
		os.exit(1)
	}
	// one Deckhand per data dir, and none beside a running pi-desk 0.1.x (instance.odin), before
	// anything is written there; test mode looks for Deckhand only in a runtime dir of its own
	check_old := !core.autotest_active || core.hook_env(.Runtime_Dir) != ""
	why := core.instance_guard(core.home_root, check_old)
	if why != "" && !core.autotest_active && instance_offer_end(why, core.instance_refused_by) do why = core.instance_guard(core.home_root, check_old)
	if why != "" {
		if core.autotest_active {
			fmt.println("[autotest] instance refused:", why)
			os.exit(3)
		}
		fmt.eprintln("Deckhand:", why)
		platform_alert("Deckhand can't start", why)
		os.exit(1)
	}
	core.event_log_open(core.home_root)
	// Atlas's prompt (an unedited older starter) and its copy of the guide (agent.odin)
	if core.home_root != "" {
		y, m, d := time.date(time.now())
		core.agent_prompt_migrate(fmt.tprintf("%04d-%02d-%02d", y, int(m), d))
		core.agent_guide_install()
	}
	// the session-title cache (titles.odin): same rule as the workspace
	if !core.autotest_active || core.hook_env(.Data_Dir) != "" do core.titles_load(core.data_dir(context.temp_allocator))
	core.claude_accounts_refresh() // Claude Code's config folders (claude_accounts.odin)
	core.rescan_now(claude = false) // pi's projects now; Claude's after the saved accounts are back
	core.rescan_at = time.tick_now() // a Rescan when the window comes to the front waits from here (commands.odin)
	// control socket (socket.odin); `--print-token script|control` mints a
	// token for local scripts and prints it once, as shell exports
	// (development and test builds only: a release build mints a control token only from
	// Settings › Copy a control token, test_hooks.odin)
	dir, token_kind := app_args.dir, app_args.token_kind
	if core.socket_start() && token_kind != "" {
		when core.TEST_HOOKS {
			kind := token_kind == "control" ? core.Caller_Kind.Control : core.Caller_Kind.Script
			fmt.printf("export DECKHAND_SOCKET='%s' DECKHAND_TOKEN='%s'\n", core.socket_path(), core.socket_mint_token({kind = kind}, context.temp_allocator))
			os.flush(os.stdout)
		}
	}
	// the saved workspace (persist.odin); test mode only with an explicit
	// DECKHAND_DATA_DIR, so scripts never read or write the user's
	core.settings_defaults() // until the saved workspace says otherwise (the core's, before the window attaches)
	if !core.autotest_active || core.hook_env(.Data_Dir) != "" {
		core.persist_init(core.data_dir(context.temp_allocator))
		core.claude_disk_launching = true // no transcript read on the main thread while it comes back
		core.persist_load(app_args.fresh)
		core.claude_disk_launching = false
		core.doc_journal_scan() // unsaved documents' recovery copies from a crash (doc_journal.odin)
		core.dry_docks_load_state() // the Dry Docks the views list (dry_dock.odin)
	}
	// services.json first: their claim runs in holder_adopt_all, before the tabs' (services_run.odin)
	if !core.autotest_active || core.hook_env(.Data_Dir) != "" do core.services_load()
	// the session holder: tabs whose processes it kept since the last run get them back now
	// (holder_adopt.odin); with keep_sessions on it is connected (or launched) here
	core.holder_adopt_all()
	if !core.autotest_active || core.hook_env(.Data_Dir) != "" {
		core.mod_host_on_startup(core.hc.previous == "crash")
		_ = core.pending_proposals_refresh()
		core.atlas_live_state_sync()
	}
	core.harness_no_sudo_sweep(at_quit = false) // no-sudo folders of runs whose Deckhand is gone (harness_install.odin)
	// Claude's projects (claude_disk.odin), on the Rescan worker, with the saved accounts (added
	// ones in, removed ones out)
	if core.claude_startup_rescan_due() do core.run_command(core.Rescan{}, {kind = .Internal})
	// the chats folder's instructions (folders.odin), then the first-run sheet
	// once while no main folder is set (test mode: only when a scene asks)
	// (not while setup is due: Done writes it where the user puts chats)
	if (!core.autotest_active || core.hook_env(.Data_Dir) != "") && !core.setup_due() {
		core.chats_instructions_ensure(core.date_stamp())
		if !core.autotest_active {
			core.memory_sync_enable_auto()
		}
	}
	if !core.autotest_active || core.hook_env(.First_Run) == "1" do core.notes_env_migrate() // MIGRATION (folders.odin): the sheet again for an inherited PI_KIT_NOTES_DIR
	if core.setup_due() && (!core.autotest_active || core.hook_env(.First_Run) == "1") do core.run_command(core.Setup_Sheet{open = true})
	// `deckhand DIR` adds/selects DIR and starts a new chat there.
	if dir != "" {
		r := core.run_command(core.Add_Project{cwd = dir})
		// only in DIR's own project: a failed add starts nothing (never the one selected before)
		app.launch_project = launch_project(r)
		if app.launch_project != 0 do app.pending_start = true
		else do fmt.eprintfln("Deckhand: %s: %s", dir, r.error)
	}
	core.update_init() // Deckhand's own updates: saved choices, leftovers, the check timer (update.odin)
	client_attach() // the window as its core's client: `state` is the replica from here on (client.odin)
	if fallback { // saved, so the next launch runs in process too
		client_call(core.Set_Separate_Core{on = false})
		toast_show("Sessions run in Deckhand itself: turn on Run sessions in a background core in the gear to try it again")
	}
	ui_bridge_live_start() // the window's UI: the Lua UI tree, once the core and its mods are up (ui_host_bridge.odin)
	app.ready = true
	app.redraw = true
	core.core_loop_start() // core_tick also while no frames run (core_loop.odin)
}

// init with a separate core (client_core.odin): the window's own setup, then the core's link.
// Nothing of the core runs here: no instance lock, socket, workspace, holder, jobs or core loop
// (the core process has them). The first-run sheet is the in-process window's only for now.
// note: a toast once attached. False: no core came up and the user chose to run the sessions in
// Deckhand itself (init goes on in process; the window is set up).
init_separate :: proc(note := "") -> bool {
	app.window_active = true
	platform_window_init()
	platform_terminate_hook(on_terminate)
	menubar_install()
	platform_watch_appearance()
	autotest_init()
	script_drain = client_drain // the script's commands go over core.sock
	if core.autotest_active do core.platform.notify = proc(title, body: string) {fmt.println("[autotest] notify:", title, "-", body)}
	if core.autotest_active do core.platform.notify_front = proc(title, body: string) {fmt.println("[autotest] notify (front):", title, "-", body)}
	if core.autotest_active do core.platform.notify_rich = proc(title, body: string, meta: core.Notify_Meta) {
		fmt.println(meta.front ? "[autotest] notify (front):" : "[autotest] notify:", title, "-", body)
	}
	if core.autotest_active && core.hook_env(.Data_Dir) == "" {
		cwd, _ := os.get_working_directory(context.temp_allocator)
		core.home_root = strings.concatenate({cwd, "/build/test-data"})
	} else do core.home_root = core.data_dir()
	if core.home_root == "" {
		platform_alert("Deckhand can't start", "Deckhand can't find your home folder, so it has nowhere to keep its files")
		os.exit(1)
	}
	window_log_open() // <run>/window.log: the app's stderr is /dev/null (window_log.odin)
	why := client_core_connect(core.home_root)
	// a leftover Deckhand process holds the data dir's lock (#78): the user may end it, then the core starts
	if why != "" && !core.autotest_active && instance_offer_end(why, core.instance_holder_now(core.home_root)) do why = client_core_connect(core.home_root)
	// a background core from before the bundle id flip refused this window: the user may restart it
	if why != "" && !core.autotest_active && core_offer_restart(why) do why = client_core_connect(core.home_root)
	if why != "" && client_core_offer_previous() do why = client_core_connect(core.home_root)
	if why != "" {
		wlog("Deckhand: cannot start the background core:", why)
		if core.autotest_active {
			fmt.println("[autotest] core refused:", why)
			os.exit(3)
		}
		if platform_ask("Deckhand can't start its background core", fmt.tprintf("%s. You can run your sessions in Deckhand itself instead (Run sessions in a background core, in the gear, turns it on again).", why), "Run Sessions in Deckhand Itself", "Quit") {
			script_drain = core.inbox_drain
			client_core_abandon()
			return false
		}
		os.exit(1)
	}
	app_restore_stopped()
	wlog(fmt.tprintf("attached to the background core, pid %d", client.core_pid))
	if core.autotest_active do fmt.printfln("[autotest] core: attached to pid %d", client.core_pid)
	if note != "" do toast_show(note)
	if client.replaced_other_login {
		client.replaced_other_login = false
		toast_show(CORE_OTHER_LOGIN_TOAST)
	}
	// `deckhand DIR`: DIR's project, and a new chat there once the pane has a size
	if app_args.dir != "" {
		r, _ := client_call_wait(core.Add_Project{cwd = app_args.dir}, 5 * time.Second)
		app.launch_project = launch_project(r)
		if app.launch_project != 0 do app.pending_start = true
		else do fmt.eprintfln("Deckhand: %s: %s", app_args.dir, r.error)
	}
	client_internal(core.System_Appearance{light = platform_system_light()})
	// what the window's views read from the core package's caches of the disk (accounts, titles)
	core.claude_accounts_refresh()
	if !core.autotest_active || core.hook_env(.Data_Dir) != "" do core.titles_load(core.data_dir(context.temp_allocator))
	// the first-run sheet, as in process: while no main folder is set (test mode: when a scene asks)
	if core.setup_due() && (!core.autotest_active || core.hook_env(.First_Run) == "1") do ui_do(core.Setup_Sheet{open = true})
	ui_bridge_live_start() // the window's UI (ui_host_bridge.odin): attached, the data dir chosen
	app.ready = true
	app.redraw = true
	// frames stop while hidden: the core's messages are read by a timer then (and the script runs)
	core.platform.core_timer(50 * time.Millisecond, proc() {
		if time.tick_since(app.last_frame_at) < 50 * time.Millisecond do return
		client_core_tick() // the core's connection ended: dial again (client_core.odin)
		client_facts() // hidden or minimised now (frames stopped): the core hears it (client.odin)
		client_drain()
		autotest_step()
	})
	return true
}

// A lock in the data dir is held by h (instance_guard refused, or the core did: why). When h is a
// leftover Deckhand process (lock_holder_endable), the user is asked to end it: true = ended, start
// again. Declined: Deckhand quits (the same alert would follow).
instance_offer_end :: proc(why: string, h: core.Lock_Holder) -> bool {
	if !core.lock_holder_endable(h) do return false
	text := fmt.tprintf("%s\n\nIt is a Deckhand process left over from an earlier run (its app has quit), %s. Ending it lets Deckhand start.", why, core.lock_holder_text(h))
	if !platform_ask("Deckhand can't start", text, "End It and Start", "Quit") do os.exit(1)
	if core.lock_holder_end(h) do return true
	platform_alert("Deckhand can't start", fmt.tprintf("%s could not be ended. Quit it in Activity Monitor, then open Deckhand again.", core.lock_holder_text(h)))
	os.exit(1)
}

CORE_RESTART_STOP_WAIT :: 20 * time.Second // its SIGTERM's save and handover, then SIGKILL

// The background core refused this window's hello for its identifier (why; client_core_hello
// noted its pid): a core from before the bundle id flip (dev.pi-desk.app to dev.deckhand.app), still
// running after a manual upgrade (a DMG, Homebrew) or before the updater's relaunch reached it.
// When it is verified (core.lock_holder_restartable_core: core_peer_check passed it as this user's
// Deckhand core, and it is the one process holding core.lock, a Deckhand Core.app's
// deckhand-core-serve), the user is asked to restart it: it is stopped cleanly (its sessions stay
// in the session holder) and true = gone, connect again (this app's core starts and adopts them).
// Declined, unverified or not stopped: false, and the alert after it offers what it did before
// (sessions in Deckhand itself, or Quit).
core_offer_restart :: proc(why: string) -> bool {
	pid := client.refused_core_pid
	if pid == 0 do return false
	h := core.instance_holder_now(core.home_root)
	if !core.lock_holder_restartable_core(why, pid, h) {
		wlog(fmt.tprintf("Deckhand: background core: pid %d refused this window, but is not the verified holder of core.lock (%s): not offered a restart", pid, h.pid != 0 ? core.lock_holder_text(h) : "none"))
		return false
	}
	text := fmt.tprintf("Deckhand's app identifier changed from dev.pi-desk.app to dev.deckhand.app in this version, and the background core from the earlier version (%s) does not accept this window.\n\nRestart it to connect: it stops cleanly (held sessions keep running; running jobs stop), and this version's background core starts and picks them up.", core.lock_holder_text(h))
	if !platform_ask("Restart Deckhand's background core", text, "Restart Background Core", "Not Now") do return false
	wlog(fmt.tprintf("Deckhand: background core: restarting pid %d (refused this window's identifier)", h.pid))
	if !core.lock_holder_core_stop(h, CORE_RESTART_STOP_WAIT) {
		platform_alert("Deckhand can't restart its background core", fmt.tprintf("%s could not be stopped. Quit it in Activity Monitor (deckhand-core-serve), then open Deckhand again.", core.lock_holder_text(h)))
		return false
	}
	// its locks went with it; a moment for the kernel to let the flocks go
	deadline := time.tick_add(time.tick_now(), 2 * time.Second)
	for core.instance_holder_now(core.home_root).pid == h.pid && time.tick_diff(time.tick_now(), deadline) > 0 do time.sleep(50 * time.Millisecond)
	return true
}

// The app's platform layer: every entry set (a nil one would make its
// commands do nothing without a word).
platform_app :: proc() -> core.Platform {
	return {
		quit = proc() {
			core.app_quitting = true
			app_request_quit()
		},
		wake = platform_wake,
		run_later = platform_run_later,
		notify = platform_notify,
		notify_front = platform_notify_front,
		notify_rich = platform_notify_rich,
		trash = fs_trash, // editor_platform_*.odin
		activity = platform_activity,
		core_timer = platform_core_timer,
		before_timer_tick = proc() {client_facts()}, // a tick outside frames: hidden or occluded now (client.odin)
	}
}

// The window's own OS layer (win_os.odin): what the core asks with a window.request, and what
// window code uses itself.
win_os_app :: proc() -> Win_OS {
	return {
		set_clipboard = proc(text: string) {sapp.set_clipboard_string(strings.clone_to_cstring(text, context.temp_allocator))},
		get_clipboard = proc() -> string {return string(sapp.get_clipboard_string())},
		pick_folder = platform_pick_folder,
		set_appearance = platform_set_appearance,
		reveal = platform_reveal,
		left_button = platform_left_button,
		open_url = platform_open_url,
		clipboard_count = platform_clipboard_count,
		set_clipboard_secret = platform_clipboard_set_secret,
		clear_clipboard_if = platform_clipboard_clear_if,
		set_badge = platform_set_badge,
		play_sound = platform_play_sound,
	}
}

// Ends the run as sokol does, from its next frame, by closing the window. AppKit never closes a
// window while the app is hidden (⌘H): the quit would wait until the user showed it again, so it is
// shown first (without taking focus): the window shows for a moment before it closes. With no
// frames at all (minimised, App Nap), the core loop's timer closes it (core_quit_stalled).
app_request_quit :: proc() {
	if app_is_hidden() do app_unhide()
	app.close_asked = time.tick_now()
	sapp.request_quit()
}

// A separate core's close that waits for a frame that does not come (minimised, App Nap), as
// core_quit_stalled is for the in-process quit: the window timer closes the window itself.
separate_close_stalled :: proc(now: time.Tick) -> bool {
	if !client_separate() || app.close_asked == {} do return false
	return time.tick_diff(app.close_asked, now) >= core.QUIT_STALL_AFTER && time.tick_diff(app.last_frame_at, now) >= core.QUIT_STALL_AFTER
}

// The window's side of the core's hooks (window_hooks.odin): the redraw signal and test mode's;
// everything else is a message (window_requests.odin, client.odin's facts). Filled in before main
// runs so the unit tests have them too.
window_hooks_app :: proc() -> core.Window_Hooks {
	return {
		state_changed = proc() {app.redraw = true},
		test_step = autotest_step,
		test_event = proc(ev: core.Event) {ui_bridge_finished(ev); notification_on_event(ev); autotest_on_event(ev)}, // an inline notification reply's (notifications.odin)
		test_facts = client.host ? client_test_facts : nil, // the unit tests' host link (client.odin)
	}
}

@(init)
window_hooks_init :: proc "contextless" () {
	context = runtime.default_context()
	core.window = window_hooks_app()
}

// The OS switched between light and dark (platform layer, main thread; the
// test mode's `system_appearance` too).
on_system_appearance :: proc(light: bool) {
	client_internal(core.System_Appearance{light = light})
}

// UI actions go through the inbox like every other caller; event() drains it
// right after, so they apply in order before the next event.
ui_do :: proc(cmd: core.Command) {
	if window_only_quit(cmd) do return
	if lost_core_save(cmd) do return
	// a separate core: which widget has the keyboard is the core's (state.focus_widget), so the
	// next event waits for it (bounded: client_before_event) before it is routed, as in process
	// (⌘K, then typing). Not here: the caller may hold a view a delta's View_Drop would free.
	if _, is := cmd.(core.Set_Focus); is {
		if client_separate() && client.sock != nil {
			client_send_focus(cmd) // client.odin
			return
		}
		client_send(cmd)
		return
	}
	confirm_bar_note_local_dispatch()
	client_send(cmd) // client.odin
}

// A Quit from the window (⌘Q, the menus, the palette): with a separate core, Quit Deckhand closes
// the window and the sessions run on in the core; Quit Deckhand and Stop All Sessions, and a
// confirmation's answer, reach the core (quit_route). True: handled here.
window_only_quit :: proc(cmd: core.Command) -> bool {
	q, is := cmd.(core.Quit)
	if !is || q.confirm != "" do return false
	if job_sheet_holds_quit() do return true
	if quit_route(q.stop_sessions ? .Stop_All : .Menu, client_separate(), app_closing()) != .Close_Window do return false
	app_request_quit()
	return true
}

// ⌘S with the separate core gone (client.lost): the window saves the buffer itself, as the core's
// tab host call would have had it do, so unsaved work is never stuck behind a dead core.
lost_core_save :: proc(cmd: core.Command) -> bool {
	c, is := cmd.(core.Save_File)
	if !is || !client.lost do return false
	r, _ := editor_apply(c, {kind = .UI})
	if !r.ok do toast_show(r.error, true)
	return true
}

// ---- the quit paths (docs/plans/background-core.md §6, §10.3 M4-D) ----

Quit_From :: enum u8 {
	Menu, // ⌘Q, the menu's or palette's Quit, the window's close button
	Dock, // -[NSApp terminate:] with no reason: the Dock's Quit, a script's `quit app "Deckhand"`
	Logout, // ...with one: log out, restart, shut down
	Stop_All, // Quit Deckhand and Stop All Sessions…
}

Quit_Do :: enum u8 {
	Terminate, // go now; cleanup does the rest
	Ask_Core, // Quit{} to the core: it asks if anything would stop, then the window closes (in process: the holder's handover)
	Close_Window, // a separate core: only the window closes; the core and its sessions run on
	Stop_All, // Quit{stop_sessions} to the core: it persists, hangs up the holder's sessions and exits; the window follows
}

// What a quit does. quitting: one already went through (a confirmed Quit, the window closing):
// macOS's terminate after the last window closed goes ahead. Logout: both sides save and exit
// (the core on the SIGTERM launchd sends it, in process cleanup's save); today's restore follows.
quit_route :: proc(from: Quit_From, separate, quitting: bool) -> Quit_Do {
	if quitting do return .Terminate
	switch from {
	case .Logout: return .Terminate
	case .Stop_All: return .Stop_All
	case .Menu, .Dock: return separate ? .Close_Window : .Ask_Core
	}
	return .Terminate
}

app_closing :: proc() -> bool {return core.app_quitting || app.closing}

// -[NSApp terminate:] (platform_terminate_hook): the Dock's Quit is ⌘Q; logout goes now. 1:
// terminate now; 0: not yet (the quit goes its usual way and terminates once the window closed).
on_terminate :: proc "c" (logout: c.int) -> c.int {
	context = core.app_context
	from := logout != 0 ? Quit_From.Logout : .Dock
	if core.autotest_active do fmt.println("[autotest] terminate:", from)
	switch quit_route(from, client_separate(), app_closing()) {
	case .Terminate: return 1
	case .Ask_Core: ui_do(core.Quit{})
	case .Close_Window:
		quit_notice.dock = true // the first close's notice brings the app forward (quit_notice.odin)
		app_request_quit()
	case .Stop_All: ui_do(core.Quit{stop_sessions = true})
	}
	return 0
}

// A menu row's command: as ui_do, then its outcome is shown where nothing
// else would show it (menu_result: a failure, a copy).
ui_do_menu :: proc(cmd: core.Command, label: string) {
	if window_only_quit(cmd) do return
	if lost_core_save(cmd) do return
	if _, is := cmd.(core.Set_Focus); !is do confirm_bar_note_local_dispatch()
	client_send(cmd, menu = label)
}

// A mutating UI command whose failures (and optional `done` success toast) must always surface:
// - When done == "", routes through client_send(cmd, menu = label) so core.menu_result toasts
//   failures in both in-process and separate-core modes with zero extra async plumbing.
// - When done != "", tracks the reply via client_checked_start so `done` is shown ONLY when
//   r.ok && !r.pending && r.error != "needs_confirmation", never optimistically.
ui_do_checked :: proc(cmd: core.Command, label: string, done := "", done_on_pending := false) {
	if window_only_quit(cmd) do return
	if lost_core_save(cmd) do return
	if _, is := cmd.(core.Set_Focus); !is do confirm_bar_note_local_dispatch()
	lbl := label != "" ? label : "Action"
	if done != "" {
		client_checked_start(cmd, lbl, done, done_on_pending = done_on_pending)
		return
	}
	client_send(cmd, menu = lbl)
}

frame :: proc "c" () {
	context = core.app_context
	defer free_all(context.temp_allocator)

	if script_frames_off() do return // test mode: as if macOS stopped calling frame() (autotest.odin)
	core.core_frame_begin(time.tick_now()) // the core loop's timer stays out of frames (core_loop.odin)
	defer core.core_frame_end(time.tick_now()) // and runs a tick it skipped meanwhile
	core.app_frames_called += 1
	client.busy += 1 // the replica's retired blocks wait for client_after_tick (client.odin)
	defer client.busy -= 1
	client_facts() // what the last event changed of the window's facts, before the core reads them (client.odin)
	if client_separate() { // the core is another process: what it sent, then the script's step
		app.last_frame_at = time.tick_now()
		client_core_tick() // the core's connection ended: dial again (client_core.odin)
		client_drain()
		client_live_mirror() // the core's install run and watched folders (client_core.odin)
		autotest_step()
	} else do core.core_tick() // inbox, the test step, terminals, persistence, jobs, Claude (core_loop.odin)
	client_after_tick() // what the tick changed, into the window's replica (client.odin)
	if notification_responses_drain() do app.redraw = true // interactive macOS notifications (notifications.odin)
	closed_tabs_settle() // the user's closes that went through (closed_tabs.odin)
	term_views_tick() // hidden tabs' terminal copies detach; a snapshot's history (term_view_stream.odin)
	editor_tick() // files changed on disk, git gutter (editor_watch.odin)
	browser_debug_tick() // DECKHAND_DEBUG_BROWSER (browser.odin, spike)
	t := active_view() // the window's copies of the terminals it shows (term_view_stream.odin)
	// Output-driven redraws are capped near 60 Hz; input redraws at once.
	drags_follow_focus()
	confirm_bar_sync_focus()
	left_down := win_os.left_button == nil || win_os.left_button()
	if t != nil do term_drag_tick(t, left_down) // a selection dragged past the grid's edge scrolls
	shown_changed := false // a terminal in another pane on screen
	for x in views_on_screen() do if x != t && x.changed do shown_changed = true
	if ((t != nil && t.changed) || shown_changed) && time.tick_since(app.last_draw) > OUTPUT_FRAME do app.redraw = true
	if ui_wants_frame() do app.redraw = true // a fade or a shine is moving
	if prompt_rails_tick(time.tick_now()) do app.redraw = true // a prompt rail's fade back (prompt_rail.odin)
	if toast_tick() do app.redraw = true // a menu choice's outcome went away (toast.odin)
	if md_images_tick() do app.redraw = true // Markdown images decoded off the main thread (markdown_view.odin)
	if inspect.on do inspect_poll()
	if ui_async_tick() do app.redraw = true // non-blocking replies (client_async.odin)
	holder_ask_tick() // a session holder from another build: asked once (below)
	if app_frames_tick() do app.redraw = true // app tabs: a frame arrived, an exit, a stall (app_tab.odin)
	dh_cef_pump_due() // CEF's pump when its timer is overdue (cef_macos.m)
	if browser_frames_tick() do app.redraw = true // browser tabs: a frame CEF painted (browser.odin)
	if browser_polish_pending_tick() do app.redraw = true // blocked popups held back a second (browser_polish.odin)
	ui_bridge_chat_tick(ui_bridge_live)
	if ui_bridge_tail_tick(ui_bridge_live) do app.redraw = true // the Services log drawer's next bytes
	ui_bridge_filter_tick(ui_bridge_live)
	if job_form_validation_due(ui_bridge_live) do app.redraw = true
	if term_search_pending_tick() do app.redraw = true // throttled live terminal search settle (term_search.odin)
	if browser_agent_tick() do app.redraw = true // agents' reads, waits, screenshots, recordings (browser_agent.odin)
	if browser_act_tick() do app.redraw = true // agents' clicks, typing, uploads (browser_act.odin)
	app_focus_tick()
	// the display link: the screen's maximum while an app or page on screen is live, else at most
	// 120 (frames.odin)
	platform_display_link_cap(display_link_cap(app_frames_live() || browser_frames_live()))
	desk_flush()
	if !app.redraw do return // nothing changed: keep the last frame on screen
	draw_at := desk_stamp()
	app.last_draw = time.tick_now()
	// moved to a display with another scale, set_theme picked another look,
	// set_text_size another size or set_terminal_text_size the terminals'
	if d := sapp.dpi_scale(); d != app.dpi || state.settings.theme != app.font_theme || state.settings.text_size != app.font_size || font_config.mono_pt != term_text_pt() {
		app.dpi = d
		app.font_theme = state.settings.theme
		app.font_size = state.settings.text_size
		fonts_apply(theme_font_config(theme()), d)
		term_fits_forget() // new cell size: every terminal resizes at the next layout
	}

	w, h := sapp.widthf(), sapp.heightf()
	term_links_frame() // the link under the pointer, before the layout shows its tip (term_links.odin)
	cmds := ui_layout(w, h) // the Lua tree and the host's protected layers (ui.odin)
	bar_layout_done()
	ui_bridge_live_panes() // the panes where the tree placed their surfaces (ui_host_bridge.odin)
	// the surface & layer registry's invariants and diagnostics, reported in test builds (each
	// distinct one once; a scene fails on it)
	when core.TEST_HOOKS {
		surface_registry_report(surface_registry_check())
		for d in surface_registry.diags do surface_registry_report(d)
	}
	if app.pane.z > 0 && !client_separate() do core.persist_after_layout(skip = app.pending_start)
	browser_tick() // browser tabs follow the pane; new textures (browser.odin)
	annot_tick() // their annotation overlays and markers (browser_annotate.odin)
	browser_polish_tick() // their zoom and fields (browser_polish.odin)
	term_search_tick() // release terminal find focus if the tab changed (term_search.odin)
	// the harness is chosen once pi's detection settled (launch_settled): kept pending till then
	if app.pending_start && app.pane.z > 0 && launch_settled(app_args.claude) {
		app.pending_start = false
		cmd := launch_start(app_args.claude, app.launch_project)
		if _, is := cmd.(core.New_Claude_Session); is do client_call(cmd) // the user's: in front, toast if Claude Code is missing
		else if cmd != nil && client_separate() do client_call(cmd)
		else if cmd != nil do core.run_command(cmd)
		t = active_view()
	}

	editors_frame_begin() // an editor takes hits only where this frame draws it (editor_view.odin)
	annot_frame_begin() // and comment badges where this frame draws them (browser_annotate.odin)
	paint_at := desk_stamp()
	draw_begin(w, h)
	// the tree's layers, each pane's tab (pages and apps too) at its surface's place, then the
	// host's protected layers above them (surface_registry.odin paint_layers)
	paint_layers(cmds, ui_bridge_draw_surfaces)
	ui_draw_field_cursor(cmds)
	draw_end()
	update_window_title()
	dock_badge_update(core.fleet_need(dock_fleet())) // the sessions that need you, on the Dock icon: this frame's count (win_os.odin)
	font_upload() // glyphs added while drawing, before the pass that uses them

	bg := theme().bg_app
	clear := sg.Color{f32(bg.r) / 255, f32(bg.g) / 255, f32(bg.b) / 255, 1}
	sg.begin_pass({action = {colors = {0 = {load_action = .CLEAR, clear_value = clear}}}, swapchain = sglue.swapchain()})
	sgl.draw()
	sg.end_pass()
	sg.commit()
	desk_measure(.Paint, paint_at)
	desk_measure(.Frame, draw_at)
	if desk_input.at != {} {
		desk_measure(.InputToCommit, desk_input)
		desk_input = {}
	}
	app_frames_committed() // slots this frame stopped showing go back once its GPU work is done
	browser_frames_committed() // the same for browser tabs
	app.redraw = font_frame_done() || md_texture_redraw // atlas changed or a Markdown texture needs alt text
	md_texture_redraw = false
	images_frame_done() // closed or reloaded image tabs' textures (image_view.odin)
	md_images_frame_done() // queued Markdown image decodes of tabs not drawn: not on a screen (markdown_view.odin)
	if t != nil do t.changed = false
	for x in views_on_screen() do x.changed = false // every pane's terminal was drawn
	app.frames_drawn += 1
	platform_frame_drawn()
}

// A drag belongs to the tab it started in: when the focused tab changes (a
// tab or session switch from a key, a click or a command), drags in tabs
// that left the screen end, so a release that lands elsewhere cannot leave
// one going. A tab still on screen (another pane's: panes.odin) keeps its
// drag.
drags_follow_focus :: proc() {
	id: u64
	if tab := core.active_tab(); tab != nil do id = tab.id
	if id == app.drag_tab do return
	app.drag_tab = id
	for tab_id, x in term_views do if !core.tab_on_screen(tab_id) do term_cancel_drag(x)
}

// This frame's counts of what needs you, every machine's (the Dock's badge).
@(private = "file")
dock_fleet_per: [dynamic]core.Fleet

@(private = "file")
dock_fleet :: proc() -> core.Fleet {
	if dock_fleet_per.allocator.procedure == nil do dock_fleet_per.allocator = runtime.heap_allocator()
	if len(dock_fleet_per) != len(state.machines) + 1 do resize(&dock_fleet_per, len(state.machines) + 1)
	return core.fleet_tally(dock_fleet_per[:])
}

// Atlas's pi is restarting (its Home tab): not drawn meanwhile.
atlas_restarting :: proc() -> bool {
	ht := core.home_tab()
	return ht != nil && (core.restart_waiting(ht.id) || core.reload_step_is(ht, true))
}

// A tab's × (⌘W): a pinned one stays; a session's main tab closes the session (asked).
close_tab_click :: proc(tab_id: u64) {
	s, tab, i := find_tab(tab_id)
	if s == nil || tab == nil do return
	if tab.pinned || (s.home && i == 0) do return
	if i == 0 && core.session_main_tab(s) != 0 do ui_do(core.Close_Session{session = s.id, ask = true})
	else {
		closed_tab_record(tab_id) // the user's own close: ⇧⌘T reopens it (closed_tabs.odin)
		ui_do(core.Close_Tab{tab_id = tab_id})
	}
}

// OS events. In script mode (DECKHAND_SCRIPT) real keyboard/mouse input is
// dropped so keystrokes meant for another app can never reach the child.
event_os :: proc "c" (e: ^sapp.Event) {
	context = core.app_context
	defer free_all(context.temp_allocator)
	if core.autotest_active && !autotest.injecting {
		#partial switch e.type {
		case .KEY_DOWN, .KEY_UP, .CHAR, .MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL, .CLIPBOARD_PASTED, .MOUSE_ENTER, .MOUSE_LEAVE, .FILES_DROPPED:
			return
		}
	}
	if e.type == .MOUSE_SCROLL && !core.autotest_active do scroll_info_begin()
	defer if e.type == .MOUSE_SCROLL do scroll_info_end()
	// First key or click that requests a frame, through the next GPU submission.
	measure := desk_input.at == {} && (e.type == .KEY_DOWN || e.type == .MOUSE_UP)
	start: Desk_Stamp
	if measure do start = desk_stamp()
	event(e)
	if measure && app.redraw do desk_input = start
}

// The overlays the Lua root shows on a focus (ui/deckhand/root.lua OVERLAYS, Settings): Esc the
// tree did not take gives the keyboard back to the pane.
LUA_OVERLAY_FOCUS :: [?]string{"project_search", "palette", "picker", "fleet", "usage", "notifications", "edit_ui", "settings", "settings_tools", "settings_crew", "settings_mods", "settings_instructions", "atlas", "shortcuts", "setup", "dry_dock"}

lua_overlay_focused :: proc() -> bool {
	for w in LUA_OVERLAY_FOCUS do if core.ui_focus_widget(state.focus_widget) == w do return true
	return false
}

// Opens (or, open, closes) a Lua overlay by its focus, the tree's first field taking the keys.
lua_overlay_toggle :: proc(widget: string) {
	ime_cancel()
	if core.ui_focus_widget(state.focus_widget) == widget {
		ui_do(core.Set_Focus{""})
		return
	}
	ui_do(core.Set_Focus{widget})
	ui_bridge_focus_field_want() // ui_host_bridge.odin: once it is laid out
}

event :: proc(e: ^sapp.Event) {
	client.busy += 1 // as in frame(): no release mid-event (client_on_drain)
	defer client.busy -= 1
	client_before_event() // the replica holds what timers did since the last frame (client.odin)
	defer client_drain()
	// the press's pane lets go (pane_geometry.odin); leaving the window keeps it (the release may come back)
	defer if e.type == .MOUSE_UP || e.type == .UNFOCUSED do pane_release()
	if e.type == .UNFOCUSED || e.type == .MOUSE_LEAVE do prompt_rails_reset() // no hover or press left on a prompt rail
	if e.type == .MOUSE_MOVE do prompt_rails_pointer(e.mouse_x, e.mouse_y) // a prompt rail's hover lets go where the pointer left it
	if e.type == .KEY_DOWN && e.key_code == .U && e.modifiers == sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT {
		if !e.key_repeat do inspect_toggle()
		return
	}
	if inspect.on {
		tree_state: ^UI_Tree_State
		if ui_bridge_live != nil do tree_state = &ui_bridge_live.tree_state
		if inspect_event(tree_state, e) {app.redraw = true; return}
	}
	term_links_event(e) // ⌘ down or up, before anything takes the key (term_links.odin)
	drags_follow_focus()
	confirm_bar_sync_focus() // a tab switch the last event or a command made
	// A local tree drag owns input until release, even over a native surface.
	if b := ui_bridge_live; b != nil && b.tree_state.row_args != "" {
		s := &b.tree_state
		if ui_bridge_overlay_active() || s.top_modal != 0 || s.popup != 0 || e.type == .UNFOCUSED || e.type == .MOUSE_LEAVE ||
		   e.type == .MOUSE_DOWN || e.type == .MOUSE_MOVE && e.modifiers & sapp.MODIFIER_LMB == 0 || e.type == .MOUSE_UP && e.mouse_button != .LEFT {
			ui_tree_cancel_row(s)
		} else {
			#partial switch e.type {
			case .KEY_DOWN:
				if e.key_code == .ESCAPE do ui_tree_cancel_row(s)
				return
			case .KEY_UP, .CHAR, .CLIPBOARD_PASTED, .FILES_DROPPED, .MOUSE_SCROLL:
				return
			}
		}
	}
	if e.type == .MOUSE_DOWN do count_click(e.mouse_x, e.mouse_y)
	// the surfaces' bars test what is under the pointer by Clay's (clay.PointerOver: pane_chrome.odin)
	#partial switch e.type {
	case .MOUSE_DOWN, .MOUSE_UP, .MOUSE_MOVE, .MOUSE_SCROLL:
		clay.SetPointerState({e.mouse_x, e.mouse_y}, false)
	}
	only_cmd := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT) == sapp.MODIFIER_SUPER
	cmd_shift := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT) == sapp.MODIFIER_SUPER | sapp.MODIFIER_SHIFT
	// a toast's action button is above everything (Z_TOAST)
	if toast_event(e) do return
	// the protected host overlays' buttons (the confirmation bar, the quit notice), before a mod's
	// prompt and the tree: nothing traps the core's confirmation
	if e.type == .MOUSE_DOWN && e.mouse_button == .LEFT {
		app.pointer = {e.mouse_x, e.mouse_y}
		if host_overlay_press(e.mouse_x, e.mouse_y) {
			app.redraw = true
			return
		}
	}
	confirm_bar_mouse_down(e)
	if confirm_bar_key(e) do return // Enter confirms, Esc cancels ONLY while the confirm bar itself has focus
	// a mod's prompt is modal: it takes every other input until answered; ⌘Q still quits
	if mod_prompt_open() && mod_prompt_event(e) do return
	// a surface's right-click menu or the editor's outline takes all input until it closes (pane_chrome.odin)
	if menu.open && menu_event(e) {
		if e.type == .KEY_DOWN do app.key_taken = true
		return
	}
	if ed_outline.open && ed_outline_event(e) {
		if e.type == .KEY_DOWN do app.key_taken = true
		return
	}
	// A drag begun in an app keeps its moves and matching release even over Lua chrome.
	if len(apps) > 0 && (e.type == .MOUSE_MOVE || e.type == .MOUSE_UP && int(e.mouse_button) <= 2) {
		p := event_pane(e)
		if a := pane_app(p); a != nil && a.buttons != {} && (e.type == .MOUSE_MOVE ? pane_shown(p) : int(e.mouse_button) in a.buttons) {
			app_event(p, e)
			return
		}
	}
	// the Lua tree takes the pointer and the keys it wants first; ⌘ chords and what it leaves go
	// on to the window's own handling (ui_host_bridge.odin)
	if ui_bridge_live_event(e) {
		app.redraw = true
		return
	}
	if e.type == .KEY_DOWN {
		// ⌘K the palette, ⌘J Atlas, ⌘, Settings, ⌘/ the keyboard's section of Settings, ⇧⌘N a new session
		switch {
		case e.key_code == .K && only_cmd:
			lua_overlay_toggle("palette")
			return
		case e.key_code == .J && only_cmd:
			ime_cancel()
			if state.home_open do ui_do(core.Set_Home{open = false})
			else do ui_do(core.Set_Home{open = true})
			return
		case (e.key_code == .COMMA || (e.key_code == .SLASH && !editor_takes_cmd_slash())) && only_cmd:
			lua_overlay_toggle(e.key_code == .SLASH ? "shortcuts" : "settings") // ⌘/: Settings on its Keyboard section
			app.key_taken = true
			return
		case e.key_code == .N && (only_cmd || cmd_shift):
			ime_cancel()
			action_run(cmd_shift ? "new_session" : "new_menu")
			app.key_taken = true
			return
		case e.key_code == .ESCAPE && e.modifiers == 0 && lua_overlay_focused():
			// Set up Deckhand's Esc is its Skip (it opens by itself no more: setup_seen)
			if state.focus_widget == "setup" do ui_do(core.Setup_Sheet{open = false})
			else do ui_do(core.Set_Focus{""})
			app.key_taken = true
			return
		}
		// the panes' keys (pane_geometry.odin): ⌘D ⇧⌘D split, ⌃⌘arrows focus, ⌃⇧⌘arrows move the
		// tab, ⇧⌘W unsplit; from anywhere but a text field
		if !ui_bridge_field_focused() && pane_key(e) {
			ime_cancel()
			app.key_taken = true
			return
		}
	}
	// a Lua dialog (or Atlas's page) covers the panes: the keys, text and paste the tree left never
	// reach a terminal the user cannot see (⌘ chords go on: the menus' and the panes' keys; a ⌃C
	// never interrupts a hidden program)
	#partial switch e.type {
	case .KEY_DOWN, .KEY_UP, .CHAR:
		if e.modifiers & sapp.MODIFIER_SUPER == 0 && ui_bridge_keys_contained() {
			if e.type == .KEY_DOWN do app.key_taken = true
			return
		}
	case .CLIPBOARD_PASTED:
		if ui_bridge_keys_contained() do return
	}
	// a key that the window took (Enter, Esc) may close a field: its CHAR and KEY_UP events must
	// not reach the terminal then
	if e.type == .KEY_DOWN {
		app.key_in_widget = state.focus_widget != ""
		app.key_taken = false
	}
	if (e.type == .CHAR || e.type == .KEY_UP) && (app.key_taken || app.key_in_widget && state.focus_widget == "") do return
	// a press in a pane without the keyboard focuses it first, then acts in it (click-through)
	if e.type == .MOUSE_DOWN && !overlay_active() do pane_press(e)
	// the per-tab handlers get the pane the event is for: the pointer's (the press's while a
	// button is held), the focused one's for keys
	fp := event_pane(e)
	if e.type == .MOUSE_MOVE do pane_pointer_moved(e) // the pane it left hears it leave
	// a pointer over a pane whose tab the tree does not show (Atlas's page stands in for the panes):
	// none of its handlers gets the press, move or wheel (its terminal, editor, page or app is hidden)
	hidden := false
	#partial switch e.type {
	case .MOUSE_DOWN, .MOUSE_MOVE, .MOUSE_SCROLL:
		hidden = fp != nil && !pane_shown(fp)
	}
	old_ids := ids_pane_begin(fp) // its bars' Clay ids (pane_chrome.odin)
	defer ids_pane_end(old_ids)
	// the editor's find/replace/go-to fields take Enter, Esc and ⌘G first
	if editor_bar_focused() && editor_bar_key(active_editor(), e) do return
	if browser_url_key(fp, e) do return // a browser tab's URL field: Enter and Esc (browser_nav.odin)
	if !hidden && browser_polish_event(fp, e) { // a browser tab's ⌘F, zoom keys, pointer shape (browser_polish.odin)
		if e.type == .KEY_DOWN do confirm_bar_clear_focus()
		return
	}
	if !hidden && term_search_event(fp, e) { // a terminal tab's ⌘F find bar, ⌘G/⇧⌘G, prompt jumps (term_search.odin)
		if e.type == .KEY_DOWN do confirm_bar_clear_focus()
		return
	}
	if !hidden && surface_field_event(e) do return // a surface bar's focused field: typing, paste, a press in it (pane_chrome.odin)
	if !hidden && markdown_event(fp, e) do return // a Markdown tab's preview: wheel, keys, links (markdown_view.odin)
	// an editor tab: its keys while it has the keyboard, mouse and wheel over it
	// (under a Markdown preview only its find bar: the source editor is hidden)
	if ed := pane_editor(fp); !hidden && ed != nil && (!md_preview_shown(fp) || e.type == .MOUSE_DOWN) && editor_event(ed, e) do return
	if !hidden && annot_event(fp, e) do return // a browser tab's comment mode (browser_annotate.odin)
	if !hidden && browser_event(fp, e) do return // a browser tab on screen: the page gets it (browser.odin)
	if !hidden && app_event(fp, e) do return // an app tab on screen: the app gets it (app_tab.odin)
	// the session on screen's, whichever machine's: another machine's terminals are relayed copies
	// and its tabs' commands run there (machine_route.odin)
	t := active_view()
	mt := pane_view(fp) // the pointer's: the pane under it (or holding its press)
	if hidden do mt = nil
	tab := core.active_tab_view()
	cs := core.cur_view()
	kt := key_view()
	ktab := ui_bridge_key_tab() // key_view's tab: the focused pane's, or Atlas's Chat on screen
	if prompt_rail_event(mt, e) do return // the prompt rail's strip (prompt_rail.odin)
	#partial switch e.type {
	case .KEY_DOWN:
		if e.modifiers & sapp.MODIFIER_SUPER != 0 {
			#partial switch e.key_code {
			case .C: if ktab != nil do ui_do(core.Copy_Selection{ktab.id})
			case .Q: if !quit_notice_key_repeat(e) do ui_do(core.Quit{}) // a held ⌘Q is not the notice's answer (quit_notice.odin)
			case .T: // ⇧⌘T: reopen the last tab the user closed (closed_tabs.odin)
				if e.modifiers & sapp.MODIFIER_SHIFT != 0 {
					if e.modifiers & sapp.MODIFIER_ALT == 0 do action_run("reopen_closed_tab")
				} else if e.modifiers & sapp.MODIFIER_ALT != 0 do action_run("new_claude_tab")
				else if cs != nil do action_run("new_shell_tab")
			case .W:
				if e.modifiers & sapp.MODIFIER_SHIFT == 0 && tab != nil {
					close_tab_click(tab.id) // like its × (no-op on pinned tabs)
				}
			case .B:
				if e.modifiers & sapp.MODIFIER_ALT != 0 do ui_do(core.Set_Layout{right_open = !state.layout.right_open})
				else do ui_do(core.Set_Layout{left_open = !state.layout.left_open})
			case ._1 ..= ._9:
				if e.modifiers & sapp.MODIFIER_ALT != 0 { 	// ⌥⌘1–⌥⌘6: the Open section's rows (actions.odin)
					if id := menubar_key_action(e.key_code, e.modifiers); id != "" do action_run(id)
				} else {
					tab_nth_run(int(e.key_code) - int(sapp.Keycode._1)) // the focused pane's tab (actions.odin)
				}
			case .BACKSPACE, .LEFT, .RIGHT: // ⌘⌫ ⌘← ⌘→ alone: line editing (term.odin, mac_key_text); never a hidden terminal's
				if kt != nil && !ui_bridge_keys_contained() && mac_key_text(e.key_code, e.modifiers, false) != "" {
					core.claude_note_typed(ktab)
					term_key_down(kt, e)
				}
			case: // shortcuts only the menu bar has (⌘+, ⇧⌘], ⌥⌘↓…; menubar.odin)
				if id := menubar_key_action(e.key_code, e.modifiers); id != "" && (id != "markdown_preview" || md_takes_keys()) do action_run(id)
			}
			return // Cmd+V arrives as CLIPBOARD_PASTED
		}
		// a Claude tab's prompt holds text now: Deckhand holds what it would send (claude.odin);
		// Enter submits it (its hook says so) and Esc does not add text
		if kt != nil && e.key_code != .ENTER && e.key_code != .KP_ENTER && e.key_code != .ESCAPE do core.claude_note_typed(ktab)
		if kt != nil do term_key_down(kt, e)
	case .KEY_UP:
		if kt != nil && e.modifiers & sapp.MODIFIER_SUPER == 0 do term_key_up(kt, e)
	case .CHAR:
		if kt != nil && e.modifiers & sapp.MODIFIER_SUPER == 0 do term_char(kt, e)
	case .CLIPBOARD_PASTED:
		core.claude_note_typed(ktab)
		if ktab != nil && ktab.has_term do ui_do(core.Send_Text{tab_id = ktab.id, text = clipboard_text()})
	case .FILES_DROPPED:
		paths := make([]string, int(sapp.get_num_dropped_files()), context.temp_allocator)
		for &path, i in paths do path = strings.clone(string(sapp.get_dropped_file_path(i32(i))), context.temp_allocator)
		if ui_bridge_drop_files(e.mouse_x, e.mouse_y, paths) do return
		// Finder outside an explicit paste/copy/add-project target opens the IDE.
		for path in paths do ui_do_checked(core.Open_Workspace{path = path}, "Open in IDE")
	case .MOUSE_DOWN:
		app.pointer = {e.mouse_x, e.mouse_y}
		if mt != nil && in_pane(mt, e.mouse_x, e.mouse_y) {
			if term_link_mouse_down(mt, e) do return // ⌘-click or right-click on a link (term_links.odin)
			term_mouse_down(mt, e, app.clicks)
			return
		}
		// the top bar is the title bar: a press the tree left there moves the window, and a
		// double-click zooms (or what the user set in System Settings); the tree starts below the
		// confirmation bar (its presses, and the quit notice's, are host_overlay_press's), so the
		// top bar moves down with it
		if e.mouse_button == .LEFT && e.mouse_y < host_bars_h() + px(TAB_STRIP_H) {
			if app.clicks == 2 do window_titlebar_double_click()
			else if app.clicks == 1 do window_drag()
			return
		}
		app.redraw = true
	case .MOUSE_UP:
		if mt != nil do term_mouse_up(mt, e)
	case .MOUSE_MOVE:
		app.pointer = {e.mouse_x, e.mouse_y}
		in_term := (mt != nil && in_pane(mt, e.mouse_x, e.mouse_y)) || editor_text_hit(pane_editor(fp), e.mouse_x, e.mouse_y)
		cursor := in_term ? sapp.Mouse_Cursor.IBEAM : .DEFAULT
		if sapp.isvalid() && sapp.get_mouse_cursor() != cursor do sapp.set_mouse_cursor(cursor)
		markdown_hover(e.mouse_x, e.mouse_y) // a link under the pointer (markdown_view.odin)
		// ⌘ held over a terminal's link: underlined, a hand and its URL (term_links.odin)
		term_links_frame()
		if mt != nil do term_mouse_move(mt, e)
	case .MOUSE_SCROLL:
		if mt != nil do term_scroll(mt, e)
	case .RESIZED, .RESTORED, .RESUMED:
		app.redraw = true
	case .FOCUSED:
		app.window_active = true
		// the session on screen is seen now: its bell entries are read
		if core.notify_wants_seen(state.current_session) do client_internal(core.Notifications_Mark_Read{session = state.current_session})
		for id in core.status_wants_seen() do client_internal(core.Set_Unread{tab_id = id, unread = false}) // agent_status.odin
		if kt != nil do term_focus(kt, true)
	case .UNFOCUSED:
		app.window_active = false
		for _, x in term_views {
			term_cancel_drag(x) // its release may go to another app
			term_link_clear(x) // and ⌘'s
		}
		if kt != nil do term_focus(kt, false)
	case .QUIT_REQUESTED:
		if !app_closing() && job_sheet_holds_quit() {
			app.close_asked = {}
			sapp.cancel_quit()
			return
		}
		// a separate core: the window closes, the core and its sessions run on (quit_route)
		if client_separate() {
			app.close_asked = {}
			// files with unsaved changes keep the window; the first close shows the notice, and the
			// close waits for it; never a modal here (quit_notice.odin)
			if !quit_close_separate(len(tab_views_unsaved_paths()) > 0) do return
			app.closing = true
			platform_hide_windows()
			if core.autotest_active do fmt.println("[autotest] quit: windows hidden")
			return
		}
		// window close / Cmd+Q from the menu: ask first if anything runs
		if !core.app_quitting {
			sapp.cancel_quit()
			ui_do(core.Quit{})
			return
		}
		// the window goes first: the handover can wait seconds (an upgrade in flight, the ack, the
		// snapshots), and nothing is drawn meanwhile
		core.core_loop_stop() // no tick from the timer during the handover's waits
		platform_hide_windows()
		if core.autotest_active do fmt.println("[autotest] quit: windows hidden")
		// keep_sessions: the holder keeps the held tabs (snapshots and handover.json first);
		// otherwise they are released as direct ones are hung up
		// services first, with the core's own stop path (Stop All; any quit while Keep sessions
		// running is off): never the holder's pid-only SIGHUP (services_run.odin)
		core.services_at_quit()
		if core.app_stop_sessions do core.holder_shutdown()
		else do core.holder_handover()
		core.relaunch_helper_send("") // an update's helper without a secret (none was handed over): it only relaunches
		core.persist_quit() // while the shells still run (their cwd is saved; held ids with a handover)
		core.close_all()
	}
}

// The confirmation bar's content as last drawn, and when it changed: a
// second click right after a Confirm/Cancel must not land on the next
// confirmation that slid into its place (a double-click).
BAR_GUARD :: 300 * time.Millisecond
bar_shown: string // token of the confirmation the bar showed in the last layout (owned)
bar_changed: time.Tick
bar_clicked: time.Tick

bar_layout_done :: proc() {
	tok := len(state.pending_confirmations) > 0 ? state.pending_confirmations[0].token : ""
	if tok == bar_shown do return
	delete(bar_shown)
	bar_shown = strings.clone(tok)
	bar_changed = time.tick_now()
}

bar_click_ok :: proc(token: string) -> bool {
	now := time.tick_now()
	defer bar_clicked = now
	// not what the user saw, or just replaced right after their last click
	if token != bar_shown do return false
	if bar_clicked != {} && time.tick_diff(bar_changed, now) < BAR_GUARD && time.tick_diff(bar_clicked, bar_changed) < BAR_GUARD do return false // the change came from that click
	return true
}

// Pane p's tab at its draw rect; IME marked text when its terminal (t) has the keyboard.
pane_draw :: proc(p: ^core.Pane, t: ^Term_View, typing: bool) {
	cs := core.cur_view()
	tab := core.pane_tab(cs, p) // another machine's: only its terminals draw (no editor, page or app of it here)
	if tab == nil || (!tab.has_term && editor_of(tab.id) == nil && browser_of(tab.id) == nil && app_of(tab.id) == nil) do return
	if cs != nil && cs.home {
		if _, is_pi := tab.kind.(core.Pi_Tab); is_pi && (tab.status != .Running || atlas_restarting()) do return
	}
	r := pane_draw_rect(p)
	if r.z <= 0 || r.w <= 0 do return
	v := tab_view(tab.kind) // nil: a kind this window does not know (a newer core's; nothing to draw)
	if v == nil || v.draw == nil do return
	// During resize the terminal stream may still hold the old, wider grid.
	if tab.has_term do sgl_scissor(r.x, r.y, r.z, r.w)
	defer if tab.has_term do sgl_scissor(0, 0, 1 << 15, 1 << 15)
	v.draw(tab.id, r.x, r.y, r.z, r.w)
	if pt := term_view_peek(tab.id); pt != nil do prompt_rail_draw(pt) // an agent tab's prompt rail (prompt_rail.odin)
	if pt := term_view_peek(tab.id); pt != nil && pt == t && typing do term_draw_marked(pt, ime.marked, ime.caret)
}

// Hit under the pointer from the last layout (no click).
// Token-bound, local-UI-only focus tracking for the confirm bar.
//
// Only confirmations raised immediately by this window's own action (caller.kind == .UI &&
// !caller.hub && !caller.web, arriving within CONFIRM_BAR_AUTO_FOCUS_WINDOW of a local dispatch
// with no intervening typing/click) auto-focus the bar when they become head while no
// modal/overlay/text field is active. Agent/CLI/mod/hub/paired-browser/remote-machine/late-async
// confirmations NEVER steal Enter/Esc from an active terminal, editor, browser or app tab; and
// any click outside the confirm bar, any non-Enter/Esc keystroke, or any session/tab switch
// immediately clears confirm-bar focus so typing in a tab can never accidentally confirm a prompt.
CONFIRM_BAR_AUTO_FOCUS_WINDOW :: 500 * time.Millisecond

confirm_bar_focus_token:       string // heap
confirm_bar_seen_head:         string // heap
confirm_bar_last_session:      u64
confirm_bar_last_tab:          u64
confirm_bar_local_dispatch_at: time.Tick

confirm_bar_note_local_dispatch :: proc() {
	confirm_bar_local_dispatch_at = time.tick_now()
}

@(private = "file")
confirm_bar_active_tab_id :: proc() -> u64 {
	if t := core.active_tab_view(); t != nil do return t.id
	return 0
}

confirm_bar_clear_focus :: proc() {
	confirm_bar_local_dispatch_at = {}
	if confirm_bar_focus_token == "" do return
	delete(confirm_bar_focus_token, runtime.heap_allocator())
	confirm_bar_focus_token = ""
	app.redraw = true
}

confirm_bar_reset :: proc() {
	heap := runtime.heap_allocator()
	delete(confirm_bar_focus_token, heap)
	delete(confirm_bar_seen_head, heap)
	confirm_bar_focus_token = ""
	confirm_bar_seen_head = ""
	confirm_bar_last_session = 0
	confirm_bar_last_tab = 0
	confirm_bar_local_dispatch_at = {}
	confirm_bar_prompt_seen = 0
}

// What keeps the keyboard from the confirmation bar: a surface's menu, the editor's outline, a
// focused widget or editor bar. Not a mod's prompt: the bar sits above it, and a click on the bar
// focuses it there too (it never focuses by itself over one: confirm_bar_sync_focus).
confirm_bar_blocked :: proc() -> bool {return menu.open || ed_outline.open || state.focus_widget != "" || editor_bar_focused()}

confirm_bar_prompt_seen: u64 // the mod prompt open at the last confirm_bar_sync_focus (0: none)

confirm_bar_focus_head :: proc() {
	if len(state.pending_confirmations) == 0 do return
	if confirm_bar_blocked() do return
	tok := state.pending_confirmations[0].token
	if confirm_bar_focus_token == tok do return
	heap := runtime.heap_allocator()
	delete(confirm_bar_focus_token, heap)
	confirm_bar_focus_token = strings.clone(tok, heap)
	app.redraw = true
}

confirm_bar_sync_focus :: proc() {
	heap := runtime.heap_allocator()
	cur_sess := state.current_session
	cur_tab := confirm_bar_active_tab_id()
	switched := cur_sess != confirm_bar_last_session || cur_tab != confirm_bar_last_tab
	confirm_bar_last_session = cur_sess
	confirm_bar_last_tab = cur_tab
	if len(state.pending_confirmations) == 0 {
		if confirm_bar_focus_token != "" {
			delete(confirm_bar_focus_token, heap)
			confirm_bar_focus_token = ""
			app.redraw = true
		}
		if confirm_bar_seen_head != "" {
			delete(confirm_bar_seen_head, heap)
			confirm_bar_seen_head = ""
		}
		return
	}
	head := state.pending_confirmations[0]
	if head.token != confirm_bar_seen_head {
		delete(confirm_bar_seen_head, heap)
		confirm_bar_seen_head = strings.clone(head.token, heap)
		delete(confirm_bar_focus_token, heap)
		confirm_bar_focus_token = ""
		local_recent := confirm_bar_local_dispatch_at != {} && time.tick_since(confirm_bar_local_dispatch_at) <= CONFIRM_BAR_AUTO_FOCUS_WINDOW
		if local_recent && head.caller.kind == .UI && !head.caller.hub && !head.caller.web && !overlay_active() && state.focus_widget == "" && !editor_bar_focused() {
			confirm_bar_focus_token = strings.clone(head.token, heap)
			confirm_bar_local_dispatch_at = {}
		}
		app.redraw = true
	} else if switched {
		confirm_bar_clear_focus()
	} else if confirm_bar_focus_token != "" && confirm_bar_focus_token != head.token {
		confirm_bar_clear_focus()
	}
	if confirm_bar_blocked() do confirm_bar_clear_focus()
	// a mod's prompt that opens while the bar has the keyboard takes it: its Enter or Esc must never
	// answer the confirmation behind it (a click on the bar focuses it over the prompt again)
	prompt := mod_prompt_open() ? state.mod_prompt.request_id : 0
	if prompt != confirm_bar_prompt_seen {
		confirm_bar_prompt_seen = prompt
		if prompt != 0 do confirm_bar_clear_focus()
	}
}

confirm_bar_is_focused :: proc() -> bool {
	return len(state.pending_confirmations) > 0 &&
		confirm_bar_focus_token != "" &&
		confirm_bar_focus_token == state.pending_confirmations[0].token &&
		!confirm_bar_blocked()
}

confirm_bar_mouse_down :: proc(e: ^sapp.Event) {
	if e.type != .MOUSE_DOWN do return
	if len(state.pending_confirmations) == 0 {
		confirm_bar_local_dispatch_at = {}
		return
	}
	// a press on the bar is host_overlay_press's (ui.odin); anywhere else takes the focus off it
	if !inside(clay.ID("confirm_bar"), e.mouse_x, e.mouse_y) do confirm_bar_clear_focus()
}

// Keyboard answering for the confirm bar: plain Enter confirms and plain Esc cancels ONLY while
// the confirm bar itself has focus. Pure modifiers leave focus alone; any other key immediately
// yields focus (and disarms any pending local auto-focus) so typing/shortcuts go straight to the active tab.
confirm_bar_key :: proc(e: ^sapp.Event) -> bool {
	confirm_bar_sync_focus()
	if e.type != .KEY_DOWN do return false
	#partial switch e.key_code {
	case .LEFT_SHIFT, .RIGHT_SHIFT, .LEFT_CONTROL, .RIGHT_CONTROL, .LEFT_ALT, .RIGHT_ALT, .LEFT_SUPER, .RIGHT_SUPER:
		return false
	}
	if !confirm_bar_is_focused() {
		confirm_bar_local_dispatch_at = {}
		return false
	}
	no_mods := e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL | sapp.MODIFIER_ALT | sapp.MODIFIER_SHIFT) == 0
	if no_mods && (e.key_code == .ENTER || e.key_code == .KP_ENTER || e.key_code == .ESCAPE) {
		if e.key_repeat do return false
		tok := strings.clone(state.pending_confirmations[0].token, context.temp_allocator)
		confirm_bar_clear_focus()
		if e.key_code == .ESCAPE {
			cancel_pending(tok)
		} else {
			confirm_pending(tok)
		}
		app.key_taken = true
		app.redraw = true
		return true
	}
	confirm_bar_clear_focus()
	return false
}

@(private = "file")
confirm_action_feedback :: proc(cmd: core.Command) -> (label, done: string) {
	#partial switch c in cmd {
	case core.Set_Claude_Default_Flags:
		if c.harness == .Codex do return "Codex full access", c.skip_permissions ? "Codex full access on" : "Codex full access off"
		return "Skip permissions", c.skip_permissions ? "Skip permissions on" : "Skip permissions off"
	case core.Remove_Claude_Account, core.Remove_Antigravity_Account:
		return "Remove account", ""
	case core.Machine_Remove:
		return "Remove machine", ""
	case core.Set_Machines_Reachable:
		return "Allow other machines", ""
	case core.Set_Web_Access:
		return "Web access", ""
	case core.Delete_Path:
		return "Delete", ""
	case core.Job_Delete:
		return "Delete job", ""
	case core.Changes_Discard:
		return "Discard changes", ""
	case core.Quit:
		return "Quit", ""
	}
	return "Confirm", ""
}

// The user confirmed a pending command: resend it with its token.
confirm_pending :: proc(token: string) {
	// TODO(M6-D/E): another machine's confirmations asked here (machine_route.odin) re-send the
	// user's command with its token; a type missing below (or Changes_Discard's second question)
	// can't be confirmed from here. Not reachable yet: only terminal tabs' commands reach one.
	for p in state.pending_confirmations {
		if p.token != token do continue
		confirm_bar_clear_focus()
		// a command this window cannot decode (a newer core's: the replica holds nil) is never
		// confirmed blind; Cancel still works
		if p.command == nil {
			toast_show("This needs a newer Deckhand to confirm: cancel it, or confirm it there", true)
			return
		}
		cmd := p.command
		#partial switch c in p.command {
		case core.Close_Tab: cmd = core.Close_Tab{tab_id = c.tab_id, confirm = token, comments = c.comments}
		case core.Close_Session: cmd = core.Close_Session{session = c.session, confirm = token, ask = c.ask, comments = c.comments}
		case core.Restart_Session: cmd = core.Restart_Session{session = c.session, tab_id = c.tab_id, confirm = token}
		case core.Quit:      cmd = core.Quit{confirm = token, stop_sessions = c.stop_sessions}
		case core.Update_Install: cmd = core.Update_Install{confirm = token}
		case core.Pi_Reload: cmd = core.Pi_Reload{tab_id = c.tab_id, confirm = token}
		case core.Pi_Reload_All: cmd = core.Pi_Reload_All{only_changed = c.only_changed, confirm = token}
		case core.Pi_Restart_Updated: cmd = core.Pi_Restart_Updated{confirm = token}
		case core.Claude_Restart_Changed: cmd = core.Claude_Restart_Changed{update = c.update, all = c.all, confirm = token, harness = c.harness}
		case core.Claude_Restart_Anyway: cmd = core.Claude_Restart_Anyway{tab_id = c.tab_id, confirm = token}
		case core.Reload_File: cmd = core.Reload_File{tab_id = c.tab_id, confirm = token}
		case core.Delete_Path: cmd = core.Delete_Path{path = c.path, paths = c.paths, confirm = token}
		case core.Create_File: cmd = core.Create_File{path = c.path, confirm = token}
		case core.Create_Dir:  cmd = core.Create_Dir{path = c.path, confirm = token}
		case core.Rename_Path: cmd = core.Rename_Path{from = c.from, to = c.to, confirm = token}
		case core.Fs_Copy:     cmd = core.Fs_Copy{from = c.from, to = c.to, unique = c.unique, confirm = token}
		case core.Worktree_Cleanup: cmd = core.Worktree_Cleanup{path = c.path, confirm = token}
		case core.Job_Delete:  cmd = core.Job_Delete{job = c.job, confirm = token}
		case core.Changes_Discard: cmd = core.Changes_Discard{tab_id = c.tab_id, path = c.path, status = c.status, second = c.second, confirm = token}
		case core.Markdown_Follow: cmd = core.Markdown_Follow{tab_id = c.tab_id, url = c.url, confirm = token}
		case core.Set_Claude_Default_Flags: cmd = core.Set_Claude_Default_Flags{skip_permissions = c.skip_permissions, harness = c.harness, confirm = token}
		case core.Set_Project_Harness: cmd = core.Set_Project_Harness{project_id = c.project_id, harness = c.harness, field = c.field, value = c.value, confirm = token}
		case core.Machine_Remove: cmd = core.Machine_Remove{no = c.no, confirm = token}
		case core.Remove_Claude_Account: cmd = core.Remove_Claude_Account{account = c.account, harness = c.harness, confirm = token}
		case core.Remove_Antigravity_Account: cmd = core.Remove_Antigravity_Account{account = c.account, confirm = token}
		case core.Set_Machines_Reachable: cmd = core.Set_Machines_Reachable{on = c.on, confirm = token}
		case core.Set_Web_Access: cmd = core.Set_Web_Access{on = c.on, confirm = token}
		case core.Install_Agy: cmd = core.Install_Agy{confirm = token}
		case core.Panel_Action:
			pa := core.Panel_Action{
				tab_id  = c.tab_id,
				panel   = strings.clone(c.panel, context.temp_allocator),
				row     = strings.clone(c.row, context.temp_allocator),
				action  = strings.clone(c.action, context.temp_allocator),
				confirm = token,
				text    = c.text != "" ? strings.clone(c.text, context.temp_allocator) : "",
			}
			cmd = pa
		}
		if p.caller.kind == .UI && !p.caller.hub do closed_tab_answered(p.command, true) // the user's own close: ⇧⌘T (closed_tabs.odin)
		lbl, done := confirm_action_feedback(cmd)
		ui_do_checked(cmd, lbl, done)
		return
	}
}

inside :: proc(id: clay.ElementId, x, y: f32) -> bool {
	d := clay.GetElementData(id)
	b := d.boundingBox
	return d.found && x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height
}

// Counts presses at about the same place within the system's double-click
// interval: 1, 2 (word), 3 (line), ...
count_click :: proc(x, y: f32) {
	now := time.tick_now()
	near := abs(x - app.last_click_at.x) <= px(SP_1) && abs(y - app.last_click_at.y) <= px(SP_1)
	quick := app.last_click != {} && time.duration_seconds(time.tick_diff(app.last_click, now)) <= platform_double_click_interval()
	app.clicks = near && quick ? app.clicks + 1 : 1
	app.last_click, app.last_click_at = now, {x, y}
}

// CHAR events carry UTF-16 units: pairs of surrogates make one character.
app_surrogate: u32

utf16_unit :: proc(pending: ^u32, cp: u32) -> (rune, bool) {
	if cp >= 0xD800 && cp < 0xDC00 {
		pending^ = cp
		return 0, false
	}
	if cp >= 0xDC00 && cp < 0xE000 {
		if pending^ == 0 do return 0, false
		r := rune(0x10000 + ((pending^ - 0xD800) << 10) + (cp - 0xDC00))
		pending^ = 0
		return r, true
	}
	pending^ = 0
	return rune(cp), true
}

// ---- input methods (platform_darwin.odin calls these) ----

// The input method committed text: into the focused field, else typed into
// the current terminal as UTF-8.
ime_commit :: proc(text: string) {
	if !autotest_allows_input() do return
	ime_set_marked("", 0)
	if inspect.composing {
		tf_insert(&inspect.field, core.cut_utf8(text, core.COMMENT_TEXT_MAX))
	} else if ui_bridge_ime_commit(text) { 	// a focused field of the live tree (ui_host_bridge.odin)
	} else if f, _, _ := focused_field(); f != nil {
		tf_insert(f, text) // a mod's prompt (ui_mod_prompt.odin)
	} else if mod_prompt_open() { // modal: never leak the text to the terminal behind it
	} else if ui_bridge_keys_contained() { // a Lua dialog or Atlas's page covers it: neither
	} else if t := key_view(); t != nil {
		core.claude_note_typed(ui_bridge_key_tab())
		term_text_input(t, text)
	} else if ed := active_editor(); ed != nil {
		editor_ime_commit(ed, text)
	}
	app.redraw = true
}

ime_set_marked :: proc(text: string, caret: int) {
	if !autotest_allows_input() do return
	if f, _, _ := focused_field(); text != "" && mod_prompt_open() && f == nil { 	// takes no text: no composition, here or in the platform
		ime_os_cancel()
		return
	}
	// a Lua dialog (or Atlas's page) covers the terminal and no field of it has the keyboard: the
	// same (ime_commit would drop the text)
	if text != "" && !inspect.composing && !ui_bridge_field_focused() && ui_bridge_keys_contained() {
		ime_os_cancel()
		return
	}
	if text == ime.marked do return
	delete(ime.marked)
	ime.marked = strings.clone(text)
	ime.caret = caret
	app.redraw = true
	if inspect.composing || ui_bridge_ime_marked(text, caret) do return // a focused field of the live tree shows it (ui_host_bridge.odin)
	if t := key_view(); t != nil do t.changed = true
}

ime_cancel :: proc() {
	if ime.marked == "" do return
	ime_os_cancel()
	ime_set_marked("", 0)
}

// The platform's input method drops its composition.
ime_os_cancel :: proc() {
	ime.os_cancels += 1
	platform_ime_cancel()
}

// Option starts dead keys (é, ü) in text fields; in a terminal it is Alt.
ime_option_composes :: proc() -> bool {
	if mod_prompt_open() || native_widget_focused() || ui_bridge_field_focused() do return true
	return active_editor() != nil
}

// The candidate window's anchor: the field caret, else the terminal cursor.
ime_anchor :: proc() -> [4]f32 {
	if !mod_prompt_open() && !native_widget_focused() && !ui_bridge_field_focused() {
		if t := key_view(); t != nil do return {t.cursor_px.x, t.cursor_px.y, font.cell_w, font.cell_h}
	}
	return ime.caret_rect // a field's caret, or the editor's (editor_draw)
}

// Sokol's _sapp.window_title is a fixed 128-byte char buffer (127 UTF-8 bytes + NUL) that
// truncates without checking UTF-8 rune boundaries (issue #411).
SOKOL_TITLE_MAX_BYTES :: 127

// Ensures a window title is valid UTF-8 with no embedded NUL bytes; when max_bytes > 0, truncates
// on a valid UTF-8 rune boundary so len(out) <= max_bytes.
window_title_sanitize :: proc(title: string, max_bytes := 0, allocator := context.temp_allocator) -> string {
	if (max_bytes <= 0 || len(title) <= max_bytes) && utf8.valid_string(title) && strings.index_byte(title, 0) < 0 {
		return title
	}
	b := strings.builder_make(allocator)
	i := 0
	for i < len(title) {
		r, w := utf8.decode_rune_in_string(title[i:])
		if w <= 0 do break
		i += w
		if r == 0 do continue
		enc, enc_n := utf8.encode_rune(r)
		if max_bytes > 0 && strings.builder_len(b) + enc_n > max_bytes do break
		strings.write_bytes(&b, enc[:enc_n])
	}
	return strings.to_string(b)
}

// Window title (hidden in the title bar; Mission Control, the Window menu
// and ⌘` show it): the current session's title.
update_window_title :: proc() {
	title := "Deckhand"
	if cs := core.cur_view(); cs != nil {
		_, place := core.session_place(cs)
		title = fmt.tprintf("%s · %s — Deckhand", place, core.open_session_title(cs))
		if cs.machine != 0 do title = fmt.tprintf("%s · %s", core.machine_name(cs.machine), title) // another machine's session
	}
	title = window_title_sanitize(title)
	if title == "" do title = "Deckhand"
	if title == app.window_title do return
	delete(app.window_title)
	app.window_title = strings.clone(title)
	platform_set_window_title(title)
}

utf8_string :: proc(r: rune) -> string {
	b, n := utf8.encode_rune(r)
	return strings.clone(string(b[:n]), context.temp_allocator)
}

cleanup :: proc "c" () {
	context = core.app_context
	ui_bridge_live_stop()
	if client_separate() { // the core's things are the core process's
		confirm_bar_reset()
		ui_async_shutdown()
		md_images_shutdown()
		cw.sock_flush(client.sock)
		browser_shutdown()
		app_shutdown()
		annot_draft_shutdown()
		sgl.shutdown()
		sg.shutdown()
		if autotest.failures > 0 do os.exit(1)
		return
	}
	core.core_loop_stop()
	core.login_env_kill_probe() // a refresh's shell still running (login_env.odin)
	core.harness_no_sudo_sweep(at_quit = true) // a run's no-sudo folder (harness_install.odin)
	core.persist_quit()
	core.titles_save()
	core.socket_stop()
	core.jobs_shutdown()
	core.mod_exec_shutdown() // mods' running commands: their process groups (mod_exec.odin)
	core.skill_verify_shutdown()
	core.memory_sync_shutdown()
	core.close_all()
	core.holder_client_stop() // the session holder's connection (holder_client.odin)
	browser_shutdown() // CEF before sokol (browser.odin)
	app_shutdown() // app tabs' processes (app_tab.odin)
	core.comments_shutdown() // this run's crops (comments.odin)
	annot_draft_shutdown() // and the comment bar's (browser_annotate.odin)
	confirm_bar_reset()
	ui_async_shutdown() // pending window async ops (client_async.odin)
	md_images_shutdown() // the Markdown image worker & its queued files and pictures (markdown_view.odin)
	sgl.shutdown()
	sg.shutdown()
	if autotest.failures > 0 do os.exit(1)
}

// Command line, checked before any window opens.
App_Args :: struct {
	dir:        string,
	token_kind: string, // "script" | "control" | ""
	fresh:      bool, // --fresh: do not restore the saved workspace
	claude:     bool, // --claude DIR: a Claude session there instead of a pi chat
}
app_args: App_Args

when core.TEST_HOOKS {
	APP_USAGE :: "usage: deckhand [--fresh] [--print-token script|control] [--claude] [DIR]   |   deckhand --ctl [--wait MS] JSON..."
	PRINT_TOKEN_FLAG :: "--print-token"
} else {
	APP_USAGE :: "usage: deckhand [--fresh] [--claude] [DIR]   |   deckhand --ctl [--wait MS] JSON..."
	PRINT_TOKEN_FLAG :: "" // never matches: a release build has no --print-token (test_hooks.odin)
}

// The command line (after the program's name; --ctl is handled before). --claude needs DIR.
app_args_parse :: proc(args: []string) -> (a: App_Args, ok: bool) {
	for i := 0; i < len(args); i += 1 {
		x := args[i]
		if PRINT_TOKEN_FLAG != "" && x == PRINT_TOKEN_FLAG && i + 1 < len(args) && (args[i + 1] == "script" || args[i + 1] == "control") {
			a.token_kind = args[i + 1]
			i += 1
		} else if x == "--fresh" {
			a.fresh = true
		} else if x == "--claude" {
			a.claude = true
		} else if strings.has_prefix(x, "-") || a.dir != "" {
			return {}, false
		} else do a.dir = x
	}
	if a.claude && a.dir == "" do return {}, false
	return a, true
}

// The project `deckhand DIR` starts in: the one Add_Project made or selected for DIR; 0 = none.
launch_project :: proc(r: core.Result) -> u64 {
	return r.ok ? r.created_id : 0
}

// What `deckhand DIR` starts in project pid once the pane has a size: a pi chat (without pi, a
// Claude session when Claude Code is installed, else a Codex session when Codex is), or with
// --claude a Claude session (the user's own launch: it comes to the front; without Claude Code a
// toast says how to install it).
launch_start :: proc(claude: bool, pid: u64) -> core.Command {
	if pid == 0 || core.find_project(pid) == nil do return nil // never the project that happened to be selected
	if claude do return core.New_Claude_Session{project_id = pid, harness = .Claude}
	if !launch_settled(claude) do return nil // not yet: the frame asks again (launch_settled)
	if !core.pi_installed() {
		if core.claude_installed() do return core.New_Claude_Session{project_id = pid, harness = .Claude} // Claude Code without pi (harness.odin)
		if core.codex_installed() do return core.New_Claude_Session{project_id = pid, harness = .Codex} // Codex alone
		if core.copilot_installed() do return core.New_Claude_Session{project_id = pid, harness = .Copilot} // Copilot alone
	}
	return core.New_Chat{project_id = pid}
}

// Whether `deckhand DIR` may choose its harness now: always with --claude; else once detection
// settled. On a cold launch a harness counts as there while the login shell is asked
// (harness_installed, harness.odin), and a user without pi would get a pi chat that exits 127 (or
// without Claude Code, a Claude tab that does); the lookups always answer (harness_lookup_timeout)
// and wake the window.
launch_settled :: proc(claude: bool) -> bool {
	if claude do return true
	for h in core.Harness do _, _ = core.harness_installed(h) // starts a lookup where nothing found it by stat
	return !core.harness_lookup_asking()
}

// Test mode's backing scale from DECKHAND_SCALE (docs/DEVELOPING.md "Test mode"): unset or empty
// is 1, so a scene's pixels are the same on every Mac; else a number from 1 to 4.
test_scale_parse :: proc(env: string) -> (scale: f64, ok: bool) {
	s := strings.trim_space(env)
	if s == "" do return 1, true
	v, parsed := strconv.parse_f64(s)
	if !parsed || !(v >= 1 && v <= 4) do return 0, false // NaN fails both
	return v, true
}

main :: proc() {
	core.persist.launch = time.tick_now()
	if len(os.args) > 1 && os.args[1] == "--ctl" {
		ctl_core_ensure() // a separate core that went: launched again (client_core.odin)
		os.exit(core.ctl_main(os.args[2:]))
	}
	ok: bool
	app_args, ok = app_args_parse(os.args[1:])
	if !ok {
		fmt.eprintln(APP_USAGE)
		os.exit(2)
	}
	core.app_context = context
	fd_limit_raise() // launchd's soft limit of 256 is too few for the window (fd_limit.odin)
	// from the Dock or Finder: the login shell's environment, before any thread (login_env.odin)
	core.login_env_startup()
	when core.TEST_HOOKS {
		// test mode is quiet unless DECKHAND_QUIET=0: the window never shows or takes focus
		if core.hook_env(.Script) != "" && core.hook_env(.Quiet) != "0" do platform_quiet()
		// test mode: the same backing scale on every Mac (DECKHAND_SCALE, default 1), quiet or not
		if core.hook_env(.Script) != "" {
			scale, sok := test_scale_parse(core.hook_env(.Scale))
			if !sok {
				fmt.eprintln("Deckhand: DECKHAND_SCALE must be a number from 1 to 4 (test mode's backing scale; unset = 1)")
				os.exit(2)
			}
			platform_test_scale(scale)
		}
	}
	platform_display_hook() // sokol's display link: the window's screen's rate (platform_macos.m)
	// Install UNUserNotificationCenterDelegate before sapp.run (before applicationDidFinishLaunching completes).
	if core.hook_env(.Script) == "" do platform_notify_init()
	sapp.run({
		init_cb = init,
		frame_cb = frame,
		event_cb = event_os,
		cleanup_cb = cleanup,
		width = 1400,
		height = 860,
		high_dpi = true,
		window_title = "Deckhand",
		enable_clipboard = true,
		enable_dragndrop = true, // folders dropped on the window become projects
		max_dropped_files = 16,
		max_dropped_file_path_length = 4096,
		clipboard_size = 4 * 1024 * 1024,
		logger = {func = slog.func},
	})
}

// A session holder from another build runs (state.holder_ask, core holder_client.odin): asked
// once, outside any frame's drawing. Test mode never shows the modal: it logs the question, and
// the script answers with holder_replace.
@(private = "file")
holder_asked: i32

@(private = "file")
holder_ask_tick :: proc() {
	ask := state.holder_ask
	if ask.pid == 0 || ask.pid == holder_asked do return
	holder_asked = ask.pid
	text := fmt.tprintf("A session holder from another build is running (%d session%s). Stop it and start a new one?", ask.sessions, ask.sessions == 1 ? "" : "s")
	if core.autotest_active {
		fmt.println("[autotest] holder ask:", text)
		return
	}
	stop := platform_ask("Another session holder is running", fmt.tprintf("%s\n\nStopping it ends its sessions. Otherwise Deckhand runs without one: tabs opened now stop when Deckhand quits.", text), "Stop It and Start a New One", "Keep It Running")
	client_send(core.Holder_Replace{stop = stop})
}

// The user cancelled a pending command (the bar's Cancel).
cancel_pending :: proc(token: string) {
	confirm_bar_clear_focus()
	for p in state.pending_confirmations do if p.token == token && p.caller.kind == .UI && !p.caller.hub do closed_tab_answered(p.command, false) // closed_tabs.odin
	ui_do(core.Cancel_Confirmation{token = token})
}
