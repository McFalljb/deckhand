package main

// The gear's text size (Settings.text_size): the command (its JSON: tests/command-codec/golden.txt),
// saving and restoring it, the fonts it opens, proportional measuring at each size (text
// field caret and clicks, ellipsis), the gear's keyboard order. The window's layout invariants
// hold on every frame the tree lays out (surface_registry_check: ui_proof_test.odin).

import "base:runtime"
import "core:strings"
import "core:testing"
import "core"
import "uiir"

@(private = "file")
ts_fonts :: proc(size: core.Text_Size) -> bool {
	if font.pixels == nil {
		font.size = ATLAS_MIN
		font.pixels = make([]u8, ATLAS_MIN * ATLAS_MIN * 4)
	}
	state.settings.text_size = size
	return fonts_apply(theme_font_config(theme()), 1)
}

@(test)
text_size_command :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.persist = {}
	defer state.settings.text_size = .Default
	// anyone but a panel; unchanged = no new version
	v := state.version
	r := core.run_command(core.Set_Text_Size{.Large}, core.Caller{kind = .Script})
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, state.settings.text_size, core.Text_Size.Large)
	testing.expect_value(t, state.version, v + 1)
	core.run_command(core.Set_Text_Size{.Large}, core.Caller{kind = .Script})
	testing.expect_value(t, state.version, v + 1)
	g := core.run_command(core.Get_State{}, core.Caller{kind = .Script})
	testing.expect(t, strings.contains(g.data, `"text_size":"large"`), g.data)
	// the palette's actions
	testing.expect(t, action_by_id("text_small") != nil && action_by_id("text_large") != nil)
	action_run("text_medium")
	core.inbox_drain()
	testing.expect_value(t, state.settings.text_size, core.Text_Size.Medium)
}

@(test)
text_size_saved :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.persist = {}
	defer state.settings.text_size = .Default
	// the default is not written
	testing.expect(t, !strings.contains(core.workspace_json(), "text_size"), core.workspace_json())
	core.run_command(core.Set_Text_Size{.Large})
	saved := strings.clone(core.workspace_json())
	testing.expect(t, strings.contains(saved, `"text_size":"large"`), saved)
	state^ = core.State{}
	core.persist = {}
	err := core.workspace_restore(saved)
	testing.expect_value(t, err, "")
	testing.expect_value(t, state.settings.text_size, core.Text_Size.Large)
	// an unknown size is ignored (the default stays)
	state^ = core.State{}
	core.persist = {}
	bad, _ := strings.replace_all(saved, `"text_size":"large"`, `"text_size":"huge"`, context.temp_allocator)
	testing.expect_value(t, core.workspace_restore(bad), "")
	testing.expect_value(t, state.settings.text_size, core.Text_Size.Default)
}

@(test)
text_size_fonts :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.app_context = context
	defer {
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
	}
	body, small, width: [core.Text_Size]f32
	faces: [core.Text_Size]Face_Id
	cell_w, cell_h: [core.Text_Size]f32
	for size in core.Text_Size {
		if !testing.expect(t, ts_fonts(size), "fonts") do return
		testing.expect_value(t, font.sets[.UI].px, TYPE_UI_PX[size][0])
		testing.expect_value(t, font.sets[.UI_Small].px, TYPE_UI_PX[size][1])
		body[size], small[size] = text_line_height(.UI), text_line_height(.UI_Small)
		width[size] = text_width("Keyboard shortcuts", .UI)
		faces[size] = font.sets[.UI].faces[0]
		cell_w[size], cell_h[size] = font.cell_w, font.cell_h
		// proportional: narrow letters take less room than wide ones
		testing.expectf(t, text_width("iiiiiiii", .UI) < 0.6 * text_width("MMMMMMMM", .UI), "%v: proportional UI font", size)
		// the terminal's font is not the UI's
		testing.expectf(t, text_width("iiiiiiii", .Mono) == text_width("MMMMMMMM", .Mono), "%v: monospaced terminal font", size)
	}
	// bigger steps, bigger text; terminals keep their cells
	order := TEXT_SIZE_ORDER
	for i in 1 ..< len(order) {
		a, b := order[i - 1], order[i]
		testing.expectf(t, width[a] < width[b], "%v < %v: width %v %v", a, b, width[a], width[b])
		testing.expectf(t, body[a] <= body[b] && small[a] <= small[b], "%v <= %v: line heights", a, b)
		testing.expect_value(t, cell_w[b], cell_w[a])
		testing.expect_value(t, cell_h[b], cell_h[a])
	}
	// each size has its own face, so its own glyphs in the atlas (the raster
	// key holds the face)
	for a in core.Text_Size do for b in core.Text_Size do if a != b {
		testing.expectf(t, faces[a] != faces[b], "%v and %v share a face", a, b)
	}
}

// The text field's caret, selection and clicks measure prefixes of the
// shaped run, at every size; ellipsis cuts fit.
@(test)
text_size_field_math :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.app_context = context
	defer {
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
	}
	s := "Will it fit? Wide MW, thin il, ünïcödé"
	for size in core.Text_Size {
		if !testing.expect(t, ts_fonts(size), "fonts") do return
		prev := f32(-1)
		for _, off in s {
			x := text_width(s[:off], .UI)
			testing.expectf(t, x > prev || off == 0, "%v: prefix widths grow (%d)", size, off)
			prev = x
			// a click just right of a boundary lands on it
			testing.expectf(t, text_offset_at(s, x + 0.5, .UI) == off, "%v: click at %.1f -> %d, want %d", size, x + 0.5, text_offset_at(s, x + 0.5, .UI), off)
		}
		testing.expect_value(t, text_offset_at(s, text_width(s, .UI) + 10, .UI), len(s))
		// rune prefixes (text_prefix_width) match byte prefixes
		testing.expect_value(t, text_prefix_width(s, 4, .UI), text_width(s[:4], .UI))
		// proportional: "il" is narrower than "MW"
		testing.expect(t, text_width("il", .UI) < text_width("MW", .UI))
		// ellipsis: the cut fits and ends in "…"
		for max_w in ([]f32{40, 80, 120}) {
			c := text_clip(s, max_w, .UI)
			testing.expectf(t, text_width(c, .UI) <= max_w + 0.5, "%v: %q is %.1f wide, room %.0f", size, c, text_width(c, .UI), max_w)
			testing.expect(t, strings.has_suffix(c, "…"))
		}
	}
}

// A size change reaches the layout at once: Clay's cached text widths are measured again (every
// one-line text the window lays out is as wide as its font now measures it).
@(test)
text_size_relayout :: proc(t: ^testing.T) {
	context.allocator = tk_window_reset()
	state.layout.left_open = true
	state.layout.right_open = true
	core.app_context = context
	app.dpi = 1
	defer {
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
	}
	if !testing.expect(t, ts_fonts(.Default), "fonts") do return
	if ui_memory == nil do ui_init()
	// the texts laid out, and how many of them are as wide as their font measures them now
	texts :: proc() -> (n, match: int) {
		cmds := ui_layout(1400, 860)
		for i in 0 ..< cmds.length {
			c := &cmds.internalArray[i]
			if c.commandType != .Text do continue
			td := c.renderData.text
			str := strings.trim_space(string(td.stringContents.chars[:td.stringContents.length]))
			if len(str) < 3 do continue
			n += 1
			if abs(c.boundingBox.width - text_w(str, td.fontId)) < 0.5 do match += 1
		}
		return
	}
	n0, _ := texts() // measured at the default size
	for size in ([]core.Text_Size{.Large, .Small, .Default}) {
		ts_fonts(size)
		_, _ = texts() // the settle pass
		n, match := texts()
		testing.expectf(t, n > 0 && n0 > 0, "%v: texts laid out", size)
		testing.expectf(t, match * 10 >= n * 9, "%v: %d of %d texts as wide as the font measures them", size, match, n)
	}
}

// Section headers use the UI font's semibold face (SF Pro has one): between
// regular and bold, its own face; a family without one uses bold.
@(test)
semibold_headers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.app_context = context
	defer fonts_apply(theme_font_config(theme()), 1)
	if !testing.expect(t, ts_fonts(.Default), "fonts") do return
	for kind in ([]Font_Kind{.UI, .UI_Small}) {
		set := &font.sets[kind]
		s := "PROJECTS Notifications"
		reg, semi, bold := text_width(s, kind), text_width(s, kind, semibold = true), text_width(s, kind, bold = true)
		when TEXT_BACKEND == "coretext" {
			testing.expectf(t, set.faces[4] != set.faces[0] && set.faces[4] != set.faces[1], "%v: a semibold face of its own", kind)
			testing.expectf(t, reg < semi && semi < bold, "%v: widths regular %.1f < semibold %.1f < bold %.1f", kind, reg, semi, bold)
		} else {
			testing.expect_value(t, set.faces[4], set.faces[1])
		}
		// the fontId bit reaches measuring
		testing.expect_value(t, text_w(s, u16(kind) | WEIGHT_HEADER), semi)
	}
}

// The type scale (POLISH-V2.md, UI-API.md `size`): every encodable font kind and weight survives
// the Clay fontId; medium is a face of its own between regular and semibold; caption < body <
// title < heading < display at every text size; an explicit size wins over tone, unset quiet
// text stays caption, and weight medium is the medium face.
@(test)
type_scale :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	state^ = core.State{}
	core.app_context = context
	defer {
		state.settings.text_size = .Default
		fonts_apply(theme_font_config(theme()), 1)
	}
	// the fontId sweep: 7 kinds x 32 flag sets
	KINDS :: [?]struct {id: u16, kind: Font_Kind} {
		{FONT_UI, .UI}, {FONT_UI_SMALL, .UI_Small}, {FONT_MONO, .Mono}, {FONT_UI_HEADING, .UI_Heading},
		{FONT_UI_TITLE, .UI_Title}, {FONT_UI_DISPLAY, .UI_Display}, {FONT_MONO_SMALL, .Mono_Small},
	}
	FLAGS :: [5]u16{FONT_BOLD, FONT_ITALIC, FONT_SEMIBOLD, FONT_TABULAR, FONT_MEDIUM}
	for k in KINDS do for bits in 0 ..< 32 {
		id := k.id
		for f, i in FLAGS do if bits & (1 << uint(i)) != 0 do id |= f
		kind, bold := font_id_split(id)
		want := k.kind
		if id & FONT_TABULAR != 0 && (want == .UI || want == .UI_Small) do want = want == .UI_Small ? .Tabular_Small : .Tabular
		testing.expectf(t, kind == want && bold == (id & FONT_BOLD != 0), "fontId %d: %v bold %v, want %v", id, kind, bold, want)
		testing.expect_value(t, font_id_italic(id), id & FONT_ITALIC != 0)
		testing.expect_value(t, font_id_semibold(id), id & FONT_SEMIBOLD != 0)
		testing.expect_value(t, font_id_medium(id), id & FONT_MEDIUM != 0)
	}
	for size in core.Text_Size {
		if !testing.expect(t, ts_fonts(size), "fonts") do return
		order := [?]Font_Kind{.UI_Small, .UI, .UI_Title, .UI_Heading, .UI_Display}
		for i in 1 ..< len(order) {
			testing.expectf(t, font.sets[order[i - 1]].px < font.sets[order[i]].px, "%v: %v < %v", size, order[i - 1], order[i])
		}
		testing.expect_value(t, font.sets[.UI_Title].px, font.sets[.UI].px + 2)
		testing.expect_value(t, font.sets[.UI_Display].px, font.sets[.UI].px + 11)
	}
	if !testing.expect(t, ts_fonts(.Default), "fonts") do return
	s := "Defaults for new tabs"
	reg, med, semi := text_width(s, .UI), text_width(s, .UI, medium = true), text_width(s, .UI, semibold = true)
	when TEXT_BACKEND == "coretext" {
		set := &font.sets[.UI]
		testing.expect(t, set.faces[5] != set.faces[0] && set.faces[5] != set.faces[4], "a medium face of its own")
		testing.expectf(t, reg < med && med < semi, "widths regular %.1f < medium %.1f < semibold %.1f", reg, med, semi)
	}
	testing.expect_value(t, text_w(s, FONT_UI | FONT_MEDIUM), med)
	// uit_weight: size over tone; unset quiet text is caption; medium weight is the medium face
	node :: proc(size, tone, weight: u8) -> uiir.Node {
		n: uiir.Node
		n.kind, n.style.size, n.style.tone, n.style.weight = .Text, size, tone, weight
		return n
	}
	CASES :: [?]struct {size, tone, weight: u8, kind: Font_Kind} {
		{0, 0, 0, .UI}, {0, 3, 0, .UI_Small}, {0, 2, 0, .UI_Small}, {2, 3, 0, .UI}, {1, 0, 0, .UI_Small},
		{3, 0, 2, .UI_Title}, {4, 3, 3, .UI_Heading}, {5, 0, 0, .UI_Display},
	}
	for c in CASES {
		n := node(c.size, c.tone, c.weight)
		id := uit_weight(&n)
		kind, _ := font_id_split(id)
		testing.expectf(t, kind == c.kind, "size %d tone %d: %v, want %v", c.size, c.tone, kind, c.kind)
		testing.expect_value(t, font_id_medium(id), c.weight == 2)
		testing.expect_value(t, font_id_semibold(id), c.weight == 3)
	}
}
