package lua_sandbox

import "core:c"
import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"
import "../uiir"

@(private = "file")
LUA_GCCOLLECT :: c.int(2)

foreign import lua_lib_test "../../build/lua/liblua.a"

@(private = "file")
@(default_calling_convention = "c")
foreign lua_lib_test {
	lua_gc :: proc(L: ^State, what: c.int, #c_vararg args: ..any) -> c.int ---
}

// Lua patterns backtrack inside C (string.find/match/gmatch/gsub), where the instruction hook
// never runs, so neither the instruction budget nor the deadline can stop one: in a user's or a
// mod's UI VM (it runs on the window's main thread) a pattern that would take long is refused
// before it runs, with a clear error. Ordinary UI patterns still work; the bundled VM is unchanged.

@(private = "file")
uvt_load :: proc(trusted: bool, src: string) -> (err: string, took: time.Duration) {
	vm, cerr := ui_vm_create(UI_Config{trusted = trusted}, context.temp_allocator)
	if vm == nil do return cerr, 0
	defer ui_vm_destroy(vm)
	t0 := time.tick_now()
	err = ui_vm_load(vm, "m", src, "user", "m.lua", context.temp_allocator)
	return err, time.tick_since(t0)
}

// The bundled UI must remain usable above the old 32 MiB ceiling. A user
// component cannot use the same workload to grow its sandbox.
@(test)
ui_vm_large_bundled_heap :: proc(t: ^testing.T) {
	for trusted in ([]bool{false, true}) {
		vm, why := ui_vm_create({trusted = trusted}, context.temp_allocator)
		if !testing.expect(t, vm != nil, why) do return
		defer ui_vm_destroy(vm)
		err := ui_vm_load(vm, "large", `local rows = {}; for i=1,36 do rows[i] = ("x"):rep(1024*1024) end; return rows`, "deckhand", "large.lua", context.temp_allocator)
		if !trusted {
			testing.expect(t, strings.contains(err, "memory"), "untrusted UI is still bounded")
			continue
		}
		if !testing.expect(t, err == "", err) do return
		testing.expect_value(t, ui_vm_load(vm, "next", "return 1", "deckhand", "next.lua", context.temp_allocator), "")
	}
}

@(test)
ui_vm_untrusted_patterns_refuse_backtracking :: proc(t: ^testing.T) {
	refused := []string {
		// the audit's: 2^40 ways to place 40 optional a's
		`return string.find(("a"):rep(40), ("a?"):rep(40) .. ("a"):rep(40))`,
		`local s = ("a"):rep(40); return s:find(("a?"):rep(40) .. ("a"):rep(40))`, // through the string metatable
		`return (("a"):rep(16000)):find(".-.-.-x")`, // three quantifiers, a long subject: n^3
		`return (("a"):rep(16000)):match("a*a*a*b")`,
		`for w in (("a"):rep(16000)):gmatch(".-.-b") do end return 1`,
		`return (("a"):rep(16000)):gsub("a-a-a-b", "")`,
		`return (("a"):rep(17 * 1024)):match("^a+$")`, // past the subject cap
		`return ("x"):match(("x?"):rep(9))`, // past the quantifier cap
		`return ("x"):match(("x"):rep(300))`, // past the pattern cap
		`return (("a"):rep(65 * 1024)):find("b", 1, true)`, // even plain: past its cap
	}
	for src in refused {
		err, took := uvt_load(false, src)
		testing.expectf(t, strings.contains(err, "pattern") && strings.contains(err, "UI module"), "%s: refused with a clear error, got %q", src, err)
		testing.expectf(t, took < 50 * time.Millisecond, "%s: refused at once, took %v", src, took)
	}

	ok := `
		assert(("   "):find("^%s*$"))
		assert(not ("  x"):find("^%s*$"))
		assert(("hello world"):match("%S+") == "hello")
		assert((("x…"):gsub("…$", "")) == "x")
		assert(string.match("  trim me  ", "^%s*(.-)%s*$") == "trim me")
		local n = 0
		for w in ("a bb ccc"):gmatch("%a+") do n = n + 1 end
		assert(n == 3)
		assert(("1.2.3"):match("(%d+)%.(%d+)%.(%d+)") == "1")
		assert(("key = value"):match("^(%w+)%s*=%s*(.-)%s*$") == "key")
		assert(select(2, ("a,b,,c"):gsub(",", ";")) == 3)
		assert(("a[x]"):find("[x]", 1, true) == 2)
		local big = ("word "):rep(3000) -- 15000 bytes
		assert(select(2, big:gsub("%s+", " ")) == 3000)
		assert(select(2, big:gsub("w", "W")) == 3000)
		assert((("a"):rep(60 * 1024) .. "b"):find("b", 1, true) == 60 * 1024 + 1)
		assert((("a"):rep(60 * 1024) .. "b"):find("b") == 60 * 1024 + 1) -- no specials: as plain
		assert(string.find(12345, "3") == 3) -- numbers are strings here too
		assert(not pcall(string.find, {}, "x")) -- the library's own errors stay
		return ui.component{id = "m.c", render = function() return ui.text{"ok"} end}
	`
	err, _ := uvt_load(false, ok)
	testing.expectf(t, err == "", "ordinary UI patterns work: %s", err)

	// a scan up to a literal that ends the match is linear on text that has it: not refused
	linear := `
		local text = ("local x = 1 -- a line of code, about sixty bytes long....\n"):rep(170) -- ~10 KB
		assert(#text > 10 * 1024 - 400 and #text < 16 * 1024)
		local n = 0
		for line in text:gmatch("(.-)\n") do n = n + 1 end
		assert(n == 170)
		assert(select(2, text:gsub("(.-)\n", "%1")) == 170)
		local html = ("<b>bold</b> and <i>it</i>\n"):rep(400)
		assert(select(2, html:gsub("<(.-)>", "")) == 1600)
		local kv = ("key_name = some value\n"):rep(186) -- ~4 KB
		assert(#kv > 4000)
		local k, v = kv:match("(.-)=(.*)")
		assert(k == "key_name " and #v == #kv - 10)
		return 1
	`
	err, _ = uvt_load(false, linear)
	testing.expectf(t, err == "", "(.-)\\n, <(.-)>, (.-)=(.*) on long text: %s", err)

	// the bundled VM is not limited this way (its library's own step limit still holds)
	err, _ = uvt_load(true, `assert((("a"):rep(17 * 1024)):match("^a+$")) assert(("x"):match(("x?"):rep(9))) return 1`)
	testing.expectf(t, err == "", "bundled: %s", err)
}

// Local user VM configuration ({trusted = true, pattern_guard = true}): keeps local-UI
// capabilities (including on-demand heap growth above 32 MiB) while still refusing catastrophic
// backtracking patterns. Untrusted VMs ({trusted = false, pattern_guard = false}) fail closed
// with pattern_guard forced on.
@(test)
ui_vm_user_trusted_keeps_pattern_guard :: proc(t: ^testing.T) {
	vm, cerr := ui_vm_create(UI_Config{trusted = true, pattern_guard = true}, context.temp_allocator)
	if !testing.expect(t, vm != nil, cerr) do return
	defer ui_vm_destroy(vm)
	testing.expect(t, vm.cfg.trusted && vm.cfg.pattern_guard, "user VM keeps both trusted capabilities and pattern guard")

	t0 := time.tick_now()
	perr := ui_vm_load(vm, "redos", `return string.find(("a"):rep(40), ("a?"):rep(40) .. ("a"):rep(40))`, "user", "redos.lua", context.temp_allocator)
	took := time.tick_since(t0)
	testing.expectf(t, strings.contains(perr, "pattern") && strings.contains(perr, "UI module"), "user VM refuses ReDoS pattern, got %q", perr)
	testing.expectf(t, took < 50 * time.Millisecond, "user VM refuses ReDoS pattern immediately, took %v", took)

	// Ordinary patterns and generous local-UI heap (> 32 MiB) still work in the same VM.
	testing.expect_value(t, ui_vm_load(vm, "ok", `assert(("hello world"):match("%S+") == "hello"); local rows = {}; for i=1,36 do rows[i] = ("x"):rep(1024*1024) end; return rows`, "user", "ok.lua", context.temp_allocator), "")

	// Fail-closed invariant: untrusted VMs cannot disable pattern_guard.
	uvm, ucerr := ui_vm_create(UI_Config{trusted = false, pattern_guard = false}, context.temp_allocator)
	if !testing.expect(t, uvm != nil, ucerr) do return
	defer ui_vm_destroy(uvm)
	testing.expect(t, !uvm.cfg.trusted && uvm.cfg.pattern_guard, "untrusted VM forces pattern_guard = true")
	uperr := ui_vm_load(uvm, "redos", `return (("a"):rep(16000)):match("a*a*a*b")`, "modx", "redos.lua", context.temp_allocator)
	testing.expectf(t, strings.contains(uperr, "pattern") && strings.contains(uperr, "UI module"), "untrusted VM still refuses ReDoS pattern, got %q", uperr)
}

@(test)
ui_hash_lua_value_canonical_and_unhashable :: proc(t: ^testing.T) {
	vm, cerr := ui_vm_create(UI_Config{trusted = true}, context.temp_allocator)
	if !testing.expect(t, vm != nil, cerr) do return
	defer ui_vm_destroy(vm)

	eval_hash :: proc(t: ^testing.T, vm: ^UI_VM, expr: string) -> (h: u64, ok: bool) {
		L := vm.L
		top := lua_gettop(L)
		defer testing.expect_value(t, lua_gettop(L), top)
		src := strings.concatenate({"return ", expr}, context.temp_allocator)
		st := luaL_loadbufferx(L, raw_data(src), len(src), "=hash_test", "t")
		if !testing.expect_value(t, st, LUA_OK) {
			lua_settop(L, top)
			return 0, false
		}
		// Give the chunk the module base env so `ui`, `math`, `coroutine`, `setmetatable` are visible.
		lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_BASE)
		lua_setupvalue(L, -2, 1)
		if !testing.expect_value(t, lua_pcall(L, 0, 1, 0), LUA_OK) {
			lua_settop(L, top)
			return 0, false
		}
		ancestors: [UI_HASH_MAX_DEPTH + 1]rawptr
		visits := 0
		h, ok = ui_hash_lua_value(L, -1, 0, &ancestors, &visits)
		lua_pop(L, 1)
		return h, ok
	}

	// Type distinction: nil, bool, int, float, string, empty table all produce distinct hashes.
	distinct_exprs := []string{
		`nil`, `false`, `true`, `0`, `0.0`, `1`, `1.0`, `""`, `"0"`, `"1"`, `{}`,
		`"a\0b"`, `"a\0c"`, `"a"`,
		`math.huge`, `-math.huge`,
		`{a = "b"}`, `{b = "a"}`, `{"a", "b"}`, `{"b", "a"}`,
		`{a = {b = 1}}`, `{a = 1, b = 1}`,
	}
	seen := make(map[u64]string, len(distinct_exprs), context.temp_allocator)
	for expr in distinct_exprs {
		h, ok := eval_hash(t, vm, expr)
		testing.expectf(t, ok, "%s must be hashable", expr)
		if prev, dup := seen[h]; dup {
			testing.expectf(t, false, "hash collision between %q and %q (0x%x)", prev, expr, h)
		}
		seen[h] = expr
	}

	// Float normalization: -0.0 == 0.0 and NaN bit patterns normalize identically.
	h_pos0, ok_pos0 := eval_hash(t, vm, `0.0`)
	h_neg0, ok_neg0 := eval_hash(t, vm, `-0.0`)
	testing.expect(t, ok_pos0 && ok_neg0 && h_pos0 == h_neg0, "-0.0 must hash equal to 0.0")

	h_nan1, ok_nan1 := eval_hash(t, vm, `0.0 / 0.0`)
	h_nan2, ok_nan2 := eval_hash(t, vm, `-(0.0 / 0.0)`)
	testing.expect(t, ok_nan1 && ok_nan2 && h_nan1 == h_nan2, "NaN values must hash identically")

	// Hash-part order independence: force different Lua hash layouts and rehash histories.
	h_ord1, ok_ord1 := eval_hash(t, vm, `(function()
		local t = {alpha = 1, beta = "two", gamma = {x = true, y = 3.5}, delta = {10, 20, 30}}
		return t
	end)()`)
	h_ord2, ok_ord2 := eval_hash(t, vm, `(function()
		local t = {}
		for i = 1, 40 do t["junk_" .. i] = i end
		t.delta = {10, 20, 30}
		t.gamma = {}
		t.gamma.y = 3.5
		t.gamma.x = true
		t.beta = "two"
		t.alpha = 1
		for i = 1, 40 do t["junk_" .. i] = nil end
		return t
	end)()`)
	testing.expect(t, ok_ord1 && ok_ord2 && h_ord1 == h_ord2, "table hash must be independent of key insertion/rehash order")

	// Shared non-cyclic DAG is hashable and matches an unshared structurally equal tree.
	h_dag, ok_dag := eval_hash(t, vm, `(function() local s = {k = "v", n = 7}; return {a = s, b = s} end)()`)
	h_copy, ok_copy := eval_hash(t, vm, `{a = {k = "v", n = 7}, b = {k = "v", n = 7}}`)
	testing.expect(t, ok_dag && ok_copy && h_dag == h_copy, "shared DAG must hash equal to structurally identical tree")

	// Unhashable values must safely return ok = false without leaking Lua stack slots.
	unhashable_exprs := []string{
		`function() return 1 end`,
		`{fn = function() end}`,
		`ui`,
		`{u = ui}`,
		`coroutine.create(function() end)`,
		`setmetatable({a = 1}, {__index = {b = 2}})`,
		`(function() local x = {}; x.self = x; return x end)()`,
		`(function() local a, b = {}, {}; a.b = b; b.a = a; return a end)()`,
		`(function() local x = 1; for i = 1, 35 do x = {x} end; return x end)()`,
		`(function() local x = {1}; for i = 1, 22 do x = {x, x} end; return x end)()`,
	}
	for expr in unhashable_exprs {
		_, ok := eval_hash(t, vm, expr)
		testing.expectf(t, !ok, "%s must be unhashable", expr)
	}
}

// Every insertion order must render like explicit, already-resolved props. Include
// array keys and irrelevant fields: neither may change the named prop walk.
@(test)
ui_walk_prop_order :: proc(t: ^testing.T) {
	vm, why := ui_vm_create({trusted = true, max_mem_bytes = 512 * 1024}, context.temp_allocator)
	if !testing.expect(t, vm != nil, why) do return
	defer ui_vm_destroy(vm)
	kinds := strings.builder_make(context.temp_allocator)
	for k in uiir.Node_Kind do if k != .None do fmt.sbprintf(&kinds, "%q,", uiir.NODE_KIND_NAMES[k])
	src := strings.concatenate({"local kinds = {", strings.to_string(kinds), `}
	return ui.component{render = function(_, _, ctx)
		local order = ctx.placement
		if order == "bad" then return {t="row", _line=7, w=false, h={}, reveal=true} end
		if order == "oom" then return ui.text{("x"):rep(1024*1024)} end
		local root = ui.column{grow=2, w=10, max_h=50}
		if order ~= "" then for j=1,300 do root[-j] = false end end
		for i, k in ipairs(kinds) do
			local p = {t=k, key=k, focusable=false, dismiss=false, disabled=true}
			if k == "surface" then p.kind, p.view = "editor", "doc:5" end
			if k == "native" then p.kind = "approval" end
			if k == "slot" then p.slot, p.fallback = "s", ui.text{"fallback"} end
			if order == "" then
				p.w, p.h, p.min_w, p.pad = 12, "fit", 3, {2,4,2,4}
				p.text, p.modal = "first", true
				if k == "text" then p.label, p.elide = "first", "middle" end
				p.on_press, p.on_context = ui.intent("press"), ui.intent("menu")
			else
				for j=1,4 do
					local op = order:sub(j,j)
					if op == "1" then p.grow, p.text, p.on_context = 2, "second", ui.intent("menu")
					elseif op == "2" then p.w, p[1], p.elide = 12, "first", "middle"
					elseif op == "3" then p.h, p.on_press = "fit", ui.intent("press")
					else p.min_w, p.pad, p.wrap = 3, {2,4}, k == "text" end
				end
				p[false], p[{}], p[-2], p.unknown = "ignored", true, 17, {w=false}
				p.title, p.value, p.src, p.ref = "third", "third", "third", "third"
			end
			root[i] = p
		end
		return root
	end}`}, context.temp_allocator)
	if !testing.expect_value(t, ui_vm_load(vm, "m", src, "deckhand", "m.lua", context.temp_allocator), "") do return
	input := UI_Render_In{module = "m", provider = "deckhand", trust = .Bundled, file = "m.lua"}
	top := lua_gettop(vm.L)
	input.placement = "bad"
	_, err, line := ui_vm_render(vm, input, context.temp_allocator)
	testing.expect_value(t, line, 7)
	testing.expect(t, strings.contains(err, "w: want a number or a string"), err) // first error, not hash order
	testing.expect_value(t, lua_gettop(vm.L), top)
	input.placement = ""
	want, why_render, _ := ui_vm_render(vm, input, context.temp_allocator)
	defer uiir.tree_destroy(&want)
	if !testing.expect(t, why_render == "", why_render) do return
	root := want.nodes[want.root]
	testing.expect_value(t, root.layout.w, uiir.Size{kind = .Fixed, v = 10})
	testing.expect_value(t, root.layout.h, uiir.Size{kind = .Grow, v = 2, max = 50})
	child := root.first_child
	for k in uiir.Node_Kind do if k != .None {
		n := want.nodes[child]
		testing.expect_value(t, n.kind, k)
		testing.expect_value(t, uiir.str_get(&want, n.text), k == .Slot ? "s" : "first")
		testing.expect(t, !n.focus.focusable && .Disabled in n.flags)
		testing.expect(t, n.events[.Press] != 0 && n.events[.Context] > n.events[.Press])
		testing.expect_value(t, .No_Dismiss in n.flags, k == .Dialog || k == .Field)
		testing.expect_value(t, .Modal in n.flags, k == .Dialog)
		child = n.next_sibling
	}
	testing.expect_value(t, child, 0)
	orders := 0
	for a in 1 ..= 4 do for b in 1 ..= 4 do for c in 1 ..= 4 {
		if a == b || b == c || a == c do continue
		input.placement = fmt.tprintf("%d%d%d%d", a, b, c, 10-a-b-c)
		got, e, _ := ui_vm_render(vm, input, context.temp_allocator)
		defer uiir.tree_destroy(&got)
		testing.expect_value(t, lua_gettop(vm.L), top)
		if !testing.expect(t, e == "", e) do return
		equal, diff := uiir.tree_equal(&want, &got)
		if !testing.expectf(t, equal, "order %s: %s", input.placement, diff) do return
		orders += 1
	}
	testing.expect_value(t, orders, 24)
	// Exhaust memory during render. Subsequent calls refuse the poisoned VM.
	for order, i in ([]string{"oom", ""}) {
		input.placement = order
		failed, e, _ := ui_vm_render(vm, input, context.temp_allocator)
		defer uiir.tree_destroy(&failed)
		testing.expect_value(t, e, i == 0 ? "memory limit exceeded" : UI_OOM)
		testing.expect_value(t, len(failed.nodes), 0)
		testing.expect_value(t, lua_gettop(vm.L), top)
	}
}

// Direct ui_vm_render(..., memo) contract: pins every UI_Render_In field hashed by
// ui_hash_render_inputs so deleting any field causes an immediate test failure.
@(test)
ui_vm_render_memo_pins_every_input_field :: proc(t: ^testing.T) {
	vm, cerr := ui_vm_create(UI_Config{trusted = true}, context.temp_allocator)
	if !testing.expect(t, vm != nil, cerr) do return
	defer ui_vm_destroy(vm)

	src :: `return ui.component{
		id = "c",
		select = function() return {v = 1} end,
		render = function(p, st, ctx)
			return ui.text{key = "t", (ctx.component or "") .. ":" .. (ctx.placement or "") .. ":" .. tostring(ctx.original ~= nil)}
		end,
	}`
	if !testing.expect_value(t, ui_vm_load(vm, "mod_a", src, "deckhand", "a.lua", context.temp_allocator), "") do return
	// Alias UI_REG_MODS["mod_b"] = UI_REG_MODS["mod_a"] so mod_b shares the exact same closure
	// and _ENV as mod_a — isolating in_.module in ui_hash_render_inputs.
	{
		L := vm.L
		top := lua_gettop(L)
		lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_MODS)
		lua_push_odin_string(L, "mod_b")
		lua_push_odin_string(L, "mod_a")
		lua_rawget(L, -3)
		lua_rawset(L, -3)
		lua_pop(L, 1)
		testing.expect_value(t, lua_gettop(L), top)
	}

	base_toks := [][2]string{{"accent", "#112233"}}
	alt_toks := [][2]string{{"accent", "#445566"}}
	base := UI_Render_In{
		module      = "mod_a",
		component   = "comp.a",
		placement   = "place.a",
		provider    = "deckhand",
		trust       = .Bundled,
		file        = "a.lua",
		profile     = 0,
		tokens      = base_toks,
		tokens_hash = 0,
		original    = false,
		state_key   = "sk.a",
	}

	// Initial render populates hash.
	memo: UI_Render_Memo
	frag, err, _ := ui_vm_render(vm, base, context.temp_allocator, &memo)
	defer uiir.tree_destroy(&frag)
	if !testing.expectf(t, err == "", "base render: %s", err) do return
	testing.expect(t, memo.hashable && !memo.hit && len(frag.nodes) > 0, "base render must be hashable and render")
	base_hash := memo.hash

	// Identical inputs must memo-hit and skip render/walk.
	hit_memo := UI_Render_Memo{has_prev = true, prev_hash = base_hash}
	hit_frag, hit_err, _ := ui_vm_render(vm, base, context.temp_allocator, &hit_memo)
	defer uiir.tree_destroy(&hit_frag)
	testing.expectf(t, hit_err == "", "hit render: %s", hit_err)
	testing.expect(t, hit_memo.hashable && hit_memo.hit && hit_memo.hash == base_hash, "identical inputs must memo-hit")
	testing.expect_value(t, len(hit_frag.nodes), 0)

	expect_miss :: proc(t: ^testing.T, vm: ^UI_VM, label: string, mutated: UI_Render_In, prev_hash: u64) -> u64 {
		top := lua_gettop(vm.L)
		defer testing.expect_value(t, lua_gettop(vm.L), top)
		m := UI_Render_Memo{has_prev = true, prev_hash = prev_hash}
		f, e, _ := ui_vm_render(vm, mutated, context.temp_allocator, &m)
		defer uiir.tree_destroy(&f)
		testing.expectf(t, e == "", "%s: render error %q", label, e)
		testing.expectf(t, m.hashable && !m.hit && m.hash != prev_hash && len(f.nodes) > 0, "%s: changing field must miss memo and change hash", label)
		return m.hash
	}

	// Mutate every single field in UI_Render_In one at a time.
	{m := base; m.module = "mod_b"; expect_miss(t, vm, "module", m, base_hash)}
	{m := base; m.component = "comp.b"; expect_miss(t, vm, "component", m, base_hash)}
	{m := base; m.placement = "place.b"; expect_miss(t, vm, "placement", m, base_hash)}
	{m := base; m.provider = "modx"; expect_miss(t, vm, "provider", m, base_hash)}
	{m := base; m.file = "b.lua"; expect_miss(t, vm, "file", m, base_hash)}
	{m := base; m.profile = 1; expect_miss(t, vm, "profile", m, base_hash)}
	{m := base; m.trust = .Mod; expect_miss(t, vm, "trust", m, base_hash)}
	{m := base; m.original = true; expect_miss(t, vm, "original", m, base_hash)}
	// tokens_hash == 0 fallback hashes tokens slice directly.
	{m := base; m.tokens = alt_toks; expect_miss(t, vm, "tokens fallback (changed)", m, base_hash)}
	{m := base; m.tokens = nil; expect_miss(t, vm, "tokens fallback (empty)", m, base_hash)}
	// tokens_hash != 0 takes precedence over tokens slice and differentiates distinct token hashes.
	th1_in := base
	th1_in.tokens_hash = 0x1111_2222_3333_4444
	h_th1 := expect_miss(t, vm, "tokens_hash != 0 (first)", th1_in, base_hash)
	{
		// Changing tokens slice while keeping the same non-zero tokens_hash must still hit.
		th1_alt := th1_in
		th1_alt.tokens = alt_toks
		m := UI_Render_Memo{has_prev = true, prev_hash = h_th1}
		f, e, _ := ui_vm_render(vm, th1_alt, context.temp_allocator, &m)
		defer uiir.tree_destroy(&f)
		testing.expectf(t, e == "" && m.hashable && m.hit && m.hash == h_th1, "non-zero tokens_hash must take precedence over tokens slice")
	}
	{
		th2_in := th1_in
		th2_in.tokens_hash = 0x5555_6666_7777_8888
		expect_miss(t, vm, "tokens_hash != 0 (changed)", th2_in, h_th1)
	}
}

// Verifies Lua stack balance across all ui_hash_render_inputs paths (hashable, unhashable props,
// unhashable ui.state, unhashable upvalue/env, self-referential _ENV/M back-edges) and proves
// UI_REG_FN_ID weak-keyed monotonic IDs eliminate closure pointer-reuse (ABA) across GC cycles.
@(test)
ui_hash_render_inputs_stack_balance_and_fn_id_gc :: proc(t: ^testing.T) {
	vm, cerr := ui_vm_create(UI_Config{trusted = true}, context.temp_allocator)
	if !testing.expect(t, vm != nil, cerr) do return
	defer ui_vm_destroy(vm)
	L := vm.L

	hash_exprs :: proc(t: ^testing.T, vm: ^UI_VM, props_expr, fn_expr: string, in_: UI_Render_In) -> (h: u64, ok: bool) {
		L := vm.L
		top := lua_gettop(L)
		defer testing.expect_value(t, lua_gettop(L), top)

		load_in_mod_env :: proc(t: ^testing.T, L: ^State, expr: string) -> bool {
			src := strings.concatenate({"return ", expr}, context.temp_allocator)
			if !testing.expect_value(t, luaL_loadbufferx(L, raw_data(src), len(src), "=hri_test", "t"), LUA_OK) do return false
			// Create a real module _ENV with UI_REG_ENV_MT so _ENV globals/backrefs match production.
			lua_createtable(L, 0, 4)
			lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_ENV_MT)
			lua_setmetatable(L, -2)
			lua_pushvalue(L, -1)
			lua_setfield(L, -2, "_G")
			lua_setupvalue(L, -2, 1)
			return testing.expect_value(t, lua_pcall(L, 0, 1, 0), LUA_OK)
		}

		if !load_in_mod_env(t, L, props_expr) {
			lua_settop(L, top)
			return 0, false
		}
		props_idx := lua_gettop(L)
		if !load_in_mod_env(t, L, fn_expr) {
			lua_settop(L, top)
			return 0, false
		}
		fn_idx := lua_gettop(L)

		call_top := lua_gettop(L)
		h, ok = ui_hash_render_inputs(vm, props_idx, fn_idx, in_)
		testing.expect_value(t, lua_gettop(L), call_top)

		// Also verify negative-index calling convention keeps stack strictly balanced.
		h_neg, ok_neg := ui_hash_render_inputs(vm, -2, -1, in_)
		testing.expect_value(t, lua_gettop(L), call_top)
		testing.expect_value(t, ok_neg, ok)
		if ok do testing.expect_value(t, h_neg, h)

		lua_settop(L, top)
		return h, ok
	}

	base_in := UI_Render_In{module = "m", component = "c", state_key = "sk"}

	// (1) Normal hashable path.
	_, ok := hash_exprs(t, vm, `{a = 1, b = "two"}`, `function(p) return p end`, base_in)
	testing.expect(t, ok, "normal render inputs must be hashable")

	// (2) Unhashable props path (function, cycle, metatable).
	for bad_props in ([]string{`{f = function() end}`, `(function() local x = {}; x.s = x; return x end)()`, `setmetatable({}, {})`}) {
		_, ok = hash_exprs(t, vm, bad_props, `function(p) return p end`, base_in)
		testing.expectf(t, !ok, "unhashable props %s must return hashable=false", bad_props)
	}

	// (3) Unhashable ui.state path (cycle inside UI_REG_STATE[state_key]).
	{
		top := lua_gettop(L)
		lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_STATE)
		lua_createtable(L, 0, 1)
		lua_pushvalue(L, -1)
		lua_setfield(L, -2, "self")
		lua_setfield(L, -2, "bad_sk")
		lua_pop(L, 1)
		testing.expect_value(t, lua_gettop(L), top)

		bad_st_in := base_in
		bad_st_in.state_key = "bad_sk"
		_, ok = hash_exprs(t, vm, `{a = 1}`, `function(p) return p end`, bad_st_in)
		testing.expect(t, !ok, "cyclic ui.state must return hashable=false")
	}

	// (4) Unhashable env != nil paths: thread upvalue, custom-metatable upvalue, and > UI_HASH_MAX_FNS closures.
	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function() local co = coroutine.create(function() end); return function() return co end end)()`, base_in)
	testing.expect(t, !ok, "thread upvalue must return hashable=false")

	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function() local m = setmetatable({x = 1}, {__index = {}}); return function() return m end end)()`, base_in)
	testing.expect(t, !ok, "custom-metatable upvalue must return hashable=false")

	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function()
		local fns = {}
		for i = 1, 135 do fns[i] = function() return i end end
		return function() return fns end
	end)()`, base_in)
	testing.expect(t, !ok, "exceeding UI_HASH_MAX_FNS closures in upvalues must return hashable=false")

	// (5) Global helper referencing _ENV is hashable via factored module_env; non-_ENV cycles
	// (self-referential M.method and cyclic table aliasing) are soundly refused (ok == false).
	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function()
		function helper() return "hi" end
		return function() return helper() end
	end)()`, base_in)
	testing.expect(t, ok, "global helper referencing _ENV must be hashable via factored module_env")

	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function()
		local M = {name = "alpha"}
		function M.label() return M.name end
		return function() return M.label() end
	end)()`, base_in)
	testing.expect(t, !ok, "self-referential non-_ENV M.method cycle must return hashable=false")

	// Cyclic table aliasing regression: distinct cycles (a.self=a, b.self=b) vs aliased (b=a)
	// must both refuse hashing rather than risk colliding under depth-only backrefs.
	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function()
		local a, b = {}, {}
		a.self = a; b.self = b
		return function() return a, b end
	end)()`, base_in)
	testing.expect(t, !ok, "distinct cyclic upvalue tables must return hashable=false")

	_, ok = hash_exprs(t, vm, `{a = 1}`, `(function()
		local a = {}
		a.self = a
		local b = a
		return function() return a, b end
	end)()`, base_in)
	testing.expect(t, !ok, "aliased cyclic upvalue tables must return hashable=false")

	// (6) UI_REG_FN_ID monotonic IDs + weak-key eviction across Lua GC cycles (eliminates LClosure* ABA).
	// Toggle between zero-upvalue closures so no captured upvalue masks UI_REG_FN_ID detection.
	count_fn_id_entries :: proc(L: ^State) -> int {
		top := lua_gettop(L)
		defer lua_settop(L, top)
		if lua_getfield(L, LUA_REGISTRYINDEX, UI_REG_FN_ID) != LUA_TTABLE do return -1
		n := 0
		lua_pushnil(L)
		for lua_next(L, -2) != 0 {
			n += 1
			lua_pop(L, 1)
		}
		return n
	}

	mod_src :: `local cb = function() return "init" end
	local toggle = false
	return ui.component{
		id = "fn_id_gc",
		select = function()
			toggle = not toggle
			-- Clear prior closure first so GC can collect it and reuse its LClosure* address.
			cb = nil
			if toggle then
				cb = function() return "odd" end
			else
				cb = function() return "even" end
			end
			return {fixed = true}
		end,
		render = function() return ui.text{key = "t", cb()} end,
	}`
	if !testing.expect_value(t, ui_vm_load(vm, "fn_id_gc", mod_src, "deckhand", "fn_id_gc.lua", context.temp_allocator), "") do return

	gc_in := UI_Render_In{module = "fn_id_gc", component = "fn_id_gc", provider = "deckhand", file = "fn_id_gc.lua", state_key = "fn_id_gc"}
	prev_hash: u64
	prev_next_id := vm.next_fn_id
	seen_hashes := make(map[u64]bool, 24, context.temp_allocator)

	// Force full GC before starting so prior temporary closures are evicted.
	lua_gc(L, LUA_GCCOLLECT)
	lua_gc(L, LUA_GCCOLLECT)

	for i in 0 ..< 20 {
		m := UI_Render_Memo{has_prev = i > 0, prev_hash = prev_hash}
		f, e, _ := ui_vm_render(vm, gc_in, context.temp_allocator, &m)
		uiir.tree_destroy(&f)
		testing.expectf(t, e == "", "iter %d: %s", i, e)
		testing.expectf(t, m.hashable && !m.hit, "iter %d: reassigned zero-upvalue closure must miss memo", i)
		testing.expectf(t, vm.next_fn_id > prev_next_id, "iter %d: new closure must receive strictly greater monotonic id (prev=%d cur=%d)", i, prev_next_id, vm.next_fn_id)
		testing.expectf(t, !seen_hashes[m.hash], "iter %d: reassigned closure must never collide with a prior hash (ABA)", i)
		seen_hashes[m.hash] = true
		prev_hash = m.hash
		prev_next_id = vm.next_fn_id

		// Trigger full Lua GC cycles to evict old weak-keyed closures and encourage LClosure* reuse.
		lua_gc(L, LUA_GCCOLLECT)
		lua_gc(L, LUA_GCCOLLECT)
	}
	// Weak-keyed table must evict dead closures instead of growing unboundedly with iterations.
	live_entries := count_fn_id_entries(L)
	testing.expectf(t, live_entries >= 1 && live_entries <= 6, "UI_REG_FN_ID weak-key table must evict collected closures (got %d live entries after 20 reassignments)", live_entries)

	// (6b) Function-first non-_ENV cycle: render visits f before M, M.label points back to f,
	// and N aliases M. Reassigning N = {label = f} changes f() == N from true to false, so
	// hashing must refuse the cycle (hashable == false).
	{
		fn_cycle_src :: `local M = {}
		local function f() return M end
		M.label = f
		local N = M
		return ui.component{
			id = "fn_cycle_alias",
			render = function() return ui.text{key = "t", tostring(f() == N)} end,
		}`
		if !testing.expect_value(t, ui_vm_load(vm, "fn_cycle_alias", fn_cycle_src, "user", "fn_cycle_alias.lua", context.temp_allocator), "") do return
		fn_cycle_in := UI_Render_In{module = "fn_cycle_alias", component = "fn_cycle_alias", provider = "user", file = "fn_cycle_alias.lua", state_key = "fn_cycle_alias"}
		fn_cycle_memo: UI_Render_Memo
		fn_cycle_frag, fn_cycle_err, _ := ui_vm_render(vm, fn_cycle_in, context.temp_allocator, &fn_cycle_memo)
		defer uiir.tree_destroy(&fn_cycle_frag)
		testing.expect_value(t, fn_cycle_err, "")
		testing.expect(t, !fn_cycle_memo.hashable, "function-first non-_ENV cycle (f -> M -> f) must refuse hashing cleanly")
	}

	// (7) Tight-memory-cap OOM inside ui_fn_id_get during ui_vm_render: must set vm.oom = true,
	// clear any pre-existing memo state, return an OOM error immediately without calling
	// ui_push_state or render(), and leave Lua stack balanced.
	{
		oom_vm, oom_cerr := ui_vm_create(UI_Config{trusted = false}, context.temp_allocator)
		if !testing.expect(t, oom_vm != nil, oom_cerr) do return
		defer ui_vm_destroy(oom_vm)

		oom_src :: `local fns = {}
		for i = 1, 48 do fns[i] = function() return i end end
		return ui.component{
			id = "fn_id_oom",
			render = function() return ui.text{key = "t", tostring(#fns)} end,
		}`
		if !testing.expect_value(t, ui_vm_load(oom_vm, "fn_id_oom", oom_src, "user", "fn_id_oom.lua", context.temp_allocator), "") do return

		// Allow props table creation in ui_vm_render, but deny UI_REG_FN_ID table growth during hashing.
		oom_vm.sb.cfg.max_mem_bytes = oom_vm.sb.mem_used + 256
		top := lua_gettop(oom_vm.L)
		oom_memo := UI_Render_Memo{has_prev = true, prev_hash = 0x1234}
		oom_in := UI_Render_In{module = "fn_id_oom", component = "fn_id_oom", provider = "user", file = "fn_id_oom.lua", state_key = "fn_id_oom"}
		oom_frag, oom_err, _ := ui_vm_render(oom_vm, oom_in, context.temp_allocator, &oom_memo)
		defer uiir.tree_destroy(&oom_frag)

		testing.expect_value(t, lua_gettop(oom_vm.L), top)
		testing.expect(t, oom_vm.next_fn_id > 0, "OOM must occur inside ui_fn_id_get during hashing")
		testing.expect(t, oom_vm.oom, "OOM inside ui_fn_id_get must mark vm.oom = true")
		testing.expectf(t, strings.contains(oom_err, "memory"), "OOM inside ui_fn_id_get must return memory error, got %q", oom_err)
		testing.expect_value(t, len(oom_frag.nodes), 0)
		testing.expect(t, !oom_memo.has_prev && oom_memo.prev_hash == 0 && !oom_memo.hashable && !oom_memo.hit && oom_memo.hash == 0, "seeded memo must be cleared on OOM")
		// Verify ui_vm_render returned before ui_push_state allocated a state entry for "fn_id_oom".
		lua_getfield(oom_vm.L, LUA_REGISTRYINDEX, UI_REG_STATE)
		lua_push_odin_string(oom_vm.L, "fn_id_oom")
		st_type := lua_rawget(oom_vm.L, -2)
		lua_pop(oom_vm.L, 2)
		testing.expect_value(t, st_type, LUA_TNIL)
		testing.expect_value(t, lua_gettop(oom_vm.L), top)
	}
}
