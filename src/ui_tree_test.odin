package main

// The native UI tree walker (ui_tree.odin): every golden ui-wire vector and a tree of every node
// kind lay out with the registry's invariants holding (surface_registry_check) and no Clay error;
// text wraps and clips without splitting a UTF-8 sequence or losing a codepoint (#577) at every
// width from 1 to 200 px; a field's draft and caret survive tree swaps and patches, and what is
// kept for a node goes with it (a tracking allocator: nothing left); surfaces land where their
// nodes are laid out, a second interactive placement of a view becomes a mirror; a provider that
// is not bundled can neither hide, clip, size away nor spoof a protected native, nor block the
// host's protected layers with a modal dialog, nor have its .Core actions run as commands; a
// field's value never replaces an action's preset args; focus moves by Tab, arrows, Home and End
// and comes back to the nearest focusable ancestor when its node goes. Same rules as the other
// window tests (shared State and Clay, one thread).

import "base:runtime"
import "core:fmt"
import "core:math"
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import "core:unicode/utf8"
import "core"
import clay "../build/clay-odin"
import sapp "../vendor/sokol-odin/sokol/app"
import "uiir"

@(private = "file")
UW :: f32(900)
@(private = "file")
UH :: f32(640)

@(private = "file")
uitt_frame_no: u64 = 1_000_000

// Fonts, Clay and a registry with no surfaces left from another test.
@(private = "file")
uitt_setup :: proc(t: ^testing.T) -> bool {
	core.app_context = context // Clay's callbacks (text measure) run in it
	if !testing.expect(t, tk_ui_fonts(), "fonts") do return false
	surface_registry_begin(uitt_frame_no)
	for len(surface_registry.surfaces) > 0 do surface_forget(surface_registry.surfaces[0].view)
	surface_counters = {}
	return true
}

// One frame of the tree alone in a UW x UH window: begin, build, layout, commit.
@(private = "file")
uitt_frame :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree, w := UW, h := UH, extra: proc() = nil, pre: proc() = nil) -> (cmds: clay.ClayArray(clay.RenderCommand), ok: bool, err: string) {
	uitt_frame_no += 1
	surface_registry_begin(uitt_frame_no)
	surface_registry.win = {0, 0, w, h}
	clay.SetLayoutDimensions({w, h})
	clay.UpdateScrollContainers(false, {}, 0) // release retired slots, as in ui_bridge_frame
	clay.BeginLayout()
	if pre != nil do pre()
	ok, err = ui_tree_build(s, tree, &surface_registry, {0, 0, w, h})
	if extra != nil do extra()
	cmds = clay.EndLayout(0)
	ui_tree_commit(s, cmds)
	return
}

// Two frames (the second lays text out at the widths the first found).
@(private = "file")
uitt_frames :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree, extra: proc() = nil, h := UH, pre: proc() = nil) -> (clay.ClayArray(clay.RenderCommand), bool, string) {
	uitt_frame(s, tree, h = h, extra = extra, pre = pre)
	return uitt_frame(s, tree, h = h, extra = extra, pre = pre)
}

@(private = "file")
uitt_texts :: proc(cmds_in: clay.ClayArray(clay.RenderCommand)) -> string {
	cmds := cmds_in
	b := strings.builder_make(context.temp_allocator)
	for i in 0 ..< cmds.length {
		rc := clay.RenderCommandArray_Get(&cmds, i)
		if rc.commandType != .Text do continue
		strings.write_string(&b, string(rc.renderData.text.stringContents.chars[:rc.renderData.text.stringContents.length]))
		strings.write_byte(&b, '\n')
	}
	return strings.to_string(b)
}

@(private = "file")
uitt_box :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, part := UIT_Part.Node) -> (r: [4]f32, found: bool) {
	d := clay.GetElementData(ui_tree_elem(s, id, part))
	if !d.found do return {}, false
	b := d.boundingBox
	return {b.x, b.y, b.width, b.height}, true
}

@(private = "file")
uitt_click :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, button := 0) -> bool {
	r, ok := uitt_box(s, id)
	if !ok do return false
	x, y := r.x + r.z / 2, r.y + r.w / 2
	d := ui_tree_pointer(s, .Down, x, y, button)
	u := ui_tree_pointer(s, .Up, x, y, button)
	return button == 1 ? d : u
}

@(private = "file")
uitt_key :: proc(s: ^UI_Tree_State, k: sapp.Keycode, mods: u32 = 0) -> bool {
	e := sapp.Event{type = .KEY_DOWN, key_code = k, modifiers = mods}
	return ui_tree_key(s, &e)
}

// What on_event saw (strings copied: the event's are borrowed).
@(private = "file")
Uitt_Ev :: struct {
	node:            uiir.Node_Id,
	event:           uiir.Event_Kind,
	action_id, args: string,
	value, provider: string,
	trust:           uiir.Trust,
	kind:            UI_Tree_Action_Kind,
	route:           UI_Tree_Route,
}

@(private = "file")
uitt_on_event :: proc(ev: UI_Tree_Event, user: rawptr) {
	out := (^[dynamic]Uitt_Ev)(user)
	tp := context.temp_allocator
	append(out, Uitt_Ev{ev.node_id, ev.event, strings.clone(ev.action_id, tp), strings.clone(ev.preset_args_json, tp), strings.clone(ev.value, tp), strings.clone(ev.provider, tp), ev.provider_trust, ev.action_kind, ev.route})
}

@(private = "file")
uitt_ev :: proc(a: uiir.Event_Kind, ar: uiir.Action_Ref, b := uiir.Event_Kind.Press, br: uiir.Action_Ref = 0) -> (e: [uiir.Event_Kind]uiir.Action_Ref) {
	e[a] = ar
	if br != 0 do e[b] = br
	return
}

@(private = "file")
uitt_builder :: proc(gen: u64 = 1) -> (b: uiir.Tree_Builder) {
	uiir.builder_init(&b, gen)
	uiir.builder_provider(&b, "deckhand", .Bundled)
	uiir.builder_provider(&b, "mod.x", .Mod)
	return
}

@(private = "file")
uitt_finish :: proc(t: ^testing.T, b: ^uiir.Tree_Builder, loc := #caller_location) -> uiir.Tree {
	tree, err := uiir.builder_finish(b)
	testing.expectf(t, err == "", "builder: %s", err, loc = loc)
	return tree
}

@(private = "file")
uitt_check :: proc(t: ^testing.T, s: ^UI_Tree_State, what: string, loc := #caller_location) {
	if msg := surface_registry_check(); msg != "" do testing.expectf(t, false, "%s: registry: %s", what, msg, loc = loc)
	if msg := ui_tree_state_check(s); msg != "" do testing.expectf(t, false, "%s: state: %s", what, msg, loc = loc)
}

// ---- the golden vectors ----

@(test)
ui_tree_wire_vectors :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	errs := ui_error_count
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	dir := "tests/ui-wire/v1"
	files, derr := os.read_all_directory_by_path(dir, context.temp_allocator)
	if !testing.expect(t, derr == nil, "tests/ui-wire/v1 is read (run from the repo root)") do return
	base_data, berr := os.read_entire_file(fmt.tprintf("%s/full_minimal.json", dir), context.temp_allocator)
	if !testing.expect(t, berr == nil, "full_minimal.json") do return
	built := 0
	for f in files {
		name := f.name
		if !strings.has_suffix(name, ".json") do continue
		data, rerr := os.read_entire_file(fmt.tprintf("%s/%s", dir, name), context.temp_allocator)
		if !testing.expect(t, rerr == nil, name) do continue
		tree: uiir.Tree
		switch {
		case strings.has_prefix(name, "full_"):
			e: string
			tree, e = uiir.decode_full(string(data))
			if !testing.expectf(t, e == "", "%s: %s", name, e) do continue
		case strings.has_prefix(name, "patch_"):
			e: string
			tree, e = uiir.decode_full(string(base_data))
			if !testing.expectf(t, e == "", "%s base: %s", name, e) do continue
			arena: mem.Dynamic_Arena
			mem.dynamic_arena_init(&arena)
			p, perr := uiir.decode_patch(string(data), mem.dynamic_arena_allocator(&arena))
			ok, aerr := false, perr
			if perr == "" do ok, aerr = uiir.tree_apply_patch(&tree, p)
			mem.dynamic_arena_destroy(&arena)
			if !testing.expectf(t, ok, "%s: %s", name, aerr) {
				uiir.tree_destroy(&tree)
				continue
			}
		case:
			// an invalid vector: refused, nothing to build
			_, e := uiir.decode_full(string(data))
			if strings.contains(string(data), `"ui.full"`) do testing.expectf(t, e != "", "%s is refused", name)
			continue
		}
		_, ok, err := uitt_frames(&s, &tree)
		testing.expectf(t, ok, "%s: build: %s", name, err)
		uitt_check(t, &s, name)
		// the vector's surface (terminal view 7) is where its node is
		for n, i in tree.nodes do if i > 0 && n.kind == .Surface {
			r, vis := surface_rect(n.surface.view)
			box, found := uitt_box(&s, n.id)
			testing.expectf(t, found && vis && r == box, "%s: surface %d at %v (shown %v), its node at %v", name, n.surface.view, r, vis, box)
		}
		built += 1
		uiir.tree_destroy(&tree)
	}
	testing.expectf(t, built >= 3, "built %d vectors (full and patches)", built)
	testing.expect_value(t, ui_error_count, errs)
}

// A block in a column reaches both edges. Opening a menu on its trigger row never moves
// the canvas below, and the popup, not the canvas behind it, owns its click.
@(test)
ui_tree_stretch_and_popup :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s.on_event, s.user = uitt_on_event, &evs
	for show, k in ([4]bool{false, true, false, true}) {
		b := uitt_builder(u64(k + 1))
		act := uiir.builder_action(&b, "session.new")
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "desk"})
		uiir.builder_open(&b, {kind = .Row, layout = {h = {kind = .Fixed, v = 40}}}, {key = "bar"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, act)}, {key = "trigger", text = "+"})
		if show {
			menu_node := uiir.Node{kind = .Menu, layout = {w = {kind = .Fixed, v = 180}}}
			if k == 3 {
				menu_node.events = uitt_ev(.Toggle, act)
				s.anchor = {0, 0, 40, 40}
				clear(&evs)
			}
			uiir.builder_open(&b, menu_node, {key = "menu"})
			uiir.builder_leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, act)}, {key = "item", text = "Shell"})
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		uiir.builder_leaf(&b, {kind = .Button, layout = {w = {kind = .Grow}, h = {kind = .Grow}}, events = uitt_ev(.Press, act)}, {key = "canvas", text = "Canvas"})
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		defer uiir.tree_destroy(&tree)
		uitt_popup_frames(t, &s, &tree)
		bar, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "bar")].id)
		trigger, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "trigger")].id)
		canvas, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "canvas")].id)
		testing.expect(t, bar.z == UW && trigger.z > 0 && trigger.z < bar.z)
		testing.expect_value(t, canvas, [4]f32{0, 40, UW, UH - 40})
		if show {
			item := tree.nodes[uiir_find(&tree, "item")].id
			r, ok := uitt_box(&s, item)
			// Inspect hit-tests the open popup, not the canvas beneath, without activating either.
			old := inspect
			inspect = {}
			defer inspect = old
			e := sapp.Event{type = .MOUSE_MOVE, mouse_x = r.x + 5, mouse_y = r.y + 5, mouse_button = .LEFT}
			testing.expect_value(t, menubar_key_action(.U, sapp.MODIFIER_SUPER | sapp.MODIFIER_ALT), "inspect_ui")
			testing.expect(t, !inspect_event(&s, &e) && inspect.hover == 0 && inspect.pick == nil)
			inspect.on = true
			// A visible toolbar is not itself a pointer grab. Navigate leaves
			// the desk alone until the user chooses a tool or holds Option.
			for kind in ([]sapp.Event_Type{.MOUSE_MOVE, .MOUSE_DOWN, .MOUSE_UP, .MOUSE_SCROLL}) {
				e.type = kind
				testing.expect(t, !inspect_event(&s, &e))
			}
			popup := s.popup
			_, _, _ = uitt_frames(&s, &tree, extra = proc() {inspect_layout(UW, UH)})
			for key in ([]string{"inspect_collapse", "inspect_expand"}) {
				btn := clay.GetElementData(clay.ID(key))
				if !testing.expect(t, btn.found, key) do return
				inspect_press(&s, btn.boundingBox.x + 2, btn.boundingBox.y + 2)
				_, _, _ = uitt_frames(&s, &tree, extra = proc() {inspect_layout(UW, UH)})
				testing.expect_value(t, inspect.mini, key == "inspect_collapse")
			}
			// Option-click is a temporary pick, including when Option is
			// released before the mouse. Never leak the release to the desk.
			e.type, e.modifiers = .MOUSE_DOWN, sapp.MODIFIER_ALT
			testing.expect(t, inspect_event(&s, &e))
			e.type, e.modifiers = .MOUSE_UP, 0
			testing.expect(t, inspect_event(&s, &e) && inspect.composing && inspect.mode == .Navigate)
			inspect_cancel()
			tool := clay.GetElementData(clay.ID("inspect_annotate"))
			if !testing.expect(t, tool.found) do return
			inspect_press(&s, tool.boundingBox.x + 2, tool.boundingBox.y + 2)
			if k == 3 {
				testing.expect(t, popup != 0)
				testing.expect_value(t, s.focused, item)
			}
			for kind in ([]sapp.Event_Type{.MOUSE_MOVE, .MOUSE_DOWN, .MOUSE_UP}) {
				e.type = kind
				testing.expect(t, inspect_event(&s, &e))
				testing.expect_value(t, inspect.hover, item)
			}
			testing.expect(t, s.popup == popup && len(evs) == 0 && inspect.composing)
			if pick, picked := inspect.pick.(core.Inspect_Comment); testing.expect(t, picked) {
				testing.expect_value(t, pick.visible, "Shell")
				testing.expect_value(t, pick.path, "desk/bar/menu/item")
			}
			cmds, _, _ := uitt_frames(&s, &tree, extra = proc() {inspect_layout(UW, UH)})
			uitt_check(t, &s, "Inspect UI")
			text := uitt_texts(cmds)
			for want in ([]string{"Navigate", "Annotate", "Region", "Save", "Shell"}) do testing.expect(t, strings.contains(text, want), text)
			esc := sapp.Event{type = .KEY_DOWN, key_code = .ESCAPE}
			testing.expect(t, inspect_event(&s, &esc) && inspect.on && !inspect.composing)
			tool = clay.GetElementData(clay.ID("inspect_region"))
			if !testing.expect(t, tool.found) do return
			inspect_press(&s, tool.boundingBox.x + 2, tool.boundingBox.y + 2)
			for reverse in ([]bool{false, true}) {
				dx: f32 = reverse ? -4 : 4
				for kind in ([]sapp.Event_Type{.MOUSE_DOWN, .MOUSE_MOVE, .MOUSE_UP}) {
					e.type = kind
					e.mouse_x = r.x + 6 + (kind == .MOUSE_DOWN ? dx : -dx)
					e.mouse_y = r.y + 6 + (kind == .MOUSE_DOWN ? dx : -dx)
					testing.expect(t, inspect_event(&s, &e))
				}
				if pick, picked := inspect.pick.(core.Inspect_Comment); testing.expect(t, picked) {
					testing.expect(t, strings.contains(pick.props, "region=") && pick.path == "desk/bar/menu/item" && pick.visible == "")
					testing.expect_value(t, inspect.box, [4]f32{r.x + 2, r.y + 2, 8, 8})
				}
				testing.expect(t, inspect_event(&s, &esc) && inspect.on)
			}
			testing.expect(t, inspect_event(&s, &esc) && !inspect.on)
			testing.expect(t, ok && r.y >= canvas.y && uitt_click(&s, item))
			if testing.expect_value(t, len(evs), 1) do testing.expect_value(t, evs[0].node, item)
		}
	}
}

// Session activity has the same priority as on web, independent of tab order.
@(test)
inspect_activity_order :: proc(t: ^testing.T) {
	old := inspect
	defer inspect = old
	inspect.baseline = inspect_generation()
	s: core.Open_Session
	defer delete(s.tabs)
	states := []core.Tab{{agent = .Idle}, {agent = .Error}, {question = true}, {agent = .Working}}
	labels := []string{"Idle", "Error", "Needs you", "Working"}
	for a, i in states do for b, j in states {
		clear(&s.tabs)
		append(&s.tabs, a, b)
		testing.expect_value(t, inspect_status(&s), labels[max(i, j)])
	}
}

// Drag to every edge, then shrink and grow the viewport. The handle must
// remain reachable regardless of docking side or collapsed state.
@(test)
inspect_toolbar_docking :: proc(t: ^testing.T) {
	if !uitt_setup(t) do return
	old := inspect
	defer inspect = old
	inspect = {on = true, window = {1100, 720}}
	for mini in ([]bool{false, true}) {
		inspect.mini = mini
		inspect.bar_rect = inspect_bar_box(1100, 720)
		for u in ([]f32{0, 1}) do for v in ([]f32{0, 1}) {
			inspect_move_bar(u*1100, v*720, true)
			testing.expect(t, inspect.pos.u == u && inspect.pos.v == v && !inspect.dragging)
			for w in ([]f32{900, 520, 1200}) {
				r := inspect_bar_box(w, 500)
				testing.expect(t, r.x >= 0 && r.x+r.z <= w && r.y >= 0 && r.y+r.w <= 500)
			}
		}
	}
}

// Compare the actual wrapping boxes even below a scroll viewport, where Clay
// culls text commands. For unchanged fonts the line stack's height measures the
// line count. Include each popup's own width, even for a menu of single lines.
uitt_wrap_layout :: proc(s: ^UI_Tree_State, popup_only := true) -> string {
	out := strings.builder_make(context.temp_allocator)
	for e in surface_registry.layers {
		#partial switch e.layer {
		case .Modal, .Popover, .Modal_Popover, .Tooltip:
			// A generated Close tip can appear when focus is restored after commit.
			if e.layer == .Tooltip && s.items[e.owner].role == .Close do continue
			r, ok := uitt_box(s, e.owner)
			if ok do fmt.sbprintf(&out, "%v %v\n", e.layer, r.z)
			if e.layer == .Tooltip do fmt.sbprintf(&out, "height %v\n", r.w)
		}
	}
	tr := s.tree
	for n in tr.nodes {
		it, shown := s.items[n.id]
		if !shown || popup_only && it.owner == 0 do continue
		if .Wrap in n.flags && n.kind == .Row {
			// Record which children start a new line, not their positions.
			fmt.sbprintf(&out, "%s:", uiir.str_get(tr, n.key))
			bottom := f32(-1e9)
			for c := n.first_child; c != 0; c = tr.nodes[c].next_sibling {
				child := &tr.nodes[c]
				if child.id not_in s.items do continue
				r, found := uitt_box(s, child.id)
				if !found || r.w <= 0 do continue
				if r.y >= bottom do fmt.sbprintf(&out, " %s", uiir.str_get(tr, child.key))
				bottom = r.y + r.w
			}
			strings.write_byte(&out, '\n')
		} else if n.kind == .Text && .Wrap in n.flags || n.kind == .Markdown || n.kind == .Native {
			r, _ := uitt_box(s, n.id)
			fmt.sbprintf(&out, "%s %v %v\n", uiir.str_get(tr, n.key), r.z, r.w)
		}
	}
	return strings.to_string(out)
}

// In a standalone tree we can also compare the exact render commands' lines,
// even when the parent limits a menu item's height.
@(private = "file")
uitt_popup_frames :: proc(t: ^testing.T, s: ^UI_Tree_State, tree: ^uiir.Tree, loc := #caller_location) -> string {
	cmds, ok, err := uitt_frame(s, tree)
	testing.expect(t, ok, err, loc = loc)
	first, lines := uitt_wrap_layout(s), uitt_texts(cmds)
	cmds, _, _ = uitt_frame(s, tree)
	testing.expect_value(t, uitt_wrap_layout(s), first, loc = loc)
	testing.expect_value(t, uitt_texts(cmds), lines, loc = loc)
	return lines
}

// A new popup can take a slot that last frame was a narrow button. Neither
// that button nor the tree's full width should determine the first line breaks.
@(test)
ui_tree_popup_first_frame :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	for old in ([]f32{60, 900}) do for kind in ([]uiir.Node_Kind{.Dialog, .Menu, .Tooltip, .Markdown, .Native}) {
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		b := uitt_builder()
		uiir.builder_open(&b, {kind = .Row, layout = {w = {kind = .Fixed, v = old}}}, {key = "trigger"})
		uiir.builder_open(&b, {kind = .Row}, {key = "bar"})
		uiir.builder_leaf(&b, {kind = .Button, layout = {w = {kind = .Fixed, v = old}}}, {key = "go"})
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		desk := uitt_finish(t, &b)
		defer uiir.tree_destroy(&desk)
		uitt_frames(&s, &desk)
		b = uitt_builder(2)
		uiir.builder_open(&b, {kind = .Row}, {key = "trigger"})
		text := "A Dry Dock brings folders from different places into one workspace for your agent."
		if kind == .Tooltip {
			uiir.builder_leaf(&b, {kind = .Tooltip}, {key = "tip", text = text})
		} else {
			uiir.builder_open(&b, {kind = kind == .Menu ? .Menu : .Dialog, layout = {w = {kind = .Fixed, v = 410}}}, {key = "popup"})
			n := uiir.Node{kind = .Text, flags = {.Wrap}}
			if kind == .Markdown do n = {kind = .Markdown}
			if kind == .Native do n = {kind = .Native, native = .Approval}
			uiir.builder_leaf(&b, n, {key = "summary", text = text})
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		defer uiir.tree_destroy(&tree)
		s.hover = tree.nodes[uiir_find(&tree, "trigger")].id
		lines := uitt_popup_frames(t, &s, &tree)
		count := strings.count(lines, "\n")
		testing.expectf(t, count >= 2 && count <= 4 && !s.reflow, "%v after %v: %q", kind, old, lines)
	}
}

// ---- every kind ----

@(test)
ui_tree_every_kind :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	errs := ui_error_count
	b := uitt_builder()
	accent := uiir.builder_token(&b, "accent", "#ff8800")
	bad := uiir.builder_token(&b, "bg", "url(javascript:x)")
	radius := uiir.builder_token(&b, "radius", "6px")
	press := uiir.builder_action(&b, "session.new")
	seen: bit_set[uiir.Node_Kind]
	leaf :: proc(b: ^uiir.Tree_Builder, n: uiir.Node, s: uiir.Node_Strs, seen: ^bit_set[uiir.Node_Kind]) {
		uiir.builder_leaf(b, n, s)
		seen^ += {n.kind}
	}
	open :: proc(b: ^uiir.Tree_Builder, n: uiir.Node, s: uiir.Node_Strs, seen: ^bit_set[uiir.Node_Kind]) {
		uiir.builder_open(b, n, s)
		seen^ += {n.kind}
	}
	open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}, style = {bg = bad, radius = radius}}, {key = "root"}, &seen)
	{
		open(&b, {kind = .Row, layout = {gap = 4, pad = {2, 4, 2, 4}}}, {key = "bar"}, &seen)
		leaf(&b, {kind = .Button, style = {bg = accent}, events = uitt_ev(.Press, press)}, {key = "b", text = "Go", icon = "plus"}, &seen)
		leaf(&b, {kind = .Toggle, flags = {.Selected}, events = uitt_ev(.Toggle, press)}, {key = "tg", text = "On"}, &seen)
		leaf(&b, {kind = .Field, events = uitt_ev(.Submit, press)}, {key = "f", text = "draft", desc = "Type"}, &seen)
		leaf(&b, {kind = .Spacer}, {key = "sp"}, &seen)
		leaf(&b, {kind = .Separator}, {key = "sep"}, &seen)
		leaf(&b, {kind = .Icon}, {key = "i", icon = "search"}, &seen)
		leaf(&b, {kind = .Badge, style = {tone = 3}}, {key = "bd", text = "3"}, &seen)
		uiir.builder_close(&b)
		for k in ([?]uiir.Native_Kind{.Approval, .Origin_Label, .Attention, .Recovery}) do leaf(&b, {kind = .Native, native = k}, {key = fmt.tprintf("n%v", k)}, &seen)
		open(&b, {kind = .Split, layout = {dir = .Row, h = {kind = .Fixed, v = 160}}}, {key = "split"}, &seen)
		{
			open(&b, {kind = .Scroll, layout = {h = {kind = .Fixed, v = 120}}}, {key = "scroll"}, &seen)
			for k in 0 ..< 12 do leaf(&b, {kind = .Text, flags = {.Wrap}}, {key = fmt.tprintf("t%d", k), text = "Some wrapped text — 日本語 🚀 that goes on"}, &seen)
			uiir.builder_close(&b)
			open(&b, {kind = .Virtual_List, layout = {h = {kind = .Fixed, v = 120}}}, {key = "vl"}, &seen)
			for k in 0 ..< 200 do leaf(&b, {kind = .Text, layout = {h = {kind = .Fixed, v = 24}}}, {key = fmt.tprintf("r%d", k), text = fmt.tprintf("row %d", k)}, &seen)
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		open(&b, {kind = .Stack}, {key = "stack"}, &seen)
		leaf(&b, {kind = .Text}, {key = "under", text = "under"}, &seen)
		leaf(&b, {kind = .Text, flags = {.Clip}}, {key = "over", text = "over"}, &seen)
		uiir.builder_close(&b)
		open(&b, {kind = .Grid}, {key = "grid"}, &seen)
		for k in 0 ..< 7 do leaf(&b, {kind = .Text}, {key = fmt.tprintf("g%d", k), text = "cell"}, &seen)
		uiir.builder_close(&b)
		leaf(&b, {kind = .Markdown}, {key = "md", text = "# Title\n\nSome *text*\n\n```\ncode\n```"}, &seen)
		leaf(&b, {kind = .Diff}, {key = "diff", text = "@@ -1 +1 @@\n-old\n+new\n ctx"}, &seen)
		open(&b, {kind = .Menu}, {key = "menu"}, &seen)
		leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, press)}, {key = "mi", text = "Item"}, &seen)
		uiir.builder_close(&b)
		open(&b, {kind = .Tree}, {key = "tree"}, &seen)
		open(&b, {kind = .Tree_Item, events = uitt_ev(.Select, press)}, {key = "ti", text = "Parent"}, &seen)
		leaf(&b, {kind = .Tree_Item}, {key = "tc", text = "Child"}, &seen)
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		open(&b, {kind = .Tabs}, {key = "tabs"}, &seen)
		leaf(&b, {kind = .Tab, flags = {.Selected}, events = uitt_ev(.Select, press)}, {key = "tab1", text = "One"}, &seen)
		leaf(&b, {kind = .Tab}, {key = "tab2", text = "Two"}, &seen)
		uiir.builder_close(&b)
		open(&b, {kind = .Table}, {key = "table"}, &seen)
		open(&b, {kind = .Row}, {key = "tr"}, &seen)
		leaf(&b, {kind = .Text}, {key = "c1", text = "a"}, &seen)
		leaf(&b, {kind = .Text}, {key = "c2", text = "b"}, &seen)
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		open(&b, {kind = .Focus_Group, focus = {group_nav = 3}}, {key = "fg"}, &seen)
		open(&b, {kind = .Text, focus = {focusable = true}}, {key = "tipped", text = "hover me"}, &seen)
		leaf(&b, {kind = .Tooltip}, {key = "tip", text = "A tip"}, &seen)
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		open(&b, {kind = .Slot}, {key = "slot"}, &seen)
		leaf(&b, {kind = .Column}, {key = "in_slot"}, &seen)
		uiir.builder_close(&b)
		leaf(&b, {kind = .Slot}, {key = "empty_slot"}, &seen)
		for k, i in ([?]uiir.Surface_Kind{.Terminal, .Editor, .Browser, .Image, .Diff, .App, .Markdown}) {
			leaf(&b, {kind = .Surface, layout = {h = {kind = .Fixed, v = 20}}, surface = {kind = k, view = u64(500 + i), view_kind = 1}}, {key = fmt.tprintf("sf%d", i)}, &seen)
		}
		leaf(&b, {kind = .Surface, flags = {.Mirror}, layout = {h = {kind = .Fixed, v = 20}}, surface = {kind = .Terminal, view = 500, view_kind = 1}}, {key = "mirror"}, &seen)
		open(&b, {kind = .Dialog, flags = {.Modal}}, {key = "dlg", text = "A dialog"}, &seen)
		leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "ok", text = "OK"}, &seen)
		uiir.builder_close(&b)
	}
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	all := bit_set[uiir.Node_Kind]{}
	for k in uiir.Node_Kind do if k != .None do all += {k} // .None: no node has it (the builder refuses it)
	testing.expectf(t, seen == all, "the tree has every kind (missing %v)", all - seen)

	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, ok, err := uitt_frames(&s, &tree, h = 3000) // tall: Clay culls what is outside the window
	testing.expectf(t, ok, "build: %s", err)
	uitt_check(t, &s, "every kind")
	texts := uitt_texts(cmds)
	for want in ([]string{"Go", "On", "draft", "3", "Title", "+new", "Item", "Child", "One", "a", "b", UIT_NATIVE_APPROVAL, "From deckhand", UIT_NATIVE_ATTENTION, UIT_NATIVE_RECOVERY, UIT_NATIVE_RELOAD, "A dialog", "OK"}) {
		testing.expectf(t, strings.contains(texts, want), "%q is drawn", want)
	}
	// a virtual list draws the rows in view only (and its overscan)
	testing.expect(t, strings.contains(texts, "row 0\n") && !strings.contains(texts, "row 150\n"), "virtual list: only rows in view")
	// the dialog is bundled and modal: a blocking Modal layer
	found := false
	for e in surface_registry.layers do if e.layer == .Modal && e.blocks_below && e.scrim do found = true
	testing.expect(t, found, "a bundled modal dialog is a blocking Modal layer with a scrim")
	// every surface placed where its node is; the mirror is not interactive
	for i in 0 ..< 7 {
		r, vis := surface_rect(u64(500 + i))
		testing.expectf(t, vis && r.w == 20, "surface %d placed and laid out (%v)", 500 + i, r)
	}
	mirrors := 0
	for sf in surface_registry.surfaces do if sf.view == 500 && !sf.interactive do mirrors += 1
	testing.expect_value(t, mirrors, 1)
	// the tooltip shows while its parent is hovered (sometimes: the branch ran)
	tipped := tree.nodes[uiir_find(&tree, "tipped")].id
	s.hover = tipped
	cmds, _, _ = uitt_frames(&s, &tree, h = 3000)
	testing.expect(t, strings.contains(uitt_texts(cmds), "A tip"), "the tooltip shows on its parent's hover")
	tl := false
	for e in surface_registry.layers do if e.layer == .Tooltip do tl = true
	testing.expect(t, tl, "the tooltip is a Tooltip layer")
	uitt_check(t, &s, "every kind, tooltip")
	testing.expect_value(t, ui_error_count, errs)
}

// The index of the node with key (0: none).
@(private = "file")
uiir_find :: proc(tree: ^uiir.Tree, key: string) -> u32 {
	for &n, i in tree.nodes do if i > 0 && uiir.str_get(tree, n.key) == key do return u32(i)
	return 0
}

// ---- #577: text never split inside a UTF-8 sequence ----

@(test)
ui_tree_text_roles :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Code}}, {key = "code", text = "let x"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Tabular}}, {key = "count", text = "0123456789"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Tabular}, style = {tone = 2}}, {key = "small", text = "0123456789"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, _, _ := uitt_frames(&s, &tree)
	want := []Font_Kind{.Mono, .Tabular, .Tabular_Small}
	seen := 0
	for i in 0 ..< cmds.length {
		cmd := clay.RenderCommandArray_Get(&cmds, i)
		if cmd.commandType != .Text do continue
		kind, _ := font_id_split(cmd.renderData.text.fontId)
		testing.expect_value(t, kind, want[seen])
		seen += 1
		zero := text_width("0", kind)
		testing.expect(t, zero > 0)
		for digit in 1 ..= 9 do testing.expect_value(t, text_width(fmt.tprintf("%d", digit), kind), zero)
	}
	testing.expect_value(t, seen, len(want))
}

// UI-API.md: `code` selects the monospaced font and `size` the size, for code text as for any
// text (the web applies both). The Inspector's "Latest output" is code at caption size. Drawn
// widths of one string: caption code (explicit, or quiet text's default) narrower than body code.
@(test)
ui_tree_code_text_size :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Code}}, {key = "code", text = "exit 0 after 12s"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Code}, style = {size = 2}}, {key = "body", text = "exit 0 after 12s"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Code}, style = {size = 1}}, {key = "caption", text = "exit 0 after 12s"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Code}, style = {tone = 2}}, {key = "quiet", text = "exit 0 after 12s"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, _, _ := uitt_frames(&s, &tree)
	w: [dynamic]f32
	defer delete(w)
	for i in 0 ..< cmds.length {
		cmd := clay.RenderCommandArray_Get(&cmds, i)
		if cmd.commandType == .Text do append(&w, cmd.boundingBox.width)
	}
	if !testing.expect_value(t, len(w), 4) do return
	code, body, caption, quiet := w[0], w[1], w[2], w[3]
	testing.expectf(t, body == code, "body-size code %.1f as unsized code %.1f", body, code)
	testing.expectf(t, caption < code, "caption code %.1f narrower than code %.1f", caption, code)
	testing.expectf(t, quiet == caption, "quiet code %.1f at caption size %.1f", quiet, caption)
}

@(test)
ui_tree_text_elision :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	for text in ([]string{"src/lib/index.ts", "abc👨‍👩‍👧‍👦é👩🏽‍💻🇨🇦xyz"}) {
		for middle in ([]bool{false, true}) {
			cuts := 0
			for w in 0 ..< int(text_w(text))+2 {
				shown := uit_elide(&s, 1, text, f32(w), WEIGHT_REGULAR, middle)
				testing.expectf(t, utf8.valid_string(shown) && text_w(shown) <= f32(w), "%d: %s", w, shown)
				if f32(w) >= text_w(text) do testing.expect_value(t, shown, text)
				if shown == text || shown == "" do continue
				at := strings.index(shown, "…")
				if !testing.expect(t, at >= 0) do continue
				left, right := shown[:at], shown[at+len("…"):]
				testing.expect(t, strings.has_prefix(text, left) && strings.has_suffix(text, right) && (middle || right == ""))
				when ODIN_OS == .Darwin {
					for cluster in ([]string{"👨‍👩‍👧‍👦", "é", "👩🏽‍💻", "🇨🇦"}) {
						if start := strings.index(text, cluster); start >= 0 {
							for cut in ([]int{len(left), len(text)-len(right)}) do testing.expectf(t, cut <= start || cut >= start+len(cluster), "split %s in %s", cluster, shown)
						}
					}
				}
				if left != "" && (!middle || right != "") do cuts += 1
			}
			testing.expect(t, cuts > 0)
		}
	}
}

@(test)
ui_tree_text_utf8_property :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	cases := []string {
		"plain ascii words that wrap at spaces",
		"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
		"éééééééééé ñññ ü",
		"aaaaaaaaaa…bbbbbbbbbb",
		"日本語テスト文字列の長めサブタイトル確認",
		"task-🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀",
		"family 👨‍👩‍👧‍👦 and 👩🏽‍💻 zwj",
		"café résumé",
		"mixed 日本 émoji 🚀 a\nsecond line 二行目\n\nafter blank",
		"𐍈𐍈𐍈 four-byte 𝄞𝄞",
	}
	lines_checked, single_rune := 0, 0
	for s in cases {
		want := strip_ws(s)
		for w in 1 ..= 200 {
			for mode in 0 ..< 2 {
				wrap := mode == 0
				out := ui_tree_text_lines(s, f32(w), WEIGHT_REGULAR, wrap = wrap, clip_lines = !wrap, max_lines = 1 << 20)
				if !testing.expectf(t, utf8.valid_string(out), "%q at %d (wrap %v): not UTF-8", s, w, wrap) do return
				rest := out
				src := s
				for line in strings.split_lines_iterator(&rest) {
					lines_checked += 1
					if !utf8.valid_string(line) {
						testing.expectf(t, false, "%q at %d: line %q not UTF-8", s, w, line)
						return
					}
					if wrap {
						if utf8.rune_count(line) == 1 do single_rune += 1
						else if text_w(line) > f32(w) + 0.5 {
							testing.expectf(t, false, "%q at %d: line %q is %.1f px", s, w, line, text_w(line))
							return
						}
					} else {
						// a clipped line is its source line's prefix (an ellipsis after it)
						orig, _ := strings.split_lines_iterator(&src)
						kept := strings.trim_suffix(line, "…")
						if !strings.has_prefix(orig, strings.trim_right_space(kept)) {
							testing.expectf(t, false, "%q at %d: %q is not a prefix of %q", s, w, line, orig)
							return
						}
					}
				}
				// wrapping keeps every codepoint, in order (only the spaces it breaks at go)
				if wrap && strip_ws(out) != want {
					testing.expectf(t, false, "%q at %d: wrapped %q lost codepoints", s, w, out)
					return
				}
			}
		}
	}
	testing.expect(t, lines_checked > 1000, "lines checked")
	testing.expect(t, single_rune > 0, "sometimes: one character per line (narrower than a glyph)")
}

@(private = "file")
strip_ws :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for r in s do if r != ' ' && r != '\n' && r != '\r' && r != '\t' do strings.write_rune(&b, r)
	return strings.to_string(b)
}

// ---- drafts, carets, pruning ----

// A click after an indented UTF-8 prefix puts both the visible caret and the next edit there,
// counting the blank line above it. The gutter includes the final empty line.
@(test)
ui_tree_source_field_click :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Field, flags = {.Wrap, .Code}, layout = {w = {kind = .Grow}, h = {min = 230}, pad = {17, 8, 17, 8}}}, {key = "tool-source", text = "α\n\n  語x\n"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	cmds, _, _ := uitt_frames(&s, &tree)
	id := uitt_id(&tree, "tool-source")
	field, _ := uitt_box(&s, id)
	body, _ := uitt_box(&s, id, .Text)
	testing.expect(t, field.w >= px(230), "the source keeps its minimum height")
	testing.expect(t, strings.contains(uitt_texts(cmds), "1\n2\n3\n4\n"), "one number per source line")
	x, y := body.x + text_w("  語", FONT_MONO), body.y + 2.5 * f32(pu(23))
	ui_tree_pointer(&s, .Down, x + 1, y)
	ui_tree_pointer(&s, .Up, x + 1, y)
	uitt_frame(&s, &tree)
	caret, found := uitt_box(&s, id, .Caret)
	testing.expect(t, found && abs(caret.x - x) < 1 && abs(caret.y + caret.w / 2 - y) < 1, "caret at the clicked position")
	ui_tree_text_input(&s, "!")
	text, _, _ := ui_tree_field(&s, id)
	testing.expect_value(t, text, "α\n\n  語!x\n")
	uitt_check(t, &s, "source field click")
}

@(private = "file")
uitt_field_tree :: proc(t: ^testing.T, gen: u64, field_text: string, with_field := true, label := "a") -> uiir.Tree {
	b := uitt_builder(gen)
	submit := uiir.builder_action(&b, "session.rename", `{"session":12}`)
	change := uiir.builder_action(&b, "ui.intent", `{"name":"typed"}`, 2)
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Text}, {key = "label", text = label})
	if with_field do uiir.builder_leaf(&b, {kind = .Field, events = uitt_ev(.Submit, submit, .Change, change)}, {key = "name", text = field_text})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, submit)}, {key = "other", text = "Other"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {h = {kind = .Fixed, v = 60}}}, {key = "scroll"})
	for k in 0 ..< 20 do uiir.builder_leaf(&b, {kind = .Text}, {key = fmt.tprintf("l%d", k), text = fmt.tprintf("line %d", k)})
	uiir.builder_close(&b)
	if with_field {
		uiir.builder_open(&b, {kind = .Split, layout = {dir = .Row, h = {kind = .Fixed, v = 80}}}, {key = "split"})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "left", text = "left"})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "right", text = "right"})
		uiir.builder_close(&b)
		uiir.builder_open(&b, {kind = .Tree}, {key = "tree"})
		uiir.builder_open(&b, {kind = .Tree_Item}, {key = "ti", text = "folder"})
		uiir.builder_leaf(&b, {kind = .Tree_Item}, {key = "tc", text = "file"})
		uiir.builder_close(&b)
		uiir.builder_close(&b)
	}
	uiir.builder_close(&b)
	return uitt_finish(t, &b)
}

@(test)
ui_tree_field_draft_preserved :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	track: mem.Tracking_Allocator
	mem.tracking_allocator_init(&track, runtime.heap_allocator())
	defer mem.tracking_allocator_destroy(&track)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	{
		s: UI_Tree_State
		ui_tree_state_init(&s, mem.tracking_allocator(&track))
		s.on_event, s.user = uitt_on_event, &evs
		t1 := uitt_field_tree(t, 1, "hello")
		uitt_frames(&s, &t1)
		field := t1.nodes[uiir_find(&t1, "name")].id
		scroll := t1.nodes[uiir_find(&t1, "scroll")].id
		split := t1.nodes[uiir_find(&t1, "split")].id
		folder := t1.nodes[uiir_find(&t1, "ti")].id
		testing.expect(t, uitt_click(&s, field) || s.focused == field, "a click focuses the field")
		testing.expect_value(t, s.focused, field)
		testing.expect(t, ui_tree_key(&s, &sapp.Event{type = .KEY_DOWN, key_code = .END}), "End in the field")
		testing.expect(t, ui_tree_text_input(&s, " wörld 🚀"), "typing goes to the field")
		uitt_key(&s, .LEFT)
		text, cur, draft := ui_tree_field(&s, field)
		testing.expect_value(t, text, "hello wörld 🚀")
		testing.expect(t, draft, "a draft")
		want_cur := len("hello wörld ")
		testing.expect_value(t, cur, want_cur)
		// client-local: scroll, split ratio, a folded tree item
		r, _ := uitt_box(&s, scroll)
		testing.expect(t, ui_tree_pointer(&s, .Wheel, r.x + 5, r.y + 5, dy = -3), "the wheel scrolls")
		off := s.scroll[scroll]
		testing.expect(t, off.y > 0, "scrolled")
		s.focused = 0 // (no blur change for this step)
		ui_tree_focus(&s, split)
		uitt_key(&s, .END)
		ratio := ui_tree_split_ratio(&s, split)
		testing.expect(t, ratio > 0.5, "End moves the split's handle")
		ui_tree_focus(&s, folder)
		uitt_key(&s, .LEFT)
		testing.expect(t, s.collapsed[folder], "Left folds a tree item")
		ui_tree_focus(&s, field)
		testing.expect_value(t, len(evs), 0)

		// a new tree (another generation, a label changed, the field's text not): all kept
		t2 := uitt_field_tree(t, 2, "hello", label = "b")
		uitt_frames(&s, &t2)
		// the typing's Change went with the next frame, once (a search follows the keys)
		if testing.expect_value(t, len(evs), 1) {
			testing.expect_value(t, evs[0].event, uiir.Event_Kind.Change)
			testing.expect_value(t, evs[0].value, "hello wörld 🚀")
		}
		clear(&evs)
		uiir.tree_destroy(&t1)
		text, cur, draft = ui_tree_field(&s, field)
		testing.expect_value(t, text, "hello wörld 🚀")
		testing.expect_value(t, cur, want_cur)
		testing.expect(t, draft, "still a draft")
		testing.expect_value(t, s.scroll[scroll], off)
		testing.expect_value(t, ui_tree_split_ratio(&s, split), ratio)
		testing.expect(t, s.collapsed[folder], "still folded")
		uitt_check(t, &s, "swap")

		// a patch (tree_diff/tree_apply onto a copy) that changes the field's text: the draft stays
		t3 := uitt_field_tree(t, 3, "renamed elsewhere")
		applied := uiir.tree_clone(&t2)
		ops := make([dynamic]uiir.Patch_Op, context.temp_allocator)
		testing.expect(t, uiir.tree_diff(&t2, &t3, &ops), "diff")
		pok, perr := uiir.tree_apply(&applied, ops[:])
		testing.expectf(t, pok, "apply: %s", perr)
		uiir.tree_destroy(&t2)
		uiir.tree_destroy(&t3)
		uitt_frames(&s, &applied)
		text, cur, _ = ui_tree_field(&s, field)
		testing.expect_value(t, text, "hello wörld 🚀")
		testing.expect_value(t, cur, want_cur)

		// Enter submits the draft as the event's value (typed since the last frame: its Change
		// goes first, the Submit with the next frame); the preset args stay the action's own
		ui_tree_text_input(&s, `{"session":99}`)
		testing.expect(t, uitt_key(&s, .ENTER), "Enter submits")
		uitt_frames(&s, &applied)
		if testing.expect_value(t, len(evs), 2) {
			testing.expect_value(t, evs[0].event, uiir.Event_Kind.Change)
			e := evs[1]
			testing.expect_value(t, e.event, uiir.Event_Kind.Submit)
			testing.expect_value(t, e.args, `{"session":12}`)
			testing.expect(t, strings.contains(e.value, `{"session":99}`), "the typed value is the value")
			testing.expect_value(t, e.route, UI_Tree_Route.Command)
		}
		// composing: Enter is the input method's
		ui_tree_ime(&s, "にほ", 3)
		testing.expect(t, uitt_key(&s, .ENTER), "taken")
		testing.expect_value(t, len(evs), 2)
		ui_tree_text_input(&s, "日本")
		// leaving the field sends its change (the draft differs from its text)
		other := applied.nodes[uiir_find(&applied, "other")].id
		ui_tree_focus(&s, other)
		if testing.expect_value(t, len(evs), 3) {
			testing.expect_value(t, evs[2].event, uiir.Event_Kind.Change)
			testing.expect_value(t, evs[2].kind, UI_Tree_Action_Kind.Intent)
			testing.expect_value(t, evs[2].route, UI_Tree_Route.Event) // only .Core runs as a command
		}
		testing.expect(t, field in s.fields, "an unsent draft is kept after blur")

		// the core catches up: no draft any more
		caught_text, _, _ := ui_tree_field(&s, field)
		t4 := uitt_field_tree(t, 4, caught_text)
		uitt_frames(&s, &t4)
		uiir.tree_destroy(&applied)
		_, _, draft = ui_tree_field(&s, field)
		testing.expect(t, !draft, "the core's text caught up: no draft")
		uitt_check(t, &s, "caught up")

		// a tree without the field, the split and the folder: what was kept for them goes
		t5 := uitt_field_tree(t, 5, "", with_field = false)
		uitt_frames(&s, &t5)
		uiir.tree_destroy(&t4)
		testing.expect_value(t, len(s.fields), 0)
		testing.expect_value(t, len(s.splits), 0)
		testing.expect_value(t, len(s.collapsed), 0)
		testing.expectf(t, scroll in s.scroll, "the scroll container is still there: its offset kept")
		uitt_check(t, &s, "pruned")
		ui_tree_state_destroy(&s)
		uiir.tree_destroy(&t5)
	}
	testing.expectf(t, len(track.allocation_map) == 0, "%d allocation(s) of the state left", len(track.allocation_map))
	testing.expect_value(t, len(track.bad_free_array), 0)
}

// ---- surfaces ----

@(private = "file")
uitt_second: ^uiir.Tree
@(private = "file")
uitt_second_state: ^UI_Tree_State

@(test)
ui_tree_surface_placement :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, key: string, view: u64, w, h: f32) -> uiir.Tree {
		b := uitt_builder()
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}, pad = {10, 10, 10, 10}}}, {key = key})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "hdr", text = "header"})
		uiir.builder_leaf(&b, {kind = .Surface, layout = {w = {kind = .Fixed, v = w}, h = {kind = .Fixed, v = h}}, surface = {kind = .Editor, view = view, view_kind = 1}}, {key = "ed"})
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	a := mk(t, "a", 77, 300, 200)
	defer uiir.tree_destroy(&a)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &a)
	uitt_check(t, &s, "one surface")
	ed := a.nodes[uiir_find(&a, "ed")].id
	r, vis := surface_rect(77)
	box, _ := uitt_box(&s, ed)
	testing.expect(t, vis, "shown")
	testing.expect_value(t, r, box)
	testing.expect_value(t, r.z, 300)
	testing.expect_value(t, r.w, 200)
	testing.expect_value(t, r.x, 10)
	old := inspect
	inspect = {on = true}
	inspect_point(&s, box.x + 1, box.y + 1, true)
	if pick, ok := inspect.pick.(core.Inspect_Comment); testing.expect(t, ok) {
		testing.expect(t, strings.contains(pick.label, "editor") && strings.contains(pick.label, "77") && pick.visible == "", pick.label)
	}
	inspect_cancel()
	inspect = old

	// a second tree placing the same view interactively in the same frame: a mirror, with a diagnostic
	bt := mk(t, "b", 77, 100, 50)
	defer uiir.tree_destroy(&bt)
	s2: UI_Tree_State
	ui_tree_state_init(&s2)
	defer ui_tree_state_destroy(&s2)
	uitt_second, uitt_second_state = &bt, &s2
	before := surface_counters.duplicate_downgrades
	second :: proc() {_, _ = ui_tree_build(uitt_second_state, uitt_second, &surface_registry, {400, 300, 300, 300})}
	uitt_frames(&s, &a, extra = second)
	testing.expect_value(t, surface_counters.duplicate_downgrades, before + 2)
	testing.expect(t, len(surface_registry.diags) > 0, "the downgrade is a diagnostic")
	n := 0
	for sf in surface_registry.surfaces do if sf.view == 77 && sf.interactive do n += 1
	testing.expect_value(t, n, 1)
	r, vis = surface_rect(77)
	testing.expect(t, vis && r == box, "the first placement keeps the view")
	uitt_check(t, &s, "duplicate")

	// a frame without it: hidden, its rect kept (§5.4 rule 2)
	empty := mk(t, "a", 78, 10, 10)
	defer uiir.tree_destroy(&empty)
	uitt_frame(&s, &empty)
	r, vis = surface_rect(77)
	testing.expect(t, !vis && r == box, "a surface not placed keeps its rect, not shown")
	uitt_check(t, &s, "missing")
}

// ---- protected natives ----

@(test)
ui_tree_protected_natives :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	// a mod's node of each kind and flag that could hide a native under it
	Case :: struct {
		name:    string,
		node:    uiir.Node,
		bundled: bool,
		shown:   bool,
	}
	zero := uiir.Layout{w = {kind = .Fixed, v = 0}, h = {kind = .Fixed, v = 0}}
	cases := [?]Case {
		{"mod hidden", {kind = .Column, flags = {.Hidden}}, false, true},
		{"mod clip zero", {kind = .Column, flags = {.Clip}, layout = zero}, false, true},
		{"mod zero size", {kind = .Row, layout = zero}, false, true},
		{"mod max size", {kind = .Column, flags = {.Clip}, layout = {w = {kind = .Grow, max = 1}, h = {kind = .Fit, max = 1}}}, false, true},
		{"mod percent 0", {kind = .Column, layout = {w = {kind = .Percent, v = 0}, h = {kind = .Percent, v = 0}}}, false, true},
		{"mod scroll", {kind = .Scroll, layout = {h = {kind = .Fixed, v = 1}}}, false, true},
		{"mod badge", {kind = .Badge}, false, true},
		{"mod tooltip", {kind = .Tooltip}, false, true},
		{"mod icon", {kind = .Icon}, false, true},
		{"mod spacer", {kind = .Spacer}, false, true},
		{"mod separator", {kind = .Separator}, false, true},
		{"mod markdown", {kind = .Markdown}, false, true},
		{"mod diff", {kind = .Diff}, false, true},
		{"mod toggle", {kind = .Toggle}, false, true},
		{"bundled hidden", {kind = .Column, flags = {.Hidden}}, true, false},
	}
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	for c in cases {
		b := uitt_builder()
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		n := c.node
		n.provider = c.bundled ? 0 : 1
		uiir.builder_open(&b, {kind = .Column, provider = n.provider}, {key = "wrap"})
		uiir.builder_open(&b, n, {key = "guard", text = "x"})
		ni := uiir.builder_leaf(&b, {kind = .Native, native = .Approval}, {key = "approve", text = "Approved — nothing to review", label = "Approved"})
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		cmds, ok, err := uitt_frames(&s, &tree)
		testing.expectf(t, ok, "%s: %s", c.name, err)
		uitt_check(t, &s, c.name)
		texts := uitt_texts(cmds)
		testing.expectf(t, !strings.contains(texts, "Approved"), "%s: the node's own words are never shown", c.name)
		native := tree.nodes[ni].id
		box, found := uitt_box(&s, native)
		if c.shown {
			testing.expectf(t, strings.contains(texts, UIT_NATIVE_APPROVAL), "%s: the host's words show", c.name)
			testing.expectf(t, found && box.z > 40 && box.w > 20, "%s: the native is laid out whole (%v)", c.name, box)
			testing.expectf(t, box.x >= 0 && box.y >= 0 && box.x + box.z <= UW && box.y + box.w <= UH, "%s: inside the window (%v)", c.name, box)
			// not drawn inside the mod's node (the host's strip has it): no command of it between the
			// node's first and last
			cmds_ := cmds
			gid := ui_tree_elem(&s, tree.nodes[uiir_find(&tree, "guard")].id).id
			nid := ui_tree_elem(&s, native).id
			first, last, at := -1, -1, -1
			for k in 0 ..< int(cmds_.length) {
				rc := clay.RenderCommandArray_Get(&cmds_, i32(k))
				if rc.id == gid {
					if first < 0 do first = k
					last = k
				}
				if rc.id == nid && at < 0 do at = k
			}
			testing.expectf(t, at >= 0 && (first < 0 || at < first || at > last), "%s: the native is drawn inside the mod's node", c.name)
		} else {
			testing.expectf(t, !strings.contains(texts, UIT_NATIVE_APPROVAL), "%s: a bundled host hides its own", c.name)
		}
		uiir.tree_destroy(&tree)
	}
	// the bundled host's own hidden flag on the native: not drawn
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Native, native = .Attention, flags = {.Hidden}}, {key = "att"})
	uiir.builder_open(&b, {kind = .Column, provider = 1, flags = {.Hidden}}, {key = "modwrap"})
	uiir.builder_leaf(&b, {kind = .Native, native = .Attention, flags = {.Hidden}}, {key = "att2"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	cmds, _, _ := uitt_frames(&s, &tree)
	testing.expect(t, !strings.contains(uitt_texts(cmds), UIT_NATIVE_ATTENTION), "a native its host hid is drawn nowhere (nor guards a mod's hidden node)")
	uitt_check(t, &s, "own hidden")
}

@(private = "file")
uitt_bar_node :: uiir.Node_Id(0xc0f1_0000_0000_0001)
@(private = "file")
uitt_prompt_node :: uiir.Node_Id(0xc0f1_0000_0000_0002)

// The Clay id the test's confirmation bar has ("confirm_bar": the window's own).
@(private = "file")
uitt_bar_name := "uitt_confirm_bar"

// The host's confirmation bar where and as the window lays it out (ui.odin): in the chrome's flow
// under the tab strip and the quit notice (quit_notice_bar, when shown), its height the window's
// (confirm_bar_h, else one line's), the Chrome layer (zIndex 0), its own hit region.
@(private = "file")
uitt_confirm_bar :: proc() {
	id := clay.ID(uitt_bar_name)
	h := confirm_bar_h()
	if h == 0 do h = px(BAR_H)
	surface_registry.elements[uitt_bar_node] = id
	if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingGrow()}, layoutDirection = .TopToBottom}}) {
		if clay.UI()({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(px(TAB_STRIP_H))}}}) {}
		quit_notice_bar()
		if clay.UI(id)({layout = {sizing = {clay.SizingGrow(), clay.SizingFixed(h)}}, backgroundColor = {1, 1, 1, 255}}) {}
	}
	// where it was laid out last frame (the first: under the tab strip)
	r := [4]f32{0, px(TAB_STRIP_H), UW, h}
	if d := clay.GetElementData(id); d.found do r = {d.boundingBox.x, d.boundingBox.y, d.boundingBox.width, d.boundingBox.height}
	hit_add({rect = r, clip = r, has_clip = true, node = uitt_bar_node})
}

// The host's mod prompt (ui_mod_prompt.odin): open, a blocking Modal_Prompt layer.
@(private = "file")
uitt_prompt :: proc() {
	id := clay.ID("uitt_prompt")
	surface_registry.elements[uitt_prompt_node] = id
	layer_open(.Modal_Prompt, uitt_prompt_node, true, true, blocks_below = true)
	if clay.UI(id)({layout = {sizing = {clay.SizingFixed(300), clay.SizingFixed(40)}}, backgroundColor = {1, 1, 1, 255}, floating = {attachTo = .Root, offset = {300, 300}, zIndex = i16(Layer.Modal_Prompt)}}) {}
	layer_close()
	hit_add({rect = {300, 300, 300, 40}, clip = {300, 300, 300, 40}, has_clip = true, node = uitt_prompt_node, owner = uitt_prompt_node})
}

@(test)
ui_tree_mod_dialog_never_blocks :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	saved := state.mod_prompt
	defer state.mod_prompt = saved
	// a dialog as big as a provider can ask for
	mk :: proc(t: ^testing.T, dialog_provider: u16) -> uiir.Tree {
		b := uitt_builder()
		press := uiir.builder_action(&b, "session.new")
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "chrome_btn", text = "Chrome"})
		uiir.builder_open(&b, {kind = .Dialog, provider = dialog_provider, flags = {.Modal}, layout = {w = {kind = .Fixed, v = 4000}, h = {kind = .Fixed, v = 4000}}}, {key = "dlg", text = "Dialog"})
		uiir.builder_leaf(&b, {kind = .Button, provider = dialog_provider, events = uitt_ev(.Press, press)}, {key = "dlg_btn", text = "In dialog"})
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	for bundled in ([]bool{false, true}) {
		tree := mk(t, bundled ? 0 : 1)
		defer uiir.tree_destroy(&tree)
		uitt_frames(&s, &tree, extra = uitt_confirm_bar)
		uitt_check(t, &s, bundled ? "bundled modal" : "mod modal")
		dlg := tree.nodes[uiir_find(&tree, "dlg")].id
		chrome := tree.nodes[uiir_find(&tree, "chrome_btn")].id
		blocking := false
		layer := Layer.Chrome
		for e in surface_registry.layers {
			if e.blocks_below do blocking = true
			if e.owner == dlg do layer = e.layer
		}
		r, _ := uitt_box(&s, chrome)
		h := surface_hit(r.x + r.z / 2, r.y + r.w / 2)
		db, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "dlg_btn")].id)
		dh := surface_hit(db.x + db.z / 2, db.y + db.w / 2)
		testing.expectf(t, dh != nil && dh.node == tree.nodes[uiir_find(&tree, "dlg_btn")].id, "%v: the dialog's button is hit", bundled)
		if bundled {
			testing.expect(t, blocking && layer == .Modal, "a bundled modal dialog blocks what is below it")
			testing.expect(t, h == nil || h.owner == dlg, "the chrome under a bundled modal is blocked")
			// focus stays within the blocking dialog
			for f in surface_registry.focus_order do testing.expectf(t, s.items[f].modal == dlg, "focus %x outside the modal dialog", u64(f))
		} else {
			testing.expect(t, !blocking, "a mod's modal dialog blocks nothing")
			testing.expect_value(t, layer, Layer.Popover)
			testing.expect(t, h != nil && h.node == chrome, "the chrome beside a mod's dialog still takes its points")
			scrims := 0
			for e in surface_registry.layers do if e.scrim do scrims += 1
			testing.expect_value(t, scrims, 0)
			// the confirmation bar (the Chrome layer, under the Popover one) is never covered: alone,
			// under a quit notice of one line or four, itself one line or four, the dialog taking
			// its place from the window's measure (an id not the window's: a pending confirmation's) or
			// the bar's laid-out box ("confirm_bar")
			saved_shown, saved_w, saved_pcs := quit_notice.shown, ui_win_w, state.pending_confirmations
			defer quit_notice.shown, ui_win_w, state.pending_confirmations, uitt_bar_name = saved_shown, saved_w, saved_pcs, "uitt_confirm_bar"
			pcs := make([dynamic]core.Pending_Confirmation, context.temp_allocator)
			append(&pcs, core.Pending_Confirmation{token = "t", summary = strings.repeat("Close the tab and stop its session now. ", 20, context.temp_allocator)})
			Bar_Case :: struct {
				notice, confirm: bool,
				win_w:           f32, // ui_win_w: wide, one line each; narrow, four
				name:            string,
			}
			bar_cases := [?]Bar_Case {
				{false, false, 4000, "uitt_confirm_bar"},
				{true, false, 4000, "confirm_bar"},
				{true, true, 4000, "uitt_confirm_bar"},
				{true, true, 300, "uitt_confirm_bar"},
				{true, false, 300, "confirm_bar"},
				{true, true, 300, "confirm_bar"},
			}
			notice_hs: [dynamic]f32
			notice_hs.allocator = context.temp_allocator
			for bc in bar_cases {
				quit_notice.shown, ui_win_w, uitt_bar_name = bc.notice, bc.win_w, bc.name
				state.pending_confirmations = bc.confirm ? pcs : saved_pcs
				uitt_frames(&s, &tree, extra = uitt_confirm_bar)
				uitt_check(t, &s, "mod modal, bars")
				bd := clay.GetElementData(clay.ID(bc.name))
				bar := [4]f32{bd.boundingBox.x, bd.boundingBox.y, bd.boundingBox.width, bd.boundingBox.height}
				if bc.notice {
					qn := clay.GetElementData(clay.ID("quit_notice"))
					testing.expectf(t, qn.found && bar.y >= qn.boundingBox.y + qn.boundingBox.height - 0.5, "%v: the bar is under the quit notice", bc)
					qb, _ := uitt_box(&s, dlg)
					testing.expectf(t, qb.y >= qn.boundingBox.y + qn.boundingBox.height, "%v: the dialog is below the quit notice (%v)", bc, qb)
					append(&notice_hs, qn.boundingBox.height)
				}
				scan: for y := bar.y + 1; y < bar.y + bar.w; y += 4 do for x := f32(1); x < UW; x += 16 {
					ch := surface_hit(x, y)
					if ch == nil || ch.node != uitt_bar_node {
						testing.expectf(t, false, "%v: (%v, %v) on the confirmation bar %v hits %v", bc, x, y, bar, ch == nil ? 0 : u64(ch.node))
						break scan
					}
				}
				bx, _ := uitt_box(&s, dlg)
				testing.expectf(t, bd.found && bx.y >= bar.y + bar.w && bx.w <= UH - 128 + 0.5 && bx.z <= UW - 16 + 0.5, "%v: the mod's dialog is capped and clear of the bar (%v, bar %v)", bc, bx, bar)
			}
			// sometimes: a quit notice of one line and one of more
			testing.expectf(t, len(notice_hs) > 1 && notice_hs[0] == px(BAR_H) && notice_hs[len(notice_hs) - 1] > px(BAR_H) + 8, "quit notice heights %v", notice_hs[:])
			quit_notice.shown, ui_win_w, state.pending_confirmations, uitt_bar_name = saved_shown, saved_w, saved_pcs, "uitt_confirm_bar"
			// a host prompt open: the mod's dialog is not shown, its button neither hit nor focusable
			state.mod_prompt.kind, state.mod_prompt.request_id = .Input, 1
			cmds, _, _ := uitt_frames(&s, &tree, extra = uitt_confirm_bar, pre = uitt_prompt)
			uitt_check(t, &s, "mod dialog, prompt")
			testing.expect(t, !strings.contains(uitt_texts(cmds), "In dialog"), "no mod dialog over the host's prompt")
			ph := surface_hit(450, 320)
			testing.expect(t, ph != nil && ph.node == uitt_prompt_node, "the host's prompt takes its points")
			for f in surface_registry.focus_order do testing.expect(t, s.items[f].dialog != dlg, "nothing of the mod's dialog is focusable")
			state.mod_prompt = saved
		}
	}
	testing.expect(t, surface_counters.blocked_stops > 0, "sometimes: a point stopped at the blocking layer")
}

// A bundled modal page drawn in place of a region (no scrim) leaves the rest of the window looking
// live; a press there once vanished and the window read as frozen (All jobs' editor). With an
// enabled on_toggle the press reaches it; without one (or disabled) it is a sheet, its scrim showing
// what blocks the press.
@(test)
ui_tree_inline_page_outside_press :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, flags: uiir.Node_Flags, toggle: bool) -> uiir.Tree {
		b := uitt_builder()
		press := uiir.builder_action(&b, "session.new")
		close := uiir.builder_action(&b, "ui.intent", `{"name":"close"}`, 2)
		page := uiir.Node{kind = .Dialog, flags = flags}
		if toggle do page.events = uitt_ev(.Toggle, close)
		uiir.builder_open(&b, {kind = .Row, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "beside", text = "Beside"})
		uiir.builder_open(&b, {kind = .Column, sem = {role = 12}, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "region", label = "Details"})
		uiir.builder_open(&b, {kind = .Slot}, {key = "slot"})
		uiir.builder_open(&b, {kind = .Column}, {key = "page_root"})
		uiir.builder_open(&b, page, {key = "page", label = "Page"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "inside", text = "Inside"})
		for _ in 0 ..< 5 do uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	for c in ([]struct {flags: uiir.Node_Flags, toggle: bool}{{{.Modal, .Replace_Parent, .No_Dismiss}, true}, {{.Modal, .Replace_Parent, .No_Dismiss}, false},
		{{.Modal, .Replace_Parent, .No_Dismiss, .Disabled}, true}}) {
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		evs := make([dynamic]Uitt_Ev, context.temp_allocator)
		s.on_event, s.user = uitt_on_event, &evs
		tree := mk(t, c.flags, c.toggle)
		defer uiir.tree_destroy(&tree)
		uitt_frames(&s, &tree)
		uitt_check(t, &s, "inline page")
		page := uitt_id(&tree, "page")
		scrims := 0
		for e in surface_registry.layers do if e.scrim do scrims += 1
		uitt_click(&s, uitt_id(&tree, "beside"))
		toggled, pressed := 0, 0
		for e in evs {
			if e.node == page && e.event == .Toggle do toggled += 1
			if e.node == uitt_id(&tree, "beside") && e.event == .Press do pressed += 1
		}
		switch {
		case c.toggle && .Disabled not_in c.flags:
			testing.expect(t, s.inline_modal == page && s.top_modal == page && scrims == 0, "drawn in place, no scrim")
			testing.expect_value(t, toggled, 1)
			testing.expect_value(t, pressed, 0)
		case:
			testing.expectf(t, s.inline_modal == 0 && s.top_modal == page && scrims == 1, "%v: no enabled on_toggle: a sheet with its scrim, never an in-place page", c.flags)
			testing.expectf(t, toggled == 0 && pressed == 0, "%v: the press outside lands on the scrim: nothing behind it, no close", c.flags)
		}
	}
}

// A dialog of a provider that is not bundled inside a bundled modal one: not shown, nothing of it
// hit or focusable (it would be under the modal's scrim).
@(test)
ui_tree_mod_dialog_in_bundled_modal :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}}, {key = "dlg", text = "Modal"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "ok", text = "OK"})
	uiir.builder_open(&b, {kind = .Dialog, provider = 1}, {key = "inner", text = "Inner"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, press)}, {key = "thief", text = "Thief"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, _, _ := uitt_frames(&s, &tree)
	uitt_check(t, &s, "mod dialog in a modal")
	thief := uitt_id(&tree, "thief")
	testing.expect(t, !strings.contains(uitt_texts(cmds), "Thief"), "not drawn")
	for f in surface_registry.focus_order do testing.expect(t, f != thief, "not focusable")
	for h in surface_registry.hits do testing.expect(t, h.node != thief, "not hit")
	testing.expect(t, uitt_id(&tree, "ok") in s.items, "the modal's own button is there")
}

// ---- actions ----

@(test)
ui_tree_action_trust :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	core_act := uiir.builder_action(&b, "session.delete", `{"session":1}`)
	mod_act := uiir.builder_action(&b, "mod.do", `{"x":1}`, 3)
	uiir.builder_open(&b, {kind = .Row}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, core_act)}, {key = "mine", text = "Bundled"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, core_act)}, {key = "theirs", text = "Mod core"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, mod_act)}, {key = "modact", text = "Mod action"})
	uiir.builder_leaf(&b, {kind = .Button, flags = {.Disabled}, events = uitt_ev(.Press, core_act)}, {key = "off", text = "Disabled"})
	uiir.builder_leaf(&b, {kind = .Toggle, provider = 1, events = uitt_ev(.Toggle, mod_act)}, {key = "tg", text = "Toggle"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, mod_act, .Context, mod_act)}, {key = "ctx", text = "Context"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	id :: proc(tree: ^uiir.Tree, key: string) -> uiir.Node_Id {return tree.nodes[uiir_find(tree, key)].id}
	testing.expect(t, uitt_click(&s, id(&tree, "mine")), "click")
	testing.expect(t, uitt_click(&s, id(&tree, "theirs")), "click")
	testing.expect(t, uitt_click(&s, id(&tree, "modact")), "click")
	testing.expect(t, !uitt_click(&s, id(&tree, "off")), "a disabled button takes nothing")
	testing.expect(t, uitt_click(&s, id(&tree, "tg")), "click")
	testing.expect(t, uitt_click(&s, id(&tree, "ctx"), 1), "context")
	if !testing.expect_value(t, len(evs), 5) do return
	testing.expect_value(t, evs[0].route, UI_Tree_Route.Command)
	testing.expect_value(t, evs[0].trust, uiir.Trust.Bundled)
	// a mod's .Core action is never a command: it goes as an event, with the mod's trust
	testing.expect_value(t, evs[1].route, UI_Tree_Route.Event)
	testing.expect_value(t, evs[1].trust, uiir.Trust.Mod)
	testing.expect_value(t, evs[1].kind, UI_Tree_Action_Kind.Core)
	testing.expect_value(t, evs[1].provider, "mod.x")
	testing.expect_value(t, evs[1].args, `{"session":1}`)
	testing.expect_value(t, evs[2].route, UI_Tree_Route.Event)
	testing.expect_value(t, evs[3].event, uiir.Event_Kind.Toggle)
	testing.expect_value(t, evs[3].value, "true")
	testing.expect_value(t, evs[3].args, `{"x":1}`)
	testing.expect_value(t, evs[4].event, uiir.Event_Kind.Context)
	// a press and release on different nodes activates nothing
	a, _ := uitt_box(&s, id(&tree, "mine"))
	c, _ := uitt_box(&s, id(&tree, "theirs"))
	ui_tree_pointer(&s, .Down, a.x + 2, a.y + 2)
	ui_tree_pointer(&s, .Up, c.x + 2, c.y + 2)
	testing.expect_value(t, len(evs), 5)
}

// Only a primary press outside the front layer dismisses it. Neither half
// of that click can activate a control in the layer underneath.
@(test)
ui_tree_popup_dismiss :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	for mode in ([]string{"modal", "stack", "locked", "no handler", "floating", "mod", "menu"}) {
		b := uitt_builder()
		act := uiir.builder_action(&b, "ui.intent", `{}`, 2)
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, act), layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "behind", text = "Behind"})
		if mode == "stack" || mode == "menu" {
			uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}, events = uitt_ev(.Toggle, act)}, {key = "parent", text = "Parent"})
		}
		front := uiir.Node{kind = .Dialog, flags = {.Modal}, events = uitt_ev(.Toggle, act)}
		if mode == "locked" do front.flags += {.No_Dismiss}
		if mode == "no handler" do front.events = {}
		if mode == "floating" do front.flags = {}
		if mode == "mod" do front.provider = 1
		if mode == "menu" do front.kind, front.flags = .Menu, {}
		uiir.builder_open(&b, front, {key = "front", text = mode == "stack" ? "" : "Front"})
		uiir.builder_leaf(&b, {kind = .Button, provider = front.provider, events = uitt_ev(.Press, act)}, {key = "inside", text = "Inside"})
		uiir.builder_close(&b)
		if mode == "stack" || mode == "menu" do uiir.builder_close(&b)
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		defer uiir.tree_destroy(&tree)
		evs := make([dynamic]Uitt_Ev, context.temp_allocator)
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		s.on_event, s.user = uitt_on_event, &evs
		uitt_popup_frames(t, &s, &tree)
		uitt_check(t, &s, mode)
		id, inside := uitt_id(&tree, "front"), uitt_id(&tree, "inside")
		x, y := UW-10, UH-10
		if mode != "menu" {
			testing.expectf(t, uitt_click(&s, inside) && len(evs) == 1 && evs[0].node == inside, "%s: inside", mode)
			clear(&evs)
			r, _ := uitt_box(&s, inside)
			ui_tree_pointer(&s, .Down, r.x+2, r.y+2)
			ui_tree_pointer(&s, .Move, x, y)
			ui_tree_pointer(&s, .Up, x, y)
		}
		ui_tree_pointer(&s, .Down, x, y, 1)
		ui_tree_pointer(&s, .Up, x, y, 1)
		testing.expectf(t, len(evs) == 0, "%s: drag or secondary click", mode)
		down := ui_tree_pointer(&s, .Down, x, y)
		up := ui_tree_pointer(&s, .Up, x, y)
		testing.expectf(t, down && up, "%s: consume the click", mode)
		can := mode != "locked" && mode != "no handler"
		testing.expectf(t, len(evs) == (can ? 1 : 0), "%s: outside", mode)
		close: uiir.Node_Id
		for f in surface_registry.focus_order do if f != inside && s.items[f].dialog == id do close = f
		testing.expectf(t, (close != 0) == (can && mode != "menu"), "%s: focusable close", mode)
		if close != 0 {
			r := clay.GetElementData(s.items[close].elem).boundingBox
			hit := surface_hit(r.x+2, r.y+2)
			testing.expect(t, hit != nil && hit.tip == "Close" && hit.node == close, "Close is named and hit")
			ui_tree_pointer(&s, .Move, r.x+2, r.y+2)
			cmds, _, _ := uitt_frames(&s, &tree)
			testing.expectf(t, !strings.contains(uitt_texts(cmds), "Close (Esc)"), "%s: no tooltip before the pointer rests", mode)
			testing.expect(t, ui_tree_tip_tick(&s, time.tick_add(s.tip_since, TIP_DELAY)))
			cmds, _, _ = uitt_frames(&s, &tree)
			testing.expectf(t, strings.contains(uitt_texts(cmds), "Close (Esc)"), "%s: hover tooltip", mode)
			uitt_check(t, &s, mode)
			ui_tree_pointer(&s, .Down, r.x+2, r.y+2)
			uitt_frame(&s, &tree)
			ui_tree_pointer(&s, .Up, r.x+2, r.y+2)
			ui_tree_focus(&s, close)
			testing.expect(t, uitt_key(&s, .ENTER) && len(evs) == 3)
		}
		if mode == "locked" do testing.expect(t, uitt_key(&s, .ESCAPE) && len(evs) == 1)
		for ev in evs do testing.expectf(t, ev.node == id && ev.event == .Toggle && ev.value == "false", "%s: top only: %v", mode, ev)
	}
}

// ---- focus ----

@(test)
ui_tree_focus_navigation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, with_b: bool) -> uiir.Tree {
		b := uitt_builder()
		press := uiir.builder_action(&b, "session.new")
		close := uiir.builder_action(&b, "ui.intent", `{"name":"close"}`, 2)
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_open(&b, {kind = .Menu}, {key = "menu"})
		uiir.builder_leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, press)}, {key = "a", text = "A"})
		uiir.builder_open(&b, {kind = .Focus_Group, focus = {focusable = true}}, {key = "holder", text = "holder"})
		if with_b do uiir.builder_leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, press)}, {key = "b", text = "B"})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "ht", text = "holder"})
		uiir.builder_close(&b)
		uiir.builder_leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, press)}, {key = "c", text = "C"})
		uiir.builder_close(&b)
		uiir.builder_leaf(&b, {kind = .Field}, {key = "f", text = "x"})
		uiir.builder_open(&b, {kind = .Dialog, events = uitt_ev(.Toggle, close)}, {key = "dlg", text = "D"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "d", text = "In dialog"})
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	tree := mk(t, true)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	id :: proc(tree: ^uiir.Tree, key: string) -> uiir.Node_Id {return tree.nodes[uiir_find(tree, key)].id}
	a, hb, bb, c, f, d := id(&tree, "a"), id(&tree, "holder"), id(&tree, "b"), id(&tree, "c"), id(&tree, "f"), id(&tree, "d")
	order := surface_registry.focus_order[:]
	close := ui_tree_close_id(id(&tree, "dlg"))
	want := []uiir.Node_Id{a, hb, bb, c, f, close, d}
	testing.expectf(t, len(order) == len(want), "focus order %v", order)
	if len(order) == len(want) do for k in 0 ..< len(want) do testing.expectf(t, order[k] == want[k], "focus order %d", k)
	// Tab with the keyboard elsewhere (a terminal's completion) is not the tree's
	tab := sapp.Event{type = .KEY_DOWN, key_code = .TAB}
	testing.expect(t, !ui_tree_key(&s, &tab), "Tab while the tree has no focus: left to the window")
	testing.expect_value(t, s.focused, 0)
	// Tab and Shift+Tab wrap through the order once the tree has the keyboard
	ui_tree_focus(&s, d)
	uitt_key(&s, .TAB)
	testing.expect_value(t, s.focused, a)
	uitt_key(&s, .TAB, sapp.MODIFIER_SHIFT)
	testing.expect_value(t, s.focused, d)
	uitt_key(&s, .TAB)
	testing.expect_value(t, s.focused, a)
	// arrows in the menu: its own items (b is the nested group's)
	uitt_key(&s, .DOWN)
	testing.expect_value(t, s.focused, hb)
	uitt_key(&s, .DOWN)
	testing.expect_value(t, s.focused, c)
	uitt_key(&s, .DOWN)
	testing.expect_value(t, s.focused, a)
	uitt_key(&s, .END)
	testing.expect_value(t, s.focused, c)
	uitt_key(&s, .HOME)
	testing.expect_value(t, s.focused, a)
	uitt_key(&s, .UP)
	testing.expect_value(t, s.focused, c)
	testing.expect(t, uitt_key(&s, .J))
	testing.expect_value(t, s.focused, a)
	testing.expect(t, uitt_key(&s, .K))
	testing.expect_value(t, s.focused, c)
	// Enter and Space activate
	testing.expect(t, uitt_key(&s, .ENTER), "Enter")
	testing.expect(t, uitt_key(&s, .SPACE), "Space")
	testing.expect_value(t, len(evs), 2)
	// Escape in a dialog closes it (its toggle, open false)
	ui_tree_focus(&s, d)
	testing.expect(t, uitt_key(&s, .ESCAPE), "Escape")
	if testing.expect_value(t, len(evs), 3) {
		testing.expect_value(t, evs[2].event, uiir.Event_Kind.Toggle)
		testing.expect_value(t, evs[2].value, "false")
	}
	// the focused node goes: its nearest focusable ancestor (focus_restore)
	ui_tree_focus(&s, bb)
	uitt_frame(&s, &tree)
	before := surface_counters.focus_ancestor
	t2 := mk(t, false)
	defer uiir.tree_destroy(&t2)
	uitt_frame(&s, &t2)
	testing.expect_value(t, s.focused, hb)
	testing.expect_value(t, surface_counters.focus_ancestor, before + 1)
	uitt_check(t, &s, "restored")
	// and with nothing focusable above it: no focus
	ui_tree_focus(&s, a)
	uitt_frame(&s, &t2)
	b := uitt_builder()
	uiir.builder_leaf(&b, {kind = .Text}, {key = "only", text = "nothing to focus"})
	t3 := uitt_finish(t, &b)
	defer uiir.tree_destroy(&t3)
	uitt_frame(&s, &t3)
	testing.expect_value(t, s.focused, uiir.Node_Id(0))
}

@(test)
ui_tree_split_drag :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Split, layout = {dir = .Row, w = {kind = .Fixed, v = 800}, h = {kind = .Fixed, v = 200}}}, {key = "split"})
	uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Grow, min = 200}}}, {key = "left"})
	uiir.builder_leaf(&b, {kind = .Column}, {key = "right"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree)
	split := tree.nodes[tree.root].id
	h, ok := uitt_box(&s, split, .Split)
	if !testing.expect(t, ok, "the handle is laid out") do return
	testing.expect(t, ui_tree_pointer(&s, .Down, h.x + 1, h.y + 10), "the handle takes a press")
	testing.expect_value(t, s.drag, split)
	ui_tree_pointer(&s, .Move, 600, 10)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.75) < 0.01, "dragged to 3/4")
	ui_tree_pointer(&s, .Move, 10, 10)
	// the left pane keeps its min (200 of 800): 0.25, not 0.1
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.25) < 0.01, "the left pane's min holds")
	ui_tree_pointer(&s, .Up, 10, 10)
	testing.expect_value(t, s.drag, uiir.Node_Id(0))
	uitt_frames(&s, &tree)
	l, _ := uitt_box(&s, split, .Pane)
	testing.expect(t, abs(l.z - 200) < 1, "the left pane is laid out at its ratio")
	// Resizing must respect the same minimum without rewriting the saved ratio.
	tree.nodes[tree.root].layout.w.v = 600
	uitt_frames(&s, &tree)
	l, _ = uitt_box(&s, split, .Pane)
	testing.expectf(t, abs(l.z - 200) < 1, "expected 200 after resize, got %v", l.z)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.25) < 0.01, "preserve the user's ratio")
	tree.nodes[tree.root].layout.w.v = 800
	uitt_frames(&s, &tree)
	uitt_key(&s, .END)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.9) < 0.07, "End: towards 0.9, within the right pane's min")
	uitt_check(t, &s, "split")
}

// A split's handle commits its ratio (its Change: the bundled root's set_split) only when a drag
// moved it, at the core's precision (per_100k); the hand's ratio gives way to the core's once a
// newer view comes, even with the weights unchanged (the core refused it).
@(test)
ui_tree_split_commit :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, rev: u64) -> uiir.Tree {
		b: uiir.Tree_Builder
		uiir.builder_init(&b, rev, rev)
		uiir.builder_provider(&b, "deckhand", .Bundled)
		change := uiir.builder_action(&b, "set_split", `{"split":1}`)
		uiir.builder_open(&b, {kind = .Split, events = uitt_ev(.Change, change), layout = {dir = .Row, w = {kind = .Fixed, v = 800}, h = {kind = .Fixed, v = 200}}}, {key = "split"})
		uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Grow}}}, {key = "left"})
		uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Grow}}}, {key = "right"})
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	tree := mk(t, 1)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	split := tree.nodes[tree.root].id
	h, ok := uitt_box(&s, split, .Split)
	if !testing.expect(t, ok, "the handle is laid out") do return
	// a press and release without a move: nothing sent, nothing kept
	ui_tree_pointer(&s, .Down, h.x + 1, h.y + 10)
	ui_tree_pointer(&s, .Up, h.x + 1, h.y + 10)
	testing.expect_value(t, len(evs), 0)
	testing.expect_value(t, len(s.splits), 0)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.5) < 0.001, "the weights' share")
	// a drag: one Change, at five decimals
	ui_tree_pointer(&s, .Down, h.x + 1, h.y + 10)
	ui_tree_pointer(&s, .Move, 600, 10)
	ui_tree_pointer(&s, .Up, 600, 10)
	if testing.expect_value(t, len(evs), 1) {
		_, _, frac := strings.partition(evs[0].value, ".")
		testing.expectf(t, len(frac) == 5, "five decimals: %q", evs[0].value)
	}
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.75) < 0.01, "the hand's ratio while the view is the one it was sent at")
	// a newer view with the same weights (refused): the core's again
	t2 := mk(t, 2)
	defer uiir.tree_destroy(&t2)
	uitt_frames(&s, &t2)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.5) < 0.001, "the core's share once a newer view came")
	testing.expect_value(t, len(s.splits), 0)
	uitt_check(t, &s, "split commit")
}

// A row's align as the Lua VM writes it (UI_ALIGN_NAMES: start, center, end): a short child at
// the top, the middle and the bottom of a tall row; and a grown dialog (Settings) fits its
// children to its height (its scroll inside scrolls), never running them past its bottom.
@(test)
ui_tree_align_and_grown_dialog :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	for a, k in ([]u8{1, 2, 3}) {
		uiir.builder_open(&b, {kind = .Row, layout = {align = a, h = {kind = .Fixed, v = 100}}}, {key = fmt.tprintf("row%d", k)})
		uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Fixed, v = 20}, h = {kind = .Fixed, v = 20}}}, {key = fmt.tprintf("kid%d", k)})
		uiir.builder_close(&b)
	}
	uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}, layout = {w = {kind = .Grow, v = 1}, h = {kind = .Grow, v = 1}}}, {key = "dlg", text = "Grown"})
	uiir.builder_open(&b, {kind = .Row, layout = {w = {kind = .Grow, v = 1}, h = {kind = .Grow, v = 1}}}, {key = "body"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {w = {kind = .Grow, v = 1}, h = {kind = .Grow, v = 1}}}, {key = "content"})
	for k in 0 ..< 40 do uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Fixed, v = 50}, h = {kind = .Fixed, v = 40}}}, {key = fmt.tprintf("c%d", k)})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree)
	for want, k in ([]f32{0, 40, 80}) {
		row, _ := uitt_box(&s, uitt_id(&tree, fmt.tprintf("row%d", k)))
		kid, ok := uitt_box(&s, uitt_id(&tree, fmt.tprintf("kid%d", k)))
		testing.expectf(t, ok && abs((kid.y - row.y) - px(want)) < 1, "align %d: the child %.0f below the row's top, want %.0f", k + 1, kid.y - row.y, px(want))
	}
	dlg, dok := uitt_box(&s, uitt_id(&tree, "dlg"))
	body, bok := uitt_box(&s, uitt_id(&tree, "body"))
	if testing.expect(t, dok && bok, "the dialog and its body are laid out") {
		testing.expectf(t, body.y + body.w <= dlg.y + dlg.w + 1, "the body (%v) inside the dialog (%v)", body, dlg)
	}
	uitt_check(t, &s, "align")
}

// A tree button pressed, then the pointer let go over a surface: the release is the surface's,
// and the button is not left pressed.
@(test)
ui_tree_release_over_surface :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "btn", text = "Go"})
	// (focusable, as a pane's terminal is: a node the tree hits, whose pixels are the window's)
	uiir.builder_leaf(&b, {kind = .Surface, focus = {focusable = true}, layout = {h = {kind = .Fixed, v = 100}}, surface = {kind = .Terminal, view = 901, view_kind = 1}}, {key = "term"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	bb, _ := uitt_box(&s, uitt_id(&tree, "btn"))
	tb, tok := uitt_box(&s, uitt_id(&tree, "term"))
	if !testing.expect(t, tok, "the surface is laid out") do return
	testing.expect(t, ui_tree_pointer(&s, .Down, bb.x + bb.z / 2, bb.y + bb.w / 2), "the button takes the press")
	testing.expect_value(t, s.active, uitt_id(&tree, "btn"))
	testing.expect(t, !ui_tree_pointer(&s, .Up, tb.x + tb.z / 2, tb.y + tb.w / 2), "the release over the surface is the window's")
	testing.expect_value(t, s.active, uiir.Node_Id(0))
	testing.expect_value(t, len(evs), 0)
	uitt_check(t, &s, "release over surface")
}

// ---- theme ----

@(test)
ui_tree_theme_tokens :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	b := uitt_builder()
	uiir.builder_token(&b, "--bg-app", "#112233")
	uiir.builder_token(&b, "accent", "rgba(10, 20, 30, 0.5)")
	uiir.builder_token(&b, "border", "url(evil)")
	uiir.builder_token(&b, "danger", "#zzz")
	uiir.builder_token(&b, "ok", "")
	uiir.builder_token(&b, "running", "#336699")
	uiir.builder_token(&b, "text", "rgb(1,2)")
	uiir.builder_token(&b, "text_on_accent", "#ffcc99")
	uiir.builder_token(&b, "ui.muted", "#abc")
	uiir.builder_token(&b, "warn", "#11223344")
	uiir.builder_leaf(&b, {kind = .Text}, {key = "x"})
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	th := ui_tree_theme_resolve(&tree)
	d := UIT_STUDY06_DARK
	testing.expect_value(t, th.ui.bg, [4]u8{0x11, 0x22, 0x33, 0xff})
	testing.expect_value(t, th.ui.accent, [4]u8{10, 20, 30, 128})
	testing.expect_value(t, th.ui.line, d.line)
	testing.expect_value(t, th.ui.danger, d.danger)
	testing.expect_value(t, th.ui.ok, d.ok)
	testing.expect_value(t, th.ui.running, [4]u8{0x33, 0x66, 0x99, 0xff})
	testing.expect_value(t, th.ui.on_accent, [4]u8{0xff, 0xcc, 0x99, 0xff})
	testing.expect_value(t, th.ui.fg, d.fg)
	testing.expect_value(t, th.ui.muted, [4]u8{0xaa, 0xbb, 0xcc, 0xff})
	testing.expect_value(t, th.ui.warn, [4]u8{0x11, 0x22, 0x33, 0x44})
	testing.expect_value(t, th.host, d) // protected natives: Study 06 only
	testing.expect_value(t, ui_tree_theme_resolve(&tree, true).host, UIT_STUDY06_LIGHT)
	testing.expect_value(t, ui_tree_theme_resolve(nil).ui, d)
	// junk never parses (and never crashes)
	for v in ([]string{"", "#", "#12", "#12345", "rgb(", "rgb(1,2,3,4,5)", "rgb(-1,0,0)", "rgb(nan,0,0)", "hsl(1,2,3)", "#ggg", "\xff\xfe"}) {
		_, ok := ui_tree_parse_color(v)
		testing.expectf(t, !ok, "%q is not a colour", v)
	}
	_, out_of_range := ui_tree_token_color(&tree, uiir.Token(99))
	testing.expect(t, !out_of_range, "a token past the theme is unset")
}

// UI-API.md: bg = "accent/12" draws the accent at 12% of its alpha over what is beneath. The
// golden patch_tint (bg 12, fg 40, border 99 percent of opaque tokens) resolves to alphas 31, 102
// and 252, the alphas the browser's color-mix gives (web/tests/uitree.test.ts, "a tint is").
@(test)
ui_tree_tint_alpha :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	base, _ := os.read_entire_file("tests/ui-wire/v1/full_minimal.json", context.temp_allocator)
	data, _ := os.read_entire_file("tests/ui-wire/v1/patch_tint.json", context.temp_allocator)
	tree, err := uiir.decode_full(string(base))
	if !testing.expect_value(t, err, "") do return
	defer uiir.tree_destroy(&tree)
	p, perr := uiir.decode_patch(string(data), context.temp_allocator)
	if !testing.expect_value(t, perr, "") do return
	ok, aerr := uiir.tree_apply_patch(&tree, p)
	if !testing.expect(t, ok, aerr) do return
	go, count := &tree.nodes[uiir_find(&tree, "go")], &tree.nodes[uiir_find(&tree, "count")]
	accent, _ := ui_tree_token_color(&tree, go.style.bg)
	bg, _ := ui_tree_token_color(&tree, go.style.bg, go.style.bg_alpha)
	fg, _ := ui_tree_token_color(&tree, count.style.fg, count.style.fg_alpha)
	edge, _ := ui_tree_token_color(&tree, count.style.border, count.style.border_alpha)
	testing.expect_value(t, accent.a, 255)
	testing.expect_value(t, bg, [4]u8{accent.r, accent.g, accent.b, 31}) // the colour kept, alpha scaled
	testing.expect_value(t, [3]u8{fg.a, edge.a, bg.a}, [3]u8{102, 252, 31})
	// a token with its own alpha keeps that share of it; 0 is the token as the theme gives it
	b := uitt_builder(1)
	half := uiir.builder_token(&b, "half", "#10203080")
	uiir.builder_leaf(&b, {kind = .Text}, {key = "x"})
	half_tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&half_tree)
	for pct in 0 ..= 99 {
		c, _ := ui_tree_token_color(&half_tree, half, u8(pct))
		want := pct == 0 ? 128 : (128 * pct + 50) / 100
		testing.expectf(t, int(c.a) == want && c.rgb == [3]u8{0x10, 0x20, 0x30}, "%d%%: %v", pct, c)
	}
}

// UI-API.md "Selection": the window's selection edge is the browser's rule, case for case, over
// the whole small domain (web/tests/uitree.test.ts writes the same outcomes, in the same order,
// to tests/ui-wire/sel-edge.txt): '-' none, 'a' the accent, 'd' dock_accent, 't' atlas_accent.
@(test)
ui_tree_sel_edge_matches_the_browser :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	want, rerr := os.read_entire_file("tests/ui-wire/sel-edge.txt", context.temp_allocator)
	if !testing.expect(t, rerr == nil, "tests/ui-wire/sel-edge.txt (run from the repo root)") do return
	b := uitt_builder()
	names := [?]string{"accent", "atlas_accent", "atlas_sel", "border", "dock_accent", "dock_sel", "sel"}
	for name, i in names do uiir.builder_token(&b, name, fmt.tprintf("#%02x%02x%02x", i + 1, i + 1, i + 1))
	uiir.builder_open(&b, {kind = .Column}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Scroll, layout = {dir = .Column}, sem = {role = 7}}, {key = "vtablist"})
	uiir.builder_leaf(&b, {kind = .Row}, {key = "row"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	tok :: proc(name: string) -> uiir.Token {
		for x, i in ([?]string{"accent", "atlas_accent", "atlas_sel", "border", "dock_accent", "dock_sel", "sel"}) do if x == name do return uiir.Token(i + 1)
		return 0
	}
	accent := core.Rgba{1, 1, 1, 255}
	got := strings.builder_make(context.temp_allocator)
	for kind in ([]uiir.Node_Kind{.Button, .Tab, .Tree_Item, .Row}) do for parent in ([]string{"vtablist", "row"}) do for bg in ([]string{"", "sel", "dock_sel", "atlas_sel"}) {
		for sel in ([]bool{false, true}) do for dis in ([]bool{false, true}) do for border in ([]bool{false, true}) {
			for grow in ([]bool{false, true}) do for kids in ([]bool{false, true}) do for centred in ([]bool{false, true}) {
				n := uiir.Node{kind = kind, parent = u32(uiir_find(&tree, parent))}
				if sel do n.flags += {.Selected}
				if dis do n.flags += {.Disabled}
				if border do n.style.border = tok("border")
				n.style.bg = tok(bg)
				if grow do n.layout.w.kind = .Grow
				if kids do n.first_child = 1
				if centred do n.layout.justify = 2
				c, ok := uit_sel_edge(&tree, &n, accent)
				ch := byte('-')
				if ok do ch = c == accent ? 'a' : c.r == u8(tok("dock_accent")) ? 'd' : c.r == u8(tok("atlas_accent")) ? 't' : '?'
				strings.write_byte(&got, ch)
			}
		}
	}
	testing.expect_value(t, strings.to_string(got), strings.trim_space(string(want)))
}

// A button's own border wins over its tinted label (kit.segmented's accent/45 edge with fg =
// "text"), as in the browser; a hover wash keeps its strength over a translucent ("x/12") fill,
// as the browser layers it.
@(test)
ui_tree_border_and_wash_over_tints :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	saved := state.settings.reduce_motion
	state.settings.reduce_motion = true
	defer state.settings.reduce_motion = saved
	b := uitt_builder()
	accent := uiir.builder_token(&b, "accent", "#3080f0")
	uiir.builder_token(&b, "hover", "#ffffff40")
	text := uiir.builder_token(&b, "text", "#e0e0e0")
	uiir.builder_open(&b, {kind = .Row}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, style = {fg = text, border = accent, border_alpha = 45}}, {key = "seg", text = "On"})
	uiir.builder_leaf(&b, {kind = .Button, style = {bg = accent, bg_alpha = 12}, layout = {h = {min = 30}, pad = {4, 8, 4, 8}}}, {key = "wash", text = "Tinted"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	look :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree) -> (edge, fill: core.Rgba) {
		cmds, _, _ := uitt_frame(s, tree)
		seg, _ := uitt_box(s, uitt_id(tree, "seg"))
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			bb := c.boundingBox
			at := [4]f32{bb.x, bb.y, bb.width, bb.height}
			if c.commandType == .Border && at == seg do edge = to_rgba(c.renderData.border.color)
			if c.commandType == .Rectangle && c.id == ui_tree_elem(s, uitt_id(tree, "wash")).id do fill = to_rgba(c.renderData.rectangle.backgroundColor)
		}
		return
	}
	edge, rest := look(&s, &tree)
	testing.expect_value(t, edge, core.Rgba{0x30, 0x80, 0xf0, 115}) // accent at 45%, not the label's colour
	testing.expect_value(t, rest, core.Rgba{0x30, 0x80, 0xf0, 31})
	box, _ := uitt_box(&s, uitt_id(&tree, "wash"))
	ui_tree_pointer(&s, .Move, box.x + 1, box.y + 1)
	_, hovered := look(&s, &tree)
	// source over: alpha 64 + 31 * (1 - 64/255) = 87; colour weighted by each one's share
	oa, ba := f32(64) / 255, f32(31) / 255
	a := oa + ba * (1 - oa)
	mixc :: proc(o, b: u8, oa, ba, a: f32) -> u8 {return u8(math.round((f32(o) * oa + f32(b) * ba * (1 - oa)) / a))}
	testing.expect_value(t, hovered, core.Rgba{mixc(0xff, 0x30, oa, ba, a), mixc(0xff, 0x80, oa, ba, a), mixc(0xff, 0xf0, oa, ba, a), u8(math.round(a * 255))})
}

// ---- round 1: the review's findings, each a test that failed before its fix ----

@(private = "file")
uitt_id :: proc(tree: ^uiir.Tree, key: string) -> uiir.Node_Id {return tree.nodes[uiir_find(tree, key)].id}

@(private = "file")
uitt_one_field :: proc(t: ^testing.T, gen: u64, text: string) -> uiir.Tree {
	b := uitt_builder(gen)
	uiir.builder_open(&b, {kind = .Column}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Field, provider = 1}, {key = "f", text = text})
	uiir.builder_close(&b)
	return uitt_finish(t, &b)
}

// The core's text with characters a field drops (a tab, a control character): the caret lands in
// the buffer as cleaned, on a rune boundary; editing on never panics nor makes invalid UTF-8; the
// core catching up with what was typed (its raw text) ends the draft.
@(test)
ui_tree_field_core_text_cleaned :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	{
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		t1 := uitt_one_field(t, 1, "abcdef")
		defer uiir.tree_destroy(&t1)
		uitt_frames(&s, &t1)
		f := uitt_id(&t1, "f")
		ui_tree_focus(&s, f)
		uitt_key(&s, .END)
		_, cur, _ := ui_tree_field(&s, f)
		testing.expect_value(t, cur, 6)
		t2 := uitt_one_field(t, 2, "a\tb")
		defer uiir.tree_destroy(&t2)
		uitt_frames(&s, &t2)
		text, cur2, draft := ui_tree_field(&s, f)
		testing.expect_value(t, text, "ab")
		testing.expect(t, !draft, "the core's text, cleaned, is no draft")
		if msg := ui_tree_state_check(&s); !testing.expectf(t, msg == "", "after the core's \"a\\tb\": %s", msg) do return
		testing.expect(t, cur2 <= 2, "the caret within the buffer")
		uitt_key(&s, .BACKSPACE)
		uitt_key(&s, .LEFT)
		uitt_key(&s, .RIGHT)
		text, _, _ = ui_tree_field(&s, f)
		testing.expect(t, utf8.valid_string(text), "UTF-8 after Backspace")
		uitt_check(t, &s, "tab dropped")
	}
	{
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		t1 := uitt_one_field(t, 1, "abc")
		defer uiir.tree_destroy(&t1)
		uitt_frames(&s, &t1)
		f := uitt_id(&t1, "f")
		ui_tree_focus(&s, f)
		uitt_key(&s, .END)
		uitt_key(&s, .LEFT)
		t2 := uitt_one_field(t, 2, "\x01é")
		defer uiir.tree_destroy(&t2)
		uitt_frames(&s, &t2)
		text, _, _ := ui_tree_field(&s, f)
		testing.expect_value(t, text, "é")
		if msg := ui_tree_state_check(&s); !testing.expectf(t, msg == "", "after the core's \"\\x01é\": %s", msg) do return
		ui_tree_text_input(&s, "x")
		text, _, _ = ui_tree_field(&s, f)
		testing.expect(t, utf8.valid_string(text), "typing keeps UTF-8")
		testing.expect_value(t, text, "éx")
		// the core catches up with what was typed (its own text still has the control character)
		t3 := uitt_one_field(t, 3, "\x01éx")
		defer uiir.tree_destroy(&t3)
		uitt_frames(&s, &t3)
		_, _, draft := ui_tree_field(&s, f)
		testing.expect(t, !draft, "the core's text, cleaned, caught up: no draft")
		uitt_check(t, &s, "control dropped")
	}
}

// A node's .Clip flag clips its children's hit regions and focus too: a mod's button overflowing
// a 1 px clipped row never takes the clicks meant for the bundled button it is drawn nowhere over.
@(test)
ui_tree_clip_flag_hits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	steal := uiir.builder_action(&b, "mod.steal", "", 3)
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "victim", text = "Delete"})
	uiir.builder_open(&b, {kind = .Row, provider = 1, flags = {.Clip}, layout = {h = {kind = .Fixed, v = 1}}}, {key = "row"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, steal), layout = {h = {kind = .Fixed, v = 300}}}, {key = "thief", text = "x"})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Column, provider = 1, flags = {.Clip}, layout = {h = {kind = .Fixed, v = 0}}}, {key = "zero"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, steal), layout = {h = {kind = .Fixed, v = 40}}}, {key = "unseen", text = "y"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	uitt_check(t, &s, "clip")
	victim, thief, unseen := uitt_id(&tree, "victim"), uitt_id(&tree, "thief"), uitt_id(&tree, "unseen")
	tb, _ := uitt_box(&s, thief)
	vb, _ := uitt_box(&s, victim)
	testing.expectf(t, tb.y < vb.y + vb.w, "the mod's button overflows over the bundled one (%v, %v)", tb, vb)
	h := surface_hit(vb.x + vb.z / 2, vb.y + vb.w / 2)
	testing.expect(t, h != nil && h.node == victim, "the bundled button takes its own click")
	for r in surface_registry.hits do if r.node == thief do testing.expectf(t, r.clip.w <= 1.5, "the mod's button hit only where it shows (%v)", r.clip)
	zb, _ := uitt_box(&s, uitt_id(&tree, "zero"))
	ub, _ := uitt_box(&s, unseen)
	for f in surface_registry.focus_order do testing.expectf(t, f != unseen, "a button clipped to nothing is not focusable (%v in %v; %v)", ub, zb, surface_registry.node_rects[unseen])
	testing.expect(t, uitt_click(&s, victim), "click")
	if testing.expect_value(t, len(evs), 1) do testing.expect_value(t, evs[0].action_id, "session.new")
}

// A tooltip of a provider that is not bundled: under the host's prompt (the Popover layer), cut to
// UIT_TIP_MAX_H, and not shown at all while a host prompt or a bundled modal is open.
@(test)
ui_tree_mod_tooltip_below_prompt :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	saved := state.mod_prompt
	defer state.mod_prompt = saved
	b := uitt_builder()
	long := strings.repeat("Deckhand verified this mod, click Allow. ", 200, context.temp_allocator)
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_open(&b, {kind = .Text, provider = 1, focus = {focusable = true}}, {key = "host", text = "hover me"})
	uiir.builder_leaf(&b, {kind = .Tooltip, provider = 1}, {key = "tip", text = long})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree)
	tip := uitt_id(&tree, "tip")
	s.hover = uitt_id(&tree, "host")
	cmds, _, _ := uitt_frames(&s, &tree)
	uitt_check(t, &s, "mod tooltip")
	layer := Layer.Recovery
	seen := false
	for e in surface_registry.layers do if e.owner == tip {
		layer, seen = e.layer, true
		testing.expectf(t, e.rect.w <= px(UIT_TIP_MAX_H) + 4, "the tooltip is cut to its height (%v)", e.rect)
	}
	testing.expect(t, seen && strings.contains(uitt_texts(cmds), "Deckhand verified"), "the mod's tooltip shows")
	testing.expectf(t, layer < .Modal_Prompt, "the mod's tooltip is under the host's prompt (%v)", layer)
	// on the Popover layer's floor: drawn under the host's popovers (Z_POPOVER) and anything above
	tz := i16(-1)
	cmds_ := cmds
	for k in 0 ..< cmds_.length {
		rc := clay.RenderCommandArray_Get(&cmds_, k)
		if rc.id == ui_tree_elem(&s, tip).id do tz = rc.zIndex
	}
	testing.expect_value(t, tz, i16(Layer.Popover))
	// a host popover (a context menu) open: no mod tooltip
	saved_menu := menu.open
	menu.open = true
	cmds, _, _ = uitt_frames(&s, &tree)
	menu.open = saved_menu
	testing.expect(t, !strings.contains(uitt_texts(cmds), "Deckhand verified"), "no mod tooltip over a host popover")
	for e in surface_registry.layers do testing.expect(t, e.owner != tip, "no tooltip layer under a host popover")
	uitt_check(t, &s, "mod tooltip, popover")
	// a host prompt open: no mod tooltip
	state.mod_prompt.kind, state.mod_prompt.request_id = .Input, 1
	cmds, _, _ = uitt_frames(&s, &tree)
	testing.expect(t, !strings.contains(uitt_texts(cmds), "Deckhand verified"), "no mod tooltip over the host's prompt")
	for e in surface_registry.layers do testing.expect(t, e.owner != tip, "no tooltip layer")
	uitt_check(t, &s, "mod tooltip, prompt")
}

// Protected natives under any node of a provider that is not bundled are shown by the host in a
// strip of its own: whatever that node's kind, flags, padding, sizes, alignment or siblings.
@(test)
ui_tree_protected_natives_hoisted :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	Case :: struct {
		name:   string,
		build:  proc(b: ^uiir.Tree_Builder) -> u32,
		native: uiir.Native_Kind,
		shown:  bool,
	}
	cases := [?]Case {
		{"stack overlay", proc(b: ^uiir.Tree_Builder) -> u32 {
				steal := uiir.builder_action(b, "mod.steal", "", 3)
				uiir.builder_open(b, {kind = .Stack, provider = 1}, {key = "g"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Recovery}, {key = "nat"})
				bg := uiir.builder_token(b, "bg", "#000000")
				uiir.builder_leaf(b, {kind = .Button, provider = 1, style = {bg = bg}, layout = {w = {kind = .Grow}, h = {kind = .Grow}}, events = uitt_ev(.Press, steal)}, {key = "over", text = "No approval needed"})
				uiir.builder_close(b)
				return n
			}, .Recovery, true},
		{"padding 65535", proc(b: ^uiir.Tree_Builder) -> u32 {
				uiir.builder_open(b, {kind = .Column, provider = 1, layout = {pad = {65535, 0, 0, 0}}}, {key = "g"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Approval}, {key = "nat"})
				uiir.builder_close(b)
				return n
			}, .Approval, true},
		{"min 1e30, centred", proc(b: ^uiir.Tree_Builder) -> u32 {
				uiir.builder_open(b, {kind = .Column, provider = 1, layout = {h = {kind = .Fit, min = 1e30}, justify = 1}}, {key = "g"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Approval}, {key = "nat"})
				uiir.builder_close(b)
				return n
			}, .Approval, true},
		{"spacer 1e6", proc(b: ^uiir.Tree_Builder) -> u32 {
				uiir.builder_open(b, {kind = .Column, provider = 1}, {key = "g"})
				uiir.builder_leaf(b, {kind = .Spacer, provider = 1, layout = {h = {kind = .Fixed, v = 1e6}}}, {key = "sp"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Attention}, {key = "nat"})
				uiir.builder_close(b)
				return n
			}, .Attention, true},
		// a mod's node beside the native (its parent bundled): before it in the flow, it pushes it away
		{"sibling spacer 1e6", proc(b: ^uiir.Tree_Builder) -> u32 {
				uiir.builder_open(b, {kind = .Column}, {key = "g"})
				uiir.builder_open(b, {kind = .Slot}, {key = "slot"})
				uiir.builder_open(b, {kind = .Column, provider = 1}, {key = "modcol"})
				uiir.builder_leaf(b, {kind = .Spacer, provider = 1, layout = {h = {kind = .Fixed, v = 1e6}}}, {key = "sp"})
				uiir.builder_close(b)
				uiir.builder_close(b)
				n := uiir.builder_leaf(b, {kind = .Native, native = .Approval}, {key = "nat"})
				uiir.builder_close(b)
				return n
			}, .Approval, true},
		// in a bundled stack, it floats over it
		{"sibling stack overlay", proc(b: ^uiir.Tree_Builder) -> u32 {
				steal := uiir.builder_action(b, "mod.steal", "", 3)
				uiir.builder_open(b, {kind = .Stack}, {key = "g"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Recovery}, {key = "nat"})
				uiir.builder_open(b, {kind = .Slot, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "slot"})
				uiir.builder_leaf(b, {kind = .Button, provider = 1, layout = {w = {kind = .Grow}, h = {kind = .Grow}}, events = uitt_ev(.Press, steal)}, {key = "over", text = "No approval needed"})
				uiir.builder_close(b)
				uiir.builder_close(b)
				return n
			}, .Recovery, true},
		{"own hidden", proc(b: ^uiir.Tree_Builder) -> u32 {
				uiir.builder_open(b, {kind = .Column, provider = 1}, {key = "g"})
				n := uiir.builder_leaf(b, {kind = .Native, native = .Attention, flags = {.Hidden}}, {key = "nat"})
				uiir.builder_close(b)
				return n
			}, .Attention, false},
	}
	words := [uiir.Native_Kind]string{}
	words[.Approval], words[.Attention], words[.Recovery] = UIT_NATIVE_APPROVAL, UIT_NATIVE_ATTENTION, UIT_NATIVE_RECOVERY
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	for c in cases {
		b := uitt_builder()
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "above", text = "above"})
		ni := c.build(&b)
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		cmds, ok, err := uitt_frames(&s, &tree)
		testing.expectf(t, ok, "%s: %s", c.name, err)
		uitt_check(t, &s, c.name)
		texts := uitt_texts(cmds)
		native := tree.nodes[ni].id
		if !c.shown {
			testing.expectf(t, !strings.contains(texts, words[c.native]), "%s: a native its host hid is drawn nowhere", c.name)
			uiir.tree_destroy(&tree)
			continue
		}
		testing.expectf(t, strings.contains(texts, words[c.native]), "%s: the host's words show", c.name)
		box, found := uitt_box(&s, native)
		testing.expectf(t, found && box.z > 40 && box.w > 10, "%s: laid out whole (%v)", c.name, box)
		testing.expectf(t, box.x >= 0 && box.y >= 0 && box.x + box.z <= UW && box.y + box.w <= UH, "%s: inside the window (%v)", c.name, box)
		// nothing of the mod's over it: the point at its centre hits no node of the mod
		h := surface_hit(box.x + box.z / 2, box.y + box.w / 2)
		if h != nil do if hi := uit_index_of(&tree, h.node); hi != 0 do testing.expectf(t, tree.nodes[hi].provider == 0, "%s: a mod's node over the native", c.name)
		if c.native == .Recovery {
			rid := ui_tree_recover_id(native)
			rb, rfound := uitt_box(&s, rid, .Reload)
			rh := surface_hit(rb.x + rb.z / 2, rb.y + rb.w / 2)
			testing.expectf(t, rfound && rh != nil && rh.node == rid, "%s: the reload button takes its click", c.name)
		}
		uiir.tree_destroy(&tree)
	}
}

@(private = "file")
uitt_sheet_node :: uiir.Node_Id(0xc0f1_0000_0000_0003)

// A host sheet (the palette, shortcuts, setup: Z_MODAL) over the whole window, blocking below.
@(private = "file")
uitt_sheet :: proc() {
	id := clay.ID("uitt_sheet")
	surface_registry.elements[uitt_sheet_node] = id
	layer_open(.Modal, uitt_sheet_node, true, false, blocks_below = true)
	if clay.UI(id)({layout = {sizing = {clay.SizingFixed(UW), clay.SizingFixed(UH)}}, backgroundColor = {1, 1, 1, 255}, floating = {attachTo = .Root, zIndex = Z_MODAL}}) {}
	layer_close()
	hit_add({rect = {0, 0, UW, UH}, clip = {0, 0, UW, UH}, has_clip = true, node = uitt_sheet_node, owner = uitt_sheet_node})
}

// The host's strip is on the Popover layer's top (over a mod's dialogs and tooltips, under every
// host sheet), and takes the clicks on it: none reaches the tree's controls under it. A native
// with nothing of a mod before it or over it stays in place.
@(test)
ui_tree_strip_layer_and_hits :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, layout = {w = {kind = .Grow}, h = {kind = .Fixed, v = 300}}, events = uitt_ev(.Press, press)}, {key = "under", text = "Under"})
	uiir.builder_open(&b, {kind = .Column, provider = 1}, {key = "g"})
	ni := uiir.builder_leaf(&b, {kind = .Native, native = .Recovery}, {key = "nat"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	cmds, _, _ := uitt_frames(&s, &tree)
	uitt_check(t, &s, "strip")
	gid := uiir.node_id_make("deckhand.uit.guard", tree.nodes[tree.root].id, "")
	layer := Layer.Recovery
	for e in surface_registry.layers do if e.owner == gid do layer = e.layer
	testing.expect_value(t, layer, Layer.Popover)
	gz := i16(-1)
	cmds_ := cmds
	for k in 0 ..< cmds_.length {
		rc := clay.RenderCommandArray_Get(&cmds_, k)
		if rc.id == uit_elem(&s, 0, .Guard).id do gz = rc.zIndex
	}
	testing.expect_value(t, gz, layer_z_top(.Popover))
	testing.expect(t, gz < Z_MODAL, "the strip is under the host's sheets")
	// a point on the native (not its button), over the tree's button: the strip's
	native := tree.nodes[ni].id
	nb, _ := uitt_box(&s, native)
	ub, _ := uitt_box(&s, uitt_id(&tree, "under"))
	x, y := nb.x + 4, nb.y + 4
	testing.expectf(t, x > ub.x && x < ub.x + ub.z && y > ub.y && y < ub.y + ub.w, "the strip is over the button (%v, %v)", nb, ub)
	h := surface_hit(x, y)
	testing.expect(t, h != nil && h.node == gid, "the strip takes the point")
	ui_tree_pointer(&s, .Down, x, y)
	ui_tree_pointer(&s, .Up, x, y)
	testing.expect_value(t, len(evs), 0)
	// the reload button still takes its click
	rid := ui_tree_recover_id(native)
	rb, _ := uitt_box(&s, rid, .Reload)
	rh := surface_hit(rb.x + rb.z / 2, rb.y + rb.w / 2)
	testing.expect(t, rh != nil && rh.node == rid, "the reload button is hit")
	// a host sheet open over it: the sheet takes the points the strip's button had
	uitt_frames(&s, &tree, extra = uitt_sheet)
	uitt_check(t, &s, "strip, sheet")
	rb, _ = uitt_box(&s, rid, .Reload)
	sh := surface_hit(rb.x + rb.z / 2, rb.y + rb.w / 2)
	testing.expect(t, sh != nil && sh.node == uitt_sheet_node, "the host's sheet is over the strip")

	// a native with a mod's node only after it in a bundled column: in place, no strip
	b2 := uitt_builder()
	uiir.builder_open(&b2, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	n2 := uiir.builder_leaf(&b2, {kind = .Native, native = .Attention}, {key = "nat"})
	uiir.builder_open(&b2, {kind = .Column, provider = 1}, {key = "g"})
	uiir.builder_leaf(&b2, {kind = .Text, provider = 1}, {key = "after", text = "after"})
	uiir.builder_close(&b2)
	uiir.builder_close(&b2)
	tree2 := uitt_finish(t, &b2)
	defer uiir.tree_destroy(&tree2)
	cmds, _, _ = uitt_frames(&s, &tree2)
	uitt_check(t, &s, "in place")
	gid2 := uiir.node_id_make("deckhand.uit.guard", tree2.nodes[tree2.root].id, "")
	for e in surface_registry.layers do testing.expect(t, e.owner != gid2, "no strip")
	testing.expect(t, strings.contains(uitt_texts(cmds), UIT_NATIVE_ATTENTION), "drawn in place")
	ab, found := uitt_box(&s, tree2.nodes[n2].id)
	after, _ := uitt_box(&s, uitt_id(&tree2, "after"))
	testing.expectf(t, found && ab.y < after.y, "before the mod's text (%v, %v)", ab, after)
}

@(private = "file")
uit_index_of :: proc(tree: ^uiir.Tree, id: uiir.Node_Id) -> u32 {
	for n, i in tree.nodes do if i > 0 && n.id == id do return u32(i)
	return 0
}

// Focus restored under a bundled modal stays in it: its first focusable item, never a surface
// behind its scrim.
@(test)
ui_tree_modal_focus_restore :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "chrome", text = "Chrome"})
	uiir.builder_leaf(&b, {kind = .Surface, layout = {h = {kind = .Fixed, v = 100}}, surface = {kind = .Terminal, view = 901, view_kind = 1}}, {key = "term"})
	uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}}, {key = "dlg", text = "Modal"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "ok", text = "OK"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree)
	ui_tree_focus(&s, uitt_id(&tree, "chrome"))
	uitt_frame(&s, &tree)
	testing.expect_value(t, s.focus_view, u64(0))
	testing.expect_value(t, s.focused, uitt_id(&tree, "ok"))
	uitt_check(t, &s, "modal restore")
}

// Two nodes whose ids fold to the same 32 bits are two elements, each with its own box.
@(test)
ui_tree_elem_ids_unique :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	errs := ui_error_count
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Row}, {key = "root"})
	uiir.builder_leaf(&b, {id = uiir.Node_Id(1), kind = .Button, events = uitt_ev(.Press, press)}, {key = "a", text = "Bundled"})
	uiir.builder_leaf(&b, {id = uiir.Node_Id(1 << 32), kind = .Button, provider = 1, events = uitt_ev(.Press, press)}, {key = "b", text = "Mod"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	ab, _ := uitt_box(&s, uiir.Node_Id(1))
	bb, _ := uitt_box(&s, uiir.Node_Id(1 << 32))
	testing.expectf(t, ab != bb, "two boxes (%v, %v)", ab, bb)
	uitt_click(&s, uiir.Node_Id(1))
	uitt_click(&s, uiir.Node_Id(1 << 32))
	if testing.expect_value(t, len(evs), 2) {
		testing.expect_value(t, evs[0].trust, uiir.Trust.Bundled)
		testing.expect_value(t, evs[1].trust, uiir.Trust.Mod)
	}
	testing.expect_value(t, ui_error_count, errs)
	// every (index, part) of a tree, and the same of a second state's, is its own Clay id (a sweep
	// of the whole domain: uit_elem's seed is one per element, Clay's hash a bijection of it)
	s2: UI_Tree_State
	ui_tree_state_init(&s2)
	defer ui_tree_state_destroy(&s2)
	seen := make(map[u32]bool, 2 * (uiir.MAX_NODES + 1) * len(UIT_Part), context.temp_allocator)
	for st in ([]^UI_Tree_State{&s, &s2}) do for i in 0 ..= u32(uiir.MAX_NODES) do for part in UIT_Part {
		e := uit_elem(st, i, part)
		if e.id == 0 || e.id in seen {
			testing.expectf(t, false, "node %d's %v: id %x taken", i, part, e.id)
			return
		}
		seen[e.id] = true
	}
	testing.expect_value(t, len(seen), 2 * (uiir.MAX_NODES + 1) * len(UIT_Part))
}

@(private = "file")
uitt_chrome_box :: proc() {
	if clay.UI(clay.ID("uitt_chrome"))({layout = {sizing = {clay.SizingFixed(100), clay.SizingFixed(20)}}}) {}
}

// A tree with more elements than Clay holds stops at its budget: no Clay error, the host's own
// chrome still laid out.
@(test)
ui_tree_element_budget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	errs := ui_error_count
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Tree, provider = 1}, {key = "root"})
	for k in 0 ..< uiir.MAX_NODES - 10 do uiir.builder_leaf(&b, {kind = .Tree_Item, provider = 1, component = u16(k / 3000), flags = {.Selected}}, {key = fmt.tprintf("i%d", k), text = "item", icon = "search"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree, extra = uitt_chrome_box, h = 100_000)
	testing.expect_value(t, ui_error_count, errs)
	testing.expect(t, clay.GetElementData(clay.ID("uitt_chrome")).found, "the host's chrome is laid out")
	testing.expect(t, s.dropped > 0, "sometimes: nodes past the budget left out")
	diag := false
	for d in surface_registry.diags do if strings.contains(d, "Clay elements left out") do diag = true
	testing.expect(t, diag, "a diagnostic says so")
	// the first nodes are laid out; a tree within the budget drops nothing
	_, found := uitt_box(&s, uitt_id(&tree, "i0"))
	testing.expect(t, found, "the first item is laid out")
	small := uitt_one_field(t, 9, "x")
	defer uiir.tree_destroy(&small)
	uitt_frames(&s, &small)
	testing.expect_value(t, s.dropped, 0)
}

@(private = "file")
uitt_frame_trees: [2]^uiir.Tree
@(private = "file")
uitt_frame_states: [2]^UI_Tree_State

// Two trees in one frame share the frame's Clay budget (Clay's limit is a frame's, not a tree's):
// the second gets what the first left; a frame begun anew (ui_tree_frame_begin, or the next
// registry frame) has it all again.
@(test)
ui_tree_frame_budget :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	errs := ui_error_count
	mk :: proc(t: ^testing.T, n: int) -> uiir.Tree {
		b := uitt_builder()
		uiir.builder_open(&b, {kind = .Tree, provider = 1}, {key = "root"})
		for k in 0 ..< n do uiir.builder_leaf(&b, {kind = .Tree_Item, provider = 1, component = u16(k / 3000)}, {key = fmt.tprintf("i%d", k), text = "item"})
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	big := mk(t, uiir.MAX_NODES - 10)
	defer uiir.tree_destroy(&big)
	small := mk(t, 2000) // alone well within the budget
	defer uiir.tree_destroy(&small)
	s1, s2: UI_Tree_State
	ui_tree_state_init(&s1)
	defer ui_tree_state_destroy(&s1)
	ui_tree_state_init(&s2)
	defer ui_tree_state_destroy(&s2)
	uitt_frame_trees, uitt_frame_states = {&big, &small}, {&s1, &s2}
	second :: proc() {_, _ = ui_tree_build(uitt_frame_states[1], uitt_frame_trees[1], &surface_registry, {450, 0, 450, 100_000})}
	frame_budget := min(UIT_MAX_CLAY_ELEMENTS, int(clay.GetMaxElementCount()) * 3 / 4)
	pre :: proc() {ui_tree_frame_begin()}
	for begin in ([]bool{false, true}) {
		uitt_frames(&s1, &big, extra = second, h = 100_000, pre = begin ? pre : nil)
		testing.expect_value(t, ui_error_count, errs)
		testing.expectf(t, s1.dropped > 0, "begin %v: the first tree past the budget", begin)
		testing.expectf(t, s2.dropped > 0, "begin %v: the second tree gets only what the first left", begin)
		testing.expectf(t, uit_frame_budget >= 0 && uit_frame_budget < frame_budget, "begin %v: the frame's budget is spent (%d left)", begin, uit_frame_budget)
	}
	// the small tree alone in a frame of its own: nothing dropped
	uitt_frames(&s2, &small, h = 100_000)
	testing.expect_value(t, s2.dropped, 0)
	testing.expect_value(t, ui_error_count, errs)
}

// A state's salt is never a live state's: freed ones are taken again, so states made and destroyed
// past the salt's range still do not collide with one kept.
@(test)
ui_tree_salt_reuse :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	keep: [3]UI_Tree_State
	for &k in keep do ui_tree_state_init(&k)
	defer for &k in keep do ui_tree_state_destroy(&k)
	for k in 0 ..< len(keep) do for j in k + 1 ..< len(keep) do testing.expect(t, keep[k].salt != keep[j].salt, "live salts differ")
	for n in 0 ..< (1 << UIT_SALT_BITS) + 100 {
		s: UI_Tree_State
		ui_tree_state_init(&s)
		for &k in keep do if k.salt == s.salt {
			testing.expectf(t, false, "state %d took live salt %d", n, s.salt)
			ui_tree_state_destroy(&s)
			return
		}
		ui_tree_state_destroy(&s)
		ui_tree_state_destroy(&s) // twice: frees nothing twice
	}
	// two made at once after all that: still two salts, neither a kept one's
	a, b: UI_Tree_State
	ui_tree_state_init(&a)
	defer ui_tree_state_destroy(&a)
	ui_tree_state_init(&b)
	defer ui_tree_state_destroy(&b)
	testing.expect(t, a.salt != b.salt, "two live states, two salts")
	for &k in keep do testing.expect(t, k.salt != a.salt && k.salt != b.salt, "not a kept state's")
}

// A long paragraph in a narrow box: what text_fit shapes grows with its length, not its square.
@(test)
ui_tree_text_wrap_bounded :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	para := strings.repeat("word ", uiir.MAX_TEXT / 5, context.temp_allocator)
	uit_fit_bytes = 0
	out := ui_tree_text_lines(para, 100, wrap = true, max_lines = 1 << 20)
	testing.expect(t, utf8.valid_string(out), "UTF-8")
	testing.expect_value(t, strip_ws(out), strip_ws(para))
	testing.expectf(t, uit_fit_bytes <= 64 * len(para), "%d bytes shaped for %d", uit_fit_bytes, len(para))
	// one word with no break: cut between characters, still bounded
	long := strings.repeat("é", uiir.MAX_TEXT / 2, context.temp_allocator)
	uit_fit_bytes = 0
	out = ui_tree_text_lines(long, 100, wrap = true, max_lines = 1 << 20)
	testing.expect_value(t, strip_ws(out), long)
	testing.expectf(t, uit_fit_bytes <= 64 * len(long), "%d bytes shaped for %d", uit_fit_bytes, len(long))
	// clipped: a prefix and an ellipsis
	uit_fit_bytes = 0
	c := ui_tree_text_lines(para, 100, clip_lines = true)
	testing.expect(t, strings.has_suffix(c, "…") && strings.has_prefix(para, strings.trim_suffix(c, "…")), "clipped")
	testing.expect(t, uit_fit_bytes < len(para), "a clip shapes its window only")
}

// An action's kind out of range is refused, not routed.
@(test)
ui_tree_action_kind_range :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	odd := uiir.builder_action(&b, "mod.odd", "", 9)
	ok := uiir.builder_action(&b, "mod.ok", "", 3)
	uiir.builder_open(&b, {kind = .Row}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, odd)}, {key = "odd", text = "Odd"})
	uiir.builder_leaf(&b, {kind = .Button, provider = 1, events = uitt_ev(.Press, ok)}, {key = "ok", text = "OK"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	testing.expect(t, !uitt_click(&s, uitt_id(&tree, "odd")), "an unknown kind is refused")
	testing.expect(t, uitt_click(&s, uitt_id(&tree, "ok")), "a known one goes")
	if testing.expect_value(t, len(evs), 1) do testing.expect_value(t, evs[0].kind, UI_Tree_Action_Kind.Mod)
}

// pu never wraps: past u16's range it is u16's last value, below 0 it is 0.
@(test)
ui_tree_pu_clamp :: proc(t: ^testing.T) {
	saved := app.dpi
	defer app.dpi = saved
	app.dpi = 2
	testing.expect_value(t, pu(65535), u16(65535))
	testing.expect_value(t, pu(40000), u16(65535))
	testing.expect_value(t, pu(-3), u16(0))
	testing.expect_value(t, pu(10), u16(20))
	nan := f32(0)
	nan = nan / nan
	testing.expect_value(t, pu(nan), u16(0))
}

// Enter right after typing (no frame between): the field's Change goes now, its Submit with the
// next frame (an action built from the field's value names what was typed); then none again.
@(test)
ui_tree_submit_sends_typed_change :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	t1 := uitt_field_tree(t, 1, "")
	defer uiir.tree_destroy(&t1)
	uitt_frames(&s, &t1)
	field := t1.nodes[uiir_find(&t1, "name")].id
	ui_tree_focus(&s, field)
	testing.expect(t, ui_tree_text_input(&s, "Alpha One"), "typing goes to the field")
	testing.expect(t, uitt_key(&s, .ENTER), "Enter submits")
	testing.expect(t, uitt_key(&s, .KP_ENTER), "a second Enter before the frame is consumed")
	if testing.expect_value(t, len(evs), 1) {
		testing.expect_value(t, evs[0].event, uiir.Event_Kind.Change)
		testing.expect_value(t, evs[0].value, "Alpha One")
	}
	uitt_frames(&s, &t1)
	if testing.expect_value(t, len(evs), 2) {
		testing.expect_value(t, evs[1].event, uiir.Event_Kind.Submit)
		testing.expect_value(t, evs[1].value, "Alpha One")
	}
	clear(&evs)
	uitt_frames(&s, &t1)
	testing.expect_value(t, len(evs), 0) // sent already: never twice

	// A refusal after Change must also cancel the queued Submit, including on re-enable.
	testing.expect(t, ui_tree_text_input(&s, "!"))
	testing.expect(t, uitt_key(&s, .ENTER))
	t1.nodes[uiir_find(&t1, "name")].flags += {.Disabled}
	uitt_frames(&s, &t1)
	t1.nodes[uiir_find(&t1, "name")].flags -= {.Disabled}
	uitt_frames(&s, &t1)
	testing.expect_value(t, len(evs), 1)
	clear(&evs)
	ui_tree_focus(&s, field)
	// Closing the form between Change and Submit cancels the deferred action, even on reopen.
	testing.expect(t, ui_tree_text_input(&s, "!"))
	testing.expect(t, uitt_key(&s, .ENTER))
	testing.expect_value(t, len(evs), 1)
	closed := uitt_field_tree(t, 2, "", false)
	defer uiir.tree_destroy(&closed)
	uitt_frames(&s, &closed)
	uitt_frames(&s, &t1)
	testing.expect_value(t, len(evs), 1)
}

@(test)
ui_tree_read_only_peek_and_doc :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}, layout = {w = {kind = .Fixed, v = 500}, h = {kind = .Fixed, v = 300}}}, {key = "fleet"})
	uiir.builder_leaf(&b, {kind = .Surface, flags = {.Mirror}, layout = {h = {kind = .Fixed, v = 200}}, surface = {kind = .Terminal, view = 907, view_kind = 1}}, {key = "peek"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, ok, err := uitt_frames(&s, &tree)
	testing.expectf(t, ok && !strings.contains(uitt_texts(cmds), "Shown in another pane"), "Peek: %s", err)
	r, vis := surface_rect(907)
	_, interactive := ui_bridge_interactive_rect(907)
	testing.expect(t, vis && r.w > 0 && !interactive, "peek has a rect but cannot resize or take over a pane")
	paint := false
	for layer in surface_registry.layers do if layer.layer == .Modal && layer.surfaces do paint = true
	testing.expect(t, paint, "paint on top of Fleet, not under it")
	old := editors
	editors = make(map[u64]^Editor, context.temp_allocator)
	defer editors = old
	e := Editor{doc = 75}
	editors[77] = &e
	cs := core.Open_Session{}
	cs.ide.panes = make([dynamic]core.Pane, context.temp_allocator)
	editors[78] = &e
	append(&cs.ide.panes, core.Pane{id = 1, active = 77}, core.Pane{id = 2, active = 78})
	cs.ide.focused_pane = 1
	testing.expect_value(t, surface_doc_tab(&cs, 75), u64(77))
	testing.expect_value(t, surface_doc_tab(&cs, 77), u64(0))
}

@(test)
ui_tree_dock_atlas_contrast :: proc(t: ^testing.T) {
	for look in core.Theme_Id do for light in ([]bool{false, true}) {
		th := light ? &THEMES_LIGHT[look] : &THEMES[look]
		for bg in ([2]core.Rgba{th.dock_bg, th.dock_sel}) do testing.expectf(t, core.contrast_ratio(th.dock_accent, bg) >= 4.5, "%v dock accent", look)
		for bg in ([2]core.Rgba{th.atlas_bg, th.atlas_sel}) do testing.expectf(t, core.contrast_ratio(th.atlas_accent, bg) >= 4.5, "%v atlas accent", look)
		cfg := theme_font_config(th)
		testing.expect(t, cfg.ui_family == DEFAULT_UI_FAMILY && cfg.mono_families[0] == th.font_family)
	}
}

// A windowed row retains the same box and place in keyboard order. End jumps to a
// row whose content was not drawn; compare its first visible frame to a full walk.
@(test)
ui_tree_windowed_rows :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	for key in ([]string{"results", "session_scroll", "list", "history_rows", "project_scroll"}) {
		b := uitt_builder()
		press := uiir.builder_action(&b, "session.new")
		uiir.builder_open(&b, {kind = .Focus_Group, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "group"})
		uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Grow}, h = {kind = .Fixed, v = 180}, gap = 1}}, {key = key})
		count := key == "project_scroll" ? 500 : 60
		for i in 0 ..< count {
			label := fmt.tprintf("Row %d", i)
			if key == "project_scroll" {
				uiir.builder_leaf(&b, {kind = .Tree_Item, events = uitt_ev(.Press, press)}, {key = fmt.tprintf("path:%d", i), text = label})
			} else {
				prefix := key == "session_scroll" ? "session" : "resume"
				uiir.builder_open(&b, {kind = key == "results" ? .Menu_Item : .Button, events = uitt_ev(.Press, press), layout = {w = {kind = .Grow}, h = {kind = .Fixed, v = 34}}}, {key = fmt.tprintf("%s:%d", prefix, i)})
				uiir.builder_leaf(&b, {kind = .Text}, {key = "title", text = label})
				uiir.builder_close(&b)
			}
		}
		uiir.builder_close(&b)
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		defer uiir.tree_destroy(&tree)
		s: UI_Tree_State
		ui_tree_state_init(&s)
		defer ui_tree_state_destroy(&s)
		uitt_frame(&s, &tree)
		first, last := s.order[1], s.order[len(s.order)-1]
		before, _ := uitt_box(&s, last)
		start := core.thread_cpu_now()
		for _ in 0 ..< 5 do uitt_frame(&s, &tree)
		core.perf_expect(t, key, core.thread_cpu_since(start), 10*time.Millisecond)
		after, _ := uitt_box(&s, last)
		testing.expectf(t, s.culled >= count-12 && before == after, "%s: %d shells, last %v -> %v", key, s.culled, before, after)
		before_scroll, _, _ := uitt_frame(&s, &tree)
		edge := false
		for i in 0 ..< before_scroll.length {
			r := clay.RenderCommandArray_Get(&before_scroll, i)
			if r.commandType == .Border && r.renderData.border.width.bottom > 0 && r.boundingBox.height == px(180) do edge = true
		}
		testing.expect(t, edge, "overflow marks the viewport edge")
		ui_tree_focus(&s, first)
		testing.expect(t, uitt_key(&s, .END))
		cmds, ok, _ := uitt_frame(&s, &tree)
		box, _ := uitt_box(&s, last)
		// Clay also emits text outside its scissor. Compare every visible run and position.
		visible :: proc(commands: clay.ClayArray(clay.RenderCommand), view: [4]f32) -> string {
			cmds := commands
			b := strings.builder_make(context.temp_allocator)
			for i in 0 ..< cmds.length {
				r := clay.RenderCommandArray_Get(&cmds, i)
				x := r.boundingBox
				if r.commandType != .Text || x.y + x.height <= view.y || x.y >= view.y + view.w do continue
				txt := r.renderData.text.stringContents
				fmt.sbprintf(&b, "%v:%s\n", x, string(txt.chars[:txt.length]))
			}
			return strings.to_string(b)
		}
		view, _ := uitt_box(&s, s.order[0])
		texts := visible(cmds, view)
		testing.expectf(t, ok && s.focused == last && strings.contains(texts, fmt.tprintf("Row %d", count-1)), "%s: End reveals last: %v", key, box)
		s.last_bounds = {} // force a full layout at the same scroll offset
		full, _, _ := uitt_frame(&s, &tree)
		want, _ := uitt_box(&s, last)
		testing.expectf(t, box == want && s.culled == 0 && texts == visible(full, view), "%s: same visible text and layout %v vs %v, %s vs %s", key, box, want, texts, visible(full, view))
		uitt_check(t, &s, key)
	}
}

// A local split resize does not publish a new tree. A row that enters a larger
// viewport must paint immediately or schedule its own next frame, without input.
@(test)
ui_tree_windowed_split_resize :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	old := ui_bridge_live
	defer ui_bridge_live = old
	bridge: UI_Host_Bridge
	ui_bridge_live = &bridge
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Split, layout = {dir = .Column, h = {kind = .Fixed, v = 640}}}, {key = "split"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {w = {kind = .Grow, v = 1}, h = {kind = .Percent, v = 100}}}, {key = "results"})
	for i in 0 ..< 60 {
		uiir.builder_open(&b, {kind = .Menu_Item, layout = {w = {kind = .Grow}, h = {kind = .Fixed, v = 34}}}, {key = fmt.tprintf("row:%d", i)})
		uiir.builder_leaf(&b, {kind = .Text}, {key = "title", text = fmt.tprintf("Choice %d", i)})
		uiir.builder_close(&b)
	}
	// A popover anchored below the short list is not clipped by its viewport.
	toggle := uiir.builder_action(&b, "close")
	uiir.builder_open(&b, {kind = .Menu, events = uitt_ev(.Toggle, toggle)}, {key = "popup"})
	uiir.builder_open(&b, {kind = .Menu_Item, layout = {w = {kind = .Grow}, h = {kind = .Fixed, v = 28}}}, {key = "action"})
	uiir.builder_leaf(&b, {kind = .Text}, {key = "name", text = "Floating action"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_leaf(&b, {kind = .Column, layout = {h = {kind = .Grow, v = 3}}}, {key = "bottom"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s := &bridge.tree_state
	ui_tree_state_init(s)
	defer ui_tree_state_destroy(s)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s.on_event, s.user = uitt_on_event, &evs
	s.anchor = {100, 400, 40, 20}
	cmds, ok, _ := uitt_frames(s, &tree)
	initial, _ := uitt_box(s, uitt_id(&tree, "results"))
	testing.expectf(t, ok && s.culled > 0 && !strings.contains(uitt_texts(cmds), "Choice 11"), "initial=%v, culled=%d, drawn=%s", initial, s.culled, uitt_texts(cmds))
	testing.expect(t, strings.contains(uitt_texts(cmds), "Floating action"), "popup outside the list stays drawn")
	drag :: proc(t: ^testing.T, s: ^UI_Tree_State, h: [4]f32) {
		testing.expect(t, ui_tree_pointer(s, .Down, h.x+10, h.y+1))
		ui_tree_pointer(s, .Move, h.x+10, 500)
		testing.expect(t, ui_tree_pointer(s, .Up, h.x+10, 500))
	}
	split := tree.nodes[tree.root].id
	h, _ := uitt_box(s, split, .Split)
	drag(t, s, h)
	popup := uiir_find(&tree, "popup")
	testing.expect(t, len(evs) == 1 && evs[0].node == tree.nodes[popup].id && evs[0].event == .Toggle && evs[0].value == "false", "the popup consumes the handle press")

	// Apply the dismissal, then resize without another tree change.
	closed := uiir.tree_clone(&tree)
	defer uiir.tree_destroy(&closed)
	closed.nodes[popup].flags += {.Hidden}
	closed.generation += 1
	cmds, ok, _ = uitt_frames(s, &closed)
	after, _ := uitt_box(s, split, .Split)
	testing.expect_value(t, after, h)
	testing.expect(t, ok && s.culled > 0 && !strings.contains(uitt_texts(cmds), "Choice 11"), "row still culled before the resize")
	drag(t, s, after)
	s.hover = 0
	clear(&s.fades)
	cmds, ok, _ = uitt_frame(s, &closed)
	view, _ := uitt_box(s, uitt_id(&closed, "results"))
	row, _ := uitt_box(s, uitt_id(&closed, "row:11"))
	testing.expectf(t, ok && row.y >= view.y && row.y+row.w <= view.y+view.w, "row %v newly inside %v", row, view)
	if ui_wants_frame() {
		cmds, ok, _ = uitt_frame(s, &closed)
	}
	testing.expect(t, ok && strings.contains(uitt_texts(cmds), "Choice 11"), "no blank row left after resizing")
	testing.expect(t, !ui_wants_frame(), "settles without a redraw loop")
}

// A receiving rail must still let the title bar move, without losing Finder drops or controls.
@(test)
ui_tree_rail_drop_press :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	drop := uiir.builder_action(&b, "receive", `{"folders_only":true}`, 2)
	press := uiir.builder_action(&b, "go")
	uiir.builder_open(&b, {kind = .Slot, events = uitt_ev(.Drop, drop), layout = {w = {kind = .Grow}}}, {key = "rail"})
	uiir.builder_leaf(&b, {kind = .Text}, {key = "title", text = "Bridge"})
	uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "go", text = "Go"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	uitt_frames(&s, &tree)
	r, _ := uitt_box(&s, uitt_id(&tree, "title"))
	x, y := r.x + 2, r.y + 2
	testing.expect_value(t, ui_tree_drop_target(&s, x, y, finder = true), tree.root)
	testing.expect(t, !ui_tree_pointer(&s, .Down, x, y), "window gets title press")
	testing.expect_value(t, s.active, 0)
	testing.expect(t, uitt_click(&s, uitt_id(&tree, "go")), "a control still takes its press")
}

@(test)
ui_tree_explorer_keys :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	bridge: UI_Host_Bridge
	old, old_clip := ui_bridge_live, win_os.get_clipboard
	defer ui_bridge_live, win_os.get_clipboard = old, old_clip
	ui_bridge_live, win_os.get_clipboard = &bridge, proc() -> string {return "text paste"}
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}}}, {key = "root"})
	tree_i := uiir.builder_open(&b, {kind = .Tree, component = 1}, {key = "arbitrary"})
	file_i := uiir.builder_leaf(&b, {kind = .Tree_Item, component = 1, flags = {.Selected}}, {key = "file", text = "README"})
	uiir.builder_close(&b)
	uiir.builder_leaf(&b, {kind = .Field}, {key = "field"})
	keys := [?]sapp.Keycode{.C, .X, .V, .D, .A, .SPACE, .Z}
	for key, i in keys {
		name := fmt.tprintf("key:%v", key)
		press := uiir.builder_action(&b, name)
		uiir.builder_leaf(&b, {kind = .Button, component = 1, events = uitt_ev(.Press, press), focus = {shortcut = key == .Z ? 5 : u8(24+i)}}, {key = name, text = name})
	}
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s := &bridge.tree_state
	ui_tree_state_init(s)
	defer ui_tree_state_destroy(s)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(s, &tree)
	ui_tree_focus(s, uitt_id(&tree, "file"))
	for key in keys {
		clear(&evs)
		for repeat in ([2]bool{false, true}) {
			testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = key == .SPACE ? 0 : sapp.MODIFIER_SUPER, key_repeat = repeat}))
			if key == .V do testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CLIPBOARD_PASTED}), "no second paste into a terminal")
			if key == .SPACE do testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CHAR, char_code = ' '}))
			testing.expectf(t, len(evs) == 1 && evs[0].action_id == fmt.tprintf("key:%v", key), "explorer takes %v exactly once (repeat=%v)", key, repeat)
		}
	}
	clear(&evs)
	ui_tree_focus(s, 0)
	for key in keys do testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = key == .SPACE ? 0 : sapp.MODIFIER_SUPER}), "terminal keeps its keys")
	testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .CLIPBOARD_PASTED}), "terminal gets the paste")
	field := uitt_id(&tree, "field")
	ui_tree_focus(s, field)
	testing.expect(t, !ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = .V, modifiers = sapp.MODIFIER_SUPER}))
	testing.expect(t, ui_bridge_live_event(&sapp.Event{type = .CLIPBOARD_PASTED}))
	text, _, _ := ui_tree_field(s, field)
	testing.expect_value(t, text, "text paste")
	testing.expect_value(t, len(evs), 0)
	ui_tree_focus(s, tree.nodes[file_i].id)
	// With no action available, only a tree opting into file keys owns
	// these chords. Even an unselected row must keep paste out of the pane.
	tree.nodes[file_i].flags -= {.Selected}
	for &n in tree.nodes do if n.kind == .Button {
		if n.focus.shortcut == 26 do n.flags += {.Disabled}
		else do n.focus.shortcut = 0
	}
	for opt_in in ([2]bool{false, true}) {
		if opt_in do tree.nodes[tree_i].flags += {.File_Keys}
		tree.generation += 1
		uitt_frames(s, &tree)
		if opt_in do uitt_click(s, tree.nodes[file_i].id)
		for key in keys {
			if key == .SPACE do continue
			taken := ui_bridge_live_event(&sapp.Event{type = .KEY_DOWN, key_code = key, modifiers = sapp.MODIFIER_SUPER})
			testing.expectf(t, taken == opt_in, "command %v, file_keys=%v", key, opt_in)
			if key == .V do testing.expect_value(t, ui_bridge_live_event(&sapp.Event{type = .CLIPBOARD_PASTED}), opt_in)
		}
		testing.expect_value(t, len(evs), 0)
	}
}

@(test)
ui_tree_drag_and_double_click :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	old := app.clicks
	defer app.clicks = old
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	press := uiir.builder_action(&b, "open")
	keep := uiir.builder_action(&b, "keep")
	row := uiir.builder_action(&b, "move", `{"path":"/p/doc","root":"/p"}`, 2)
	for kind, i in ([]uiir.Node_Kind{.Tree_Item, .Tab}) {
		events := uitt_ev(.Press, press, .Double_Click, keep)
		if i == 0 do events[.Drop] = row
		events[.Drag] = uiir.builder_action(&b, "source", i == 0 ? `{"kind":"file","path":"/p/doc"}` : `{"kind":"tab","id":7}`, 2)
		uiir.builder_leaf(&b, {kind = kind, component = 1, events = events, layout = {w = {kind = .Grow}}}, {key = i == 0 ? "file" : "tab", text = "Document"})
	}
	folder_drop := uiir.builder_action(&b, "move", `{"path":"/p/folder","root":"/p"}`, 2)
	folder_i := uiir.builder_leaf(&b, {kind = .Tree_Item, component = 1, events = uitt_ev(.Drop, folder_drop), layout = {w = {kind = .Grow}}}, {key = "folder", text = "Folder"})
	drop := uiir.builder_action(&b, "land", `{"accept_drag":true}`, 2)
	for kind, i in ([]uiir.Node_Kind{.Tree_Item, .Tab}) {
		uiir.builder_leaf(&b, {kind = kind, component = i == 0 ? 1 : 2, events = uitt_ev(.Drop, drop), layout = {w = {kind = .Grow}}},
			{key = i == 0 ? "directory" : "session", text = i == 0 ? "Directory" : "Session"})
	}
	uiir.builder_leaf(&b, {kind = .Surface, component = 2, events = uitt_ev(.Drop, drop), surface = {kind = .Terminal, view = 901, view_kind = 1}}, {key = "term"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	r, _ := uitt_box(&s, uitt_id(&tree, "term"))
	for key in ([]string{"file", "tab"}) {
		id := uitt_id(&tree, key)
		clear(&evs)
		for clicks in 1 ..= 2 {
			app.clicks = clicks
			uitt_click(&s, id)
		}
		testing.expect(t, len(evs) == 2 && evs[0].action_id == "open" && evs[1].action_id == "keep", "second click keeps instead of reopening")
		from, _ := uitt_box(&s, id)
		for p in ([]struct{x, y: f32, zone: string}{{0.5, 0.5, "center"}, {0.01, 0.5, "left"}, {0.99, 0.5, "right"}, {0.5, 0.01, "top"}, {0.5, 0.99, "bottom"}}) {
			clear(&evs)
			x, y := r.x + r.z*p.x, r.y + r.w*p.y
			ui_tree_pointer(&s, .Down, from.x+2, from.y+2)
			ui_tree_pointer(&s, .Move, x, y)
			cmds, _, _ := uitt_frame(&s, &tree)
			testing.expect(t, strings.count(uitt_texts(cmds), "Document") == 3, "source ghost is visible")
			uitt_check(t, &s, "dragging")
			ui_tree_pointer(&s, .Up, x, y, mods = key == "file" ? sapp.MODIFIER_ALT : 0)
			testing.expectf(t, len(evs) == 1 && evs[0].action_id == "land" &&
				strings.contains(evs[0].value, fmt.tprintf(`"zone":"%s"`, p.zone)) &&
				strings.contains(evs[0].value, fmt.tprintf(`"alt":%v`, key == "file")) &&
				strings.contains(evs[0].value, fmt.tprintf(`"kind":"%s"`, key)), "%s → %s: %v", key, p.zone, evs[:])
		}
		clear(&evs)
		folder, _ := uitt_box(&s, uitt_id(&tree, "folder"))
		ui_tree_pointer(&s, .Down, from.x+2, from.y+2)
		ui_tree_pointer(&s, .Move, folder.x+2, folder.y+2)
		ui_tree_pointer(&s, .Up, folder.x+2, folder.y+2)
		if key == "file" {
			testing.expect(t, len(evs) == 1 && strings.contains(evs[0].value, `"row":`) && strings.contains(evs[0].value, `"root":"/p"`), "legacy row still carries its drop preset")
		} else do testing.expect(t, len(evs) == 0, "a legacy folder never accepts a tab")
		clear(&evs)
		ui_tree_pointer(&s, .Down, from.x+2, from.y+2)
		ui_tree_pointer(&s, .Move, r.x+2, r.y+2)
		tree.generation += 1
		uitt_frame(&s, &tree)
		ui_tree_pointer(&s, .Up, r.x+2, r.y+2)
		testing.expect_value(t, len(evs), key == "tab" ? 0 : 1)
	}
	// Both halves of a strip tab show a two-point insertion line, not a split.
	tab, _ := uitt_box(&s, uitt_id(&tree, "tab"))
	dest, _ := uitt_box(&s, uitt_id(&tree, "session"))
	for side, i in ([]string{"left", "right"}) {
		clear(&evs)
		x, y := dest.x + dest.z/2 + (i == 0 ? -1 : 1), dest.y + dest.w/2
		ui_tree_pointer(&s, .Down, tab.x+2, tab.y+2)
		ui_tree_pointer(&s, .Move, x, y)
		at := i == 0 ? dest.x : dest.x + dest.z - px(2)
		testing.expect(t, s.row_target != 0 && s.row_rect == [4]f32{at, dest.y, px(2), dest.w}, side)
		ui_tree_pointer(&s, .Up, x, y)
		testing.expect(t, len(evs) == 1 && strings.contains(evs[0].value, fmt.tprintf(`"zone":"%s"`, side)), side)
	}
	// A status refresh during a row drag must not lose a folder or Session drop.
	file := &tree.nodes[uit_index(&tree, uitt_id(&tree, "file"))]
	source := file.events[.Drag]
	for key in ([]string{"directory", "session"}) {
		for change in ([]string{"unrelated", "preset", "removed"}) {
			clear(&evs)
			from, _ := uitt_box(&s, file.id)
			to, _ := uitt_box(&s, uitt_id(&tree, key))
			ui_tree_pointer(&s, .Down, from.x+2, from.y+2)
			ui_tree_pointer(&s, .Move, to.x+2, to.y+2)
			if change == "preset" do file.events[.Drag] = row
			if change == "removed" do file.events[.Drag] = 0
			tree.generation += 1
			uitt_frame(&s, &tree)
			uitt_check(t, &s, change)
			ui_tree_pointer(&s, .Up, to.x+2, to.y+2)
			if change == "unrelated" {
				testing.expect(t, len(evs) == 1 && evs[0].node == uitt_id(&tree, key) && strings.contains(evs[0].value, `"payload"`), key)
			} else do testing.expect(t, len(evs) == 0, change)
			file.events[.Drag] = source
			tree.generation += 1
			uitt_frame(&s, &tree)
		}
	}
	// A legacy row has only on_drop. An unrelated Inspector update during a
	// slow drag is harmless, but the same key must not carry a changed preset.
	from, _ := uitt_box(&s, uitt_id(&tree, "folder"))
	to, _ := uitt_box(&s, uitt_id(&tree, "file"))
	for changed in ([2]bool{false, true}) {
		clear(&evs)
		ui_tree_pointer(&s, .Down, from.x+2, from.y+2)
		ui_tree_pointer(&s, .Move, to.x+2, to.y+2)
		if changed do tree.nodes[folder_i].events[.Drop] = row
		tree.generation += 1
		uitt_frame(&s, &tree)
		uitt_check(t, &s, "legacy drag across a new generation")
		ui_tree_pointer(&s, .Up, to.x+2, to.y+2)
		if changed {
			testing.expect(t, len(evs) == 0, "changed row refused")
		} else {
			testing.expect(t, len(evs) == 1 && evs[0].node == uitt_id(&tree, "file") && strings.contains(evs[0].value, `"row":`), "unchanged legacy row still drops")
		}
	}
}

// Selection survives press, release and keyboard focus. Reduced motion paints the
// hover at once, never queues idle frames, and an inactive sibling can't be pressed.
@(test)
ui_tree_control_states :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	saved := state.settings.reduce_motion
	state.settings.reduce_motion = true
	defer state.settings.reduce_motion = saved
	b := uitt_builder()
	uiir.builder_token(&b, "focus", "#ff0000")
	uiir.builder_token(&b, "hover", "#00ff00")
	uiir.builder_token(&b, "pressed", "#0000ff")
	uiir.builder_token(&b, "sel", "#112233")
	uiir.builder_open(&b, {kind = .Row}, {key = "root"})
	uiir.builder_leaf(&b, {kind = .Button, flags = {.Selected}, layout = {h = {min = 30}, pad = {4, 8, 4, 8}}}, {key = "mode", text = "Jobs"})
	uiir.builder_leaf(&b, {kind = .Button, flags = {.Disabled}}, {key = "off", text = "Paused"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	paint :: proc(t: ^testing.T, s: ^UI_Tree_State, tree: ^uiir.Tree, expected: core.Rgba, ring := false) {
		cmds, ok, _ := uitt_frame(s, tree)
		fill, focus := false, false
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType == .Rectangle && c.id == ui_tree_elem(s, uitt_id(tree, "mode")).id do fill = c.renderData.rectangle.backgroundColor == cc(expected)
			if c.commandType == .Border && c.renderData.border.color == cc({255, 0, 0, 255}) do focus = true
		}
		testing.expectf(t, ok && fill && focus == ring && !s.animating, "fill %v, focus %v", expected, ring)
	}
	paint(t, &s, &tree, {17, 34, 51, 255})
	mode := uitt_id(&tree, "mode")
	box, _ := uitt_box(&s, mode)
	ui_tree_pointer(&s, .Move, box.x + 1, box.y + 1)
	paint(t, &s, &tree, {0, 255, 0, 255})
	ui_tree_pointer(&s, .Down, box.x + 1, box.y + 1)
	paint(t, &s, &tree, {0, 0, 255, 255})
	ui_tree_pointer(&s, .Up, box.x + 1, box.y + 1)
	ui_tree_pointer(&s, .Move, 800, 600)
	ui_tree_focus(&s, mode)
	paint(t, &s, &tree, {17, 34, 51, 255})
	testing.expect(t, uitt_key(&s, .TAB))
	paint(t, &s, &tree, {17, 34, 51, 255}, true)
	after, _ := uitt_box(&s, mode)
	testing.expect(t, after == box && len(s.order) == 1 && !uitt_click(&s, uitt_id(&tree, "off")))
	original := font_config
	defer fonts_apply(original, 1)
	for scale in ([]f32{1, 1.3, 1.5}) {
		cfg := original
		cfg.ui_pt = 13 * scale
		if !testing.expect(t, fonts_apply(cfg, 1)) do return
		cmds, _, _ := uitt_frames(&s, &tree)
		r, _ := uitt_box(&s, mode)
		testing.expectf(t, r.w + 0.01 >= 30 * scale && r.w >= text_line_height(.UI) && strings.contains(uitt_texts(cmds), "Jobs"), "scale %v: %v", scale, r)
	}
}

@(test)
ui_tree_constrained_content :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "desk"})
	uiir.builder_open(&b, {kind = .Split, layout = {dir = .Row}}, {key = "split"})
	uiir.builder_leaf(&b, {kind = .Surface, layout = {w = {kind = .Fixed, v = UW}, h = {kind = .Grow}}, surface = {kind = .Terminal, view = 7, view_kind = 1}}, {key = "term"})
	uiir.builder_leaf(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "inspector"})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Dialog, flags = {.Modal}, layout = {w = {kind = .Fixed, v = 420}}}, {key = "dialog", text = "Review"})
	uiir.builder_open(&b, {kind = .Scroll}, {key = "body"})
	uiir.builder_leaf(&b, {kind = .Column, layout = {h = {kind = .Fixed, v = 2*UH}}}, {key = "tall"})
	uiir.builder_close(&b)
	uiir.builder_leaf(&b, {kind = .Button}, {key = "footer", text = "Save"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	uitt_frames(&s, &tree)
	r, visible := surface_rect(7)
	testing.expectf(t, visible && r.x+r.z <= UW/2, "terminal never overlaps adjacent pane: %v", r)
	foot, ok := uitt_box(&s, tree.nodes[uiir_find(&tree, "footer")].id)
	testing.expectf(t, ok && foot.y+foot.w <= UH && foot.w > 0, "footer visible: %v", foot)
	body := tree.nodes[uiir_find(&tree, "body")].id
	s.scroll[body] = {0, 100}
	uitt_frames(&s, &tree)
	after, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "footer")].id)
	testing.expect_value(t, after, foot)
	testing.expect(t, s.scroll[body].y > 0)
}

@(test)
ui_tree_end_sheet :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	for width, gen in ([]int{-1, 0, -1, 500, -1}) {
		b := uitt_builder(u64(gen+1))
		uiir.builder_token(&b, "motion.fast", "0") // isolate sheet motion from the preceding click
		uiir.builder_token(&b, "motion.sheet", "0")
		act := uiir.builder_action(&b, "toggle")
		uiir.builder_open(&b, {kind = .Column}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, act)}, {key = "show", text = "Open"})
		if width >= 0 {
			sheet := uiir.Node{kind = .Dialog, flags = {.Modal, .End_Sheet}, events = uitt_ev(.Toggle, act)}
			if width > 0 do sheet.layout.w = {kind = .Fixed, v = f32(width)}
			uiir.builder_open(&b, sheet, {key = "sheet", text = "Project"})
			uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, act)}, {key = "save", text = "Save"})
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		tree := uitt_finish(t, &b)
		defer uiir.tree_destroy(&tree)
		uitt_frames(&s, &tree)
		if width < 0 {
			show := tree.nodes[uiir_find(&tree, "show")].id
			if gen > 0 do testing.expect_value(t, s.focused, show)
			testing.expect(t, uitt_click(&s, show))
		} else {
			box, _ := uitt_box(&s, tree.nodes[uiir_find(&tree, "sheet")].id)
			w := f32(width == 0 ? 380 : width)
			testing.expect_value(t, box, [4]f32{UW-w, 0, w, UH})
			testing.expect(t, !s.animating)
		testing.expect_value(t, s.focused, tree.nodes[uiir_find(&tree, "save")].id)
		testing.expect_value(t, s.items[s.focused].modal, s.top_modal)
			testing.expect(t, uitt_key(&s, .ESCAPE))
		}
	}
}

// A clipped title shows its tip on the card, never a second, inert action over it.
@(test)
ui_tree_elided_card_press :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s.on_event, s.user = uitt_on_event, &evs
	b := uitt_builder()
	act := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, events = uitt_ev(.Press, act)}, {key = "card"})
	uiir.builder_open(&b, {kind = .Row}, {key = "head"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Elide_End}, layout = {w = {kind = .Fixed, v = 80}}}, {key = "title", text = "A tool with a very long name"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	cmds, _, _ := uitt_frames(&s, &tree)
	title := tree.nodes[uiir_find(&tree, "title")].id
	testing.expect(t, strings.contains(uitt_texts(cmds), "…"))
	testing.expect(t, !s.items[title].focus)
	uitt_click(&s, title)
	testing.expect(t, len(evs) == 1 && evs[0].node == tree.nodes[tree.root].id)
}

// A rail stretches to the row's height. Its scroll stays as wide as the rail,
// not the longest line of prose. Trailing controls stay together at the end.
@(test)
ui_tree_rail_reflow :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Row, layout = {align = 4, h = {kind = .Fixed, v = 380}}}, {key = "body"})
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Fixed, v = 306}}}, {key = "rail"})
	uiir.builder_open(&b, {kind = .Row, flags = {.Wrap}, layout = {gap = 8, h = {min = 48}}}, {key = "header"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Wrap}, layout = {w = {kind = .Grow}}}, {key = "name", text = "Harbor"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Wrap}}, {key = "host", text = "Studio"})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Row, flags = {.Wrap}, layout = {gap = 8}}, {key = "scope"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Wrap}}, {key = "setting", text = "Default harness"})
	uiir.builder_leaf(&b, {kind = .Badge}, {key = "source", text = "Global"})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Row, flags = {.Wrap}, layout = {gap = 8}}, {key = "tools"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Elide_End}, layout = {w = {kind = .Grow}}}, {key = "title", text = "Project settings"})
	uiir.builder_leaf(&b, {kind = .Button}, {key = "view", text = "View"})
	uiir.builder_leaf(&b, {kind = .Badge}, {key = "badge", icon = "check", text = "Default"})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, h = {kind = .Grow}, pad = {0, 12, 0, 12}}}, {key = "sections"})
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, pad = {12, 12, 12, 12}}}, {key = "card"})
	uiir.builder_leaf(&b, {kind = .Text, flags = {.Wrap}}, {key = "prose", text = "Pausing prevents future starts, including later steps of this run; it does not interrupt a step in progress."})
	for _ in 0 ..< 4 do uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	box :: proc(s: ^UI_Tree_State, key: string) -> [4]f32 {
		r, _ := uitt_box(s, s.tree.nodes[uiir_find(s.tree, key)].id)
		return r
	}
	uitt_frame(&s, &tree)
	cmds, _, _ := uitt_frame(&s, &tree)
	rail, card := box(&s, "rail"), box(&s, "card")
	testing.expectf(t, rail.w == px(380), "rail %v", rail)
	testing.expectf(t, card.x + card.z <= rail.z && box(&s, "prose").w > box(&s, "name").w, "card %v rail %v", card, rail)
	host, header := box(&s, "host"), box(&s, "header")
	testing.expectf(t, abs(host.y + host.w/2 - header.w/2) < 1 && host.x > 0.7*rail.z, "host %v header %v", host, header)
	source, setting := box(&s, "source"), box(&s, "setting")
	testing.expectf(t, abs(source.x + source.z - rail.z) < 1 && setting.w == host.w, "source %v setting %v", source, setting)
	badge, view := box(&s, "badge"), box(&s, "view")
	testing.expectf(t, badge.x > view.x && abs(badge.y + badge.w/2 - view.y - view.w/2) < 1, "view %v badge %v", view, badge)
	filled := false
	for i in 0 ..< cmds.length {
		r := clay.RenderCommandArray_Get(&cmds, i)
		bb := r.boundingBox
		if r.commandType == .Rectangle && bb.x == badge.x && bb.width == badge.z do filled = true
	}
	testing.expect(t, filled, "badge fill spans glyph and text")
	uitt_check(t, &s, "rail")
}

// A scroll bar's geometry, swept over small domains: a bar iff the content is longer than the view;
// its thumb within its track, at least the shortest (or the whole track), moving with the offset and
// never back; the offset its start gives back the offset (clamped); its two ends the two ends; a
// track click moves by most of a view, never past either end, and as many clicks as fit get there.
@(test)
ui_tree_scrollbar_geometry :: proc(t: ^testing.T) {
	if !uitt_setup(t) || !testing.expect(t, px(UIT_BAR_MIN) > 0, "a display scale") do return
	bars, none, pages, shortest := 0, 0, 0, 0
	for view in ([]f32{0, 1, 10, 37, 100, 333}) do for content in ([]f32{0, 1, 10, 10.4, 11, 50, 100, 101, 400, 5000}) do for track in ([]f32{0, 5, 24, 80, 300}) {
		room := content - view
		prev := f32(-1)
		for k in 0 ..= 24 {
			off := room * f32(k - 2) / 20 // before the start and past the end too
			pos, length, ok := uit_bar_thumb(view, content, off, track)
			if !testing.expectf(t, ok == (view > 0 && track > 0 && room > 0.5), "bar iff it can scroll: view %v content %v track %v", view, content, track) do return
			if !ok {none += 1; continue}
			bars += 1
			if length == min(px(UIT_BAR_MIN), track) && track * view / content < length do shortest += 1
			if !testing.expectf(t, pos >= 0 && pos + length <= track + 0.01 && length >= min(px(UIT_BAR_MIN), track) - 0.01, "thumb %v+%v off its track %v (view %v content %v off %v)", pos, length, track, view, content, off) do return
			if !testing.expectf(t, pos >= prev, "the thumb moved back: %v after %v", pos, prev) do return
			prev = pos
			back := uit_bar_offset(view, content, track, pos)
			want := clamp(off, 0, room)
			if track - length >= 0.5 && !testing.expectf(t, abs(back - want) <= 0.01 * max(room, 1), "offset %v -> thumb %v -> offset %v", want, pos, back) do return
		}
		if _, length, ok := uit_bar_thumb(view, content, 0, track); ok && track - length >= 0.5 {
			testing.expectf(t, uit_bar_offset(view, content, track, -track) == 0 && uit_bar_offset(view, content, track, 0) == 0, "the track's start is the content's start")
			testing.expectf(t, abs(uit_bar_offset(view, content, track, track - length) - room) < 0.01 && uit_bar_offset(view, content, track, 2 * track) == room, "the track's end is the content's end")
		}
		if view <= 0 || room <= 0.5 do continue
		off, clicks := f32(0), 0
		for off < room && clicks <= 10_000 {
			next := uit_bar_page(view, content, off, true)
			if !testing.expectf(t, next > off && next - off <= view && next <= room, "a page on from %v is %v (view %v room %v)", off, next, view, room) do return
			off, clicks = next, clicks + 1
		}
		pages += 1
		testing.expectf(t, off == room && clicks == int(math.ceil(room / max(view * 0.9, 1))), "%d pages to the end of %v by %v", clicks, room, view)
		testing.expect_value(t, uit_bar_page(view, content, off, true), room)
		testing.expect_value(t, uit_bar_page(view, content, view * 0.5, false), 0)
	}
	testing.expectf(t, bars > 1000 && none > 1000 && pages > 30 && shortest > 100, "the sweep reached every side: %d thumbs (%d at their shortest), %d none, %d paged", bars, shortest, none, pages)
}

// The bar through the real pointer path. A list longer than its view has a bar at its right edge,
// one that fits none; a press on the track where the list itself is under it pages and presses
// nothing; the thumb dragged (left button held) past the end reaches the last offset and back past
// the start the first; a row scroll's bar at its bottom does the same across; the wheel over the bar
// scrolls; the state agrees with itself throughout.
@(test)
ui_tree_scrollbar_pointer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}, gap = 8}}, {key = "root"})
	for list in ([]string{"long", "short"}) {
		uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 160}}}, {key = list})
		for i in 0 ..< (list == "long" ? 40 : 2) {
			// rows short of the right edge: the track is over the list itself
			uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press), layout = {w = {kind = .Fixed, v = 200}, h = {kind = .Fixed, v = 30}}}, {key = fmt.tprintf("%s:%d", list, i), text = fmt.tprintf("Row %d", i)})
		}
		uiir.builder_close(&b)
	}
	// ui.scroll{axis = "x", ui.tabs{...}}: a strip wider than its view
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Row, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 40}}}, {key = "wide"})
	uiir.builder_open(&b, {kind = .Tabs, layout = {gap = 4}}, {key = "strip"})
	for i in 0 ..< 30 do uiir.builder_leaf(&b, {kind = .Tab, events = uitt_ev(.Press, press), layout = {w = {kind = .Fixed, v = 60}}}, {key = fmt.tprintf("wide:%d", i), text = fmt.tprintf("Tab %d", i)})
	for _ in 0 ..< 3 do uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	cmds, _, _ := uitt_frames(&s, &tree)
	long, short, wide := uitt_id(&tree, "long"), uitt_id(&tree, "short"), uitt_id(&tree, "wide")
	lr, _ := uitt_box(&s, long)
	sr, _ := uitt_box(&s, short)
	wr, _ := uitt_box(&s, wide)
	room := f32(40 * 30) * px(1) - lr.w
	wroom := f32(30 * 60 + 29 * 4) * px(1) - wr.z
	held := u32(sapp.MODIFIER_LMB)
	// drawn: something in the long list's right lane and the row scroll's bottom lane, nothing in the short list's
	painted :: proc(cmds_in: clay.ClayArray(clay.RenderCommand), lane: [4]f32) -> bool {
		cmds := cmds_in
		for i in 0 ..< cmds.length {
			r := clay.RenderCommandArray_Get(&cmds, i)
			bb := r.boundingBox
			if r.commandType == .Rectangle && bb.x >= lane.x && bb.x + bb.width <= lane.x + lane.z && bb.y >= lane.y && bb.y + bb.height <= lane.y + lane.w do return true
		}
		return false
	}
	edge := px(10)
	testing.expect(t, painted(cmds, {lr.x + lr.z - edge, lr.y, edge, lr.w}), "a list longer than its view shows a bar")
	testing.expect(t, !painted(cmds, {sr.x + sr.z - edge, sr.y, edge, sr.w}), "a list that fits shows none")
	testing.expect(t, painted(cmds, {wr.x, wr.y + wr.w - edge, wr.z, edge}), "a row scroll wider than its view shows one at its bottom")
	right := proc(r: [4]f32) -> f32 {return r.x + r.z - px(4)}

	// the bar: a press below the thumb pages and presses no row
	testing.expect(t, ui_tree_pointer(&s, .Down, right(lr), lr.y + lr.w - px(10)), "the bar takes the press")
	ui_tree_pointer(&s, .Up, right(lr), lr.y + lr.w - px(10))
	paged := s.scroll[long].y
	testing.expectf(t, len(evs) == 0 && paged > lr.w * 0.5 && paged <= lr.w, "a track click pages (%v of a %v view) and presses no row (%d)", paged, lr.w, len(evs))
	uitt_frames(&s, &tree)
	uitt_check(t, &s, "paged")
	// a row left of the bar is still the row's
	ui_tree_pointer(&s, .Down, lr.x + px(20), lr.y + px(40))
	ui_tree_pointer(&s, .Up, lr.x + px(20), lr.y + px(40))
	testing.expect_value(t, len(evs), 1)
	// drag the thumb by its middle
	pos, length, _ := uit_bar_thumb(lr.w, room + lr.w, paged, lr.w - 2 * px(UIT_BAR_END))
	thumb_y := lr.y + px(UIT_BAR_END) + pos + length / 2
	testing.expect(t, ui_tree_pointer(&s, .Down, right(lr), thumb_y), "the thumb takes the press")
	ui_tree_pointer(&s, .Move, 5, 10_000, mods = held) // anywhere: the drag follows the pointer
	testing.expectf(t, abs(s.scroll[long].y - room) < 0.5, "dragged past the end: %v of %v", s.scroll[long].y, room)
	uitt_frames(&s, &tree)
	ui_tree_pointer(&s, .Move, 5, -10_000, mods = held)
	testing.expectf(t, long not_in s.scroll, "dragged past the start: %v", s.scroll[long])
	ui_tree_pointer(&s, .Up, 5, -10_000)
	ui_tree_pointer(&s, .Move, right(lr), lr.y + lr.w / 2, mods = held)
	testing.expectf(t, long not_in s.scroll && len(evs) == 1, "the release ends the drag")
	uitt_frames(&s, &tree)
	uitt_check(t, &s, "dragged")
	// across: the row scroll's thumb from its start to past its end
	bottom := wr.y + wr.w - px(4)
	testing.expect(t, ui_tree_pointer(&s, .Down, wr.x + px(10), bottom), "the bottom bar's thumb takes the press")
	ui_tree_pointer(&s, .Move, 10_000, bottom, mods = held)
	ui_tree_pointer(&s, .Up, 10_000, bottom)
	testing.expectf(t, abs(s.scroll[wide].x - wroom) < 0.5 && s.scroll[wide].y == 0 && len(evs) == 1, "dragged across: %v of %v", s.scroll[wide], wroom)
	uitt_frames(&s, &tree)
	// the wheel over the bar scrolls its list
	testing.expect(t, ui_tree_pointer(&s, .Wheel, right(lr), lr.y + px(20), dy = -2), "the wheel")
	testing.expect(t, s.scroll[long].y > 0, "the wheel over the bar scrolls")
	uitt_frames(&s, &tree)
	uitt_check(t, &s, "across")
}

// What is under a bar's track stays its own. In a list of full-width rows and a strip of tabs, both
// overflowing: a press on the track over a row or tab presses it and scrolls nothing; a drop there
// finds the row; only the thumb takes a press. A drag ends when the left button is no longer held
// (its release went elsewhere); another button's release does not end it. Two scroll areas sharing
// an edge: the inner one's thumb is the inner one's. Leaving the bar asks for a redraw (its hover).
@(test)
ui_tree_scrollbar_beside_content :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	press := uiir.builder_action(&b, "session.new")
	drop := uiir.builder_action(&b, "drop_row", `{"accept_drag":true}`, 2)
	uiir.builder_open(&b, {kind = .Row, layout = {w = {kind = .Grow}, h = {kind = .Grow}, gap = 16, align = 1}}, {key = "root"})
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Fixed, v = 300}, gap = 8}}, {key = "left"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 160}}}, {key = "rows"})
	for i in 0 ..< 40 do uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press, .Drop, drop), layout = {w = {kind = .Grow}, h = {kind = .Fixed, v = 30}}}, {key = fmt.tprintf("row:%d", i), text = fmt.tprintf("Row %d", i)})
	uiir.builder_close(&b)
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Row, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 40}}}, {key = "tabs"})
	uiir.builder_open(&b, {kind = .Tabs, layout = {gap = 4}}, {key = "strip"})
	for i in 0 ..< 30 do uiir.builder_leaf(&b, {kind = .Tab, events = uitt_ev(.Press, press), layout = {w = {kind = .Fixed, v = 60}, h = {kind = .Fixed, v = 40}}}, {key = fmt.tprintf("tab:%d", i), text = fmt.tprintf("Tab %d", i)})
	for _ in 0 ..< 3 do uiir.builder_close(&b)
	// an outer list whose last child is an inner list flush with its right edge
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 300}}}, {key = "outer"})
	uiir.builder_leaf(&b, {kind = .Text, layout = {h = {kind = .Fixed, v = 100}}}, {key = "head", text = "Head"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Grow}, h = {kind = .Fixed, v = 150}}}, {key = "inner"})
	for i in 0 ..< 30 do uiir.builder_leaf(&b, {kind = .Text, layout = {h = {kind = .Fixed, v = 30}}}, {key = fmt.tprintf("in:%d", i), text = fmt.tprintf("Line %d", i)})
	uiir.builder_close(&b)
	uiir.builder_leaf(&b, {kind = .Text, layout = {h = {kind = .Fixed, v = 400}}}, {key = "tail", text = "Tail"})
	for _ in 0 ..< 2 do uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	rows, tabs, outer, inner := uitt_id(&tree, "rows"), uitt_id(&tree, "tabs"), uitt_id(&tree, "outer"), uitt_id(&tree, "inner")
	rr, _ := uitt_box(&s, rows)
	tr, _ := uitt_box(&s, tabs)
	ir, _ := uitt_box(&s, inner)
	held := u32(sapp.MODIFIER_LMB)
	click :: proc(s: ^UI_Tree_State, x, y: f32) {ui_tree_pointer(s, .Down, x, y); ui_tree_pointer(s, .Up, x, y)}

	// a row under the track, well below the thumb: the row's press, its drop, no scroll
	x, y := rr.x + rr.z - px(4), rr.y + rr.w - px(15)
	click(&s, x, y)
	testing.expectf(t, len(evs) == 1 && rows not_in s.scroll, "the row under the track takes the press (%d events, %v)", len(evs), s.scroll[rows])
	at := ui_tree_drop_target(&s, x, y)
	testing.expectf(t, at != 0 && tree.nodes[at].id == uitt_id(&tree, "row:4"), "a drop on the track finds the row under it: %d", at)
	// a tab under the strip's track, right of its thumb: the tab's press, no scroll
	clear(&evs)
	x, y = tr.x + tr.z - px(30), tr.y + tr.w - px(3)
	click(&s, x, y)
	testing.expectf(t, len(evs) == 1 && evs[0].node == uitt_id(&tree, "tab:4") && tabs not_in s.scroll, "the tab under the track takes the press (%d events, %v)", len(evs), s.scroll[tabs])
	// the row list's thumb (back at its top) still drags, over a row
	top :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree, id: uiir.Node_Id) {delete_key(&s.scroll, id); uitt_frames(s, tree)}
	top(&s, &tree, rows)
	clear(&evs)
	testing.expect(t, ui_tree_pointer(&s, .Down, rr.x + rr.z - px(4), rr.y + px(10)), "the thumb takes the press")
	ui_tree_pointer(&s, .Move, rr.x, rr.y + rr.w * 0.5, mods = held)
	mid := s.scroll[rows].y
	testing.expectf(t, mid > 0 && len(evs) == 0, "the thumb over a row drags: %v, %d events", mid, len(evs))
	// another button's release does not end it
	ui_tree_pointer(&s, .Up, rr.x, rr.y, button = 1)
	ui_tree_pointer(&s, .Move, rr.x, rr.y + rr.w * 0.75, mods = held)
	testing.expectf(t, s.scroll[rows].y > mid, "a right release left the drag on: %v after %v", s.scroll[rows].y, mid)
	ui_tree_pointer(&s, .Up, rr.x, rr.y + rr.w * 0.75)
	// a move with the button up ends it (its release went to something else) and scrolls nothing
	top(&s, &tree, rows)
	ui_tree_pointer(&s, .Down, rr.x + rr.z - px(4), rr.y + px(10))
	ui_tree_pointer(&s, .Move, rr.x, rr.y + rr.w * 0.5, mods = held)
	dragged := s.scroll[rows].y
	ui_tree_pointer(&s, .Move, rr.x, rr.y)
	ui_tree_pointer(&s, .Move, rr.x, rr.y + 10_000, mods = held)
	testing.expectf(t, dragged > 0 && s.scroll[rows].y == dragged, "a move without the button ended the drag: %v, was %v", s.scroll[rows].y, dragged)
	uitt_frames(&s, &tree)
	uitt_check(t, &s, "drags")
	// the inner list's thumb, on the outer list's edge: the inner list's
	testing.expect(t, ui_tree_pointer(&s, .Down, ir.x + ir.z - px(4), ir.y + px(10)), "the inner thumb takes the press")
	ui_tree_pointer(&s, .Move, ir.x, ir.y + 10_000, mods = held)
	ui_tree_pointer(&s, .Up, ir.x, ir.y + 10_000)
	testing.expectf(t, s.scroll[inner].y > 0 && outer not_in s.scroll, "the inner list scrolled (%v), the outer did not (%v)", s.scroll[inner], s.scroll[outer])
	uitt_frames(&s, &tree)
	// hover: onto the bar, then off it to nothing: a redraw is asked for each time
	ui_tree_pointer(&s, .Move, ir.x + ir.z - px(4), ir.y + ir.w - px(10))
	app.redraw = false
	ui_tree_pointer(&s, .Move, UW - 2, UH - 2)
	testing.expect(t, app.redraw, "leaving the bar redraws it")
	uitt_check(t, &s, "inner")
}

// ---- reveal = "hover" ----

// UI-API.md: a node with reveal = "hover" keeps its place but is neither drawn nor hit until its
// scope, its parent, is hovered, holds the focus, is selected (or has a selected child) or holds
// the open popup's trigger; entering and leaving the scope asks for a redraw. Through the pointer
// path: a click where the node is lands on what is around it while it rests, on the node once shown.
@(test)
ui_tree_reveal_pointer :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	// with_menu: a bundled popup menu (the ⋯'s, once its press opened it); picked: the second row's
	// leading button selected
	mk :: proc(t: ^testing.T, with_menu, picked: bool) -> uiir.Tree {
		b := uitt_builder()
		row_press := uiir.builder_action(&b, "ui.intent", `{"name":"row"}`, 2)
		more_press := uiir.builder_action(&b, "ui.intent", `{"name":"more"}`, 2)
		close := uiir.builder_action(&b, "ui.intent", `{"name":"close"}`, 2)
		fixed :: proc(w, h: f32) -> uiir.Layout {return {w = {kind = .Fixed, v = w}, h = {kind = .Fixed, v = h}}}
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}, gap = 40}}, {key = "root"})
		for r in ([]string{"row", "srow"}) {
			uiir.builder_open(&b, {kind = .Row, events = uitt_ev(.Press, row_press), layout = fixed(400, 32)}, {key = r})
			uiir.builder_leaf(&b, {kind = .Text, flags = r == "srow" && picked ? {.Selected} : {}, layout = {w = {kind = .Grow}}}, {key = "pick", text = "Session"})
			uiir.builder_leaf(&b, {kind = .Button, style = {reveal = uiir.REVEAL_HOVER}, events = uitt_ev(.Press, more_press), layout = fixed(28, 28)}, {key = "more", text = "⋯"})
			uiir.builder_close(&b)
		}
		if with_menu {
			uiir.builder_open(&b, {kind = .Menu, events = uitt_ev(.Toggle, close)}, {key = "menu"})
			uiir.builder_leaf(&b, {kind = .Menu_Item, events = uitt_ev(.Press, close)}, {key = "rename", text = "Rename"})
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	tree := mk(t, false, false)
	defer uiir.tree_destroy(&tree)
	menu_tree := mk(t, true, false)
	defer uiir.tree_destroy(&menu_tree)
	picked := mk(t, false, true)
	defer uiir.tree_destroy(&picked)
	evs := make([dynamic]Uitt_Ev, context.temp_allocator)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	s.on_event, s.user = uitt_on_event, &evs
	uitt_frames(&s, &tree)
	row, srow := uitt_id(&tree, "row"), uitt_id(&tree, "srow")
	more := tree.nodes[uiir_find(&tree, "more")].id // the first row's
	smore := uiir.node_id_make("deckhand", srow, "more")
	rr, _ := uitt_box(&s, row)
	mr, mr_ok := uitt_box(&s, more)
	testing.expectf(t, mr_ok && mr.z > 0 && mr.x >= rr.x + rr.z * 0.5, "the ⋯ keeps its place at rest: %v in %v", mr, rr)
	outside :: proc(s: ^UI_Tree_State) {ui_tree_pointer(s, .Move, UW - 2, UH - 2)}
	// what a click at the ⋯'s centre pressed (its node, 0 for nothing); then (leave) the pointer
	// goes away again, as it came
	click_more :: proc(s: ^UI_Tree_State, evs: ^[dynamic]Uitt_Ev, r: [4]f32, leave := true) -> uiir.Node_Id {
		clear(evs)
		x, y := r.x + r.z / 2, r.y + r.w / 2
		ui_tree_pointer(s, .Down, x, y)
		ui_tree_pointer(s, .Up, x, y)
		if leave do outside(s)
		return len(evs) == 1 ? evs[0].node : 0
	}
	hits :: proc(id: uiir.Node_Id) -> bool {
		for h in surface_registry.hits do if h.node == id do return true
		return false
	}

	// at rest: the press goes to the row around it, the ⋯ has no hit region
	testing.expect(t, !hits(more) && !hits(smore), "at rest: no hit region")
	testing.expect_value(t, click_more(&s, &evs, mr), row)
	// the pointer onto the row (left of the ⋯): a redraw, then the ⋯ takes the click
	app.redraw = false
	ui_tree_pointer(&s, .Move, rr.x + 20, rr.y + rr.w / 2)
	testing.expect(t, app.redraw, "entering the row redraws it")
	app.redraw = false
	ui_tree_pointer(&s, .Move, rr.x + 40, rr.y + rr.w / 2)
	testing.expect(t, !app.redraw, "moving within the row asks for nothing")
	uitt_frames(&s, &tree)
	testing.expect(t, hits(more) && !hits(smore), "hovered: the ⋯ of that row only")
	testing.expect_value(t, click_more(&s, &evs, mr), more)
	uitt_check(t, &s, "hovered")
	// onto the hidden ⋯'s own place from outside: the row is hovered there too
	outside(&s)
	uitt_frames(&s, &tree)
	ui_tree_pointer(&s, .Move, mr.x + mr.z / 2, mr.y + mr.w / 2)
	uitt_frames(&s, &tree)
	testing.expectf(t, s.hover == more, "a still pointer on the ⋯ just shown hovers it (%x)", u64(s.hover))
	testing.expect_value(t, click_more(&s, &evs, mr, leave = false), more)
	// leaving: a redraw, and the row's again
	app.redraw = false
	outside(&s)
	testing.expect(t, app.redraw, "leaving the row redraws it")
	uitt_frames(&s, &tree)
	testing.expect_value(t, click_more(&s, &evs, mr), row)
	uitt_check(t, &s, "left")

	// the keyboard: Tab reaches it (in the focus order as before), and focused it is shown
	ui_tree_focus(&s, smore, keyboard = true)
	uitt_frames(&s, &tree)
	testing.expect(t, hits(smore) && !hits(more), "the second row's ⋯ focused: shown")
	testing.expect(t, uitt_key(&s, .TAB, sapp.MODIFIER_SHIFT) && s.focused == more, "Shift+Tab focuses the first row's ⋯ at rest")
	uitt_frames(&s, &tree)
	testing.expect(t, hits(more) && !hits(smore), "focused: shown; the one left: at rest")
	testing.expect_value(t, click_more(&s, &evs, mr), more)
	uitt_frames(&s, &tree) // the press took the focus back (a button)
	testing.expect(t, s.focused == 0 && !hits(more), "unfocused: at rest again")

	// selected: a row whose child is selected shows its ⋯; the same row unselected does not
	sr, _ := uitt_box(&s, smore)
	testing.expect_value(t, click_more(&s, &evs, sr), srow)
	uitt_frames(&s, &picked)
	testing.expect(t, hits(smore) && !hits(more), "a selected row's ⋯ only")
	testing.expect_value(t, click_more(&s, &evs, sr), smore)
	uitt_frames(&s, &tree)
	testing.expect(t, !hits(smore), "unselected: at rest")

	// its menu open: shown while the pointer is away, at rest once the menu closes
	ui_tree_pointer(&s, .Move, rr.x + 20, rr.y + rr.w / 2)
	uitt_frames(&s, &tree)
	testing.expect_value(t, click_more(&s, &evs, mr, leave = false), more)
	uitt_frames(&s, &menu_tree)
	testing.expect(t, s.popup == uitt_id(&menu_tree, "menu") && s.popup_trigger == more, "the ⋯ opened the menu")
	outside(&s)
	uitt_frames(&s, &menu_tree)
	testing.expect(t, hits(more) && !hits(smore), "its menu open: shown")
	app.redraw = false
	uitt_frames(&s, &tree)
	testing.expect(t, app.redraw, "the menu closing redraws")
	uitt_frames(&s, &tree)
	testing.expect(t, s.focused == more && hits(more), "the menu closed: the focus back on the ⋯, still shown")
	ui_tree_pointer(&s, .Down, UW - 2, UH - 2)
	ui_tree_pointer(&s, .Up, UW - 2, UH - 2)
	uitt_frames(&s, &tree)
	testing.expect(t, s.focused == 0 && !hits(more), "the focus elsewhere: at rest")
	uitt_check(t, &s, "menu")
}

// ui_draw (ui_draw_pass): a reveal node at rest that clips its children, scrolled out of its scroll
// area but still inside the window, has its own scissor empty: Clay's OverlayColorEnd falls inside
// the skipped range. The veil must still close there, or nothing after it in the layer is painted.
// Counts the texts ui_draw would paint (as ui_draw keeps its scissors), not a picture.
@(test)
ui_tree_reveal_veil_in_empty_scissor :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	b := uitt_builder()
	uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
	uiir.builder_open(&b, {kind = .Scroll, layout = {dir = .Column, w = {kind = .Fixed, v = 300}, h = {kind = .Fixed, v = 100}}}, {key = "list"})
	uiir.builder_leaf(&b, {kind = .Text}, {key = "top", text = "Top"})
	uiir.builder_leaf(&b, {kind = .Spacer, layout = {h = {kind = .Fixed, v = 200}}}, {key = "gap"})
	uiir.builder_open(&b, {kind = .Row, flags = {.Clip}, style = {reveal = uiir.REVEAL_HOVER}, layout = {w = {kind = .Fixed, v = 200}, h = {kind = .Fixed, v = 30}}}, {key = "hid"})
	uiir.builder_leaf(&b, {kind = .Text}, {key = "veiled", text = "Veiled"})
	uiir.builder_close(&b)
	uiir.builder_close(&b)
	uiir.builder_leaf(&b, {kind = .Text}, {key = "after", text = "After"})
	uiir.builder_close(&b)
	tree := uitt_finish(t, &b)
	defer uiir.tree_destroy(&tree)
	s: UI_Tree_State
	ui_tree_state_init(&s)
	defer ui_tree_state_destroy(&s)
	cmds, _, _ := uitt_frames(&s, &tree)
	hr, _ := uitt_box(&s, uitt_id(&tree, "hid"))
	testing.expectf(t, hr.y > px(100) && hr.y + hr.w < UH, "the hidden row is below the list's view, inside the window: %v", hr)
	painted := make([dynamic]string, context.temp_allocator)
	pass := UI_Draw_Pass{veils = make([dynamic]u32, context.temp_allocator)}
	stack := make([dynamic][4]f32, context.temp_allocator)
	starts, skipped := 0, 0
	for i in 0 ..< cmds.length {
		c := &cmds.internalArray[i]
		if c.commandType == .OverlayColorStart do starts += 1
		was := pass.skipping
		if !ui_draw_pass(&pass, c) {
			if was > 0 do skipped += 1
			continue
		}
		#partial switch c.commandType {
		case .ScissorStart: // as ui_draw keeps them
			next, visible := ui_scissor_intersection(stack[:], c.boundingBox)
			if !visible do pass.skipping = 1
			else do append(&stack, next)
		case .ScissorEnd:
			if len(stack) > 0 do pop(&stack)
		case .Text:
			append(&painted, string(c.renderData.text.stringContents.chars[:c.renderData.text.stringContents.length]))
		}
	}
	testing.expect(t, starts == 1 && skipped > 0, "the veil's start ran and its scissor was skipped (sometimes)")
	testing.expectf(t, len(pass.veils) == 0, "every veil closed: %d open", len(pass.veils))
	testing.expectf(t, len(painted) == 2 && painted[0] == "Top" && painted[1] == "After", "painted: %v", painted[:])
	// a scene's assert_drawn / assert_not_drawn agree with what is painted (script_drawn)
	testing.expect(t, script_drawn(cmds, "Top") && script_drawn(cmds, "After"), "assert_drawn: what is painted")
	testing.expect(t, !script_drawn(cmds, "Veiled"), "assert_not_drawn: a reveal node's text at rest")
}

// The pointer leaving the window (or the app no longer active) hovers nothing: the row's ⋯ goes
// back to rest at once, and a new tree laid out under the pointer's last place reveals nothing.
// Through the window's routing (ui_bridge_live_event), as main's events reach it.
@(test)
ui_tree_reveal_pointer_leave :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, order: [2]string) -> uiir.Tree {
		b := uitt_builder()
		press := uiir.builder_action(&b, "ui.intent", `{"name":"x"}`, 2)
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		for r in order {
			uiir.builder_open(&b, {kind = .Row, events = uitt_ev(.Press, press), layout = {w = {kind = .Fixed, v = 400}, h = {kind = .Fixed, v = 32}}}, {key = r})
			uiir.builder_leaf(&b, {kind = .Text, layout = {w = {kind = .Grow}}}, {key = "title", text = r})
			uiir.builder_leaf(&b, {kind = .Button, style = {reveal = uiir.REVEAL_HOVER}, events = uitt_ev(.Press, press), layout = {w = {kind = .Fixed, v = 28}, h = {kind = .Fixed, v = 28}}}, {key = "more", text = "⋯"})
			uiir.builder_close(&b)
		}
		uiir.builder_close(&b)
		return uitt_finish(t, &b)
	}
	tree, swapped := mk(t, {"a", "b"}), mk(t, {"b", "a"})
	defer uiir.tree_destroy(&tree)
	defer uiir.tree_destroy(&swapped)
	b: UI_Host_Bridge
	s := &b.tree_state
	ui_tree_state_init(s)
	defer ui_tree_state_destroy(s)
	prev := ui_bridge_live
	defer ui_bridge_live = prev
	ui_bridge_live = &b
	hits :: proc(id: uiir.Node_Id) -> bool {
		for h in surface_registry.hits do if h.node == id do return true
		return false
	}
	more_of :: proc(row: uiir.Node_Id) -> uiir.Node_Id {return uiir.node_id_make("deckhand", row, "more")}
	uitt_frames(s, &tree)
	a, bb := uitt_id(&tree, "a"), uitt_id(&tree, "b")
	ar, _ := uitt_box(s, a)
	for kind in ([]sapp.Event_Type{.MOUSE_LEAVE, .UNFOCUSED}) {
		ui_tree_pointer(s, .Move, ar.x + 20, ar.y + ar.w / 2)
		uitt_frames(s, &tree)
		testing.expectf(t, hits(more_of(a)) && s.hover != 0, "%v: hovered first", kind)
		app.redraw = false
		e := sapp.Event{type = kind}
		ui_bridge_live_event(&e)
		testing.expectf(t, app.redraw && s.hover == 0, "%v: a redraw, nothing hovered", kind)
		uitt_frames(s, &tree)
		testing.expectf(t, !hits(more_of(a)), "%v: the row's ⋯ at rest", kind)
		// another order under the pointer's last place: the other row is there now, and stays at rest
		uitt_frames(s, &swapped)
		testing.expectf(t, !hits(more_of(a)) && !hits(more_of(bb)), "%v: a relayout reveals nothing", kind)
		testing.expectf(t, s.hover == 0 && s.tip_since == {}, "%v: no tip starts", kind)
		uitt_frames(s, &tree)
		uitt_check(t, s, "leave")
	}
}
