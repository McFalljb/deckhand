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
//             dispatch" effect); effects then run by the provider's trust: a bundled provider's
//             dispatch is the user's command, a user or mod provider's only when its command may
//             be sent by anyone, asks no confirmation and is not long running (never elevated:
//             the rest is refused and counted, with a diagnostic); other effects (deck.exec,
//             timers) belong to the mod host and are refused here;
//   .Host     the host's own: the recovery notice's reload, safe mode on and off.
//
// Reload is transactional (uilua.host_reload): a package that does not load, render or validate
// keeps the last good tree and adds a diagnostic naming the file and line; with no good
// generation at all the pre-Lua recovery tree shows (a Recovery native and the focused terminal).
// ui_bridge_watch reads the package again every UI_BRIDGE_WATCH and reloads when its hash moved.
//
// Opt-in until the W14 cutover: DECKHAND_UI_TREE=1 (a test-build hook, compiled out of release)
// makes the live window lay out the Lua tree in place of the Odin screens (ui_bridge_live);
// otherwise nothing here runs and the legacy UI is unchanged.

import "core:encoding/json"
import "core:fmt"
import "core:slice"
import "core:strings"
import "core:time"
import "core"
import jg "jsonguard"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import "uiir"
import "uilua"

UI_BRIDGE_WATCH :: 500 * time.Millisecond
UI_BRIDGE_PENDING_MAX :: 64 // activations queued by one input event at most

// Host-route action ids (UI_Tree_Route.Host).
UI_BRIDGE_RECOVER :: "deckhand.ui.recover"
UI_BRIDGE_SAFE_ON :: "deckhand.ui.safe_mode_on"
UI_BRIDGE_SAFE_OFF :: "deckhand.ui.safe_mode_off"

UI_Bridge_Mod :: struct {
	id, dir: string, // an approved mod's id and its ui/ folder
}

UI_Bridge_Config :: struct {
	ui_dir:   string, // the bundled ui/ folder ("": none: the recovery tree)
	data_dir: string, // the user's data dir: <data_dir>/ui overrides and components ("": none)
	mods:     []UI_Bridge_Mod, // approved UI mods (the core's mod policy decided)
	profile:  u8, // uilua.PROFILE_DESKTOP or PROFILE_COMPACT
	platform: string, // "macos" (default), "linux", "web"
	// runs the user's command (nil: client_call, the window's own path to the core)
	run:      proc(cmd: core.Command) -> core.Result,
}

UI_Bridge_Counters :: struct {
	commands, events, host_actions, effects_run, effects_refused, refused: int,
	reloads, reload_failures, view_pushes, frames, check_failures: int,
}

// An activation, its strings copied (temp: valid until the frame's free_all).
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
	shown_rec:   bool,
	view_hashes: map[string]u64, // selector -> the hash the host has
	cfg:         UI_Bridge_Config, // strings owned
	pkg_hash:    [32]u8,
	watch_at:    time.Tick,
	reload_want: bool,
	pending:     [dynamic]UI_Bridge_Event,
	synced:      u64, // the State.version the views were last projected from (0: never)
	last_check:  string, // the last surface_registry_check failure (owned; "" none)
	counters:    UI_Bridge_Counters,
}

// The live window's bridge (DECKHAND_UI_TREE=1), nil otherwise.
ui_bridge_live: ^UI_Host_Bridge

ui_bridge_init :: proc(b: ^UI_Host_Bridge, cfg: UI_Bridge_Config) -> bool {
	b^ = {}
	uilua.host_init(&b.host)
	b.cfg = cfg
	b.cfg.ui_dir = strings.clone(cfg.ui_dir)
	b.cfg.data_dir = strings.clone(cfg.data_dir)
	b.cfg.platform = strings.clone(cfg.platform != "" ? cfg.platform : "macos")
	mods := make([]UI_Bridge_Mod, len(cfg.mods))
	for m, i in cfg.mods do mods[i] = {strings.clone(m.id), strings.clone(m.dir)}
	b.cfg.mods = mods
	delete(b.host.platform)
	b.host.platform = strings.clone(b.cfg.platform)
	b.host.light = core.theme_is_light()
	// the profile the window shows, only it composed
	for &p in b.host.profiles do p.active = false
	b.host.profiles[cfg.profile].active = true
	ui_tree_state_init(&b.tree_state)
	b.tree_state.on_event = ui_bridge_on_event
	b.tree_state.user = b
	b.view_hashes = make(map[string]u64)
	b.pending = make([dynamic]UI_Bridge_Event)
	ok := ui_bridge_reload(b)
	b.watch_at = time.tick_now()
	return ok
}

ui_bridge_destroy :: proc(b: ^UI_Host_Bridge) {
	ui_tree_state_destroy(&b.tree_state)
	if b.has_shown do uiir.tree_destroy(&b.shown)
	uilua.host_destroy(&b.host)
	for k in b.view_hashes do delete(k)
	delete(b.view_hashes)
	delete(b.pending)
	delete(b.cfg.ui_dir)
	delete(b.cfg.data_dir)
	delete(b.cfg.platform)
	for m in b.cfg.mods {delete(m.id); delete(m.dir)}
	delete(b.cfg.mods)
	delete(b.last_check)
	b^ = {}
}

// The package as it is on disk now (the caller's: package_destroy): the bundled ui/, then the
// user's files and the approved mods' (each one that does not read is left out with a
// diagnostic: the rest still loads). A bundled package that does not read is an empty package:
// host_reload refuses it and the recovery tree shows.
ui_bridge_package :: proc(b: ^UI_Host_Bridge) -> (pkg: uilua.Package) {
	if b.cfg.ui_dir == "" {
		uilua.host_diag(&b.host.diags, uilua.BUNDLED_PROVIDER, "", "", 0, uilua.DIAG_ERROR, "no bundled ui/ folder")
		return
	}
	if err := uilua.package_read_bundled(&pkg, b.cfg.ui_dir); err != "" {
		uilua.host_diag(&b.host.diags, uilua.BUNDLED_PROVIDER, "", "", 0, uilua.DIAG_ERROR, fmt.tprintf("the bundled package does not read: %s", err))
		uilua.package_destroy(&pkg)
		return {}
	}
	extra :: proc(b: ^UI_Host_Bridge, pkg: ^uilua.Package, what: string, read: proc(p: ^uilua.Package, a, b: string) -> string, x, y: string) {
		cand := uilua.package_clone(pkg)
		if err := read(&cand, x, y); err != "" {
			uilua.host_diag(&b.host.diags, what, "", "", 0, uilua.DIAG_ERROR, fmt.tprintf("%s: left out: %s", what, err))
			uilua.package_destroy(&cand)
			return
		}
		uilua.package_destroy(pkg)
		pkg^ = cand
	}
	if b.cfg.data_dir != "" {
		extra(b, &pkg, uilua.USER_PROVIDER, proc(p: ^uilua.Package, dir, _: string) -> string {return uilua.package_read_user(p, dir)}, b.cfg.data_dir, "")
	}
	for m in b.cfg.mods do extra(b, &pkg, m.id, proc(p: ^uilua.Package, dir, id: string) -> string {return uilua.package_read_mod(p, dir, id)}, m.dir, m.id)
	return
}

// Loads the package again (transactional: uilua.host_reload). True: a new generation committed.
ui_bridge_reload :: proc(b: ^UI_Host_Bridge) -> bool {
	pkg := ui_bridge_package(b)
	defer uilua.package_destroy(&pkg)
	return ui_bridge_reload_pkg(b, &pkg)
}

@(private = "file")
ui_bridge_reload_pkg :: proc(b: ^UI_Host_Bridge, pkg: ^uilua.Package) -> bool {
	b.pkg_hash = pkg.hash
	b.reload_want = false
	b.counters.reloads += 1
	ok := uilua.host_reload(&b.host, pkg)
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

// Every UI_BRIDGE_WATCH (or at once when asked): the package read again; reloaded when its
// hash moved. True: it reloaded (and committed or kept the last good tree).
ui_bridge_watch :: proc(b: ^UI_Host_Bridge, now := time.Tick{}) -> bool {
	now := now
	if now == {} do now = time.tick_now()
	if !b.reload_want && time.tick_diff(b.watch_at, now) < UI_BRIDGE_WATCH do return false
	b.watch_at = now
	pkg := ui_bridge_package(b)
	defer uilua.package_destroy(&pkg)
	if !b.reload_want && pkg.hash == b.pkg_hash do return false
	ui_bridge_reload_pkg(b, &pkg)
	return true
}

// The selectors whose JSON changed since the host had them, pushed (core.ui_view_json over s,
// paths included: this is the window's own view), then host_update. True: the window's profile
// has a new tree.
ui_bridge_sync_views :: proc(b: ^UI_Host_Bridge, s: ^core.State, cp: ^core.Ui_Control_Plane = nil) -> bool {
	// nothing changed since (a frame with no command): no projection at all
	if cp == nil && b.synced != 0 && b.synced == s.version do return false
	b.synced = s.version
	scope := core.Ui_View_Scope{profile = uiir.PROFILE_NAMES[b.cfg.profile], platform = b.cfg.platform}
	b.host.view_rev = s.version
	for sel in core.UI_VIEW_SELECTORS {
		if sel == "client" do continue // the host's own, per profile
		text, hash := core.ui_view_json(s, sel, scope, cp)
		if old, has := b.view_hashes[sel]; has && old == hash do continue
		if !uilua.host_set_view(&b.host, sel, text) do continue
		if sel in b.view_hashes do b.view_hashes[sel] = hash
		else do b.view_hashes[strings.clone(sel)] = hash
		b.counters.view_pushes += 1
	}
	return uilua.host_update(&b.host)[b.cfg.profile]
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
	}
	return &b.shown
}

// One frame of the tree in bounds (framebuffer px): the registry begun, Clay's layout around
// ui_tree_build (extra: the host's own overlays, in the same layout), the commit, the registry's
// invariants. err: why nothing was built, or the invariant that broke (also kept in last_check).
ui_bridge_frame :: proc(b: ^UI_Host_Bridge, frame: u64, bounds: [4]f32, extra: proc() = nil) -> (cmds: clay.ClayArray(clay.RenderCommand), ok: bool, err: string) {
	b.counters.frames += 1
	surface_registry_begin(frame)
	surface_registry.win = bounds
	clay.SetLayoutDimensions({bounds.x + bounds.z, bounds.y + bounds.w})
	clay.BeginLayout()
	ui_tree_frame_begin()
	if t := ui_bridge_show(b); t != nil {
		ok, err = ui_tree_build(&b.tree_state, t, &surface_registry, bounds)
	} else {
		err = "no tree"
	}
	if extra != nil do extra()
	cmds = clay.EndLayout(0)
	if ok do ui_tree_commit(&b.tree_state, cmds)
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
	tp := context.temp_allocator
	append(&b.pending, UI_Bridge_Event{ev.gen, ev.node_id, ev.event, strings.clone(ev.action_id, tp), ev.action_kind, strings.clone(ev.preset_args_json, tp), strings.clone(ev.value, tp), strings.clone(ev.provider, tp), ev.provider_trust, ev.route})
}

// The queued activations, run in order (after the input that made them).
@(private = "file")
ui_bridge_drain :: proc(b: ^UI_Host_Bridge) {
	for len(b.pending) > 0 {
		ev := b.pending[0]
		ordered_remove(&b.pending, 0)
		ui_bridge_dispatch(b, ev)
	}
}

// A pointer event (framebuffer px). True: the tree took it.
ui_bridge_pointer :: proc(b: ^UI_Host_Bridge, kind: UI_Tree_Pointer, x, y: f32, button := 0, dx: f32 = 0, dy: f32 = 0) -> bool {
	took := ui_tree_pointer(&b.tree_state, kind, x, y, button, dx, dy)
	ui_bridge_drain(b)
	return took
}

ui_bridge_key :: proc(b: ^UI_Host_Bridge, e: ^sapp.Event) -> bool {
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
ui_bridge_command :: proc(action_id, args, value: string, ev: uiir.Event_Kind) -> (core.Command, string) {
	obj := make(json.Object, 8, context.temp_allocator)
	if (ev == .Change || ev == .Submit) && value != "" do obj["text"] = json.String(value)
	if args != "" {
		v, err := jg.parse_string(args, .JSON, true, context.temp_allocator)
		o, isobj := v.(json.Object)
		if err != nil || !isobj do return nil, "the action's args are not a JSON object"
		for k, x in o do obj[k] = x
	}
	obj["type"] = json.String(action_id)
	text, merr := json.marshal(obj, {sort_maps_by_key = true}, context.temp_allocator)
	if merr != nil do return nil, "the command does not encode"
	return core.parse_command(string(text), context.temp_allocator)
}

// May a provider that is not bundled have this command run (its dispatch effect, a .Core action
// of its node)? Only what anyone may send, that asks no confirmation and is not long running.
ui_bridge_untrusted_may :: proc(action_id: string) -> bool {
	spec := core.command_spec(action_id)
	if spec == nil || spec.who != .Anyone || spec.long_running do return false
	_, asks := spec.confirm.?
	return !asks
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

// Runs one activation by its route (see the top of the file). ok: it ran; why: what refused it.
ui_bridge_dispatch :: proc(b: ^UI_Host_Bridge, ev: UI_Bridge_Event) -> (ok: bool, why: string) {
	switch ev.route {
	case .Command:
		// ui_tree routes only a bundled provider's .Core action here; anything else is refused
		if ev.trust != .Bundled || ev.kind != .Core do return false, ui_bridge_refuse(b, ev.provider, fmt.tprintf("%s: only a bundled provider's core action runs as a command", ev.action_id))
		cmd, err := ui_bridge_command(ev.action_id, ev.args, ev.value, ev.event)
		if err != "" do return false, ui_bridge_refuse(b, ev.provider, fmt.tprintf("%s: %s", ev.action_id, err))
		b.counters.commands += 1
		res := ui_bridge_run(b, cmd)
		return res.ok, res.error
	case .Event:
		b.counters.events += 1
		args := ""
		switch {
		case ev.event == .Toggle:
			args = ev.value == "true" ? `{"value":true}` : `{"value":false}`
		case ev.value != "":
			sb := strings.builder_make(context.temp_allocator)
			strings.write_string(&sb, `{"value":`)
			uilua.json_str(&sb, ev.value)
			strings.write_byte(&sb, '}')
			args = strings.to_string(sb)
		}
		uilua.host_effects_clear(&b.host)
		hok, herr := uilua.host_event(&b.host, b.cfg.profile, ev.node, uiir.EVENT_NAMES[ev.event], args, ev.gen)
		ui_bridge_effects(b, ev.provider, ev.trust)
		uilua.host_update(&b.host)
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
ui_bridge_effects :: proc(b: ^UI_Host_Bridge, provider: string, trust: uiir.Trust) {
	effects := slice.clone(b.host.effects[:], context.temp_allocator)
	for &e in effects {
		e.kind = strings.clone(e.kind, context.temp_allocator)
		e.json = strings.clone(e.json, context.temp_allocator)
	}
	uilua.host_effects_clear(&b.host)
	for e in effects {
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
		if trust != .Bundled && !ui_bridge_untrusted_may(string(id)) {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, fmt.tprintf("%s may not run %s from the window (it needs the user or a confirmation)", provider, id))
			continue
		}
		cmd, cerr := ui_bridge_command(string(id), args, "", .Press)
		if cerr != "" {
			b.counters.effects_refused += 1
			ui_bridge_refuse(b, provider, fmt.tprintf("%s: %s", id, cerr))
			continue
		}
		b.counters.effects_run += 1
		ui_bridge_run(b, cmd)
	}
}

// ---- the live window (DECKHAND_UI_TREE=1) ----

// Starts the live bridge when the test-build hook asks for it (never in a release build).
ui_bridge_live_start :: proc() {
	if core.hook_env(.Ui_Tree) != "1" || ui_bridge_live != nil do return
	mods := make([dynamic]UI_Bridge_Mod, context.temp_allocator)
	if !client_separate() do for m in core.mods_running_dirs() do append(&mods, UI_Bridge_Mod{m[0], fmt.tprintf("%s/ui", m[1])})
	b := new(UI_Host_Bridge)
	ui_bridge_init(b, {ui_dir = core.ui_host_ui_dir_find(), data_dir = core.data_dir(context.temp_allocator), mods = mods[:], profile = uilua.PROFILE_DESKTOP})
	ui_bridge_live = b
}

ui_bridge_live_stop :: proc() {
	if ui_bridge_live == nil do return
	ui_bridge_destroy(ui_bridge_live)
	free(ui_bridge_live)
	ui_bridge_live = nil
}

// The live window's layout (ui_layout in tree mode): the views, a reload the watch found, the
// tree, and the host's own overlays and confirmation bar over it.
ui_bridge_live_layout :: proc(w, h: f32) -> clay.ClayArray(clay.RenderCommand) {
	b := ui_bridge_live
	ui_bridge_watch(b)
	ui_bridge_sync_views(b, state)
	cmds, _, err := ui_bridge_frame(b, ui_layout_pass, {0, 0, w, h}, ui_bridge_host_overlays) // (ui.odin)
	when core.TEST_HOOKS do if err != "" do surface_registry_report(fmt.tprintf("ui bridge: %s", err))
	return cmds
}

// Each pane's rect from where the tree placed its tab's surface (the terminals fit to them). No
// surface placed (no session yet): the centre is the tree's work area, so a launch's first
// session (app.pending_start) still starts.
ui_bridge_live_panes :: proc() {
	app.pane = {}
	cs := core.cur()
	if cs == nil {
		b := ui_bridge_live
		if !b.has_shown do return
		for n, i in b.shown.nodes do if i > 0 && uiir.str_get(&b.shown, n.key) == "work" {
			d := clay.GetElementData(ui_tree_elem(&b.tree_state, n.id))
			if d.found do app.pane = {d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}
			break
		}
		return
	}
	for &p in cs.panes {
		if r, vis := surface_rect(p.active); vis {
			p.rect, p.frame = r, r
			if app.pane.z == 0 do app.pane = r
		}
	}
	if t := core.active_tab(); t != nil {
		if r, vis := surface_rect(t.id); vis {
			app.pane = r
			if p := core.session_focused_pane(cs); p != nil && len(cs.panes) == 0 do p.rect = r
		}
	}
	if app.pane.z > 0 do panes_fit_terms()
}

// The live window's surfaces, after the tree's chrome: the panes' tabs where the tree placed them.
ui_bridge_draw_surfaces :: proc(layer: Layer, owner: uiir.Node_Id) {
	if layer != .Surfaces do return
	t := active_view()
	typing := state.focus_widget == ""
	if cs := core.cur(); cs != nil && len(cs.panes) > 1 {
		panes_draw(cs, t, typing)
	} else if p := core.focused_pane(); p != nil {
		pane_draw(p, t, typing)
	}
}

// An OS event for the live tree: pointer events, keys without ⌘/Ctrl, typed text. True: taken.
ui_bridge_live_event :: proc(e: ^sapp.Event) -> bool {
	b := ui_bridge_live
	#partial switch e.type {
	case .MOUSE_MOVE:
		return ui_bridge_pointer(b, .Move, e.mouse_x, e.mouse_y)
	case .MOUSE_DOWN:
		return ui_bridge_pointer(b, .Down, e.mouse_x, e.mouse_y, e.mouse_button == .RIGHT ? 1 : 0)
	case .MOUSE_UP:
		return ui_bridge_pointer(b, .Up, e.mouse_x, e.mouse_y, e.mouse_button == .RIGHT ? 1 : 0)
	case .MOUSE_SCROLL:
		return ui_bridge_pointer(b, .Wheel, e.mouse_x, e.mouse_y, 0, e.scroll_x, e.scroll_y)
	case .KEY_DOWN:
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL) != 0 && e.key_code != .ENTER do return false
		return ui_bridge_key(b, e)
	case .CHAR:
		if e.char_code < 0x20 || e.char_code == 0x7f do return false
		if e.modifiers & (sapp.MODIFIER_SUPER | sapp.MODIFIER_CTRL) != 0 do return false
		return ui_bridge_text(b, utf8_string(rune(e.char_code)))
	}
	return false
}
