package uilua

import "core:fmt"
import "core:strings"
import "core:testing"
import lua "../lua_sandbox"
import "../uiir"

// UI-API.md: reveal takes "hover" (Style.reveal = REVEAL_HOVER), or false/nil for always shown;
// anything else, another string or another type, is refused naming the value, never ignored.
// Swept through a user component's render (the walker): every name another prop accepts, case
// and spacing variants of "hover", and the other Lua types.
@(test)
reveal_accepts_hover_only :: proc(t: ^testing.T) {
	value: string // JSON: what select hands render as p.v
	view :: proc(ud: rawptr, key: string) -> (string, bool) {
		if key != "v" do return "", false
		return (^string)(ud)^, true
	}
	vm, cerr := lua.ui_vm_create({ud = &value, view_fn = view})
	if !testing.expect_value(t, cerr, "") do return
	defer lua.ui_vm_destroy(vm)
	src := `return ui.component{
	select = function(v) return {v = v.v} end,
	render = function(p) return ui.row{key = "r", ui.button{key = "b", label = "x", reveal = p.v}} end,
}`
	if !testing.expect_value(t, lua.ui_vm_load(vm, "reveal", src, "user", "reveal.lua", context.temp_allocator), "") do return
	render :: proc(vm: ^lua.UI_VM) -> (reveal: u8, err: string) {
		frag, e, _ := lua.ui_vm_render(vm, {module = "reveal", component = "user.reveal", provider = "user", trust = .User, file = "reveal.lua"}, context.temp_allocator)
		if e != "" do return 0, e
		defer uiir.tree_destroy(&frag)
		for n in frag.nodes do if n.kind == .Button do return n.style.reveal, ""
		return 0, "no button"
	}

	strs := make([dynamic]string, context.temp_allocator)
	for list in ([][]string{lua.UI_TONE_NAMES[:], lua.UI_WEIGHT_NAMES[:], lua.UI_SIZE_NAMES[:], lua.UI_ALIGN_NAMES[:], lua.UI_MOTION_NAMES[:], lua.UI_NAV_NAMES[:], lua.UI_LIVE_NAMES[:], lua.UI_ROLE_NAMES[:], lua.UI_REVEAL_NAMES[:]}) {
		for s in list do append(&strs, s)
	}
	for s in ([]string{"Hover", "HOVER", " hover", "hover ", "hovered", "hover/1", "always", "focus", "true", "1", "none"}) do append(&strs, s)
	accepted, refused := 0, 0
	for s in strs {
		value = fmt.tprintf("%q", s)
		got, err := render(vm)
		if s == "hover" {
			testing.expectf(t, err == "" && got == uiir.REVEAL_HOVER, "reveal = %q: %d %q", s, got, err)
			accepted += 1
		} else {
			testing.expectf(t, strings.contains(err, "reveal = ") && strings.contains(err, fmt.tprintf("%q", s)) && strings.contains(err, "hover"), "reveal = %q refused naming it, got %q", s, err)
			refused += 1
		}
	}
	// the other types: false and nil are "always shown", the rest refused
	for c in ([][3]string{{"false", "", "0"}, {"null", "", "0"}, {"true", "true", ""}, {"1", "number", ""}, {"0", "number", ""}, {`{}`, "table", ""}, {`["hover"]`, "table", ""}}) {
		value = c[0]
		got, err := render(vm)
		if c[2] == "0" {
			testing.expectf(t, err == "" && got == 0, "reveal = %s: %d %q", c[0], got, err)
			accepted += 1
		} else {
			testing.expectf(t, strings.contains(err, fmt.tprintf("reveal = %s", c[1])), "reveal = %s refused, got %q", c[0], err)
			refused += 1
		}
	}
	hovers := 0
	for s in strs do if s == "hover" do hovers += 1
	testing.expect_value(t, accepted, hovers + 2) // sometimes: both sides ran
	testing.expect_value(t, refused, len(strs) - hovers + 5)
}

// UI-API.md: reveal is for small row actions. The walker refuses it on a node that floats, scrolls,
// stacks, splits or holds a surface (uiir.REVEAL_REFUSED) or clips (clip = true), and refuses any
// of those, a slot too, inside a reveal node; a tooltip inside one (the kit's icon button) and an
// elided text are fine, and so is any of them beside one. Each refusal names the kind.
@(test)
reveal_refused_on_and_inside_floating_scrolling_clipping :: proc(t: ^testing.T) {
	value: string
	view :: proc(ud: rawptr, key: string) -> (string, bool) {
		if key != "v" do return "", false
		return (^string)(ud)^, true
	}
	vm, cerr := lua.ui_vm_create({ud = &value, view_fn = view})
	if !testing.expect_value(t, cerr, "") do return
	defer lua.ui_vm_destroy(vm)
	Case :: struct {lua, want: string} // want: "" accepted, else a word the refusal holds
	cases := []Case {
		{`ui.dialog{key = "b", reveal = "hover"}`, "ui.dialog"},
		{`ui.menu{key = "b", reveal = "hover"}`, "ui.menu"},
		{`ui.tooltip{key = "b", reveal = "hover", "tip"}`, "ui.tooltip"},
		{`ui.scroll{key = "b", reveal = "hover"}`, "ui.scroll"},
		{`ui.virtual_list{key = "b", reveal = "hover", items = {}, render = function() return ui.text{"x"} end}`, "ui.virtual_list"},
		{`ui.stack{key = "b", reveal = "hover"}`, "ui.stack"},
		{`ui.split{key = "b", reveal = "hover"}`, "ui.split"},
		{`ui.surface{key = "b", reveal = "hover", kind = "terminal", view = 1}`, "ui.surface"},
		{`ui.row{key = "b", reveal = "hover", clip = true}`, "clip = true"},
		{`ui.row{key = "b", reveal = "hover", ui.dialog{key = "d"}}`, "ui.dialog inside"},
		{`ui.row{key = "b", reveal = "hover", ui.menu{key = "d"}}`, "ui.menu inside"},
		{`ui.row{key = "b", reveal = "hover", ui.column{key = "c", ui.scroll{key = "d"}}}`, "ui.scroll inside"},
		{`ui.row{key = "b", reveal = "hover", ui.stack{key = "d"}}`, "ui.stack inside"},
		{`ui.row{key = "b", reveal = "hover", ui.surface{key = "d", kind = "terminal", view = 1}}`, "ui.surface inside"},
		{`ui.row{key = "b", reveal = "hover", ui.slot("x")}`, "ui.slot inside"},
		{`ui.row{key = "b", reveal = "hover", ui.row{key = "c", clip = true}}`, "clip = true inside"},
		// fine: the kit's icon button (a tooltip child), an elided text, a nested reveal, anything beside one
		{`ui.button{key = "b", label = "x", reveal = "hover", ui.tooltip{key = "tip", "x"}}`, ""},
		{`ui.row{key = "b", reveal = "hover", ui.text{key = "t", "x", elide = "end"}, ui.button{key = "c", label = "y", reveal = "hover"}}`, ""},
		{`ui.row{key = "b", ui.button{key = "c", label = "y", reveal = "hover"}, ui.scroll{key = "s", clip = true}, ui.dialog{key = "d"}}`, ""},
	}
	src := strings.builder_make(context.temp_allocator)
	strings.write_string(&src, "local cases = {\n")
	for c in cases do fmt.sbprintf(&src, "\tfunction() return %s end,\n", c.lua)
	strings.write_string(&src, `}
return ui.component{
	select = function(v) return {v = v.v} end,
	render = function(p) return ui.row{key = "root", cases[p.v]()} end,
}`)
	if !testing.expect_value(t, lua.ui_vm_load(vm, "reveal_kinds", strings.to_string(src), "user", "reveal_kinds.lua", context.temp_allocator), "") do return
	accepted, refused := 0, 0
	for c, i in cases {
		value = fmt.tprintf("%d", i + 1)
		frag, err, _ := lua.ui_vm_render(vm, {module = "reveal_kinds", component = "user.reveal_kinds", provider = "user", trust = .User, file = "reveal_kinds.lua"}, context.temp_allocator)
		if err == "" do uiir.tree_destroy(&frag)
		if c.want == "" {
			testing.expectf(t, err == "", "%s: accepted, got %q", c.lua, err)
			accepted += 1
		} else {
			testing.expectf(t, strings.contains(err, "reveal") && strings.contains(err, c.want), "%s: refused naming %q, got %q", c.lua, c.want, err)
			refused += 1
		}
	}
	testing.expect_value(t, accepted, 3) // sometimes: both sides ran
	testing.expect_value(t, refused, len(cases) - 3)
}
