package main

// The surface & layer registry (surface_registry.odin, W01-ARCHITECTURE.md §5): its five
// invariants (surface_registry_check) hold on a hand-built registry and refuse a deliberate fault
// each. Focus restores by Node_Id, then ancestor, then the focused pane's surface. Same rules as
// the other window tests (shared State, one thread).

import "base:runtime"
import "core:fmt"
import "core:mem"
import "core:strings"
import "core:testing"
import "core:time"
import "core"
import clay "../build/clay-odin"
import "uiir"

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
@(private = "file")
SR_HIT_CHROME :: uiir.Node_Id(0xc3) // the regions' own nodes: which one a point hits
@(private = "file")
SR_HIT_MODAL :: uiir.Node_Id(0xd4)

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
		hit_add({rect = {0, 0, 400, 300}, clip = {0, 0, 400, 300}, owner = REG_CHROME_NODE, node = SR_HIT_CHROME})
		hit_add({rect = {60, 60, 20, 20}, clip = {60, 60, 20, 20}, owner = SR_NODE_B, node = SR_HIT_MODAL})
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
	if h := surface_hit(65, 65); testing.expect(t, h != nil) do testing.expect(t, h.node == SR_HIT_MODAL, "the modal's region")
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
	hit_add({rect = {0, 0, 400, 300}, clip = {0, 0, 400, 300}, owner = SR_NODE_B, node = SR_HIT_MODAL})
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
// the window) is hit nowhere; one given no clip is clipped by its own rect.
@(test)
surface_registry_empty_clip_not_hit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer surface_registry_begin(surface_registry.frame + 1)
	sr_manual()
	hit_add({rect = {10, 10, 50, 50}, clip = {30, 30, 0, 0}, has_clip = true, owner = REG_CHROME_NODE, node = SR_HIT_MODAL}) // zero-area clip
	hit_add({rect = {100, 10, 50, 50}, clip = {100, 10, 50, 0}, has_clip = true, owner = REG_CHROME_NODE, node = SR_HIT_MODAL}) // zero height
	hit_add({rect = {200, 10, 50, 50}, clip = {500, 500, 10, 10}, has_clip = true, owner = REG_CHROME_NODE, node = SR_HIT_MODAL}) // off the window
	hit_add({rect = {300, 10, 50, 50}, owner = REG_CHROME_NODE, node = SR_HIT_CHROME}) // no clip
	surface_registry_commit({})
	testing.expect_value(t, surface_registry_check(), "")
	for x in ([3]f32{20, 120, 220}) do testing.expectf(t, surface_hit(x + 10, 30) == nil, "(%v, 30): an empty clip is hit nowhere", x + 10)
	if h := surface_hit(320, 30); testing.expect(t, h != nil, "no clip: its rect") do testing.expect(t, h.node == SR_HIT_CHROME)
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
