package main

// The Surface & Layer Registry (docs/programmable-ide/W01-ARCHITECTURE.md §5): one committed
// record per frame of where each view's surface is (terminal, editor, browser...), which Clay
// render commands each layer paints, what a point hits (topmost layer first, stopping at a layer
// that blocks those below), and the focus order. It replaces three hand-kept copies of one
// ordering: the paint split (FRAME_OVERLAY_NAMES, main.odin), the hit chain (ui_hit) and the
// geometry read back from named Clay elements (ui_pane_rects).
//
// W01 runs it in shadow (§5.6): surface_registry_shadow fills it each frame from today's names
// (pid(p, "pane_body"), "panes", FRAME_OVERLAY_NAMES, ui_hits) and nothing reads it yet, so what
// the window draws and hits is unchanged. In shadow a layer's own hit test is still the legacy
// proc of what it shows (Hit_Region.resolve: picker_hit, peek_hit...); which layer gets the point
// and what blocks what is the registry's. Those resolvers read the pointer as ui_hit does, so in
// shadow surface_hit(x, y) means "at the current pointer". W02–W04 switch the consumers; W14
// deletes the names.
//
// surface_registry_check runs the §5.4 invariants (each frame in test builds), and
// surface_counters counts the branches they guard (AGENTS.md rule 5).

import "base:runtime"
import "core:fmt"
import "core:strings"
import "core"
import clay "../build/clay-odin"
import "uiir"

// Values are today's Z_* (ui_overlay.odin) so a Clay zIndex stays numerically equal. A layer
// takes the zIndex values from its own up to the next one's (layer_of_z).
Layer :: enum u8 {
	Chrome        = 0,
	Surfaces      = 1,
	Chrome_Over   = 2, // tab drop/ghost, terminal find (TERM_FIND_Z 6), drag ghosts below 8
	Popover       = 8,
	Modal         = 20,
	Modal_Prompt  = 24,
	Modal_Popover = 30,
	Toast         = 40,
	Tooltip       = 50,
	Recovery      = 60,
}

Surface_Entry :: struct {
	view:        u64, // tab id (or doc id)
	kind:        uiir.Surface_Kind,
	pane:        u64,
	node:        uiir.Node_Id, // its content's node: rect
	frame_node:  uiir.Node_Id, // its pane's whole box (strip and bars too): clip; 0 = rect
	rect, clip:  [4]f32, // x, y, w, h (framebuffer px)
	layer:       Layer,
	interactive: bool, // the one attachment that takes input for this view
	visible:     bool,
	last_rect:   [4]f32, // its last placed, laid-out rect: kept while it is not placed
	gen:         u64, // the frame it was last placed in
}

Layer_Entry :: struct {
	layer:            Layer,
	owner:            uiir.Node_Id,
	rect:             [4]f32,
	modal:            bool,
	scrim:            bool,
	blocks_below:     bool,
	cmd_from, cmd_to: i32, // Clay render-command range painted for this layer entry
	alpha:            f32, // peek fade etc.
	surfaces:         bool, // paint_layers calls draw_surfaces(layer, owner) after its range
	z_max:            i16, // the last Clay zIndex its range takes (0: its layer's last)
	resolve:          proc() -> Hit, // shadow: its legacy hit test (a region over the window)
}

Hit_Region :: struct {
	rect, clip: [4]f32,
	has_clip:   bool, // clip given (an empty one: hit nowhere); else the region's own rect
	layer:      Layer,
	order:      u32, // paint order: a later region is above an earlier one
	node:       uiir.Node_Id,
	event:      uiir.Action_Ref,
	legacy:     Hit, // only during migration
	pane:       u64, // != 0: hit only when the pane under the point (hit_pane's) is this one
	tip:        string,
	cursor:     u8,
	owner:      uiir.Node_Id, // the layer entry it belongs to (its owner)
	entry:      i32, // its index in layers (commit)
	resolve:    proc() -> Hit, // shadow: a legacy hit test; nil from it falls through to below
}

Surface_Registry :: struct {
	frame:       u64,
	surfaces:    [dynamic]Surface_Entry,
	by_view:     map[u64]int, // the view's interactive (or first) entry
	layers:      [dynamic]Layer_Entry,
	hits:        [dynamic]Hit_Region,
	focus_order: [dynamic]uiir.Node_Id,
	centre:      [4]f32,
	// beyond §5.1
	win:         [4]f32,
	cmds_len:    i32,
	elements:    map[uiir.Node_Id]clay.ElementId, // shadow: nodes named by today's Clay ids
	node_rects:  map[uiir.Node_Id][4]f32, // rects given directly (native surfaces, focus nodes)
	pending:     [dynamic]Layer_Entry, // layer_open's, placed by commit
	claims:      map[u32]int, // a Clay element id that starts a pending layer -> its index
	open_stack:  [dynamic]int,
	diags:       [dynamic]string, // this frame's (in diags' allocator: they outlive the frame's temp one; begin frees them)
}

// How often each guarded branch ran (never reset by the registry; tests reset it).
Surface_Counters :: struct {
	hits:                 #sparse[Layer]int, // surface_hit returned a region on that layer
	blocked_stops:        int, // surface_hit stopped at a blocks_below layer
	missing_keeps:        int, // a surface not placed (or not laid out) kept its last_rect
	duplicate_downgrades: int, // a second interactive placement of a view became a mirror
	focus_exact:          int,
	focus_ancestor:       int,
	focus_pane:           int,
}

surface_registry: Surface_Registry
surface_counters: Surface_Counters

// Deliberate faults, for the tests that show surface_registry_check refuses them.
when ODIN_TEST {
	surface_fault: struct {
		ignore_block: bool, // surface_hit looks through blocks_below layers
	}
}

// Fixed nodes of native-only entries.
REG_CHROME_NODE :: uiir.Node_Id(0xdec0_0000_0000_0001)
REG_SURFACES_NODE :: uiir.Node_Id(0xdec0_0000_0000_0002)

// A node for a Clay element named today (shadow mode); commit reads its box from Clay.
shadow_node :: proc(id: clay.ElementId) -> uiir.Node_Id {
	node := uiir.Node_Id(0xc1a7_0000_0000_0000 | u64(id.id))
	surface_registry_alloc()
	surface_registry.elements[node] = id
	return node
}

// A node's rect given directly (a native surface, a focus node) instead of read from Clay.
surface_node_rect :: proc(node: uiir.Node_Id, rect: [4]f32) {
	surface_registry_alloc()
	surface_registry.node_rects[node] = rect
}

layer_of_z :: proc(z: i16) -> Layer {
	switch {
	case z >= i16(Layer.Recovery):      return .Recovery
	case z >= i16(Layer.Tooltip):       return .Tooltip
	case z >= i16(Layer.Toast):         return .Toast
	case z >= i16(Layer.Modal_Popover): return .Modal_Popover
	case z >= i16(Layer.Modal_Prompt):  return .Modal_Prompt
	case z >= i16(Layer.Modal):         return .Modal
	case z >= i16(Layer.Popover):       return .Popover
	case z >= i16(Layer.Chrome_Over):   return .Chrome_Over
	}
	return .Chrome
}

// The last zIndex a layer takes.
layer_z_top :: proc(l: Layer) -> i16 {
	switch l {
	case .Chrome, .Surfaces: return i16(Layer.Chrome_Over) - 1
	case .Chrome_Over:       return i16(Layer.Popover) - 1
	case .Popover:           return i16(Layer.Modal) - 1
	case .Modal:             return i16(Layer.Modal_Prompt) - 1
	case .Modal_Prompt:      return i16(Layer.Modal_Popover) - 1
	case .Modal_Popover:     return i16(Layer.Toast) - 1
	case .Toast:             return i16(Layer.Tooltip) - 1
	case .Tooltip:           return i16(Layer.Recovery) - 1
	case .Recovery:          return max(i16)
	}
	return max(i16)
}

@(private = "file")
surface_registry_alloc :: proc() {
	r := &surface_registry
	if r.surfaces.allocator.procedure != nil do return
	heap := runtime.heap_allocator()
	r.surfaces = make([dynamic]Surface_Entry, 0, 16, heap)
	r.by_view = make(map[u64]int, 16, heap)
	r.layers = make([dynamic]Layer_Entry, 0, 16, heap)
	r.hits = make([dynamic]Hit_Region, 0, 128, heap)
	r.focus_order = make([dynamic]uiir.Node_Id, 0, 32, heap)
	r.elements = make(map[uiir.Node_Id]clay.ElementId, 64, heap)
	r.node_rects = make(map[uiir.Node_Id][4]f32, 16, heap)
	r.pending = make([dynamic]Layer_Entry, 0, 32, heap)
	r.claims = make(map[u32]int, 32, heap)
	r.open_stack = make([dynamic]int, 0, 4, heap)
	r.diags = make([dynamic]string, 0, 4, heap)
}

@(private = "file")
reg_diag :: proc(format: string, args: ..any) {
	d := &surface_registry.diags
	append(d, fmt.aprintf(format, ..args, allocator = d.allocator))
}

@(private = "file")
rect_has :: proc(r: [4]f32, x, y: f32) -> bool {return x >= r.x && y >= r.y && x < r.x + r.z && y < r.y + r.w}

@(private = "file")
rect_meet :: proc(a, b: [4]f32) -> [4]f32 {
	x0, y0 := max(a.x, b.x), max(a.y, b.y)
	x1, y1 := min(a.x + a.z, b.x + b.z), min(a.y + a.w, b.y + b.w)
	return {x0, y0, max(x1 - x0, 0), max(y1 - y0, 0)}
}

@(private = "file")
rect_join :: proc(a, b: [4]f32) -> [4]f32 {
	if a.z <= 0 || a.w <= 0 do return b
	if b.z <= 0 || b.w <= 0 do return a
	x0, y0 := min(a.x, b.x), min(a.y, b.y)
	x1, y1 := max(a.x + a.z, b.x + b.z), max(a.y + a.w, b.y + b.w)
	return {x0, y0, x1 - x0, y1 - y0}
}

// a inside b, allowing half a pixel of rounding; an empty a is inside anything.
@(private = "file")
rect_within :: proc(a, b: [4]f32) -> bool {
	if a.z <= 0 || a.w <= 0 do return true
	return a.x >= b.x - 0.5 && a.y >= b.y - 0.5 && a.x + a.z <= b.x + b.z + 0.5 && a.y + a.w <= b.y + b.w + 0.5
}

// A node's rect this frame: given directly, else its Clay element's box.
@(private = "file")
node_box :: proc(node: uiir.Node_Id) -> (r: [4]f32, found: bool) {
	reg := &surface_registry
	if rr, ok := reg.node_rects[node]; ok do return rr, true
	id, ok := reg.elements[node]
	if !ok || clay.GetCurrentContext() == nil do return {}, false
	d := clay.GetElementData(id)
	if !d.found do return {}, false
	b := d.boundingBox
	return {b.x, b.y, b.width, b.height}, true
}

// A new frame: layers, hits, focus and the frame's placements start over; surfaces stay (each
// keeps its last_rect until it is placed again or forgotten). Mirrors go.
surface_registry_begin :: proc(frame: u64) {
	surface_registry_alloc()
	r := &surface_registry
	r.frame = frame
	keep := 0
	for s, i in r.surfaces {
		if idx, ok := r.by_view[s.view]; !ok || idx != i do continue // a mirror
		r.surfaces[keep] = s
		keep += 1
	}
	resize(&r.surfaces, keep)
	clear(&r.by_view)
	for s, i in r.surfaces do r.by_view[s.view] = i
	clear(&r.layers)
	clear(&r.hits)
	clear(&r.focus_order)
	clear(&r.elements)
	clear(&r.node_rects)
	clear(&r.pending)
	clear(&r.claims)
	clear(&r.open_stack)
	for s in r.diags do delete(s, r.diags.allocator)
	clear(&r.diags)
	r.centre = {}
	r.cmds_len = 0
}

// A view's surface placed this frame (during the tree walk). A second interactive placement of
// the same view is downgraded to a mirror (§5.4 rule 1).
surface_place :: proc(view: u64, kind: uiir.Surface_Kind, node: uiir.Node_Id, pane: u64, layer: Layer, interactive: bool, frame_node: uiir.Node_Id = 0) {
	surface_registry_alloc()
	r := &surface_registry
	e := Surface_Entry{view = view, kind = kind, pane = pane, node = node, frame_node = frame_node, layer = layer, interactive = interactive, gen = r.frame}
	idx, ok := r.by_view[view]
	if !ok {
		append(&r.surfaces, e)
		r.by_view[view] = len(r.surfaces) - 1
		return
	}
	prev := &r.surfaces[idx]
	if prev.gen != r.frame { 	// placed again: same entry, its last_rect kept
		e.last_rect = prev.last_rect
		e.rect = prev.rect
		prev^ = e
		return
	}
	if interactive && prev.interactive {
		e.interactive = false
		surface_counters.duplicate_downgrades += 1
		reg_diag("surface: view %d placed interactive twice; the second is a mirror", view)
	} else if interactive { 	// the interactive one takes the view; the first becomes its mirror
		e.last_rect = prev.last_rect
		mirror := prev^
		mirror.last_rect = {}
		prev^ = e
		e = mirror
	}
	e.last_rect = {}
	append(&r.surfaces, e)
}

// A view that is gone (its tab closed): no last_rect to keep.
surface_forget :: proc(view: u64) {
	r := &surface_registry
	if _, ok := r.by_view[view]; !ok do return
	keep := 0
	for s in r.surfaces {
		if s.view == view do continue
		r.surfaces[keep] = s
		keep += 1
	}
	resize(&r.surfaces, keep)
	clear(&r.by_view)
	for s, i in r.surfaces do if s.view not_in r.by_view || s.interactive do r.by_view[s.view] = i
}

// Brackets a floating element: commit gives the layer the render commands from the owner's
// first one (or a layer_claim'ed element's) on.
layer_open :: proc(layer: Layer, owner: uiir.Node_Id, modal, scrim: bool, blocks_below := false, alpha: f32 = 1, surfaces := false, z_max: i16 = 0, resolve: proc() -> Hit = nil) {
	surface_registry_alloc()
	r := &surface_registry
	append(&r.pending, Layer_Entry{layer = layer, owner = owner, modal = modal, scrim = scrim, blocks_below = blocks_below, alpha = alpha, surfaces = surfaces, z_max = z_max, resolve = resolve})
	append(&r.open_stack, len(r.pending) - 1)
	layer_claim(owner)
}

// Another element of the open layer (a popover's shadow and box) starts it too.
layer_claim :: proc(node: uiir.Node_Id) {
	r := &surface_registry
	if len(r.open_stack) == 0 do return
	if id, ok := r.elements[node]; ok do r.claims[id.id] = r.open_stack[len(r.open_stack) - 1]
}

layer_close :: proc() {
	r := &surface_registry
	if len(r.open_stack) > 0 do pop(&r.open_stack)
	else do reg_diag("layer_close without layer_open")
}

hit_add :: proc(region: Hit_Region) {
	surface_registry_alloc()
	r := &surface_registry
	h := region
	h.order = u32(len(r.hits))
	if h.owner == 0 do h.owner = REG_CHROME_NODE
	append(&r.hits, h)
}

// Focusable node, in traversal order, with where it shows.
focus_add :: proc(node: uiir.Node_Id, rect: [4]f32) {
	surface_registry_alloc()
	append(&surface_registry.focus_order, node)
	surface_registry.node_rects[node] = rect
}

// Resolves this frame from the layout: the layer ranges (Chrome up to the first command of an
// opened layer, an empty Surfaces range, then one entry per opened layer or zIndex class), the
// layers' and surfaces' rects (a surface not placed or not laid out keeps its last_rect, not
// visible) and which layer each hit region is in.
surface_registry_commit :: proc(cmds: clay.ClayArray(clay.RenderCommand)) {
	surface_registry_alloc()
	r := &surface_registry
	r.cmds_len = cmds.length
	if len(r.open_stack) > 0 do reg_diag("%d layer(s) not closed", len(r.open_stack))
	clear(&r.layers)

	start := cmds.length
	if len(r.claims) > 0 do for i in 0 ..< cmds.length do if cmds.internalArray[i].id in r.claims {
		start = i
		break
	}
	append(&r.layers, Layer_Entry{layer = .Chrome, owner = REG_CHROME_NODE, rect = r.win, cmd_from = 0, cmd_to = start, alpha = 1})
	append(&r.layers, Layer_Entry{layer = .Surfaces, owner = REG_SURFACES_NODE, rect = r.win, cmd_from = start, cmd_to = start, alpha = 1, surfaces = true})
	cur_pending := -1
	z_max := i16(0)
	open := false
	for i in start ..< cmds.length {
		c := &cmds.internalArray[i]
		if p, ok := r.claims[c.id]; ok && p != cur_pending {
			if open do r.layers[len(r.layers) - 1].cmd_to = i
			e := r.pending[p]
			e.cmd_from = i
			append(&r.layers, e)
			cur_pending, open = p, true
			z_max = e.z_max != 0 ? e.z_max : layer_z_top(e.layer)
			continue
		}
		if open && c.zIndex <= z_max do continue
		if open do r.layers[len(r.layers) - 1].cmd_to = i
		l := layer_of_z(c.zIndex)
		append(&r.layers, Layer_Entry{layer = l, owner = uiir.Node_Id(0xc1a7_0000_0000_0000 | u64(c.id)), cmd_from = i, alpha = 1})
		cur_pending, open = -1, true
		z_max = layer_z_top(l)
	}
	if open do r.layers[len(r.layers) - 1].cmd_to = cmds.length

	// rects: Chrome and a blocking layer the window (it takes every point), else what it paints
	for &e, ei in r.layers {
		if ei < 2 do continue
		if e.blocks_below {
			e.rect = r.win
		} else {
			e.rect = {}
			for i in e.cmd_from ..< e.cmd_to {
				b := cmds.internalArray[i].boundingBox
				e.rect = rect_join(e.rect, {b.x, b.y, b.width, b.height})
			}
			e.rect = rect_meet(e.rect, r.win)
		}
		if e.resolve != nil do append(&r.hits, Hit_Region{rect = r.win, clip = e.rect, has_clip = true, layer = e.layer, order = u32(len(r.hits)), owner = e.owner, resolve = e.resolve})
	}

	// hit regions into their layers (one whose layer did not paint goes)
	keep := 0
	for h in r.hits {
		hh := h
		hh.entry = -1
		for e, ei in r.layers do if e.owner == h.owner {
			hh.entry = i32(ei)
			hh.layer = e.layer
			hh.clip = rect_meet(h.has_clip ? h.clip : h.rect, e.rect)
		}
		if hh.entry < 0 do continue
		r.hits[keep] = hh
		keep += 1
	}
	resize(&r.hits, keep)

	for &s in r.surfaces {
		rect, found := node_box(s.node)
		if s.gen != r.frame || !found || rect.z <= 0 || rect.w <= 0 {
			s.visible = false
			s.rect = s.last_rect
			s.clip = {}
			if idx, ok := r.by_view[s.view]; ok && &r.surfaces[idx] == &s do surface_counters.missing_keeps += 1
			continue
		}
		s.rect = rect
		s.visible = true
		s.clip = rect
		if s.frame_node != 0 do if f, ok := node_box(s.frame_node); ok do s.clip = f
		if idx, ok := r.by_view[s.view]; ok && &r.surfaces[idx] == &s do s.last_rect = rect
	}
}

// Where a view's surface is: its rect this frame, or (not placed) its last one, not visible.
surface_rect :: proc(view: u64) -> (rect: [4]f32, visible: bool) {
	r := &surface_registry
	idx, ok := r.by_view[view]
	if !ok do return {}, false
	s := r.surfaces[idx]
	return s.rect, s.visible
}

// The region a point hits: topmost layer first, within a layer the region painted last first; a
// layer that blocks those below stops the search there (nil: the point hits nothing).
surface_hit :: proc(x, y: f32) -> ^Hit_Region {
	h, _ := surface_hit_at(x, y, true)
	if h != nil do surface_counters.hits[h.layer] += 1
	return h
}

// surface_hit and the layer it stopped in (-1: none). With resolve false a region's legacy hit
// test is not run (it counts as hit: what the region could return).
surface_hit_at :: proc(x, y: f32, resolve: bool) -> (^Hit_Region, int) {
	r := &surface_registry
	for e := len(r.layers) - 1; e >= 0; e -= 1 {
		le := &r.layers[e]
		for j := len(r.hits) - 1; j >= 0; j -= 1 {
			h := &r.hits[j]
			if h.entry != i32(e) || !rect_has(h.rect, x, y) || !rect_has(h.clip, x, y) do continue
			if h.pane != 0 {
				hp := pane_at(x, y)
				if hp == nil do hp = core.focused_pane()
				if hp == nil || hp.id != h.pane do continue
			}
			if h.resolve != nil && resolve {
				got := h.resolve()
				if got == nil do continue
				h.legacy = got
			}
			return h, e
		}
		ignore := false
		when ODIN_TEST do ignore = surface_fault.ignore_block
		if le.blocks_below && rect_has(le.rect, x, y) && !ignore {
			if resolve do surface_counters.blocked_stops += 1
			return nil, e
		}
	}
	return nil, -1
}

// The focusable node after (before) from in focus order, wrapping; 0 when there is none. One not
// in the order starts at the first (last).
focus_next :: proc(from: uiir.Node_Id, back := false) -> uiir.Node_Id {
	order := surface_registry.focus_order[:]
	n := len(order)
	if n == 0 do return 0
	at := -1
	for id, i in order do if id == from do at = i
	if at < 0 do return back ? order[n - 1] : order[0]
	return order[(at + (back ? n - 1 : 1)) % n]
}

// Where focus goes after a reload (§5.5): the same node, else its nearest focusable ancestor in
// the tree it was in (old), else the focused pane's surface (view).
focus_restore :: proc(want: uiir.Node_Id, old: ^uiir.Tree, focused_pane: u64) -> (node: uiir.Node_Id, view: u64) {
	r := &surface_registry
	focusable :: proc(id: uiir.Node_Id) -> bool {
		for f in surface_registry.focus_order do if f == id do return true
		return false
	}
	if want != 0 && focusable(want) {
		surface_counters.focus_exact += 1
		return want, 0
	}
	if old != nil && want != 0 {
		at := u32(0)
		for n, i in old.nodes do if i > 0 && n.id == want {
			at = u32(i)
			break
		}
		for depth := 0; at != 0 && depth <= uiir.MAX_DEPTH && int(at) < len(old.nodes); depth += 1 {
			at = old.nodes[at].parent
			if at == 0 || int(at) >= len(old.nodes) do break
			if id := old.nodes[at].id; focusable(id) {
				surface_counters.focus_ancestor += 1
				return id, 0
			}
		}
	}
	for s in r.surfaces do if s.pane == focused_pane && s.interactive && s.visible {
		surface_counters.focus_pane += 1
		return 0, s.view
	}
	return 0, 0
}

// Paints the layers in order (ui_draw per range at its alpha); after a layer that shows native
// surfaces (Surfaces: the panes; a peek's panel) draw_surfaces(layer, owner) draws them.
paint_layers :: proc(cmds: clay.ClayArray(clay.RenderCommand), draw_surfaces: proc(layer: Layer, owner: uiir.Node_Id), draw: proc(cmds: clay.ClayArray(clay.RenderCommand), from, to: i32) = ui_draw) {
	for e in surface_registry.layers {
		draw_alpha = e.alpha
		if e.cmd_to > e.cmd_from do draw(cmds, e.cmd_from, e.cmd_to)
		if e.surfaces && draw_surfaces != nil do draw_surfaces(e.layer, e.owner)
		draw_alpha = 1
	}
}

// The §5.4 invariants; "" when they hold, else the first broken one.
surface_registry_check :: proc() -> string {
	r := &surface_registry
	tp := context.temp_allocator
	// 1. at most one interactive entry per view, and by_view points at it
	for s, i in r.surfaces {
		if !s.interactive do continue
		for t, j in r.surfaces do if j > i && t.view == s.view && t.interactive do return fmt.aprintf("1: view %d has two interactive surfaces", s.view, allocator = tp)
		if idx, ok := r.by_view[s.view]; !ok || idx != i do return fmt.aprintf("1: view %d's interactive surface is not its by_view entry", s.view, allocator = tp)
	}
	// 2. a surface not placed (or not laid out) keeps its last_rect and is not visible; a visible
	//    one's last_rect is its rect
	for s, i in r.surfaces {
		primary := r.by_view[s.view] == i
		placed := s.gen == r.frame
		if !placed && s.visible do return fmt.aprintf("2: view %d not placed but visible", s.view, allocator = tp)
		if !s.visible && primary && s.rect != s.last_rect do return fmt.aprintf("2: view %d not shown lost its last rect (%v, kept %v)", s.view, s.rect, s.last_rect, allocator = tp)
		if s.visible && primary && s.rect != s.last_rect do return fmt.aprintf("2: view %d shown at %v but last_rect %v", s.view, s.rect, s.last_rect, allocator = tp)
		if s.visible && (s.rect.z <= 0 || s.rect.w <= 0) do return fmt.aprintf("2: view %d visible at an empty rect", s.view, allocator = tp)
	}
	// 3. layer ranges: disjoint, covering [0, cmds_len), ordered by Layer
	if len(r.layers) > 0 {
		if r.layers[0].cmd_from != 0 do return fmt.aprintf("3: the first layer starts at %d", r.layers[0].cmd_from, allocator = tp)
		for e, i in r.layers {
			if e.cmd_to < e.cmd_from do return fmt.aprintf("3: layer %d's range [%d, %d) is backwards", i, e.cmd_from, e.cmd_to, allocator = tp)
			if i == 0 do continue
			p := r.layers[i - 1]
			if e.cmd_from != p.cmd_to do return fmt.aprintf("3: layer %d starts at %d, the one below ends at %d", i, e.cmd_from, p.cmd_to, allocator = tp)
			if e.layer < p.layer do return fmt.aprintf("3: layer %d (%v) above %v", i, e.layer, p.layer, allocator = tp)
		}
		if last := r.layers[len(r.layers) - 1]; last.cmd_to != r.cmds_len do return fmt.aprintf("3: layers end at %d of %d commands", last.cmd_to, r.cmds_len, allocator = tp)
	} else if r.cmds_len != 0 do return fmt.aprintf("3: %d commands in no layer", r.cmds_len, allocator = tp)
	// 4. surface_hit never returns a region below a blocks_below layer (each region's centre and
	//    the window's corners)
	top_block := -1
	for e, i in r.layers do if e.blocks_below do top_block = i
	if top_block >= 0 {
		blk := r.layers[top_block].rect
		probe :: proc(x, y: f32, top_block: int, blk: [4]f32) -> bool {
			if !rect_has(blk, x, y) do return true
			h, e := surface_hit_at(x, y, false)
			return e >= top_block && (h == nil || int(h.entry) >= top_block)
		}
		w := r.win
		for p in ([4][2]f32{{w.x, w.y}, {w.x + w.z - 1, w.y}, {w.x, w.y + w.w - 1}, {w.x + w.z - 1, w.y + w.w - 1}}) do if !probe(p.x, p.y, top_block, blk) do return fmt.aprintf("4: (%v, %v) hit below the blocking layer %d", p.x, p.y, top_block, allocator = tp)
		for h in r.hits {
			c := h.clip
			x, y := c.x + c.z / 2, c.y + c.w / 2
			if !probe(x, y, top_block, blk) do return fmt.aprintf("4: (%v, %v) hit below the blocking layer %d", x, y, top_block, allocator = tp)
		}
	}
	// 5. every region's clip inside its layer's rect; every focusable node visible
	for h in r.hits {
		if h.entry < 0 || int(h.entry) >= len(r.layers) do return fmt.aprintf("5: a hit region in no layer (%d)", h.entry, allocator = tp)
		if lr := r.layers[h.entry].rect; !rect_within(h.clip, lr) do return fmt.aprintf("5: hit region clip %v outside its layer's %v", h.clip, lr, allocator = tp)
	}
	for id in r.focus_order {
		rr, ok := r.node_rects[id]
		if !ok || rr.z <= 0 || rr.w <= 0 || rect_meet(rr, r.win).z <= 0 || rect_meet(rr, r.win).w <= 0 do return fmt.aprintf("5: focusable node %x not visible", u64(id), allocator = tp)
	}
	return ""
}

REPORTED_MAX :: 256 // distinct messages remembered; past that, more go unreported

// A broken invariant or a diagnostic of the registry (frame(), test-hook builds): each distinct
// message once on stderr, and in a scene each distinct one fails the script (script_fail), so a
// layout that breaks the registry fails the scene that shows it.
surface_registry_report :: proc(msg: string) {
	@(static) reported: map[string]struct{}
	if msg == "" || msg in reported || len(reported) >= REPORTED_MAX do return
	heap := runtime.heap_allocator()
	if reported == nil do reported = make(map[string]struct{}, 16, heap)
	reported[strings.clone(msg, heap)] = {}
	fmt.eprintln("surface registry:", msg)
	if core.autotest_active do script_fail("surface registry:", msg)
}

// ---- W01 shadow: filled from today's names, read by nothing yet (§5.6) ----

@(private = "file")
Shadow_Layer :: struct {
	names:   []string,
	z:       i16,
	blocks:  bool,
	scrim:   bool,
	resolve: proc() -> Hit,
}

@(private = "file")
shadow_nothing :: proc() -> Hit {return nil}

@(private = "file")
shadow_kind :: proc(tab: ^core.Tab) -> uiir.Surface_Kind {
	if tab == nil do return .None
	#partial switch _ in tab.kind {
	case core.Editor_Tab:   return .Editor
	case core.Changes_Tab:  return .Diff
	case core.Markdown_Tab: return .Markdown
	case core.Browser_Tab:  return .Browser
	case core.App_Tab:      return .App
	}
	return .Terminal
}

// This frame's registry from the layout just made (frame(), after ui_pane_rects).
surface_registry_shadow :: proc(cmds: clay.ClayArray(clay.RenderCommand), w, h: f32) {
	surface_registry_begin(ui_layout_pass)
	r := &surface_registry
	r.win = {0, 0, w, h}

	// the chrome: ui_hit's chain under the overlays, the layout-registered controls between the
	// toolbar and the rest (as ui_hit tries them)
	hit_add({rect = r.win, clip = r.win, has_clip = true, owner = REG_CHROME_NODE, resolve = ui_hit_rest})
	cs := core.cur()
	for e in ui_hits {
		d := clay.GetElementData(e.id)
		if !d.found do continue
		b := d.boundingBox
		clip := r.win
		if e.clip_id.id != 0 {
			cd := clay.GetElementData(e.clip_id)
			if !cd.found do continue
			cb := cd.boundingBox
			clip = rect_meet(clip, {cb.x, cb.y, cb.width, cb.height})
		}
		if e.pane_id != 0 && cs != nil {
			if p := core.session_pane(cs, e.pane_id); p != nil && p.frame.z > 0 do clip = rect_meet(clip, p.frame)
		}
		hit_add({rect = {b.x, b.y, b.width, b.height}, clip = clip, has_clip = true, owner = REG_CHROME_NODE, legacy = e.hit, pane = e.pane_id, tip = e.tip})
	}
	hit_add({rect = r.win, clip = r.win, has_clip = true, owner = REG_CHROME_NODE, resolve = toolbar_hit})

	// the overlays: FRAME_OVERLAY_NAMES's, blocking where ui_hit's chain stops
	pop := z_for_popover()
	shadow := [?]Shadow_Layer {
		{names = {"tab_drop"}, z = 7},
		{names = {"tab_ghost"}, z = 7},
		{names = {"palette_scrim"}, z = Z_MODAL, blocks = true, scrim = true, resolve = palette_hit},
		{names = {"ed_outline_shadow", "ed_outline"}, z = Z_POPOVER},
		{names = {"menu_shadow", "menu"}, z = pop, blocks = true, resolve = menu_hit},
		{names = {"picker_shadow", "picker"}, z = pop, blocks = true, resolve = picker_hit},
		{names = {"settings_shadow", "settings_pop"}, z = Z_POPOVER, blocks = true, resolve = settings_hit},
		{names = {"bell_shadow", "bell_pop"}, z = Z_POPOVER, blocks = true, resolve = bell_hit},
		{names = {"sheet_scrim"}, z = Z_MODAL, blocks = true, scrim = true, resolve = sheet_hit},
		{names = {"setup_scrim"}, z = Z_MODAL, blocks = true, scrim = true, resolve = setup_hit},
		{names = {"jobsheet_scrim"}, z = Z_MODAL, blocks = true, scrim = true, resolve = job_sheet_hit},
		{names = {"act_scrim"}, z = Z_MODAL, blocks = true, scrim = true, resolve = action_item_hit},
		{names = {"peek_scrim"}, z = PEEK_Z_SCRIM, blocks = true, scrim = true, resolve = peek_hit},
		{names = {"files_pane_drop"}, z = 19},
		{names = {"files_drag"}, z = Z_MODAL},
		{names = {"linktip"}, z = Z_TOOLTIP},
		{names = {"toast"}, z = Z_TOAST},
		{names = {"tooltip"}, z = Z_TOOLTIP},
		{names = {"pg_tooltip"}, z = Z_TOOLTIP},
		{names = {"mod_prompt_scrim"}, z = Z_MODAL_PROMPT, blocks = true, scrim = true, resolve = shadow_nothing},
	}
	for s in shadow {
		owner := shadow_node(clay.ID(s.names[0]))
		if s.names[0] == "peek_scrim" {
			// (peek_progress only while it shows, as frame() calls it: it notes the fade's frames)
			alpha := peek_is_open() ? peek_progress() : 1
			layer_open(.Modal, owner, true, true, blocks_below = true, alpha = alpha, surfaces = true, z_max = PEEK_Z_BOX, resolve = s.resolve)
		} else {
			layer_open(layer_of_z(s.z), owner, s.blocks, s.scrim, blocks_below = s.blocks, surfaces = s.names[0] == "setup_scrim", resolve = s.resolve)
		}
		for name in s.names[1:] do layer_claim(shadow_node(clay.ID(name)))
		layer_close()
	}
	// a terminal's find bar, above the terminals (term_search_overlay_start's)
	if vs := core.cur_view(); vs != nil {
		find_bar :: proc(p: ^core.Pane) {
			if t := pane_view(p); t != nil && t.search.open {
				layer_open(.Chrome_Over, shadow_node(pidi(p, "term_find_shadow", 0)), false, false)
				layer_claim(shadow_node(pid(p, "term_find_bar")))
				layer_close()
			}
		}
		if len(vs.panes) > 1 {
			for &p in vs.panes do find_bar(&p)
		} else if p := core.session_focused_pane(vs); p != nil do find_bar(p)
	}

	// the surfaces: each pane's shown tab, and a peek's (a mirror: it takes no keys). Where
	// main.odin draws one pane alone (pane_draw): a session with no panes (its implicit pane,
	// s.active_tab at app.pane: ui_terminal_rect's element) or another machine's (its focused pane)
	if cs != nil && len(cs.panes) > 0 {
		for &p in cs.panes {
			if p.active == 0 do continue
			_, tab, _ := find_tab(p.active)
			surface_place(p.active, shadow_kind(tab), shadow_node(pid(&p, "pane_body")), p.id, .Surfaces, true, frame_node = shadow_node(pid(&p, "pane")))
		}
	} else if vs := core.cur_view(); vs != nil {
		if p := core.session_focused_pane(vs); p != nil && p.active != 0 {
			body := pid(p, "pane_body")
			if len(vs.panes) == 0 && clay.GetElementData(pid(p, "terminal")).found do body = pid(p, "terminal")
			_, tab, _ := find_tab(p.active)
			surface_place(p.active, shadow_kind(tab), shadow_node(body), p.id, .Surfaces, true, frame_node = shadow_node(pid(p, "pane")))
		}
	}
	if v := peek_view(); v != nil && peek_is_open() do surface_place(v.tab_id, .Terminal, shadow_node(clay.ID("peek_term")), 0, .Modal, false)
	for i := len(r.surfaces) - 1; i >= 0; i -= 1 {
		if i >= len(r.surfaces) do continue
		if s, _, _ := find_tab(r.surfaces[i].view); s == nil do surface_forget(r.surfaces[i].view)
	}

	surface_registry_commit(cmds)
	if d := clay.GetElementData(clay.ID("panes")); d.found {
		b := d.boundingBox
		r.centre = {b.x, b.y, b.width, b.height}
	}
}
