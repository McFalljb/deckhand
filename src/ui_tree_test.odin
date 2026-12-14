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
import "core:mem"
import "core:os"
import "core:strings"
import "core:testing"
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
uitt_frame :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree, w := UW, h := UH, extra: proc() = nil) -> (cmds: clay.ClayArray(clay.RenderCommand), ok: bool, err: string) {
	uitt_frame_no += 1
	surface_registry_begin(uitt_frame_no)
	surface_registry.win = {0, 0, w, h}
	clay.SetLayoutDimensions({w, h})
	clay.BeginLayout()
	ok, err = ui_tree_build(s, tree, &surface_registry, {0, 0, w, h})
	if extra != nil do extra()
	cmds = clay.EndLayout(0)
	ui_tree_commit(s, cmds)
	return
}

// Two frames (the second lays text out at the widths the first found).
@(private = "file")
uitt_frames :: proc(s: ^UI_Tree_State, tree: ^uiir.Tree, extra: proc() = nil, h := UH) -> (clay.ClayArray(clay.RenderCommand), bool, string) {
	uitt_frame(s, tree, h = h, extra = extra)
	return uitt_frame(s, tree, h = h, extra = extra)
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
uitt_box :: proc(id: uiir.Node_Id, part := "uit") -> (r: [4]f32, found: bool) {
	d := clay.GetElementData(ui_tree_elem(id, part))
	if !d.found do return {}, false
	b := d.boundingBox
	return {b.x, b.y, b.width, b.height}, true
}

@(private = "file")
uitt_click :: proc(s: ^UI_Tree_State, id: uiir.Node_Id, button := 0) -> bool {
	r, ok := uitt_box(id)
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
			box, found := uitt_box(n.id)
			testing.expectf(t, found && vis && r == box, "%s: surface %d at %v (shown %v), its node at %v", name, n.surface.view, r, vis, box)
		}
		built += 1
		uiir.tree_destroy(&tree)
	}
	testing.expectf(t, built >= 3, "built %d vectors (full and patches)", built)
	testing.expect_value(t, ui_error_count, errs)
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
		r, _ := uitt_box(scroll)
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

		// Enter submits the draft as the event's value; the preset args stay the action's own
		ui_tree_text_input(&s, `{"session":99}`)
		testing.expect(t, uitt_key(&s, .ENTER), "Enter submits")
		if testing.expect_value(t, len(evs), 1) {
			e := evs[0]
			testing.expect_value(t, e.event, uiir.Event_Kind.Submit)
			testing.expect_value(t, e.args, `{"session":12}`)
			testing.expect(t, strings.contains(e.value, `{"session":99}`), "the typed value is the value")
			testing.expect_value(t, e.route, UI_Tree_Route.Command)
		}
		// composing: Enter is the input method's
		ui_tree_ime(&s, "にほ", 3)
		testing.expect(t, uitt_key(&s, .ENTER), "taken")
		testing.expect_value(t, len(evs), 1)
		ui_tree_text_input(&s, "日本")
		// leaving the field sends its change (the draft differs from its text)
		other := applied.nodes[uiir_find(&applied, "other")].id
		ui_tree_focus(&s, other)
		if testing.expect_value(t, len(evs), 2) {
			testing.expect_value(t, evs[1].event, uiir.Event_Kind.Change)
			testing.expect_value(t, evs[1].kind, UI_Tree_Action_Kind.Intent)
			testing.expect_value(t, evs[1].route, UI_Tree_Route.Event) // only .Core runs as a command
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
	box, _ := uitt_box(ed)
	testing.expect(t, vis, "shown")
	testing.expect_value(t, r, box)
	testing.expect_value(t, r.z, 300)
	testing.expect_value(t, r.w, 200)
	testing.expect_value(t, r.x, 10)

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
		box, found := uitt_box(native)
		if c.shown {
			testing.expectf(t, strings.contains(texts, UIT_NATIVE_APPROVAL), "%s: the host's words show", c.name)
			testing.expectf(t, found && box.z > 40 && box.w > 20, "%s: the native is laid out whole (%v)", c.name, box)
			testing.expectf(t, box.x >= 0 && box.y >= 0 && box.x + box.z <= UW && box.y + box.w <= UH, "%s: inside the window (%v)", c.name, box)
			// no scissor of the mod's node around it
			cmds_ := cmds
			gid := ui_tree_elem(tree.nodes[uiir_find(&tree, "guard")].id).id
			for k in 0 ..< cmds_.length {
				rc := clay.RenderCommandArray_Get(&cmds_, k)
				if rc.commandType == .ScissorStart && rc.id == gid do testing.expectf(t, false, "%s: the mod's node clips the native", c.name)
			}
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
uitt_confirm_node :: uiir.Node_Id(0xc0f1_0000_0000_0001)

// The host's confirmation bar: a protected layer above every tree layer (Modal_Prompt).
@(private = "file")
uitt_confirm :: proc() {
	id := clay.ID("uitt_confirm")
	surface_registry.elements[uitt_confirm_node] = id
	layer_open(.Modal_Prompt, uitt_confirm_node, false, false)
	if clay.UI(id)({layout = {sizing = {clay.SizingFixed(300), clay.SizingFixed(40)}}, backgroundColor = {1, 1, 1, 255}, floating = {attachTo = .Root, offset = {300, 300}, zIndex = i16(Layer.Modal_Prompt)}}) {}
	layer_close()
	hit_add({rect = {300, 300, 300, 40}, clip = {300, 300, 300, 40}, has_clip = true, node = uitt_confirm_node, owner = uitt_confirm_node})
}

@(test)
ui_tree_mod_dialog_never_blocks :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)
	if !uitt_setup(t) do return
	mk :: proc(t: ^testing.T, dialog_provider: u16) -> uiir.Tree {
		b := uitt_builder()
		press := uiir.builder_action(&b, "session.new")
		uiir.builder_open(&b, {kind = .Column, layout = {w = {kind = .Grow}, h = {kind = .Grow}}}, {key = "root"})
		uiir.builder_leaf(&b, {kind = .Button, events = uitt_ev(.Press, press)}, {key = "chrome_btn", text = "Chrome"})
		uiir.builder_leaf(&b, {kind = .Native, native = .Approval}, {key = "approve"})
		uiir.builder_open(&b, {kind = .Dialog, provider = dialog_provider, flags = {.Modal}, layout = {w = {kind = .Fixed, v = 500}, h = {kind = .Fixed, v = 300}}}, {key = "dlg", text = "Dialog"})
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
		uitt_frames(&s, &tree, extra = uitt_confirm)
		uitt_check(t, &s, bundled ? "bundled modal" : "mod modal")
		dlg := tree.nodes[uiir_find(&tree, "dlg")].id
		chrome := tree.nodes[uiir_find(&tree, "chrome_btn")].id
		blocking := false
		layer := Layer.Chrome
		for e in surface_registry.layers {
			if e.blocks_below do blocking = true
			if e.owner == dlg do layer = e.layer
		}
		r, _ := uitt_box(chrome)
		h := surface_hit(r.x + r.z / 2, r.y + r.w / 2)
		ch := surface_hit(450, 320)
		testing.expectf(t, ch != nil && ch.node == uitt_confirm_node, "%v: the host's confirmation bar above the dialog takes its points", bundled)
		db, _ := uitt_box(tree.nodes[uiir_find(&tree, "dlg_btn")].id)
		dh := surface_hit(db.x + db.z / 2, db.y + db.w / 2)
		testing.expectf(t, dh != nil && dh.node == tree.nodes[uiir_find(&tree, "dlg_btn")].id, "%v: the dialog's button is hit", bundled)
		if bundled {
			testing.expect(t, blocking && layer == .Modal, "a bundled modal dialog blocks what is below it")
			testing.expect(t, h == nil, "the chrome under a bundled modal is blocked")
			// focus stays within the blocking dialog
			for f in surface_registry.focus_order do testing.expectf(t, s.items[f].modal == dlg, "focus %x outside the modal dialog", u64(f))
		} else {
			testing.expect(t, !blocking, "a mod's modal dialog blocks nothing")
			testing.expect_value(t, layer, Layer.Popover)
			testing.expect(t, h != nil && h.node == chrome, "the chrome beside a mod's dialog still takes its points")
			scrims := 0
			for e in surface_registry.layers do if e.scrim do scrims += 1
			testing.expect_value(t, scrims, 0)
		}
	}
	testing.expect(t, surface_counters.blocked_stops > 0, "sometimes: a point stopped at the blocking layer")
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
	a, _ := uitt_box(id(&tree, "mine"))
	c, _ := uitt_box(id(&tree, "theirs"))
	ui_tree_pointer(&s, .Down, a.x + 2, a.y + 2)
	ui_tree_pointer(&s, .Up, c.x + 2, c.y + 2)
	testing.expect_value(t, len(evs), 5)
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
	want := []uiir.Node_Id{a, hb, bb, c, f, d}
	testing.expectf(t, len(order) == len(want), "focus order %v", order)
	if len(order) == len(want) do for k in 0 ..< len(want) do testing.expectf(t, order[k] == want[k], "focus order %d", k)
	// Tab and Shift+Tab wrap through the order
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
	h, ok := uitt_box(split, "uit.split")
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
	l, _ := uitt_box(split, "uit.pane")
	testing.expect(t, abs(l.z - 200) < 1, "the left pane is laid out at its ratio")
	uitt_key(&s, .END)
	testing.expect(t, abs(ui_tree_split_ratio(&s, split) - 0.9) < 0.07, "End: towards 0.9, within the right pane's min")
	uitt_check(t, &s, "split")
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
	uiir.builder_token(&b, "text", "rgb(1,2)")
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
