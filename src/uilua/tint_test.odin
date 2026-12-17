package uilua

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import lua "../lua_sandbox"
import "../uiir"

// UI-API.md: bg, fg and border take a theme token or "<token>/<NN>", that token at NN percent
// (1..99); an unknown token or a bad suffix is refused like an unknown token always was, and
// radius takes a token only. Swept over every token of a real theme and NN in 0..100, through
// a user component's render (the walker), not the parser alone.
@(test)
tint_props_accept_known_tokens_at_1_to_99 :: proc(t: ^testing.T) {
	data, read_err := os.read_entire_file(UI_DIR + "/deckhand/themes/study06.lua", context.temp_allocator)
	if !testing.expect(t, read_err == nil) do return
	theme_vm, _ := lua.ui_vm_create({trusted = true})
	defer lua.ui_vm_destroy(theme_vm)
	testing.expect_value(t, lua.ui_vm_load(theme_vm, "theme", string(data), BUNDLED_PROVIDER, "study06.lua", context.temp_allocator), "")
	tokens, terr := lua.ui_vm_theme_tokens(theme_vm, "theme", "dark")
	if !testing.expect_value(t, terr, "") do return
	defer lua.ui_vm_tokens_free(tokens)

	value: string // what select hands render as p.v
	view :: proc(ud: rawptr, key: string) -> (string, bool) {
		if key != "v" do return "", false
		return fmt.tprintf("%q", (^string)(ud)^), true
	}
	vm, cerr := lua.ui_vm_create({ud = &value, view_fn = view})
	if !testing.expect_value(t, cerr, "") do return
	defer lua.ui_vm_destroy(vm)
	src := `return ui.component{
	select = function(v) return {v = v.v} end,
	render = function(p) return ui.text{key = "t", "x", [PROP] = p.v} end,
}`
	for prop in ([]string{"bg", "fg", "border", "radius"}) {
		module := fmt.tprintf("tint_%s", prop)
		code, _ := strings.replace_all(src, "PROP", fmt.tprintf("%q", prop), context.temp_allocator)
		if !testing.expect_value(t, lua.ui_vm_load(vm, module, code, "user", "tint.lua", context.temp_allocator), "") do return
	}
	render :: proc(vm: ^lua.UI_VM, prop: string, tokens: [][2]string) -> (tok: uiir.Token, pct: u8, err: string) {
		frag, e, _ := lua.ui_vm_render(vm, {module = fmt.tprintf("tint_%s", prop), component = "user.tint", provider = "user", trust = .User, file = "tint.lua", tokens = tokens}, context.temp_allocator)
		if e != "" do return 0, 0, e
		defer uiir.tree_destroy(&frag)
		st := frag.nodes[frag.root].style
		switch prop {
		case "bg": return st.bg, st.bg_alpha, ""
		case "fg": return st.fg, st.fg_alpha, ""
		case "border": return st.border, st.border_alpha, ""
		}
		return st.radius, 0, ""
	}

	accepted, refused := 0, 0
	for name, i in tokens {
		for prop in ([]string{"bg", "fg", "border", "radius"}) {
			// the plain name keeps working, as the theme gives it
			value = name[0]
			tok, pct, err := render(vm, prop, tokens)
			testing.expectf(t, err == "" && int(tok) == i + 1 && pct == 0, "%s = %q: %v %d %q", prop, value, tok, pct, err)
			for v in 0 ..= 100 {
				value = fmt.tprintf("%s/%d", name[0], v)
				tok, pct, err = render(vm, prop, tokens)
				want := prop != "radius" && v >= 1 && v <= 99
				if want {
					testing.expectf(t, err == "" && int(tok) == i + 1 && int(pct) == v, "%s = %q: %v %d %q", prop, value, tok, pct, err)
					accepted += 1
				} else {
					testing.expectf(t, strings.contains(err, "is not a theme token"), "%s = %q refused, got %q", prop, value, err)
					refused += 1
				}
			}
		}
		if i % 16 == 0 do free_all(context.temp_allocator)
	}
	// unknown tokens and malformed suffixes: refused whatever the number
	for bad in ([]string{"nope/12", "nope", "accent/", "/", "/12", "accent/x", "accent/07", "accent/12/3", "accent/1.5", "accent/-1", "accent//12", "accent /12"}) {
		value = bad
		for prop in ([]string{"bg", "fg", "border"}) {
			_, _, err := render(vm, prop, tokens)
			testing.expectf(t, strings.contains(err, "is not a theme token") && strings.contains(err, bad), "%s = %q refused with the value named, got %q", prop, bad, err)
			refused += 1
		}
	}
	testing.expect_value(t, accepted, len(tokens) * 3 * 99) // sometimes: every accepted form ran
	testing.expect(t, refused > len(tokens) * 4 * 2)
}
