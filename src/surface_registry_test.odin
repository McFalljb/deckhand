package main

// The surface & layer registry (surface_registry.odin, W01-ARCHITECTURE.md §5): its five
// invariants (surface_registry_check) hold on real layouts and refuse a deliberate fault each;
// the shadow it runs in today is equivalent to the legacy paths it replaces (§5.6): every pane's
// p.rect / p.frame and app.centre, the overlay start main.odin paints from (frame_overlay_start)
// and its peek split, and ui_hit at every point of an 8 px grid, over split panes, a peek over
// them, the palette over the action item overlay, a picker over the job sheet and the mod prompt. Focus
// restores by Node_Id, then ancestor, then the focused pane's surface; a surface missing from a
// frame keeps its size. Same rules as the other window tests (shared State, one thread).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import "uiir"

@(private = "file")
SR_W :: f32(1280)
@(private = "file")
SR_H :: f32(800)

// What frame() does between the layout and drawing, up to the registry's shadow: the panes'
// rects (another machine's session's too) and app.pane, the implicit pane's.
@(private = "file")
sr_frame :: proc(w := SR_W, h := SR_H) -> clay.ClayArray(clay.RenderCommand) {
	cmds := ui_layout(w, h)
	peek_after_layout()
	cs := core.cur()
	if cs != nil do ui_pane_rects(cs)
	if rs := find_session(state.current_session); rs != nil && rs != cs do ui_pane_rects(rs)
	if x, y, tw, th, ok := ui_terminal_rect(); ok do app.pane = {x, y, tw, th}
	surface_registry_shadow(cmds, w, h)
	return cmds
}

// One paint step: a command range at an alpha, or native surfaces drawn (the layer entry's).
@(private = "file")
Sr_Paint :: struct {
	from, to: i32,
	alpha:    f32,
	surface:  bool,
	layer:    Layer,
	owner:    uiir.Node_Id,
}

// The node shadow_node gives a Clay element named today (without registering it).
@(private = "file")
sr_node :: proc(name: string) -> uiir.Node_Id {return uiir.Node_Id(0xc1a7_0000_0000_0000 | u64(clay.ID(name).id))}

@(private = "file")
sr_paints: [dynamic]Sr_Paint

// Adjacent ranges at one alpha are one step (the split into layers is not observable).
@(private = "file")
sr_push :: proc(from, to: i32, alpha: f32) {
	if to <= from do return
	if n := len(sr_paints); n > 0 {
		last := &sr_paints[n - 1]
		if !last.surface && last.to == from && last.alpha == alpha {
			last.to = to
			return
		}
	}
	append(&sr_paints, Sr_Paint{from = from, to = to, alpha = alpha})
}

@(private = "file")
sr_draw :: proc(cmds: clay.ClayArray(clay.RenderCommand), from, to: i32) {sr_push(from, to, draw_alpha)}

@(private = "file")
sr_surfaces :: proc(layer: Layer, owner: uiir.Node_Id) {append(&sr_paints, Sr_Paint{surface = true, layer = layer, owner = owner})}

// main.odin's frame: chrome, the panes, then the overlays (a peek's range at its fade, its
// terminal after it), and last the setup sheet's install terminal (harness_term_draw) while the
// sheet shows.
@(private = "file")
sr_legacy_paint :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> []Sr_Paint {
	clear(&sr_paints)
	overlay := frame_overlay_start(cmds)
	sr_push(0, overlay, 1)
	append(&sr_paints, Sr_Paint{surface = true, layer = .Surfaces, owner = REG_SURFACES_NODE})
	if peek_is_open() {
		pf, pt := peek_commands(cmds)
		sr_push(overlay, pf, 1)
		sr_push(pf, pt, peek_progress())
		append(&sr_paints, Sr_Paint{surface = true, layer = .Modal, owner = sr_node("peek_scrim")})
		sr_push(pt, cmds.length, 1)
	} else do sr_push(overlay, cmds.length, 1)
	if setup_open() do append(&sr_paints, Sr_Paint{surface = true, layer = .Modal, owner = sr_node("setup_scrim")})
	out := make([]Sr_Paint, len(sr_paints), context.temp_allocator)
	copy(out, sr_paints[:])
	return out
}

@(private = "file")
sr_registry_paint :: proc(cmds: clay.ClayArray(clay.RenderCommand)) -> []Sr_Paint {
	clear(&sr_paints)
	paint_layers(cmds, sr_surfaces, sr_draw)
	out := make([]Sr_Paint, len(sr_paints), context.temp_allocator)
	copy(out, sr_paints[:])
	return out
}

// The registry's results against the legacy ones for the layout just made (§5.6). Returns how
// many grid points ui_hit found something at (so a scene that hits nothing shows).
@(private = "file")
sr_equivalent :: proc(t: ^testing.T, scene: string, cmds: clay.ClayArray(clay.RenderCommand), w := SR_W, h := SR_H) -> (hits_found: int) {
	reg := &surface_registry
	if msg := surface_registry_check(); msg != "" do testing.expectf(t, false, "%s: check: %s", scene, msg)

	// geometry: each pane's content and frame, the panes' area; the one pane main.odin draws
	// alone (pane_draw) where a session has no panes (its implicit pane, at app.pane) or is
	// another machine's (its focused pane), and focus falls back to its surface (§5.5)
	cs, vs := core.cur(), core.cur_view()
	if vs != nil && (cs == nil || len(cs.panes) == 0) {
		if p := core.session_focused_pane(vs); p != nil && p.active != 0 {
			want := pane_rect(p)
			r, vis := surface_rect(p.active)
			testing.expectf(t, vis && r == want, "%s: the lone pane's rect %v (shown %v), legacy %v", scene, r, vis, want)
			_, view := focus_restore(0, nil, p.id)
			testing.expectf(t, view == p.active, "%s: focus falls back to tab %d's surface, got %d", scene, p.active, view)
		}
	}
	if cs != nil {
		for p in cs.panes {
			r, vis := surface_rect(p.active)
			if p.rect == {} {
				testing.expectf(t, !vis, "%s: pane %d not laid out, not visible", scene, p.id)
				continue
			}
			testing.expectf(t, vis && r == p.rect, "%s: pane %d rect %v, legacy %v", scene, p.id, r, p.rect)
			idx := reg.by_view[p.active]
			testing.expectf(t, reg.surfaces[idx].clip == p.frame, "%s: pane %d frame %v, legacy %v", scene, p.id, reg.surfaces[idx].clip, p.frame)
		}
	}
	testing.expectf(t, reg.centre == app.centre, "%s: centre %v, legacy %v", scene, reg.centre, app.centre)

	// paint: the overlay start and the whole sequence main.odin draws
	overlay := frame_overlay_start(cmds)
	testing.expectf(t, len(reg.layers) >= 2 && reg.layers[0].cmd_to == overlay && reg.layers[1].cmd_from == overlay, "%s: chrome ends at %d, frame_overlay_start %d", scene, reg.layers[0].cmd_to, overlay)
	legacy, got := sr_legacy_paint(cmds), sr_registry_paint(cmds)
	if setup_open() {
		// harness_term_draw: main.odin draws it after everything; the registry right after the
		// setup sheet's range, below toasts and tooltips (§5.3's intended order). Equal otherwise.
		harness := sr_node("setup_scrim")
		n := len(legacy)
		testing.expectf(t, n > 0 && legacy[n - 1].surface && legacy[n - 1].owner == harness, "%s: legacy draws the install terminal last", scene)
		hi := -1
		for p, i in got do if p.surface && p.owner == harness do hi = i
		sheet := ui_overlay_start(cmds, "setup_scrim")
		if testing.expectf(t, hi > 0 && !got[hi - 1].surface, "%s: the registry draws the install terminal after a range: %v", scene, got) {
			at := got[hi - 1].to
			testing.expectf(t, sheet < at, "%s: the install terminal after the sheet (%d) starts, at %d", scene, sheet, at)
			for i in sheet ..< at do testing.expectf(t, cmds.internalArray[i].zIndex < Z_TOAST, "%s: command %d (z %d) under the install terminal", scene, i, cmds.internalArray[i].zIndex)
			if at < cmds.length do testing.expectf(t, cmds.internalArray[at].zIndex > layer_z_top(.Modal), "%s: the sheet's range ends at %d (z %d)", scene, at, cmds.internalArray[at].zIndex)
		}
		// without it, the same ranges
		legacy = sr_without(legacy, harness)
		got = sr_without(got, harness)
	}
	same := len(legacy) == len(got)
	if same do for p, i in legacy do if p != got[i] do same = false
	testing.expectf(t, same, "%s: paint\n  registry %v\n  legacy   %v", scene, got, legacy)

	// hits: the 8 px grid sweep
	saved := app.pointer
	defer {
		app.pointer = saved
		clay.SetPointerState({saved.x, saved.y}, false)
	}
	bad := 0
	for y := f32(0); y < h; y += 8 {
		for x := f32(0); x < w; x += 8 {
			app.pointer = {x, y}
			clay.SetPointerState({x, y}, false)
			want := ui_hit()
			have: Hit
			if r := surface_hit(x, y); r != nil do have = r.legacy
			if want != nil do hits_found += 1
			if want != have {
				bad += 1
				if bad <= 5 do testing.expectf(t, false, "%s: (%v, %v) surface_hit %v, ui_hit %v", scene, x, y, have, want)
			}
		}
	}
	testing.expectf(t, bad == 0, "%s: %d grid points differ", scene, bad)
	return
}

// A paint sequence without the surfaces step of owner, adjacent ranges at one alpha merged.
@(private = "file")
sr_without :: proc(steps: []Sr_Paint, owner: uiir.Node_Id) -> []Sr_Paint {
	clear(&sr_paints)
	for p in steps {
		if p.surface && p.owner == owner do continue
		if p.surface do append(&sr_paints, p)
		else do sr_push(p.from, p.to, p.alpha)
	}
	out := make([]Sr_Paint, len(sr_paints), context.temp_allocator)
	copy(out, sr_paints[:])
	return out
}

// A session with no panes (one read back from its snapshot): its implicit pane shows s.active_tab.
@(private = "file")
sr_unsplit :: proc(s: ^core.Open_Session) {
	core.session_panes_free(s)
	for &tab in s.tabs do tab.pane = 0
}

// Two sessions (100 shown, 200 another to peek at); 100 split into two panes.
@(private = "file")
sr_split_scene :: proc(t: ^testing.T) -> (a, b: u64) {
	pk_reset()
	pk_session(100, "Here", pk_tab(101), pk_tab(102))
	pk_session(200, "There", pk_tab(201, "waiting", 3 * time.Minute))
	state.current_session = 100
	_ = pk_view(101, 80, 24)
	_ = pk_view(102, 80, 24)
	_ = pk_view(201, 80, 24)
	r := core.run_command(core.Split_Pane{direction = .Right, tab_id = 102}, PT_UI)
	testing.expectf(t, r.ok, "split: %s", r.error)
	cs := core.cur()
	testing.expect_value(t, len(cs.panes), 2)
	return cs.panes[0].id, cs.panes[1].id
}

@(test)
surface_registry_shadow_equivalence :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer pk_reset()
	surface_counters = {}

	// split panes
	sr_split_scene(t)
	cmds := sr_frame()
	testing.expect(t, sr_equivalent(t, "split panes", cmds) > 0, "split panes: something to hit")
	n_layers := len(surface_registry.layers)

	// a peek over them (its scrim blocks everything under it; its panel at its fade)
	testing.expect(t, peek_open_session(200), "peeks")
	cmds = sr_frame()
	testing.expect(t, sr_equivalent(t, "peek", cmds) > 0, "peek: its buttons")
	testing.expect(t, len(surface_registry.layers) > n_layers, "peek: a layer more")
	peek_close()

	// the Settings page, and a peek over it
	settings_page_open()
	core.inbox_drain()
	cmds = sr_frame()
	testing.expect(t, settings_page_shown(), "the Settings page")
	testing.expect(t, sr_equivalent(t, "settings page", cmds) > 0, "settings page: its controls")
	testing.expect(t, peek_open_session(200), "peeks over the Settings page")
	cmds = sr_frame()
	_ = sr_equivalent(t, "peek over settings page", cmds)
	peek_close()
	settings_page_off()
	core.inbox_drain()

	// the palette over a modal: the action item overlay (the core refuses the palette over the
	// job sheet: Set_Focus)
	action_item_ui.open = true
	ui_do(core.Set_Focus{"palette"})
	core.inbox_drain()
	palette_reset()
	cmds = sr_frame()
	testing.expectf(t, palette_is_open() && action_item_open(), "palette over the action item: %v %v", palette_is_open(), action_item_open())
	testing.expect(t, sr_equivalent(t, "palette over action item", cmds) > 0, "palette: its rows")
	ui_do(core.Set_Focus{""})
	core.inbox_drain()
	action_item_ui.open = false
	job_sheet.open = true

	// a picker over the job sheet (Z_MODAL_POPOVER over Z_MODAL)
	opts := [?]Picker_Option{{id = "a", label = "Alpha"}, {id = "b", label = "Beta"}, {id = "c", label = "Gamma"}}
	picker_open_with({mode = .Single, anchor = {300, 200, 160, 28}}, opts[:])
	cmds = sr_frame()
	testing.expect(t, picker_open() && job_sheet_open(), "picker over the job sheet")
	testing.expect(t, sr_equivalent(t, "picker over job sheet", cmds) > 0, "picker: its rows")
	picker_close()

	// the mod prompt over the job sheet (it takes every point: ui_hit nil everywhere)
	items := make([dynamic]string, 0, 3, context.temp_allocator)
	append(&items, "one", "two", "three")
	state.mod_prompt = {request_id = 77, kind = .Pick, mod_id = "sr-mod", prompt = "Pick one", items = items}
	mod_prompt_ui = {}
	cmds = sr_frame()
	testing.expect(t, mod_prompt_open(), "mod prompt")
	_ = sr_equivalent(t, "mod prompt over job sheet", cmds)
	stops := surface_counters.blocked_stops
	testing.expect(t, stops > 0, "mod prompt: surface_hit stopped at it")
	job_sheet.open = false
	cmds = sr_frame()
	_ = sr_equivalent(t, "mod prompt", cmds)
	state.mod_prompt = {}
	mod_prompt_ui = {}

	// the setup sheet, a toast over it: its install terminal between the two (§5.3)
	ui_do(core.Set_Focus{"setup"})
	core.inbox_drain()
	toast_show("over the sheet")
	cmds = sr_frame()
	testing.expect(t, setup_open(), "the setup sheet")
	_ = sr_equivalent(t, "setup sheet", cmds)
	toast_clear()
	ui_do(core.Set_Focus{""})
	core.inbox_drain()

	// an unsplit session read back from its snapshot: no panes, its implicit one at app.pane
	pk_reset()
	pk_session(100, "Here", pk_tab(101), pk_tab(102))
	state.current_session = 100
	_ = pk_view(101, 80, 24)
	_ = pk_view(102, 80, 24)
	sr_unsplit(&state.open_sessions[0])
	cmds = sr_frame()
	testing.expect_value(t, len(core.cur().panes), 0)
	focus_pane := surface_counters.focus_pane
	testing.expect(t, sr_equivalent(t, "unsplit session", cmds) > 0, "unsplit session: something to hit")

	// another machine's session (core.cur() nil): its focused pane, with and without panes
	pk_session(300, "Remote", pk_tab(301))
	state.open_sessions[1].machine = 5
	state.current_session = 300
	_ = pk_view(301, 80, 24)
	cmds = sr_frame()
	testing.expect(t, core.cur() == nil && core.cur_view() != nil, "another machine's session shown")
	_ = sr_equivalent(t, "remote view", cmds)
	sr_unsplit(&state.open_sessions[1])
	cmds = sr_frame()
	_ = sr_equivalent(t, "remote view, no panes", cmds)

	// sometimes: every scene hit the chrome, the surfaces' layer had no regions, the modals and
	// popovers were hit and stopped at; the lone panes' focus fell back to their surface
	c := surface_counters
	testing.expectf(t, c.hits[.Chrome] > 0 && c.hits[.Modal] > 0 && c.hits[.Modal_Popover] > 0 && c.blocked_stops > stops, "sometimes: %v", c)
	testing.expectf(t, c.focus_pane >= focus_pane + 3, "sometimes: the lone panes' fallbacks: %v", c)
}

// Split panes whose tabs have bars of layout-registered controls (a dead pi tab's Restart bar:
// ui_hits, per pane), which the registry hits as its own regions; a menu over them blocks them.
@(test)
surface_registry_shadow_pane_bars :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	x := pt_two()
	defer pt_two_done(x)
	defer menu_close()
	surface_counters = {}
	// pane A shows its pi tab, exited: the dead tab's bar and its Restart buttons
	x.s.tabs[0].status = .Exited
	core.session_pane(x.s, x.a).active = x.pi
	cmds := sr_frame()
	regions, per_pane := 0, 0
	for h in surface_registry.hits do if h.resolve == nil {
		regions += 1
		if h.pane != 0 do per_pane += 1
	}
	testing.expectf(t, regions >= 2 && per_pane >= 2, "the bars' controls are regions: %d (%d per pane)", regions, per_pane)
	testing.expect(t, sr_equivalent(t, "pane bars", cmds) > 0, "pane bars: something to hit")
	testing.expect(t, surface_counters.hits[.Chrome] > 0, "sometimes: chrome hit")

	menu_open(Menu_New{}, {200, 40})
	cmds = sr_frame()
	_ = sr_equivalent(t, "menu over pane bars", cmds)
	testing.expect(t, surface_counters.hits[.Popover] > 0 && surface_counters.blocked_stops > 0, "sometimes: the menu hit, and stopped at")
}

// A surface missing from a frame (its pane hidden by another's zoom: no "pane_body" laid out)
// keeps its last rect and is not visible; legacy p.rect goes to {} there. Its terminal is never
// fitted to a missing placement: the rect kept is the one it was shown at, at least the pane
// minimum.
@(test)
surface_registry_missing_placement_keeps_size :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	if !testing.expect(t, audit_ui(), "fonts") do return
	defer pk_reset()
	surface_counters = {}
	a, b := sr_split_scene(t)
	_ = sr_frame()
	testing.expect_value(t, surface_registry_check(), "")
	cs := core.cur()
	view_a := core.session_pane(cs, a).active
	ra, va := surface_rect(view_a)
	testing.expect(t, va && ra.z >= px(core.PANE_MIN_W) && ra.w >= px(core.PANE_MIN_H), "A shown, at least the pane minimum")
	fits_before := term_fits[view_a]

	testing.expect(t, core.run_command(core.Zoom_Pane{pane = b}, PT_UI).ok, "zoom B")
	_ = sr_frame()
	panes_fit_terms()
	testing.expect_value(t, surface_registry_check(), "")
	testing.expect(t, core.session_pane(cs, a).rect == {}, "legacy: A's rect gone")
	rk, vk := surface_rect(view_a)
	testing.expectf(t, !vk && rk == ra, "registry: A kept %v (was %v), not visible", rk, ra)
	testing.expect(t, term_fits[view_a] == fits_before, "A's terminal not resized")
	testing.expect(t, surface_counters.missing_keeps > 0, "sometimes: a missing placement kept")

	// shown again: visible at its rect
	testing.expect(t, core.run_command(core.Zoom_Pane{zoom = false}, PT_UI).ok, "unzoom")
	_ = sr_frame()
	rb, vb := surface_rect(view_a)
	testing.expect(t, vb && rb == ra, "A back where it was")
	testing.expect_value(t, surface_registry_check(), "")

	// a view not placed at all (no Clay, no rect given) keeps its last rect too
	surface_registry_begin(surface_registry.frame + 1)
	surface_registry.win = {0, 0, SR_W, SR_H}
	surface_registry_commit({})
	rn, vn := surface_rect(view_a)
	testing.expect(t, !vn && rn == ra, "not placed: kept")
	testing.expect_value(t, surface_registry_check(), "")
	surface_registry_begin(surface_registry.frame + 1)
	surface_forget(view_a)
	_, vf := surface_rect(view_a)
	testing.expect(t, !vf, "forgotten")
}

// A registry built by hand (no Clay): rects given directly.
@(private = "file")
sr_manual :: proc() {
	surface_registry_begin(surface_registry.frame + 1)
	surface_registry.win = {0, 0, 400, 300}
}

@(private = "file")
SR_NODE_A :: uiir.Node_Id(0xa1)
@(private = "file")
SR_NODE_B :: uiir.Node_Id(0xb2)

// Two commands painted, chrome then a modal owned by a node with a given rect.
@(private = "file")
sr_cmds :: proc(n: int, zs: []i16, ids: []u32) -> clay.ClayArray(clay.RenderCommand) {
	arr := make([]clay.RenderCommand, n, context.temp_allocator)
	for i in 0 ..< n {
		arr[i].zIndex = zs[i]
		arr[i].id = ids[i]
		arr[i].boundingBox = {50, 50, 100, 100}
	}
	return {capacity = i32(n), length = i32(n), internalArray = raw_data(arr)}
}

@(private = "file")
sr_hit_a :: proc() -> Hit {return Hit_Home{}}

// Each invariant holds on a hand-built registry, and a deliberate fault of each is refused.
@(test)
surface_registry_invariants_refuse_faults :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	surface_counters = {}
	reg := &surface_registry
	defer surface_registry_begin(reg.frame + 1)

	build :: proc() -> clay.ClayArray(clay.RenderCommand) {
		sr_manual()
		reg := &surface_registry
		// a modal owned by a fake element id 900, blocking, with a region
		reg.elements[SR_NODE_B] = clay.ElementId{id = 900}
		layer_open(.Modal, SR_NODE_B, true, true, blocks_below = true)
		layer_close()
		hit_add({rect = {0, 0, 400, 300}, clip = {0, 0, 400, 300}, owner = REG_CHROME_NODE, legacy = Hit_New{}})
		hit_add({rect = {60, 60, 20, 20}, clip = {60, 60, 20, 20}, owner = SR_NODE_B, legacy = Hit_Home{}})
		surface_node_rect(SR_NODE_A, {10, 10, 200, 150})
		surface_place(7, .Terminal, SR_NODE_A, 1, .Surfaces, true)
		focus_add(SR_NODE_A, {10, 10, 50, 20})
		zs := [?]i16{0, 0, 20, 20}
		ids := [?]u32{1, 2, 900, 901}
		cmds := sr_cmds(4, zs[:], ids[:])
		surface_registry_commit(cmds)
		return cmds
	}
	_ = build()
	testing.expect_value(t, surface_registry_check(), "")
	testing.expect_value(t, len(reg.layers), 3) // chrome, surfaces, the modal
	testing.expect(t, reg.layers[2].cmd_from == 2 && reg.layers[2].cmd_to == 4 && reg.layers[2].layer == .Modal, "the modal's range")
	// the modal's region is hit; elsewhere the modal blocks the chrome's
	if h := surface_hit(65, 65); testing.expect(t, h != nil) do testing.expect(t, h.legacy == Hit(Hit_Home{}), "the modal's region")
	testing.expect(t, surface_hit(5, 5) == nil, "blocked: the chrome's region not reached")

	// 1: a second interactive placement is downgraded (and a hand-made duplicate refused)
	_ = build()
	surface_place(7, .Terminal, SR_NODE_A, 1, .Surfaces, true)
	testing.expect_value(t, surface_counters.duplicate_downgrades, 1)
	testing.expect(t, len(reg.diags) == 1, "a diagnostic")
	testing.expect_value(t, surface_registry_check(), "")
	reg.surfaces[len(reg.surfaces) - 1].interactive = true
	testing.expect(t, strings.has_prefix(surface_registry_check(), "1:"), "1: two interactive refused")

	// 2: a missing surface that lost its last rect, or one visible though not placed
	_ = build()
	sr_manual()
	surface_registry_commit({})
	testing.expect_value(t, surface_registry_check(), "")
	reg.surfaces[0].rect = {}
	testing.expect(t, strings.has_prefix(surface_registry_check(), "2:"), "2: resized to nothing refused")
	reg.surfaces[0].rect = reg.surfaces[0].last_rect
	reg.surfaces[0].visible = true
	testing.expect(t, strings.has_prefix(surface_registry_check(), "2:"), "2: visible while not placed refused")

	// 3: a gap, an overlap, out of order, not covering
	for fault in 0 ..< 4 {
		_ = build()
		switch fault {
		case 0: reg.layers[2].cmd_from = 3
		case 1: reg.layers[1].cmd_to = 3
		case 2: reg.layers[2].layer = .Chrome
		case 3: reg.cmds_len = 5
		}
		testing.expectf(t, strings.has_prefix(surface_registry_check(), "3:"), "3: fault %d refused", fault)
	}

	// 4: a hit test that looks through a blocking layer
	_ = build()
	when ODIN_TEST {
		surface_fault.ignore_block = true
		testing.expect(t, strings.has_prefix(surface_registry_check(), "4:"), "4: hit below a blocking layer refused")
		surface_fault.ignore_block = false
	}
	testing.expect_value(t, surface_registry_check(), "")

	// 5: a region outside its layer, a focusable node not shown
	_ = build()
	reg.hits[len(reg.hits) - 1].clip = {380, 280, 50, 40}
	testing.expect(t, strings.has_prefix(surface_registry_check(), "5:"), "5: clip outside its layer refused")
	_ = build()
	reg.node_rects[SR_NODE_A] = {500, 500, 10, 10}
	testing.expect(t, strings.has_prefix(surface_registry_check(), "5:"), "5: focus off screen refused")

	// commit itself keeps regions inside their layer, and drops those of a layer not painted
	sr_manual()
	reg.elements[SR_NODE_B] = clay.ElementId{id = 900}
	layer_open(.Popover, SR_NODE_B, false, false)
	layer_close()
	hit_add({rect = {0, 0, 400, 300}, clip = {0, 0, 400, 300}, owner = SR_NODE_B, resolve = sr_hit_a})
	hit_add({rect = {0, 0, 10, 10}, owner = uiir.Node_Id(0x5555)})
	zs := [?]i16{0, 8}
	ids := [?]u32{1, 900}
	surface_registry_commit(sr_cmds(2, zs[:], ids[:]))
	testing.expect_value(t, len(reg.hits), 1)
	testing.expect(t, reg.hits[0].clip == [4]f32{50, 50, 100, 100}, "clipped to what the popover paints")
	testing.expect_value(t, surface_registry_check(), "")
	// a non-blocking layer lets the point through where its region has nothing
	testing.expect(t, surface_hit(5, 5) == nil && surface_hit(60, 60) != nil, "popover: hit inside, through outside")

	// sometimes
	c := surface_counters
	testing.expectf(t, c.hits[.Modal] > 0 && c.hits[.Popover] > 0 && c.blocked_stops > 0 && c.duplicate_downgrades > 0 && c.missing_keeps > 0, "sometimes: %v", c)
}

// Focus after a reload: the same Node_Id, else its nearest focusable ancestor (in the tree it was
// in), else the focused pane's surface; focus_next walks the order and wraps.
@(test)
surface_registry_focus_restore :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	surface_counters = {}
	defer surface_registry_begin(surface_registry.frame + 1)

	root := uiir.node_id_make("sr", 0, "root")
	group := uiir.node_id_make("sr", root, "group")
	field := uiir.node_id_make("sr", group, "field")
	other := uiir.node_id_make("sr", root, "other")
	old := uiir.Tree{}
	append(&old.nodes, uiir.Node{}) // the sentinel
	append(&old.nodes, uiir.Node{id = root})
	append(&old.nodes, uiir.Node{id = group, parent = 1})
	append(&old.nodes, uiir.Node{id = field, parent = 2})
	append(&old.nodes, uiir.Node{id = other, parent = 1})
	defer delete(old.nodes)

	sr_manual()
	surface_node_rect(SR_NODE_A, {0, 0, 200, 200})
	surface_place(42, .Terminal, SR_NODE_A, 9, .Surfaces, true)
	focus_add(group, {10, 10, 100, 20})
	focus_add(field, {10, 40, 100, 20})
	focus_add(other, {10, 70, 100, 20})
	surface_registry_commit({})
	testing.expect_value(t, surface_registry_check(), "")

	n, v := focus_restore(field, &old, 9)
	testing.expect(t, n == field && v == 0, "exact")
	testing.expect(t, focus_next(field) == other && focus_next(other) == group && focus_next(group, back = true) == other, "next, wrap, back")

	// the field is gone after the reload: its group
	sr_manual()
	surface_node_rect(SR_NODE_A, {0, 0, 200, 200})
	surface_place(42, .Terminal, SR_NODE_A, 9, .Surfaces, true)
	focus_add(group, {10, 10, 100, 20})
	surface_registry_commit({})
	n, v = focus_restore(field, &old, 9)
	testing.expect(t, n == group && v == 0, "ancestor")

	// nothing focusable left: the focused pane's surface
	sr_manual()
	surface_node_rect(SR_NODE_A, {0, 0, 200, 200})
	surface_place(42, .Terminal, SR_NODE_A, 9, .Surfaces, true)
	surface_registry_commit({})
	n, v = focus_restore(field, &old, 9)
	testing.expect(t, n == 0 && v == 42, "the pane's surface")
	testing.expect(t, focus_next(field) == 0, "no order: none")
	n, v = focus_restore(field, &old, 8)
	testing.expect(t, n == 0 && v == 0, "another pane: nothing")

	c := surface_counters
	testing.expectf(t, c.focus_exact > 0 && c.focus_ancestor > 0 && c.focus_pane > 0, "sometimes: %v", c)
}

// A region whose clip came out empty (its scroll container laid out at zero size, its pane off
// the window) is hit nowhere, as legacy ui_hit_lookup skips it (PointerOver(clip_id) false); one
// given no clip is clipped by its own rect.
@(test)
surface_registry_empty_clip_not_hit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer surface_registry_begin(surface_registry.frame + 1)
	sr_manual()
	hit_add({rect = {10, 10, 50, 50}, clip = {30, 30, 0, 0}, has_clip = true, owner = REG_CHROME_NODE, legacy = Hit_Home{}}) // zero-area clip
	hit_add({rect = {100, 10, 50, 50}, clip = {100, 10, 50, 0}, has_clip = true, owner = REG_CHROME_NODE, legacy = Hit_Home{}}) // zero height
	hit_add({rect = {200, 10, 50, 50}, clip = {500, 500, 10, 10}, has_clip = true, owner = REG_CHROME_NODE, legacy = Hit_Home{}}) // off the window
	hit_add({rect = {300, 10, 50, 50}, owner = REG_CHROME_NODE, legacy = Hit_New{}}) // no clip
	surface_registry_commit({})
	testing.expect_value(t, surface_registry_check(), "")
	for x in ([3]f32{20, 120, 220}) do testing.expectf(t, surface_hit(x + 10, 30) == nil, "(%v, 30): an empty clip is hit nowhere", x + 10)
	if h := surface_hit(320, 30); testing.expect(t, h != nil, "no clip: its rect") do testing.expect(t, h.legacy == Hit(Hit_New{}))
}

// The registry's diagnostics outlive the frame's temp allocator (frame() frees it after every
// frame; an event handler reads them between frames) and the next frame frees them.
@(test)
surface_registry_diags_outlive_temp :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	reg := &surface_registry
	defer surface_registry_begin(reg.frame + 1)
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	sr_manual()
	saved := reg.diags
	reg.diags = make([dynamic]string, 0, 4, mem.tracking_allocator(&track))
	defer {
		delete(reg.diags)
		reg.diags = saved
	}
	arrays := len(track.allocation_map) // the array's own
	layer_close() // without layer_open: a diagnostic
	testing.expect_value(t, len(reg.diags), 1)
	testing.expectf(t, len(track.allocation_map) == arrays + 1, "the diagnostic in the registry's allocator: %d allocations", len(track.allocation_map) - arrays)
	free_all(context.temp_allocator)
	junk := make([]u8, 256, context.temp_allocator) // what the next frame's temp strings write
	for &b in junk do b = 'X'
	testing.expect_value(t, reg.diags[0], "layer_close without layer_open")
	surface_registry_begin(reg.frame + 1)
	testing.expect_value(t, len(reg.diags), 0)
	testing.expectf(t, len(track.allocation_map) == arrays, "begin freed them: %d left", len(track.allocation_map) - arrays)
	testing.expect_value(t, len(track.bad_free_array), 0)
}

// frame()'s report (test-hook builds): every distinct broken invariant or diagnostic fails a
// scene, each once; outside a scene each distinct one is only printed, once.
@(test)
surface_registry_report_each_distinct :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	active, fails, fast := core.autotest_active, autotest.failures, autotest.fail_fast
	defer core.autotest_active, autotest.failures, autotest.fail_fast = active, fails, fast
	core.autotest_active, autotest.failures, autotest.fail_fast = true, 0, false
	tag := time.tick_now()._nsec // messages no earlier run reported
	a, b := fmt.tprintf("sr report %d: one", tag), fmt.tprintf("sr report %d: two", tag)
	surface_registry_report(a)
	surface_registry_report(a)
	surface_registry_report("")
	surface_registry_report(b)
	testing.expect_value(t, autotest.failures, 2)
	core.autotest_active = false
	surface_registry_report(fmt.tprintf("sr report %d: three", tag))
	testing.expect_value(t, autotest.failures, 2)
}
