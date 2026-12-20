package uilua

// The UI API contract (W13): ui/api.lua, docs/UI-API.md and the Odin agree.
// Requirement (docs/UI-API.md, first paragraph): every node kind and its ui.* constructor, every
// prop the walker reads, every ui / deck / deck.ui / deck.actions / deck.timer function, every
// ui.component field the host reads, every surface and native kind, event, profile, trust,
// enum value (tones, weights, aligns, motions, navs, lives, roles, action and view kinds) and
// every theme token is listed in ui/api.lua exactly as the Odin defines it and named in
// docs/UI-API.md. The lists the Odin declares are compared directly; the walker's props and the
// component fields are read from ui_vm.odin's own source, so a prop added there without
// api.lua fails here. A deliberately dropped entry is caught (list_diff bites).

import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:testing"
import lua "../lua_sandbox"
import "../uiir"

@(private = "file")
UI_VM_SRC :: #directory + "/../lua_sandbox/ui_vm.odin"
@(private = "file")
RELOAD_SRC :: #directory + "/reload.odin"
@(private = "file")
DOC :: #directory + "/../../docs/UI-API.md"
// Set by constructors, not props a component passes.
@(private = "file")
INTERNAL_FIELDS := [?]string{"t", "_line", "id", "slot"}

// "" when got and want hold the same strings in the same order, else what differs.
@(private = "file")
list_diff :: proc(got, want: []string) -> string {
	b := strings.builder_make(context.temp_allocator)
	for w in want do if !slice.contains(got, w) do fmt.sbprintf(&b, "missing %q; ", w)
	for g in got do if !slice.contains(want, g) do fmt.sbprintf(&b, "extra %q; ", g)
	if strings.builder_len(b) == 0 && !slice.equal(got, want) do fmt.sbprintf(&b, "order %v, want %v", got, want)
	return strings.to_string(b)
}

@(private = "file")
api_vm :: proc(t: ^testing.T) -> ^lua.UI_VM {
	data, err := os.read_entire_file(UI_DIR + "/api.lua", context.temp_allocator)
	testing.expect(t, err == nil, "reads ui/api.lua")
	vm, verr := lua.ui_vm_create({})
	testing.expect_value(t, verr, "")
	testing.expect_value(t, lua.ui_vm_load(vm, API_FILE, string(data), BUNDLED_PROVIDER, API_FILE, context.temp_allocator), "")
	return vm
}

@(private = "file")
api_list :: proc(t: ^testing.T, vm: ^lua.UI_VM, field: string) -> []string {
	got, ok := lua.ui_vm_module_strings(vm, API_FILE, field, context.temp_allocator)
	testing.expectf(t, ok, "api.lua has %s", field)
	return got
}

// The quoted names in src right after any of the prefixes (`ui_field(L, idx, "` …), sorted,
// unique, skip left out (temp).
@(private = "file")
source_names :: proc(src: string, prefixes: []string, skip: []string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	for p in prefixes {
		rest := src
		for {
			i := strings.index(rest, p)
			if i < 0 do break
			rest = rest[i + len(p):]
			j := strings.index_byte(rest, '"')
			if j <= 0 do continue
			name := rest[:j]
			if !slice.contains(skip, name) && !slice.contains(out[:], name) do append(&out, name)
		}
	}
	slice.sort(out[:])
	return out[:]
}

// Read the dispatch itself (including on_<event>), not the error strings or node kinds.
// Also catch direct field probes added outside the dispatch.
@(private = "file")
walker_props :: proc(t: ^testing.T) -> []string {
	data, err := os.read_entire_file(UI_VM_SRC, context.temp_allocator)
	testing.expect(t, err == nil, "reads ui_vm.odin")
	src := string(data)
	a := strings.index(src, "ui_node_props :: proc")
	b, c := strings.index(src, "ui_walk_node :: proc"), strings.index(src, "ui_top_string :: proc")
	if !testing.expect(t, a > 0 && b > a && c > b, "node prop dispatch and walk source") do return nil
	out := make([dynamic]string, context.temp_allocator)
	append(&out, ..source_names(src[a:b], {`case "`}, INTERNAL_FIELDS[:]))
	for name in uiir.EVENT_NAMES {
		field := fmt.tprintf("on_%s", name)
		testing.expectf(t, slice.contains(out[:], field), "the walker dispatches %s", field)
	}
	probes := source_names(src[a:c], {`ui_field(L, idx, "`, `ui_get_str(L, idx, "`, `lua_getfield(L, idx, "`}, INTERNAL_FIELDS[:])
	for f in probes do if !slice.contains(out[:], f) do append(&out, f)
	// The action table's own keys are not node props; in particular, its kind
	// must not hide a missing "kind" case for surface/native nodes.
	events := source_names(src[b:c], {`ui_field(L, ev, "`, `ui_get_str(L, ev, "`}, {"action", "args", "kind"})
	for f in events do if !slice.contains(out[:], f) do append(&out, f)
	slice.sort(out[:])
	return out[:]
}

// What the host reads from a ui.component{} table: ui_vm.odin's spec fields and reload.odin's api.
@(private = "file")
component_fields_read :: proc(t: ^testing.T) -> []string {
	vm_src, _ := os.read_entire_file(UI_VM_SRC, context.temp_allocator)
	re_src, _ := os.read_entire_file(RELOAD_SRC, context.temp_allocator)
	out := make([dynamic]string, context.temp_allocator)
	append(&out, ..source_names(string(vm_src), {`ui_field(L, spec, "`, `ui_field(L, -1, "`}, {"t", "appearance"}))
	append(&out, ..source_names(string(re_src), {`ui_vm_module_int(vm, f.path, "`}, nil))
	slice.sort(out[:])
	return out[:]
}

@(test)
api_lua_matches_the_odin :: proc(t: ^testing.T) {
	vm := api_vm(t)
	defer lua.ui_vm_destroy(vm)
	check :: proc(t: ^testing.T, vm: ^lua.UI_VM, field: string, want: []string) {
		d := list_diff(api_list(t, vm, field), want)
		testing.expectf(t, d == "", "api.lua %s drifted from the Odin: %s", field, d)
	}
	// the constructors: every node kind but Slot (ui.slot is its own) has one
	ctors := make([dynamic]string, context.temp_allocator)
	for k in uiir.Node_Kind do if k != .None && k != .Slot do append(&ctors, uiir.NODE_KIND_NAMES[k])
	made := make([dynamic]string, context.temp_allocator)
	for k in lua.UI_NODE_CTORS do append(&made, uiir.NODE_KIND_NAMES[k])
	testing.expectf(t, list_diff(made[:], ctors[:]) == "", "UI_NODE_CTORS covers every node kind but slot: %s", list_diff(made[:], ctors[:]))
	check(t, vm, "node_kinds", slice.enumerated_array(&uiir.NODE_KIND_NAMES)[1:])
	check(t, vm, "surface_kinds", slice.enumerated_array(&uiir.SURFACE_KIND_NAMES)[1:])
	check(t, vm, "native_kinds", slice.enumerated_array(&uiir.NATIVE_KIND_NAMES)[1:])
	check(t, vm, "events", slice.enumerated_array(&uiir.EVENT_NAMES))
	check(t, vm, "trusts", slice.enumerated_array(&uiir.TRUST_NAMES))
	check(t, vm, "profiles", uiir.PROFILE_NAMES[:])
	check(t, vm, "tones", lua.UI_TONE_NAMES[1:])
	check(t, vm, "weights", lua.UI_WEIGHT_NAMES[1:])
	check(t, vm, "sizes", lua.UI_SIZE_NAMES[1:])
	check(t, vm, "aligns", lua.UI_ALIGN_NAMES[1:])
	check(t, vm, "motions", lua.UI_MOTION_NAMES[1:])
	check(t, vm, "reveals", lua.UI_REVEAL_NAMES[1:])
	check(t, vm, "navs", lua.UI_NAV_NAMES[1:])
	check(t, vm, "lives", lua.UI_LIVE_NAMES[1:])
	check(t, vm, "roles", lua.UI_ROLE_NAMES[1:])
	check(t, vm, "action_kinds", lua.UI_ACTION_KIND_NAMES[:])
	check(t, vm, "view_kinds", lua.UI_VIEW_KIND_NAMES[1:])
	check(t, vm, "ui_functions", lua.UI_FUNCTION_NAMES[:])
	check(t, vm, "deck_functions", lua.UI_DECK_NAMES[:])
	check(t, vm, "deck_ui", lua.UI_DECK_UI_NAMES[:])
	check(t, vm, "deck_actions", lua.UI_DECK_ACTIONS_NAMES[:])
	check(t, vm, "deck_timer", lua.UI_DECK_TIMER_NAMES[:])
	check(t, vm, "props", walker_props(t))
	// the component fields: the Odin list is what the host reads (sorted, they agree)
	fields := slice.clone(lua.UI_COMPONENT_FIELDS[:], context.temp_allocator)
	slice.sort(fields)
	testing.expectf(t, list_diff(component_fields_read(t), fields) == "", "UI_COMPONENT_FIELDS is what the host reads: %s", list_diff(component_fields_read(t), fields))
	check(t, vm, "component_fields", lua.UI_COMPONENT_FIELDS[:])
	pkg := bundled_pkg(t)
	defer package_destroy(&pkg)
	// Stock slots come from the bundled layouts; repeated placements count once.
	slots := make([dynamic]string, context.temp_allocator)
	for f in pkg.files {
		for name in source_names(f.source, {`ui.slot("`}, slots[:]) do append(&slots, name)
	}
	slice.sort(slots[:])
	stock := api_list(t, vm, "slots")
	slice.sort(stock)
	testing.expect_value(t, list_diff(stock, slots[:]), "")

	// the theme tokens: the default theme's names, in both appearances
	tvm, _ := lua.ui_vm_create({})
	defer lua.ui_vm_destroy(tvm)
	for f in pkg.files do if f.path == "deckhand/themes/study06.lua" {
		testing.expect_value(t, lua.ui_vm_load(tvm, f.path, f.source, f.provider, f.path, context.temp_allocator), "")
		for appearance in ([]string{"dark", "light"}) {
			toks, _ := lua.ui_vm_theme_tokens(tvm, f.path, appearance, context.temp_allocator)
			names := make([]string, len(toks), context.temp_allocator)
			for x, i in toks do names[i] = x[0]
			check(t, vm, "tokens", names)
		}
	}
	// the bite: a list missing one entry, or one too many, is caught
	nk := slice.enumerated_array(&uiir.NODE_KIND_NAMES)[1:]
	testing.expect(t, list_diff(nk[:len(nk) - 1], nk) != "", "a dropped node kind is caught")
	testing.expect(t, list_diff(lua.UI_DECK_UI_NAMES[:], lua.UI_DECK_UI_NAMES[1:]) != "", "an extra deck.ui method is caught")
}

// Seed every projection so a missing value cannot masquerade as an access denial.
@(test)
api_selector_access :: proc(t: ^testing.T) {
	vm := api_vm(t)
	defer lua.ui_vm_destroy(vm)
	bundled := api_list(t, vm, "bundled_selectors")
	h: Host
	host_init(&h)
	defer host_destroy(&h)
	// Private web projection: third-party mod VMs use the untrusted path (bundled_view = false);
	// local UI (.Bundled and .User) may read it.
	assert(host_set_view(&h, "queued_answers", `{"private":true}`))
	for trusted in ([]bool{false, true}) {
		h.bundled_view = trusted
		text, ok := host_view_fn(&h, "queued_answers")
		testing.expect_value(t, ok, trusted)
		testing.expect_value(t, text != "", trusted)
	}
	for name in api_list(t, vm, "selectors") {
		testing.expect(t, host_set_view(&h, name, `{}`))
		for trusted in ([]bool{false, true}) {
			h.bundled_view = trusted
			text, ok := host_view_fn(&h, name)
			allowed := trusted || !slice.contains(bundled, name)
			testing.expectf(t, ok == allowed && (text != "") == allowed, "%s: bundled=%v, expected access=%v", name, trusted, allowed)
		}
	}
}

// The functions really registered on ui, deck, deck.ui, deck.actions and deck.timer (every key
// of the tables behind the read-only proxies) are exactly what api.lua lists (and the Odin lists
// it is checked against): nothing unlisted is registered, nothing listed is missing.
@(test)
api_runtime_tables_are_exactly_the_lists :: proc(t: ^testing.T) {
	vm := api_vm(t)
	defer lua.ui_vm_destroy(vm)
	cvm, _ := lua.ui_vm_create({})
	defer lua.ui_vm_destroy(cvm)
	sorted :: proc(xs: []string) -> []string {
		out := slice.clone(xs, context.temp_allocator)
		slice.sort(out)
		return out
	}
	ui_names := make([dynamic]string, context.temp_allocator)
	for k in uiir.Node_Kind do if k != .None && k != .Slot do append(&ui_names, uiir.NODE_KIND_NAMES[k])
	append(&ui_names, ..api_list(t, vm, "ui_functions"))
	groups := [?]struct {
		table: string,
		want:  []string,
	} {
		{"ui", ui_names[:]},
		{"deck", api_list(t, vm, "deck_functions")},
		{"deck.ui", api_list(t, vm, "deck_ui")},
		{"deck.actions", api_list(t, vm, "deck_actions")},
		{"deck.timer", api_list(t, vm, "deck_timer")},
	}
	for g in groups {
		got, ok := lua.ui_vm_api_functions(cvm, g.table, context.temp_allocator)
		testing.expectf(t, ok, "%s is a table behind a proxy", g.table)
		d := list_diff(got, sorted(g.want))
		testing.expectf(t, d == "", "%s registers exactly what api.lua lists: %s", g.table, d)
	}
	// the bite: the enumeration sees a function added behind the lists' back
	got, _ := lua.ui_vm_api_functions(cvm, "deck", context.temp_allocator)
	testing.expect(t, list_diff(got, sorted(lua.UI_DECK_NAMES[1:])) != "", "an unlisted deck function is caught")
	_, ok := lua.ui_vm_api_functions(cvm, "deck.nosuch", context.temp_allocator)
	testing.expect(t, !ok, "no such table")
}

// Every function api.lua names exists in a component's VM, as a function (and nothing called
// so is missing): ui.<ctor>, ui.<fn>, deck.<fn>, deck.ui.<fn>, deck.actions.<fn>, deck.timer.<fn>.
@(test)
api_functions_exist_at_runtime :: proc(t: ^testing.T) {
	vm := api_vm(t)
	defer lua.ui_vm_destroy(vm)
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, "local missing = {}\nlocal function need(v, name) if type(v) ~= 'function' then missing[#missing + 1] = name end end\n")
	for k in uiir.Node_Kind do if k != .None && k != .Slot do fmt.sbprintf(&b, "need(ui.%s, 'ui.%s')\n", uiir.NODE_KIND_NAMES[k], uiir.NODE_KIND_NAMES[k])
	groups := [?]struct {
		prefix, field: string,
	}{{"ui", "ui_functions"}, {"deck", "deck_functions"}, {"deck.ui", "deck_ui"}, {"deck.actions", "deck_actions"}, {"deck.timer", "deck_timer"}}
	for g in groups do for name in api_list(t, vm, g.field) do fmt.sbprintf(&b, "need(%s.%s, '%s.%s')\n", g.prefix, name, g.prefix, name)
	for removed in ([]string{"deck.ui.layout", "deck.ui.theme", "deck.ui.command", "deck.ui.keybinding", "deck.actions.list", "ui.virtual_list"}) {
		fmt.sbprintf(&b, "assert(%s == nil, '%s was removed')\n", removed, removed)
	}
	strings.write_string(&b, "assert(#missing == 0, 'missing: ' .. table.concat(missing, ', '))\nassert(ui.api == 1 and deck.ui.api == 1, 'api')\nassert(deck.ui.nosuch == nil and ui.nosuch == nil, 'nothing else answers')\nreturn ui.component{render = function() return ui.text{'x'} end}\n")
	cvm, _ := lua.ui_vm_create({})
	defer lua.ui_vm_destroy(cvm)
	testing.expect_value(t, lua.ui_vm_load(cvm, "check.lua", strings.to_string(b), BUNDLED_PROVIDER, "check.lua", context.temp_allocator), "")
}

// docs/UI-API.md names everything api.lua lists (the constructors as ui.<kind>, the functions
// with their table), says this revision, and its minimal example loads and renders.
@(test)
ui_api_doc_matches :: proc(t: ^testing.T) {
	data, err := os.read_entire_file(DOC, context.temp_allocator)
	testing.expect(t, err == nil, "reads docs/UI-API.md")
	doc := string(data)
	testing.expect(t, strings.contains(doc, fmt.tprintf("revision %d", uiir.API_REVISION)), "the doc's revision is the API's")
	vm := api_vm(t)
	defer lua.ui_vm_destroy(vm)
	prefixed := make(map[string]string, 8, context.temp_allocator)
	prefixed["kit"] = "ui.kit."
	prefixed["node_kinds"], prefixed["ui_functions"], prefixed["deck_functions"] = "ui.", "ui.", "deck."
	prefixed["deck_ui"], prefixed["deck_actions"], prefixed["deck_timer"] = "deck.ui.", "deck.actions.", "deck.timer."
	fields := [?]string {
		"node_kinds", "ui_functions", "deck_functions", "deck_ui", "deck_actions", "deck_timer", "surface_kinds", "native_kinds",
		"events", "profiles", "tones", "weights", "aligns", "motions", "navs", "lives", "roles", "action_kinds", "view_kinds",
		"trusts", "component_fields", "props", "slots", "selectors", "bundled_selectors", "tokens", "kit",
	}
	named := 0
	for f in fields {
		pre := prefixed[f] or_else ""
		names := api_list(t, vm, f)
		// Compare these lists exactly, not just mentions elsewhere in the manual.
		marker := ""
		switch f {
		case "props":             marker = "The walker reads exactly these props: "
		case "selectors":         marker = "Selectors: "
		case "bundled_selectors": marker = "Bundled-only selectors: "
		case "slots":             marker = "Slots of the stock shell: "
		}
		if marker != "" {
			_, _, rest := strings.partition(doc, marker)
			list, _, _ := strings.partition(rest, "`.")
			got := strings.split(strings.trim_prefix(list, "`"), "`, `", context.temp_allocator)
			testing.expectf(t, slice.equal(got, names), "docs/UI-API.md %s: %s", f, list_diff(got, names))
			named += len(names)
			continue
		}
		for name in names {
			// ui.slot is a function, not a constructor call ui.slot{}
			want := fmt.tprintf("`%s%s`", pre, name)
			if f == "node_kinds" && name == "slot" do want = "`ui.slot("
			testing.expectf(t, strings.contains(doc, want), "docs/UI-API.md names %s (%s)", want, f)
			named += 1
		}
	}
	testing.expect(t, named > 250, "every list was read")
	// the minimal example: the first ```lua block loads as a user component and renders
	a := strings.index(doc, "```lua\n")
	testing.expect(t, a >= 0, "the doc has an example")
	if a < 0 do return
	code := doc[a + 7:]
	code = code[:strings.index(code, "```")]
	pkg := bundled_pkg(t)
	defer package_destroy(&pkg)
	testing.expect_value(t, package_add(&pkg, "user/components/hello.lua", USER_PROVIDER, .User, code), "")
	package_seal(&pkg)
	h: Host
	defer host_destroy(&h)
	host_init(&h)
	h.view_rev = 1
	for v in FIXTURE_SMALL do host_set_view(&h, v[0], v[1])
	testing.expectf(t, host_reload(&h, &pkg), "the doc's example loads: %v", h.diags[:])
	tr := &h.profiles[PROFILE_DESKTOP].tree
	found := false
	for i in 1 ..< len(tr.nodes) do if uiir.str_get(tr, tr.nodes[i].text) == "Hello" do found = true
	testing.expect(t, found, "and renders in the inspector")
	testing.expect_value(t, uiir.uiir_check(tr), "")
}

@(private = "file")
bundled_pkg :: proc(t: ^testing.T) -> Package {
	p: Package
	testing.expect_value(t, package_read_bundled(&p, UI_DIR), "")
	return p
}
