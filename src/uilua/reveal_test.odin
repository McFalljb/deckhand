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
