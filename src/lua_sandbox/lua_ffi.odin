package lua_sandbox

// Thin Odin FFI bindings to the vendored Lua 5.4.7 static library (build/lua/liblua.a,
// compiled by scripts/build-lua.sh from vendor/lua/*.c without readline or dlopen).

import "core:c"

foreign import lua_lib "../../build/lua/liblua.a"

State :: struct {}
Debug :: struct {
	event:           c.int,
	name:            cstring,
	namewhat:        cstring,
	what:            cstring,
	source:          cstring,
	srclen:          c.size_t,
	currentline:     c.int,
	linedefined:     c.int,
	lastlinedefined: c.int,
	nups:            u8,
	nparams:         u8,
	isvararg:        c.char,
	istailcall:      c.char,
	ftransfer:       c.ushort,
	ntransfer:       c.ushort,
	short_src:       [60]c.char,
	i_ci:            rawptr,
}

Alloc_Proc :: #type proc "c" (ud: rawptr, ptr: rawptr, osize: c.size_t, nsize: c.size_t) -> rawptr
CFunction :: #type proc "c" (L: ^State) -> c.int
Hook_Proc :: #type proc "c" (L: ^State, ar: ^Debug)
KFunction :: #type proc "c" (L: ^State, status: c.int, ctx: c.ptrdiff_t) -> c.int

LUA_MULTRET :: c.int(-1)
LUA_MAXSTACK :: c.int(1000000)
LUA_REGISTRYINDEX :: -LUA_MAXSTACK - 1000

LUA_OK :: c.int(0)
LUA_YIELD :: c.int(1)
LUA_ERRRUN :: c.int(2)
LUA_ERRSYNTAX :: c.int(3)
LUA_ERRMEM :: c.int(4)
LUA_ERRERR :: c.int(5)

LUA_TNONE :: c.int(-1)
LUA_TNIL :: c.int(0)
LUA_TBOOLEAN :: c.int(1)
LUA_TLIGHTUSERDATA :: c.int(2)
LUA_TNUMBER :: c.int(3)
LUA_TSTRING :: c.int(4)
LUA_TTABLE :: c.int(5)
LUA_TFUNCTION :: c.int(6)
LUA_TUSERDATA :: c.int(7)
LUA_TTHREAD :: c.int(8)

LUA_HOOKCOUNT :: c.int(3)
LUA_MASKCOUNT :: c.int(1 << 3)

lua_upvalueindex :: proc "contextless" (i: c.int) -> c.int {
	return LUA_REGISTRYINDEX - i
}

@(default_calling_convention = "c")
foreign lua_lib {
	lua_newstate :: proc(f: Alloc_Proc, ud: rawptr) -> ^State ---
	lua_close :: proc(L: ^State) ---
	lua_getallocf :: proc(L: ^State, ud: ^rawptr) -> Alloc_Proc ---
	lua_atpanic :: proc(L: ^State, panicf: CFunction) -> CFunction ---

	lua_absindex :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_gettop :: proc(L: ^State) -> c.int ---
	lua_settop :: proc(L: ^State, idx: c.int) ---
	lua_pushvalue :: proc(L: ^State, idx: c.int) ---
	lua_rotate :: proc(L: ^State, idx: c.int, n: c.int) ---
	lua_copy :: proc(L: ^State, fromidx: c.int, toidx: c.int) ---
	lua_checkstack :: proc(L: ^State, n: c.int) -> c.int ---

	lua_isinteger :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_type :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_typename :: proc(L: ^State, tp: c.int) -> cstring ---
	lua_tonumberx :: proc(L: ^State, idx: c.int, isnum: ^c.int) -> f64 ---
	lua_tointegerx :: proc(L: ^State, idx: c.int, isnum: ^c.int) -> i64 ---
	lua_toboolean :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_tolstring :: proc(L: ^State, idx: c.int, len: ^c.size_t) -> [^]u8 ---
	lua_rawlen :: proc(L: ^State, idx: c.int) -> c.size_t ---
	lua_topointer :: proc(L: ^State, idx: c.int) -> rawptr ---

	lua_pushnil :: proc(L: ^State) ---
	lua_pushnumber :: proc(L: ^State, n: f64) ---
	lua_pushinteger :: proc(L: ^State, n: i64) ---
	lua_pushlstring :: proc(L: ^State, s: rawptr, len: c.size_t) -> cstring ---
	lua_pushstring :: proc(L: ^State, s: cstring) -> cstring ---
	lua_pushcclosure :: proc(L: ^State, fn: CFunction, n: c.int) ---
	lua_pushboolean :: proc(L: ^State, b: c.int) ---
	lua_pushlightuserdata :: proc(L: ^State, p: rawptr) ---

	lua_getglobal :: proc(L: ^State, name: cstring) -> c.int ---
	lua_getfield :: proc(L: ^State, idx: c.int, k: cstring) -> c.int ---
	lua_rawget :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_rawgeti :: proc(L: ^State, idx: c.int, n: i64) -> c.int ---
	lua_createtable :: proc(L: ^State, narr: c.int, nrec: c.int) ---

	lua_setglobal :: proc(L: ^State, name: cstring) ---
	lua_setfield :: proc(L: ^State, idx: c.int, k: cstring) ---
	lua_rawset :: proc(L: ^State, idx: c.int) ---
	lua_rawseti :: proc(L: ^State, idx: c.int, n: i64) ---
	lua_setmetatable :: proc(L: ^State, objindex: c.int) -> c.int ---
	lua_getmetatable :: proc(L: ^State, objindex: c.int) -> c.int ---
	lua_newuserdatauv :: proc(L: ^State, sz: c.size_t, nuvalue: c.int) -> rawptr ---
	lua_getupvalue :: proc(L: ^State, funcindex: c.int, n: c.int) -> cstring ---
	lua_setupvalue :: proc(L: ^State, funcindex: c.int, n: c.int) -> cstring ---

	lua_pcallk :: proc(L: ^State, nargs: c.int, nresults: c.int, errfunc: c.int, ctx: c.ptrdiff_t, k: KFunction) -> c.int ---
	lua_error :: proc(L: ^State) -> c.int ---
	lua_next :: proc(L: ^State, idx: c.int) -> c.int ---
	lua_sethook :: proc(L: ^State, func: Hook_Proc, mask: c.int, count: c.int) ---
	lua_getstack :: proc(L: ^State, level: c.int, ar: ^Debug) -> c.int ---
	lua_getinfo :: proc(L: ^State, what: cstring, ar: ^Debug) -> c.int ---

	luaL_loadbufferx :: proc(L: ^State, buff: rawptr, sz: c.size_t, name: cstring, mode: cstring) -> c.int ---
	luaL_requiref :: proc(L: ^State, modname: cstring, openf: CFunction, glb: c.int) ---

	luaopen_base :: proc(L: ^State) -> c.int ---
	luaopen_coroutine :: proc(L: ^State) -> c.int ---
	luaopen_table :: proc(L: ^State) -> c.int ---
	luaopen_string :: proc(L: ^State) -> c.int ---
	luaopen_utf8 :: proc(L: ^State) -> c.int ---
	luaopen_math :: proc(L: ^State) -> c.int ---
}

lua_pop :: proc "contextless" (L: ^State, n: c.int) {
	lua_settop(L, -n - 1)
}

lua_remove :: proc "contextless" (L: ^State, idx: c.int) {
	lua_rotate(L, idx, -1)
	lua_pop(L, 1)
}

lua_pushcfunction :: proc "contextless" (L: ^State, fn: CFunction) {
	lua_pushcclosure(L, fn, 0)
}

lua_pcall :: proc "contextless" (L: ^State, nargs: c.int, nresults: c.int, errfunc: c.int) -> c.int {
	return lua_pcallk(L, nargs, nresults, errfunc, 0, nil)
}

lua_push_odin_string :: proc "contextless" (L: ^State, s: string) {
	if len(s) == 0 {
		lua_pushlstring(L, nil, 0)
	} else {
		lua_pushlstring(L, raw_data(s), c.size_t(len(s)))
	}
}

lua_to_odin_string :: proc "contextless" (L: ^State, idx: c.int) -> (string, bool) {
	if lua_type(L, idx) != LUA_TSTRING do return "", false
	n: c.size_t
	p := lua_tolstring(L, idx, &n)
	if p == nil do return "", false
	return string(p[:n]), true
}
