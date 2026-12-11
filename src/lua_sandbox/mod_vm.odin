package lua_sandbox

// Persistent sandboxed Lua 5.4.7 VM for supervised mods (`tools/deckhand-mod-host`).
//
// Extends the core sandbox with:
// - `deck.on(event_type, fn)` — LOAD-TIME ONLY registration (throws Lua error after load).
// - `deck.action(spec)` — LOAD-TIME ONLY registration ({id, title, subtitle?, handler}):
//   calls `mod_register_action` over `cfg.call_fn` and stores handler in Lua registry.
// - `deck.ui.input(prompt, opts?)` and `deck.ui.pick(prompt, items, opts?)` — calls
//   `mod_ui_prompt` over `cfg.call_fn`, returning `(value, nil)` or `(nil, reason)`.
// - `deck.exec(spec, fn?)` — calls `mod_exec` and returns its exec_id; `fn` (kept in a registry
//   table by exec_id, so allowed after load, unlike deck.on) runs once on that exec's
//   `mod.exec.done` under the normal per-event budget. No blocking variant: the 5 s deadline.
// - Per-event instruction & wall-clock budget reset on every `mod_vm_dispatch` call.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:time"
import jg "../jsonguard"

MOD_REG_EVENTS  :: "__dh_mod_events"
MOD_REG_ACTIONS :: "__dh_mod_actions"
MOD_REG_EXECS   :: "__dh_mod_execs" // exec_id -> deck.exec callback

MOD_SURFACE_PRELUDE :: `
local backing, call, execs = ...
local function ro(t)
	return setmetatable({}, {
		__index = t,
		__newindex = function() error("deck table is read-only", 2) end,
		__metatable = false,
	})
end
backing.panel = ro({
	set = function(spec)
		if type(spec) ~= "table" then error("deck.panel.set: expected table", 2) end
		return call("mod_panel_set", spec)
	end,
	remove = function(panel_id, session_id)
		local t = { panel_id = panel_id }
		if session_id ~= nil then t.session_id = session_id end
		return call("mod_panel_remove", t)
	end,
})
backing.bar = ro({
	set = function(spec)
		if type(spec) ~= "table" then error("deck.bar.set: expected table", 2) end
		return call("bar.set", spec)
	end,
	remove = function(bar_id, session_id)
		local t = { bar_id = bar_id }
		if session_id ~= nil then t.session_id = session_id end
		return call("bar.remove", t)
	end,
})
backing.exec = function(spec, fn)
	if type(spec) ~= "table" then error("deck.exec: expected a spec table {argv | cmd, cwd?, stdin?, env?, timeout_s?}", 2) end
	if fn ~= nil and type(fn) ~= "function" then error("deck.exec: second argument must be a function", 2) end
	local r = call("mod_exec", spec)
	local id = r and r.data and r.data.exec_id
	if math.type(id) ~= "integer" then error("deck.exec: no exec_id in the reply", 2) end
	if fn ~= nil then execs[id] = fn end
	return id
end
backing.style = ro({
	set = function(spec)
		if type(spec) ~= "table" then error("deck.style.set: expected table", 2) end
		return call("mod_style_set", spec)
	end,
	clear = function(target_kind, target_id)
		local t = {}
		if target_kind ~= nil then t.target_kind = target_kind end
		if target_id ~= nil then t.target_id = target_id end
		return call("mod_style_clear", t)
	end,
})
`

Mod_VM :: struct {
	L:        ^State,
	sb:       ^Sandbox,
	mod_id:   string,
	last_ran: bool, // true if the last mod_vm_dispatch invoked at least one Lua handler
}

// deck.on(event_type, fn) — load-time registration ONLY.
@(private = "file")
deck_on_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil do return 0
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	if !sb.loading {
		lua_pushstring(L, "deck.on can only be called during mod load")
		return lua_error(L)
	}
	ev_name, ok := lua_to_odin_string(L, 1)
	if !ok || len(ev_name) == 0 || len(ev_name) > 128 {
		lua_pushstring(L, "deck.on: first argument must be a non-empty event name string")
		return lua_error(L)
	}
	if lua_type(L, 2) != LUA_TFUNCTION {
		lua_pushstring(L, "deck.on: second argument must be a handler function")
		return lua_error(L)
	}

	// registry[MOD_REG_EVENTS][ev_name][#list + 1] = fn
	lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_EVENTS)
	lua_push_odin_string(L, ev_name)
	lua_rawget(L, -2)
	if lua_type(L, -1) != LUA_TTABLE {
		lua_pop(L, 1)
		lua_createtable(L, 2, 0)
		lua_push_odin_string(L, ev_name)
		lua_pushvalue(L, -2)
		lua_rawset(L, -4)
	}
	n := i64(lua_rawlen(L, -1))
	lua_pushvalue(L, 2)
	lua_rawseti(L, -2, n + 1)
	lua_pop(L, 2)
	return 0
}

// deck.action({id, title, subtitle?, handler}) — load-time registration ONLY.
@(private = "file")
deck_action_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil do return 0
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	if !sb.loading {
		lua_pushstring(L, "deck.action can only be called during mod load")
		return lua_error(L)
	}
	if lua_type(L, 1) != LUA_TTABLE {
		lua_pushstring(L, "deck.action: argument must be a spec table {id, title, subtitle?, handler}")
		return lua_error(L)
	}

	lua_getfield(L, 1, "id")
	action_id, id_ok := lua_to_odin_string(L, -1)
	lua_pop(L, 1)
	if !id_ok || len(action_id) == 0 || len(action_id) > 48 {
		lua_pushstring(L, "deck.action: spec.id must be a non-empty string")
		return lua_error(L)
	}

	lua_getfield(L, 1, "title")
	title, title_ok := lua_to_odin_string(L, -1)
	lua_pop(L, 1)
	if !title_ok || len(title) == 0 || len(title) > 120 {
		lua_pushstring(L, "deck.action: spec.title must be a non-empty string")
		return lua_error(L)
	}

	subtitle := ""
	lua_getfield(L, 1, "subtitle")
	if lua_type(L, -1) == LUA_TSTRING {
		subtitle, _ = lua_to_odin_string(L, -1)
	}
	lua_pop(L, 1)

	lua_getfield(L, 1, "handler")
	if lua_type(L, -1) != LUA_TFUNCTION {
		lua_pop(L, 1)
		lua_pushstring(L, "deck.action: spec.handler must be a function")
		return lua_error(L)
	}

	// Register handler in registry[MOD_REG_ACTIONS][action_id] = handler
	lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_ACTIONS)
	lua_push_odin_string(L, action_id)
	lua_pushvalue(L, -3) // handler
	lua_rawset(L, -3)
	lua_pop(L, 2) // pop actions table and handler

	// Notify core via mod_register_action if call_fn is wired
	if sb.cfg.call_fn != nil {
		context = runtime.default_context()
		arena: virtual.Arena
		if virtual.arena_init_growing(&arena) == nil {
			defer virtual.arena_destroy(&arena)
			a := virtual.arena_allocator(&arena)
			b := strings.builder_make(a)
			strings.write_string(&b, `{"type":"mod_register_action","action_id":`)
			write_json_string(&b, action_id)
			strings.write_string(&b, `,"title":`)
			write_json_string(&b, title)
			if subtitle != "" {
				strings.write_string(&b, `,"subtitle":`)
				write_json_string(&b, subtitle)
			}
			strings.write_byte(&b, '}')
			_, cerr := sb.cfg.call_fn(sb.cfg.call_ud, strings.to_string(b))
			if cerr != "" {
				lua_push_odin_string(L, cerr)
				return lua_error(L)
			}
		}
	}
	return 0
}

// Helper for deck.ui.input / deck.ui.pick: calls mod_ui_prompt and returns (value, nil) or (nil, reason).
@(private = "file")
deck_ui_prompt_call :: proc(L: ^State, sb: ^Sandbox, cmd_json: string) -> c.int {
	if sb.cfg.call_fn == nil {
		lua_pushnil(L)
		lua_pushstring(L, "no_window")
		return 2
	}
	// Exclude wall-clock time spent waiting on user UI prompt from the 5s execution deadline.
	wait_start := time.tick_now()
	reply_json, cerr := sb.cfg.call_fn(sb.cfg.call_ud, cmd_json)
	wait_dur := time.tick_since(wait_start)
	if wait_dur > 0 {
		sb.started = time.tick_add(sb.started, wait_dur)
	}
	if cerr != "" {
		lua_pushnil(L)
		lua_push_odin_string(L, cerr)
		return 2
	}
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil {
		lua_pushnil(L)
		lua_pushstring(L, "out of memory")
		return 2
	}
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)
	v, perr := jg.parse_string(reply_json, .JSON, true, a)
	if perr != nil {
		lua_pushnil(L)
		lua_pushstring(L, "invalid reply")
		return 2
	}
	obj, is_obj := v.(json.Object)
	if !is_obj {
		lua_pushnil(L)
		lua_pushstring(L, "invalid reply")
		return 2
	}
	// Reply envelope from core may be {ok: true, data: {ok: true, value: "..."}} or direct {ok: true, value: "..."}
	payload := obj
	if d, has_d := obj["data"].(json.Object); has_d {
		payload = d
	}
	if ok_v, is_b := payload["ok"].(json.Boolean); is_b && bool(ok_v) {
		val := ""
		if sv, is_s := payload["value"].(json.String); is_s do val = string(sv)
		lua_push_odin_string(L, val)
		lua_pushnil(L)
		return 2
	}
	reason := "cancelled"
	if rv, is_s := payload["reason"].(json.String); is_s && len(rv) > 0 {
		reason = string(rv)
	} else if ev, is_e := obj["error"].(json.String); is_e && len(ev) > 0 {
		reason = string(ev)
	}
	lua_pushnil(L)
	lua_push_odin_string(L, reason)
	return 2
}

// deck.ui.input(prompt, opts?) -> (value, nil) | (nil, reason)
@(private = "file")
deck_ui_input_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil do return 0
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	prompt, pok := lua_to_odin_string(L, 1)
	if !pok || len(prompt) == 0 {
		lua_pushstring(L, "deck.ui.input: prompt string required")
		return lua_error(L)
	}
	placeholder := ""
	timeout_ms := 0
	if lua_gettop(L) >= 2 && lua_type(L, 2) == LUA_TTABLE {
		lua_getfield(L, 2, "placeholder")
		if lua_type(L, -1) == LUA_TSTRING do placeholder, _ = lua_to_odin_string(L, -1)
		lua_pop(L, 1)
		lua_getfield(L, 2, "timeout_ms")
		if lua_type(L, -1) == LUA_TNUMBER do timeout_ms = int(lua_tointegerx(L, -1, nil))
		lua_pop(L, 1)
	}

	context = runtime.default_context()
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil {
		lua_pushnil(L)
		lua_pushstring(L, "out of memory")
		return 2
	}
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)
	b := strings.builder_make(a)
	strings.write_string(&b, `{"type":"mod_ui_prompt","kind":"input","prompt":`)
	write_json_string(&b, prompt)
	if placeholder != "" {
		strings.write_string(&b, `,"placeholder":`)
		write_json_string(&b, placeholder)
	}
	if timeout_ms > 0 {
		fmt.sbprintf(&b, `,"timeout_ms":%d`, timeout_ms)
	}
	strings.write_byte(&b, '}')
	return deck_ui_prompt_call(L, sb, strings.to_string(b))
}

// deck.ui.pick(prompt, items, opts?) -> (value, nil) | (nil, reason)
@(private = "file")
deck_ui_pick_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil do return 0
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	prompt, pok := lua_to_odin_string(L, 1)
	if !pok || len(prompt) == 0 {
		lua_pushstring(L, "deck.ui.pick: prompt string required")
		return lua_error(L)
	}
	if lua_type(L, 2) != LUA_TTABLE {
		lua_pushstring(L, "deck.ui.pick: items array table required")
		return lua_error(L)
	}
	timeout_ms := 0
	if lua_gettop(L) >= 3 && lua_type(L, 3) == LUA_TTABLE {
		lua_getfield(L, 3, "timeout_ms")
		if lua_type(L, -1) == LUA_TNUMBER do timeout_ms = int(lua_tointegerx(L, -1, nil))
		lua_pop(L, 1)
	}

	context = runtime.default_context()
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil {
		lua_pushnil(L)
		lua_pushstring(L, "out of memory")
		return 2
	}
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)
	b := strings.builder_make(a)
	strings.write_string(&b, `{"type":"mod_ui_prompt","kind":"pick","prompt":`)
	write_json_string(&b, prompt)
	strings.write_string(&b, `,"items":[`)
	n := i64(lua_rawlen(L, 2))
	for i in 1 ..= n {
		if i > 1 do strings.write_byte(&b, ',')
		lua_rawgeti(L, 2, i)
		s, sok := lua_to_odin_string(L, -1)
		lua_pop(L, 1)
		if !sok {
			lua_pushstring(L, "deck.ui.pick: all items must be strings")
			return lua_error(L)
		}
		write_json_string(&b, s)
	}
	strings.write_byte(&b, ']')
	if timeout_ms > 0 {
		fmt.sbprintf(&b, `,"timeout_ms":%d`, timeout_ms)
	}
	strings.write_byte(&b, '}')
	return deck_ui_prompt_call(L, sb, strings.to_string(b))
}

@(private = "file")
mod_setup_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	open_safe_libs(L)

	// Registry tables for event listeners and registered actions
	lua_createtable(L, 0, 8)
	lua_setfield(L, LUA_REGISTRYINDEX, MOD_REG_EVENTS)
	lua_createtable(L, 0, 8)
	lua_setfield(L, LUA_REGISTRYINDEX, MOD_REG_ACTIONS)
	lua_createtable(L, 0, 4)
	lua_setfield(L, LUA_REGISTRYINDEX, MOD_REG_EXECS)

	// deck.ui backing + read-only proxy
	lua_createtable(L, 0, 2)
	lua_pushcfunction(L, deck_ui_input_cb)
	lua_setfield(L, -2, "input")
	lua_pushcfunction(L, deck_ui_pick_cb)
	lua_setfield(L, -2, "pick")

	lua_createtable(L, 0, 0) // ui_proxy
	lua_createtable(L, 0, 3) // ui_mt
	lua_pushvalue(L, -3)     // ui_backing
	lua_setfield(L, -2, "__index")
	lua_pushcfunction(L, deck_readonly_newindex)
	lua_setfield(L, -2, "__newindex")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setmetatable(L, -2)

	// deck backing + read-only proxy
	lua_createtable(L, 0, 8)
	lua_pushcfunction(L, deck_call_cb)
	lua_setfield(L, -2, "call")
	lua_pushcfunction(L, deck_log_cb)
	lua_setfield(L, -2, "log")
	lua_pushcfunction(L, deck_on_cb)
	lua_setfield(L, -2, "on")
	lua_pushcfunction(L, deck_action_cb)
	lua_setfield(L, -2, "action")
	lua_pushvalue(L, -2) // ui_proxy
	lua_setfield(L, -2, "ui")

	// Install read-only deck.panel, deck.bar, and deck.style wrappers delegating to deck.call
	prelude := MOD_SURFACE_PRELUDE
	if luaL_loadbufferx(L, raw_data(prelude), c.size_t(len(prelude)), "@deck_surfaces", "t") != LUA_OK {
		return lua_error(L)
	}
	lua_pushvalue(L, -2) // deck_backing
	lua_pushcfunction(L, deck_call_cb)
	lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_EXECS)
	if lua_pcall(L, 3, 0, 0) != LUA_OK {
		return lua_error(L)
	}

	lua_createtable(L, 0, 0) // deck_proxy
	lua_createtable(L, 0, 3) // deck_mt
	lua_pushvalue(L, -3)     // deck_backing
	lua_setfield(L, -2, "__index")
	lua_pushcfunction(L, deck_readonly_newindex)
	lua_setfield(L, -2, "__newindex")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setmetatable(L, -2)

	lua_setglobal(L, "deck")
	lua_pop(L, 3) // deck_backing, ui_proxy, ui_backing
	return 0
}

// Creates a persistent sandboxed Mod_VM and loads `init_lua` (text-only) with load-time
// registration enabled. Once `init_lua` returns, `deck.on` and `deck.action` are locked out.
mod_vm_create :: proc(mod_id, init_lua: string, chunk_name := "@init.lua", cfg := Config{}, allocator := context.allocator) -> (vm: ^Mod_VM, err: string) {
	if len(init_lua) > 0 && init_lua[0] == 0x1b {
		return nil, strings.clone("binary bytecode chunks are not allowed in sandbox", allocator)
	}
	sb := new(Sandbox, runtime.heap_allocator())
	sb.cfg = cfg
	if sb.cfg.max_mem_bytes <= 0 do sb.cfg.max_mem_bytes = DEFAULT_MAX_MEM_BYTES
	if sb.cfg.max_instructions <= 0 do sb.cfg.max_instructions = DEFAULT_MAX_INSTRUCTIONS
	if sb.cfg.deadline <= 0 do sb.cfg.deadline = DEFAULT_DEADLINE
	sb.started = time.tick_now()

	L := lua_newstate(lua_alloc_cb, sb)
	if L == nil {
		free(sb, runtime.heap_allocator())
		return nil, strings.clone("failed to create Lua state", allocator)
	}

	cleanup_fail :: proc(L: ^State, sb: ^Sandbox, msg: string, alloc: runtime.Allocator) -> (^Mod_VM, string) {
		lua_close(L)
		free(sb, runtime.heap_allocator())
		return nil, strings.clone(msg, alloc)
	}

	lua_pushcfunction(L, mod_setup_cb)
	if st := lua_pcall(L, 0, 0, 0); st != LUA_OK || sb.mem_exceeded {
		msg := "failed to initialize mod sandbox"
		if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 do msg = s
		return cleanup_fail(L, sb, msg, allocator)
	}

	cname := strings.clone_to_cstring(chunk_name, context.temp_allocator)
	src_ptr: rawptr = len(init_lua) > 0 ? raw_data(init_lua) : nil
	if lst := luaL_loadbufferx(L, src_ptr, c.size_t(len(init_lua)), cname, "t"); lst != LUA_OK {
		msg := "failed to load init.lua"
		if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 do msg = s
		return cleanup_fail(L, sb, msg, allocator)
	}

	// Execute initial script with loading = true so deck.on & deck.action are allowed.
	sb.loading = true
	sb.instructions = 0
	sb.budget_exceeded = false
	sb.started = time.tick_now()
	lua_sethook(L, hook_cb, LUA_MASKCOUNT, HOOK_STEP)
	st := lua_pcall(L, 0, 0, 0)
	sb.loading = false

	if sb.budget_exceeded {
		msg := sb.budget_reason != "" ? sb.budget_reason : "instruction budget exceeded"
		return cleanup_fail(L, sb, msg, allocator)
	}
	if st != LUA_OK {
		msg := "Lua runtime error during mod load"
		if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 do msg = s
		return cleanup_fail(L, sb, msg, allocator)
	}

	vm = new(Mod_VM, runtime.heap_allocator())
	vm.L = L
	vm.sb = sb
	vm.mod_id = strings.clone(mod_id, runtime.heap_allocator())
	return vm, ""
}

// Dispatches an event JSON payload to all `deck.on(event_name, ...)` handlers and
// (for `mod.action`) the matching `deck.action` handler under a fresh per-call budget.
mod_vm_dispatch :: proc(vm: ^Mod_VM, event_name, event_json: string, action_id := "", allocator := context.allocator) -> (ok: bool, err: string) {
	if vm == nil || vm.L == nil do return false, strings.clone("vm is closed", allocator)
	vm.last_ran = false
	L := vm.L
	sb := vm.sb

	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return false, strings.clone("out of memory", allocator)
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)

	ev_val, perr := jg.parse_string(event_json, .JSON, true, a)
	if perr != nil do return false, strings.clone("invalid event JSON", allocator)

	invoke_fn :: proc(L: ^State, sb: ^Sandbox, ev_val: json.Value, alloc: runtime.Allocator) -> (bool, string) {
		// Top of stack must be the handler function; pops it on return.
		sb.loading = false
		sb.instructions = 0
		sb.budget_exceeded = false
		sb.budget_reason = ""
		sb.started = time.tick_now()
		lua_sethook(L, hook_cb, LUA_MASKCOUNT, HOOK_STEP)

		if jerr := json_to_lua(L, ev_val, 0); jerr != "" {
			lua_pop(L, 1) // pop fn
			return false, strings.clone(jerr, alloc)
		}
		st := lua_pcall(L, 1, 0, 0)
		if sb.budget_exceeded {
			if st != LUA_OK do lua_pop(L, 1)
			msg := sb.budget_reason != "" ? sb.budget_reason : "instruction budget exceeded"
			return false, strings.clone(msg, alloc)
		}
		if st != LUA_OK {
			msg := "Lua handler error"
			if s, sok := lua_to_odin_string(L, -1); sok && len(s) > 0 do msg = s
			lua_pop(L, 1)
			return false, strings.clone(msg, alloc)
		}
		return true, ""
	}

	// 1. Invoke all deck.on(event_name, fn) listeners. For mod.exec.done a failing listener's
	// error waits for step 3: the exec's deck.exec callback runs (and is forgotten) regardless.
	first_err := ""
	lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_EVENTS)
	lua_push_odin_string(L, event_name)
	lua_rawget(L, -2)
	if lua_type(L, -1) == LUA_TTABLE {
		n := i64(lua_rawlen(L, -1))
		for i in 1 ..= n {
			lua_rawgeti(L, -1, i)
			if lua_type(L, -1) == LUA_TFUNCTION {
				vm.last_ran = true
				if iok, ierr := invoke_fn(L, sb, ev_val, allocator); !iok {
					if event_name == "mod.exec.done" {
						first_err = ierr
						break // list + events table: popped below
					}
					lua_pop(L, 2) // list + events table
					return false, ierr
				}
			} else {
				lua_pop(L, 1)
			}
		}
	}
	lua_pop(L, 2) // list/nil + events table

	// 2. For mod.action, invoke the matching deck.action handler
	if event_name == "mod.action" && action_id != "" {
		lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_ACTIONS)
		lua_push_odin_string(L, action_id)
		lua_rawget(L, -2)
		if lua_type(L, -1) == LUA_TFUNCTION {
			vm.last_ran = true
			if iok, ierr := invoke_fn(L, sb, ev_val, allocator); !iok {
				lua_pop(L, 1) // actions table
				return false, ierr
			}
		} else {
			lua_pop(L, 1)
		}
		lua_pop(L, 1) // actions table
	}

	// 3. For mod.exec.done, the deck.exec callback of that exec_id, once
	if event_name == "mod.exec.done" {
		if obj, is_obj := ev_val.(json.Object); is_obj {
			if id, is_int := obj["exec_id"].(json.Integer); is_int {
				lua_getfield(L, LUA_REGISTRYINDEX, MOD_REG_EXECS)
				lua_pushinteger(L, i64(id))
				lua_rawget(L, -2)
				if lua_type(L, -1) == LUA_TFUNCTION {
					// forget it first: a failing callback is not run again
					lua_pushinteger(L, i64(id))
					lua_pushnil(L)
					lua_rawset(L, -4)
					vm.last_ran = true
					if iok, ierr := invoke_fn(L, sb, ev_val, allocator); !iok {
						lua_pop(L, 1) // execs table
						if first_err != "" {
							delete(ierr, allocator)
							return false, first_err
						}
						return false, ierr
					}
				} else {
					lua_pop(L, 1)
				}
				lua_pop(L, 1) // execs table
			}
		}
	}

	if first_err != "" do return false, first_err
	return true, ""
}

mod_vm_destroy :: proc(vm: ^Mod_VM) {
	if vm == nil do return
	if vm.L != nil do lua_close(vm.L)
	if vm.sb != nil do free(vm.sb, runtime.heap_allocator())
	delete(vm.mod_id, runtime.heap_allocator())
	free(vm, runtime.heap_allocator())
}

// Validates that `init_lua` is valid text-only Lua 5.4 syntax without executing any code or handlers.
mod_vm_check_syntax :: proc(init_lua: string, chunk_name := "@init.lua", allocator := context.allocator) -> (ok: bool, err: string) {
	if len(init_lua) > 0 && init_lua[0] == 0x1b {
		return false, strings.clone("binary bytecode chunks are not allowed in sandbox", allocator)
	}
	sb := new(Sandbox, runtime.heap_allocator())
	defer free(sb, runtime.heap_allocator())
	sb.cfg.max_mem_bytes = DEFAULT_MAX_MEM_BYTES
	sb.cfg.max_instructions = DEFAULT_MAX_INSTRUCTIONS
	sb.cfg.deadline = DEFAULT_DEADLINE
	sb.started = time.tick_now()

	L := lua_newstate(lua_alloc_cb, sb)
	if L == nil {
		return false, strings.clone("failed to create Lua state", allocator)
	}
	defer lua_close(L)

	cname := strings.clone_to_cstring(chunk_name, context.temp_allocator)
	src_ptr: rawptr = len(init_lua) > 0 ? raw_data(init_lua) : nil
	if lst := luaL_loadbufferx(L, src_ptr, c.size_t(len(init_lua)), cname, "t"); lst != LUA_OK {
		msg := "Lua syntax error"
		if s, sok := lua_to_odin_string(L, -1); sok && len(s) > 0 do msg = s
		return false, strings.clone(msg, allocator)
	}
	return true, ""
}
