package lua_sandbox

import "core:strings"
import "core:testing"
import "core:time"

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
