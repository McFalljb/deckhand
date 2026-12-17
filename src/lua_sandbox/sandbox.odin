package lua_sandbox

// Sandboxed Lua 5.4.7 runtime for `deckhand do <file.lua>` (#191 item 4).
//
// Security guarantees:
// - Custom lua_Alloc enforcing a hard memory cap (default 16 MiB).
// - Setup and result encoding run under lua_pcall so memory exhaustion never
//   triggers Lua panic / abort().
// - Instruction-count hook (LUA_MASKCOUNT) enforcing BOTH an instruction budget
//   (default 10_000_000) and a wall-clock deadline (default 5 s). Once tripped,
//   the hook re-arms at count=1 so pcall() cannot swallow the budget error, and
//   run() always returns ok=false if the budget was exceeded.
// - `__gc` finalizers are disabled in wrapped `setmetatable` (Lua 5.4 disables
//   hooks inside GCTM, so a __gc loop could otherwise hang lua_close).
// - Pattern matching backtracking in vendored lstrlib.c is step-bounded.
// - Text chunks ONLY via luaL_loadbufferx(..., "t"); binary bytecode (\x1bLua)
//   is rejected at top-level and inside the sandboxed load() wrapper.
// - Only safe standard libraries opened: base, table, string, math, utf8, coroutine.
// - Dangerous globals removed: io, os, package, debug, require, dofile, loadfile,
//   loadlib, collectgarbage, string.dump. `print` is redirected to deck.log so
//   stdout remains pure JSON.
// - Read-only `deck` global with `deck.call`, `deck.args`, `deck.log`.
// - Cycle-safe, depth-bounded (<= 32), size-bounded (<= 256 KiB), UTF-8-validated
//   Lua <-> JSON codec using src/jsonguard for all JSON parsing.

import "base:runtime"
import "core:c"
import "core:c/libc"
import "core:encoding/json"
import "core:fmt"
import "core:math"
import "core:mem"
import "core:mem/virtual"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"

DEFAULT_MAX_MEM_BYTES    :: 16 * 1024 * 1024 // 16 MiB
DEFAULT_MAX_INSTRUCTIONS :: i64(10_000_000)
DEFAULT_DEADLINE         :: 5 * time.Second
HOOK_STEP                :: c.int(1000)

MAX_JSON_DEPTH :: 32
MAX_JSON_BYTES :: 256 * 1024 // 256 KiB
MAX_LOG_LINE   :: 4096
MAX_LOG_TOTAL  :: 256 * 1024

Call_Fn :: #type proc(ud: rawptr, cmd_json: string) -> (reply_json: string, err: string)
Log_Fn  :: #type proc(ud: rawptr, line: string)

Config :: struct {
	max_mem_bytes:    int,
	max_instructions: i64,
	deadline:         time.Duration,
	args:             []string,
	call_fn:          Call_Fn,
	call_ud:          rawptr,
	log_fn:           Log_Fn,
	log_ud:           rawptr,
}

Run_Result :: struct {
	ok:                bool,
	result_json:       string,
	error:             string,
	instructions_used: i64,
	peak_mem_bytes:    int,
}

@(private)
Sandbox :: struct {
	cfg:              Config,
	mem_used:         int,
	grow_limit:       int, // zero for fixed-budget sandboxes; only the bundled UI opts in
	peak_mem:         int,
	mem_exceeded:     bool,
	instructions:     i64,
	started:          time.Tick,
	budget_exceeded:  bool,
	budget_reason:    string,
	log_bytes:        int,
	log_capped:       bool,
	loading:          bool, // Mod_VM: true ONLY during initial init.lua execution (enforces load-time-only deck.on / deck.action)
}

@(private)
sandbox_from_state :: proc "contextless" (L: ^State) -> ^Sandbox {
	ud: rawptr
	lua_getallocf(L, &ud)
	return (^Sandbox)(ud)
}

@(private)
lua_alloc_cb :: proc "c" (ud: rawptr, ptr: rawptr, osize: c.size_t, nsize: c.size_t) -> rawptr {
	sb := (^Sandbox)(ud)
	old_size := ptr != nil ? int(osize) : 0
	if nsize == 0 {
		if ptr != nil {
			libc.free(ptr)
			sb.mem_used -= old_size
			if sb.mem_used < 0 do sb.mem_used = 0
		}
		return nil
	}
	retained := sb.mem_used - old_size
	if nsize > c.size_t(sb.cfg.max_mem_bytes - retained) {
		if sb.grow_limit == 0 || nsize > c.size_t(sb.grow_limit - retained) {
			sb.mem_exceeded = true
			return nil
		}
		// Raise the allowance, not the allocation. Lua still requests and frees
		// individual blocks, including when it collects an old view.
		sb.cfg.max_mem_bytes = min(sb.grow_limit, max(2 * sb.cfg.max_mem_bytes, retained + int(nsize)))
	}
	new_used := retained + int(nsize)
	p := libc.realloc(ptr, nsize)
	if p == nil do return nil
	sb.mem_used = new_used
	if sb.mem_used > sb.peak_mem do sb.peak_mem = sb.mem_used
	return p
}

@(private)
check_budget :: proc "c" (L: ^State, sb: ^Sandbox, step: i64) -> cstring {
	if sb.budget_exceeded {
		if sb.budget_reason == "execution deadline exceeded" do return "execution deadline exceeded"
		return "instruction budget exceeded"
	}
	sb.instructions += step
	if sb.instructions > sb.cfg.max_instructions {
		sb.budget_exceeded = true
		sb.budget_reason = "instruction budget exceeded"
		lua_sethook(L, hook_cb, LUA_MASKCOUNT, 1)
		return "instruction budget exceeded"
	}
	context = runtime.default_context()
	if time.tick_since(sb.started) > sb.cfg.deadline {
		sb.budget_exceeded = true
		sb.budget_reason = "execution deadline exceeded"
		lua_sethook(L, hook_cb, LUA_MASKCOUNT, 1)
		return "execution deadline exceeded"
	}
	return nil
}

@(private)
hook_cb :: proc "c" (L: ^State, ar: ^Debug) {
	sb := sandbox_from_state(L)
	if sb == nil do return
	step := sb.budget_exceeded ? i64(1) : i64(HOOK_STEP)
	if reason := check_budget(L, sb, step); reason != nil {
		lua_pushstring(L, reason)
		lua_error(L)
	}
}

// Sandboxed setmetatable(t, mt): refuses any metatable defining __gc, because Lua 5.4
// disables hooks during GCTM finalizers and a __gc loop could hang lua_close.
// Upvalue 1 is the original base `setmetatable`.
@(private = "file")
sandbox_setmetatable_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb != nil {
		if reason := check_budget(L, sb, 0); reason != nil {
			lua_pushstring(L, reason)
			return lua_error(L)
		}
	}
	nargs := lua_gettop(L)
	if nargs >= 2 && lua_type(L, 2) == LUA_TTABLE {
		lua_pushstring(L, "__gc")
		lua_rawget(L, 2)
		has_gc := lua_type(L, -1) != LUA_TNIL
		lua_pop(L, 1)
		if has_gc {
			lua_pushstring(L, "__gc metamethod is disabled in sandbox")
			return lua_error(L)
		}
	}
	lua_pushvalue(L, lua_upvalueindex(1))
	for i in 1 ..= nargs {
		lua_pushvalue(L, i)
	}
	if lua_pcall(L, nargs, 1, 0) != LUA_OK {
		return lua_error(L)
	}
	return 1
}

// Sandboxed load(chunk [, chunkname [, mode [, env]]]): enforces text-only mode "t".
// Upvalue 1 is the original base `load` function.
@(private = "file")
sandbox_load_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb != nil {
		if reason := check_budget(L, sb, 0); reason != nil {
			lua_pushstring(L, reason)
			return lua_error(L)
		}
	}
	nargs := lua_gettop(L)
	if nargs < 1 {
		lua_pushnil(L)
		lua_pushstring(L, "bad argument #1 to 'load' (value expected)")
		return 2
	}
	if nargs >= 3 && lua_type(L, 3) != LUA_TNIL {
		mode, ok := lua_to_odin_string(L, 3)
		if !ok || mode != "t" {
			lua_pushnil(L)
			lua_pushstring(L, "binary chunks are not allowed in sandbox")
			return 2
		}
	}
	// Call original load(chunk, chunkname, "t" [, env])
	lua_pushvalue(L, lua_upvalueindex(1))
	lua_pushvalue(L, 1) // chunk
	if nargs >= 2 {
		lua_pushvalue(L, 2) // chunkname
	} else {
		lua_pushnil(L)
	}
	lua_pushstring(L, "t") // forced text mode
	call_n := c.int(3)
	if nargs >= 4 {
		lua_pushvalue(L, 4) // env
		call_n = 4
	}
	if lua_pcall(L, call_n, 2, 0) != LUA_OK {
		return lua_error(L)
	}
	return 2
}

@(private)
deck_readonly_newindex :: proc "c" (L: ^State) -> c.int {
	lua_pushstring(L, "deck table is read-only")
	return lua_error(L)
}

@(private = "file")
args_readonly_newindex :: proc "c" (L: ^State) -> c.int {
	lua_pushstring(L, "deck.args is read-only")
	return lua_error(L)
}

@(private = "file")
args_len_cb :: proc "c" (L: ^State) -> c.int {
	n := lua_rawlen(L, lua_upvalueindex(1))
	lua_pushinteger(L, i64(n))
	return 1
}

@(private = "file")
args_pairs_cb :: proc "c" (L: ^State) -> c.int {
	// Upvalue 1 = backing table, Upvalue 2 = base next
	lua_pushvalue(L, lua_upvalueindex(2))
	lua_pushvalue(L, lua_upvalueindex(1))
	lua_pushnil(L)
	return 3
}

// Sanitize control characters (keeping \t) and cap line length.
@(private = "file")
sanitize_log_line :: proc(raw: string, allocator := context.allocator) -> string {
	b := strings.builder_make(0, min(len(raw), MAX_LOG_LINE), allocator)
	for i := 0; i < len(raw) && strings.builder_len(b) < MAX_LOG_LINE; i += 1 {
		ch := raw[i]
		if ch == '\t' || (ch >= 0x20 && ch != 0x7f) {
			strings.write_byte(&b, ch)
		} else {
			strings.write_byte(&b, ' ')
		}
	}
	return strings.to_string(b)
}

@(private)
deck_log_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil do return 0
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	if sb.cfg.log_fn == nil || sb.log_capped do return 0

	context = runtime.default_context()
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil do return 0
	alloc := virtual.arena_allocator(&arena)

	nargs := lua_gettop(L)
	b := strings.builder_make(alloc)
	for i in 1 ..= nargs {
		if i > 1 do strings.write_byte(&b, '\t')
		t := lua_type(L, i)
		switch t {
		case LUA_TNIL:
			strings.write_string(&b, "nil")
		case LUA_TBOOLEAN:
			strings.write_string(&b, lua_toboolean(L, i) != 0 ? "true" : "false")
		case LUA_TNUMBER:
			if lua_isinteger(L, i) != 0 {
				fmt.sbprintf(&b, "%d", lua_tointegerx(L, i, nil))
			} else {
				fmt.sbprintf(&b, "%g", lua_tonumberx(L, i, nil))
			}
		case LUA_TSTRING:
			if s, ok := lua_to_odin_string(L, i); ok {
				strings.write_string(&b, s)
			}
		case:
			tn := lua_typename(L, t)
			fmt.sbprintf(&b, "<%s>", tn != nil ? string(tn) : "value")
		}
		if strings.builder_len(b) >= MAX_LOG_LINE do break
	}
	line := sanitize_log_line(strings.to_string(b), alloc)
	if sb.log_bytes + len(line) + 1 > MAX_LOG_TOTAL {
		sb.log_capped = true
		virtual.arena_destroy(&arena)
		return 0
	}
	sb.log_bytes += len(line) + 1
	sb.cfg.log_fn(sb.cfg.log_ud, line)
	virtual.arena_destroy(&arena)
	return 0
}

// Helper called under lua_pcall so LUA_ERRMEM during json_to_lua is caught before
// destroying the caller's Odin virtual.Arena.
@(private = "file")
push_json_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	vp := (^json.Value)(lua_topointer(L, 1))
	if vp == nil {
		lua_pushnil(L)
		return 1
	}
	if err := json_to_lua(L, vp^, 0); err != "" {
		lua_push_odin_string(L, err)
		return lua_error(L)
	}
	return 1
}

// deck.call(cmd_type, args_table?) -> result table on ok==true, raises Lua error on failure.
// All host allocations live in a per-call virtual.Arena destroyed BEFORE any lua_error longjmp.
@(private)
deck_call_cb :: proc "c" (L: ^State) -> c.int {
	sb := sandbox_from_state(L)
	if sb == nil {
		lua_pushstring(L, "sandbox state missing")
		return lua_error(L)
	}
	if reason := check_budget(L, sb, 0); reason != nil {
		lua_pushstring(L, reason)
		return lua_error(L)
	}
	if sb.cfg.call_fn == nil {
		lua_pushstring(L, "deck.call is not available")
		return lua_error(L)
	}
	nargs := lua_gettop(L)
	if nargs < 1 || lua_type(L, 1) != LUA_TSTRING {
		lua_pushstring(L, "deck.call: first argument must be a command type string")
		return lua_error(L)
	}
	cmd_type, _ := lua_to_odin_string(L, 1)
	if len(cmd_type) == 0 {
		lua_pushstring(L, "deck.call: command type must not be empty")
		return lua_error(L)
	}
	if !utf8.valid_string(cmd_type) {
		lua_pushstring(L, "deck.call: command type is not valid UTF-8")
		return lua_error(L)
	}
	if nargs >= 2 && lua_type(L, 2) != LUA_TNIL && lua_type(L, 2) != LUA_TTABLE {
		lua_pushstring(L, "deck.call: second argument must be a table or nil")
		return lua_error(L)
	}

	context = runtime.default_context()
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil {
		lua_pushstring(L, "deck.call: out of host memory")
		return lua_error(L)
	}
	alloc := virtual.arena_allocator(&arena)

	// Helper: destroy arena cleanly BEFORE lua_error longjmps.
	fail_with :: proc(L: ^State, arena: ^virtual.Arena, msg: string) -> c.int {
		// Copy message onto Lua stack before freeing arena!
		// If lua_push_odin_string hits LUA_ERRMEM, we still want arena destroyed:
		// use a fixed stack buffer for the message so we can destroy arena first.
		buf: [512]u8
		n := copy(buf[:], msg)
		virtual.arena_destroy(arena)
		lua_push_odin_string(L, string(buf[:n]))
		return lua_error(L)
	}

	// Build command JSON: {"type": cmd_type, ...args} without allocating Lua strings
	b := strings.builder_make(alloc)
	strings.write_string(&b, `{"type":`)
	write_json_string(&b, cmd_type)

	if nargs >= 2 && lua_type(L, 2) == LUA_TTABLE {
		seen := make(map[rawptr]bool, 16, alloc)
		ptr := lua_topointer(L, 2)
		seen[ptr] = true

		Entry :: struct {
			key: string,
			val: string,
		}
		entries := make([dynamic]Entry, alloc)
		lua_pushnil(L)
		for lua_next(L, 2) != 0 {
			if lua_type(L, -2) != LUA_TSTRING {
				lua_pop(L, 2)
				return fail_with(L, &arena, "deck.call: args table keys must be strings")
			}
			ks, _ := lua_to_odin_string(L, -2)
			if !utf8.valid_string(ks) {
				lua_pop(L, 2)
				return fail_with(L, &arena, "invalid UTF-8 string in JSON value")
			}
			if ks == "type" {
				lua_pop(L, 2)
				return fail_with(L, &arena, "deck.call: args table must not contain 'type'")
			}
			vb := strings.builder_make(alloc)
			enc_err := lua_to_json(L, -1, &vb, 1, &seen, MAX_JSON_BYTES, alloc)
			lua_pop(L, 1) // pop value, keep key
			if enc_err != "" {
				lua_pop(L, 1) // pop key
				return fail_with(L, &arena, enc_err)
			}
			append(&entries, Entry{
				key = strings.clone(ks, alloc),
				val = strings.to_string(vb),
			})
			if strings.builder_len(b) + len(ks) + strings.builder_len(vb) > MAX_JSON_BYTES {
				lua_pop(L, 1)
				return fail_with(L, &arena, "deck.call: JSON command exceeds 256 KiB limit")
			}
		}
		slice.sort_by(entries[:], proc(a, b: Entry) -> bool {return a.key < b.key})
		for e in entries {
			strings.write_byte(&b, ',')
			write_json_string(&b, e.key)
			strings.write_byte(&b, ':')
			strings.write_string(&b, e.val)
			if strings.builder_len(b) > MAX_JSON_BYTES {
				return fail_with(L, &arena, "deck.call: JSON command exceeds 256 KiB limit")
			}
		}
	}
	strings.write_byte(&b, '}')
	cmd_json := strings.to_string(b)

	// Re-check deadline before blocking on host call
	if reason := check_budget(L, sb, 0); reason != nil {
		virtual.arena_destroy(&arena)
		lua_pushstring(L, reason)
		return lua_error(L)
	}

	reply_json, call_err := sb.cfg.call_fn(sb.cfg.call_ud, cmd_json)

	// Re-check deadline after host call
	if reason := check_budget(L, sb, 0); reason != nil {
		virtual.arena_destroy(&arena)
		lua_pushstring(L, reason)
		return lua_error(L)
	}

	if call_err != "" {
		return fail_with(L, &arena, call_err)
	}

	v, jerr := jg.parse_string(reply_json, .JSON, true, alloc)
	if jerr != nil {
		return fail_with(L, &arena, "deck.call: invalid JSON reply from Deckhand")
	}
	obj, is_obj := v.(json.Object)
	if !is_obj {
		return fail_with(L, &arena, "deck.call: reply is not a JSON object")
	}
	ok_val, has_ok := obj["ok"].(json.Boolean)
	if !has_ok || !bool(ok_val) {
		msg := "command failed"
		if ev, has_e := obj["error"].(json.String); has_e && len(ev) > 0 {
			msg = string(ev)
		}
		return fail_with(L, &arena, msg)
	}

	// Push reply into Lua under lua_pcall so LUA_ERRMEM cannot skip arena_destroy
	lua_pushcfunction(L, push_json_cb)
	lua_pushlightuserdata(L, &v)
	pstatus := lua_pcall(L, 1, 1, 0)
	virtual.arena_destroy(&arena)
	if pstatus != LUA_OK {
		return lua_error(L)
	}
	return 1
}

// ---- Lua <-> JSON codec ----

@(private)
write_json_string :: proc(b: ^strings.Builder, s: string) {
	strings.write_byte(b, '"')
	for i := 0; i < len(s); i += 1 {
		ch := s[i]
		switch ch {
		case '"':  strings.write_string(b, `\"`)
		case '\\': strings.write_string(b, `\\`)
		case '\b': strings.write_string(b, `\b`)
		case '\f': strings.write_string(b, `\f`)
		case '\n': strings.write_string(b, `\n`)
		case '\r': strings.write_string(b, `\r`)
		case '\t': strings.write_string(b, `\t`)
		case:
			if ch < 0x20 {
				fmt.sbprintf(b, `\u%04x`, ch)
			} else {
				strings.write_byte(b, ch)
			}
		}
	}
	strings.write_byte(b, '"')
}

// Encodes Lua value at `idx` to JSON without allocating any Lua objects (all temporary
// structures live in `alloc`, an Odin arena). Validates UTF-8 on all strings and keys.
// Package-private: the UI VM (ui_vm.odin) encodes action args and persisted ui.state with it.
@(private)
lua_to_json :: proc(L: ^State, idx: c.int, b: ^strings.Builder, depth: int, seen: ^map[rawptr]bool, max_bytes: int, alloc: mem.Allocator) -> string {
	if depth > MAX_JSON_DEPTH do return "JSON nesting depth exceeded (max 32)"
	if strings.builder_len(b^) > max_bytes do return "JSON size limit exceeded (max 256 KiB)"

	abs := lua_absindex(L, idx)
	t := lua_type(L, abs)
	switch t {
	case LUA_TNIL:
		strings.write_string(b, "null")
		return ""
	case LUA_TBOOLEAN:
		strings.write_string(b, lua_toboolean(L, abs) != 0 ? "true" : "false")
		return ""
	case LUA_TNUMBER:
		if lua_isinteger(L, abs) != 0 {
			fmt.sbprintf(b, "%d", lua_tointegerx(L, abs, nil))
			return ""
		}
		f := lua_tonumberx(L, abs, nil)
		if math.is_nan(f) || math.is_inf(f, 0) {
			return "cannot encode NaN or Infinity to JSON"
		}
		if f == 0 {
			strings.write_byte(b, '0')
			return ""
		}
		buf: [64]u8
		s := strings.trim_prefix(strconv.write_float(buf[:], f, 'g', 17, 64), "+")
		strings.write_string(b, s)
		return ""
	case LUA_TSTRING:
		s, _ := lua_to_odin_string(L, abs)
		if !utf8.valid_string(s) {
			return "invalid UTF-8 string in JSON value"
		}
		write_json_string(b, s)
		if strings.builder_len(b^) > max_bytes do return "JSON size limit exceeded (max 256 KiB)"
		return ""
	case LUA_TTABLE:
		ptr := lua_topointer(L, abs)
		if ptr in seen^ do return "cannot encode cyclic table to JSON"
		seen^[ptr] = true
		defer delete_key(seen, ptr)

		if lua_checkstack(L, 4) == 0 do return "Lua stack overflow during JSON encoding"

		Entry :: struct {
			key: string,
			val: string,
		}
		int_count: i64 = 0
		min_int: i64 = max(i64)
		max_int: i64 = min(i64)
		entries := make([dynamic]Entry, alloc)
		total_est := strings.builder_len(b^)

		// Single pass: classify keys and encode object values directly without pushing new Lua strings
		lua_pushnil(L)
		for lua_next(L, abs) != 0 {
			kt := lua_type(L, -2)
			if kt == LUA_TSTRING {
				if int_count > 0 {
					lua_pop(L, 2)
					return "cannot encode table with mixed string and integer keys"
				}
				ks, _ := lua_to_odin_string(L, -2)
				if !utf8.valid_string(ks) {
					lua_pop(L, 2)
					return "invalid UTF-8 string in JSON value"
				}
				vb := strings.builder_make(alloc)
				err := lua_to_json(L, -1, &vb, depth + 1, seen, max_bytes, alloc)
				lua_pop(L, 1) // pop value, keep key
				if err != "" {
					lua_pop(L, 1)
					return err
				}
				total_est += len(ks) + strings.builder_len(vb) + 4
				if total_est > max_bytes {
					lua_pop(L, 1)
					return "JSON size limit exceeded (max 256 KiB)"
				}
				append(&entries, Entry{
					key = strings.clone(ks, alloc),
					val = strings.to_string(vb),
				})
			} else if kt == LUA_TNUMBER && lua_isinteger(L, -2) != 0 {
				if len(entries) > 0 {
					lua_pop(L, 2)
					return "cannot encode table with mixed string and integer keys"
				}
				ki := lua_tointegerx(L, -2, nil)
				int_count += 1
				if ki < min_int do min_int = ki
				if ki > max_int do max_int = ki
				lua_pop(L, 1) // pop value, keep key
			} else {
				lua_pop(L, 2)
				return "table keys must be strings or positive integers"
			}
		}

		if int_count > 0 {
			if min_int != 1 || max_int != int_count {
				return "cannot encode sparse or non-1-indexed array"
			}
			strings.write_byte(b, '[')
			for i in i64(1) ..= int_count {
				if i > 1 do strings.write_byte(b, ',')
				lua_rawgeti(L, abs, i)
				err := lua_to_json(L, -1, b, depth + 1, seen, max_bytes, alloc)
				lua_pop(L, 1)
				if err != "" do return err
			}
			strings.write_byte(b, ']')
			return ""
		}

		// Object (or empty table -> {})
		slice.sort_by(entries[:], proc(a, b: Entry) -> bool {return a.key < b.key})
		strings.write_byte(b, '{')
		for e, i in entries {
			if i > 0 do strings.write_byte(b, ',')
			write_json_string(b, e.key)
			strings.write_byte(b, ':')
			strings.write_string(b, e.val)
			if strings.builder_len(b^) > max_bytes do return "JSON size limit exceeded (max 256 KiB)"
		}
		strings.write_byte(b, '}')
		return ""
	case:
		tn := lua_typename(L, t)
		return fmt.aprintf("cannot encode Lua %s to JSON", tn != nil ? string(tn) : "value", allocator = alloc)
	}
}

@(private)
json_to_lua :: proc(L: ^State, v: json.Value, depth: int) -> string {
	if depth > MAX_JSON_DEPTH do return "JSON nesting depth exceeded (max 32)"
	if lua_checkstack(L, 4) == 0 do return "Lua stack overflow"
	switch x in v {
	case json.Null:
		lua_pushnil(L)
	case json.Boolean:
		lua_pushboolean(L, x ? 1 : 0)
	case json.Integer:
		lua_pushinteger(L, x)
	case json.Float:
		lua_pushnumber(L, x)
	case json.String:
		lua_push_odin_string(L, string(x))
	case json.Array:
		lua_createtable(L, c.int(len(x)), 0)
		for elem, i in x {
			if err := json_to_lua(L, elem, depth + 1); err != "" {
				lua_pop(L, 1)
				return err
			}
			lua_rawseti(L, -2, i64(i + 1))
		}
	case json.Object:
		lua_createtable(L, 0, c.int(len(x)))
		for k, elem in x {
			lua_push_odin_string(L, k)
			if err := json_to_lua(L, elem, depth + 1); err != "" {
				lua_pop(L, 2)
				return err
			}
			lua_rawset(L, -3)
		}
	}
	return ""
}

@(private)
open_safe_libs :: proc(L: ^State) {
	// Open ONLY safe standard libraries: base, table, string, math, utf8, coroutine.
	// Never open io, os, package, or debug.
	luaL_requiref(L, "_G", luaopen_base, 1)
	lua_pop(L, 1)
	luaL_requiref(L, "table", luaopen_table, 1)
	lua_pop(L, 1)
	luaL_requiref(L, "string", luaopen_string, 1)
	lua_pop(L, 1)
	luaL_requiref(L, "math", luaopen_math, 1)
	lua_pop(L, 1)
	luaL_requiref(L, "utf8", luaopen_utf8, 1)
	lua_pop(L, 1)
	luaL_requiref(L, "coroutine", luaopen_coroutine, 1)
	lua_pop(L, 1)

	// Wrap `load` so it enforces text-only mode "t"
	lua_getglobal(L, "load")
	lua_pushcclosure(L, sandbox_load_cb, 1)
	lua_setglobal(L, "load")

	// Wrap `setmetatable` so __gc finalizers cannot be registered
	lua_getglobal(L, "setmetatable")
	lua_pushcclosure(L, sandbox_setmetatable_cb, 1)
	lua_setglobal(L, "setmetatable")

	// Redirect `print` to deck.log so scripts never corrupt JSON stdout
	lua_pushcfunction(L, deck_log_cb)
	lua_setglobal(L, "print")

	// Explicitly nil out dangerous globals
	for name in ([]cstring{
		"io", "os", "package", "debug",
		"require", "dofile", "loadfile", "loadlib", "collectgarbage",
	}) {
		lua_pushnil(L)
		lua_setglobal(L, name)
	}

	// Remove string.dump (can emit bytecode)
	lua_getglobal(L, "string")
	if lua_type(L, -1) == LUA_TTABLE {
		lua_pushnil(L)
		lua_setfield(L, -2, "dump")
	}
	lua_pop(L, 1)
}

@(private = "file")
install_deck_global :: proc(L: ^State, args: []string) {
	// Backing table for deck.args
	lua_createtable(L, c.int(len(args)), 0)
	for arg, i in args {
		lua_push_odin_string(L, arg)
		lua_rawseti(L, -2, i64(i + 1))
	}
	// Stack: [args_backing]

	// Read-only proxy for deck.args
	lua_createtable(L, 0, 0)
	// Stack: [args_backing, args_proxy]
	lua_createtable(L, 0, 5) // metatable
	lua_pushvalue(L, -3)     // args_backing
	lua_setfield(L, -2, "__index")
	lua_pushcfunction(L, args_readonly_newindex)
	lua_setfield(L, -2, "__newindex")
	lua_pushvalue(L, -3) // args_backing upvalue
	lua_pushcclosure(L, args_len_cb, 1)
	lua_setfield(L, -2, "__len")
	lua_pushvalue(L, -3)     // args_backing upvalue 1
	lua_getglobal(L, "next") // next upvalue 2
	lua_pushcclosure(L, args_pairs_cb, 2)
	lua_setfield(L, -2, "__pairs")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setmetatable(L, -2) // sets metatable on args_proxy
	// Stack: [args_backing, args_proxy]

	// Backing table for `deck`
	lua_createtable(L, 0, 3)
	// Stack: [args_backing, args_proxy, deck_backing]
	lua_pushcfunction(L, deck_call_cb)
	lua_setfield(L, -2, "call")
	lua_pushcfunction(L, deck_log_cb)
	lua_setfield(L, -2, "log")
	lua_pushvalue(L, -2) // args_proxy
	lua_setfield(L, -2, "args")

	// Read-only proxy for `deck`
	lua_createtable(L, 0, 0)
	// Stack: [args_backing, args_proxy, deck_backing, deck_proxy]
	lua_createtable(L, 0, 3) // metatable
	lua_pushvalue(L, -3)     // deck_backing
	lua_setfield(L, -2, "__index")
	lua_pushcfunction(L, deck_readonly_newindex)
	lua_setfield(L, -2, "__newindex")
	lua_pushboolean(L, 0)
	lua_setfield(L, -2, "__metatable")
	lua_setmetatable(L, -2)

	lua_setglobal(L, "deck")
	lua_pop(L, 3) // pop deck_backing, args_proxy, args_backing
}

// Protected setup callback so LUA_ERRMEM during library init cannot panic/abort.
@(private = "file")
setup_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	sb := sandbox_from_state(L)
	open_safe_libs(L)
	install_deck_global(L, sb.cfg.args)
	return 0
}

@(private = "file")
Encode_Ctx :: struct {
	out_json: string,
	err:      string,
	alloc:    mem.Allocator,
}

// Protected result-encoding callback so any Lua C-API OOM cannot panic/abort.
@(private = "file")
encode_result_cb :: proc "c" (L: ^State) -> c.int {
	context = runtime.default_context()
	ec := (^Encode_Ctx)(lua_topointer(L, 1))
	// Stack: [1 = ec lightuserdata, 2 = return value]
	arena: virtual.Arena
	if virtual.arena_init_growing(&arena) != nil {
		ec.err = strings.clone("out of host memory encoding result", ec.alloc)
		return 0
	}
	defer virtual.arena_destroy(&arena)
	a := virtual.arena_allocator(&arena)
	b := strings.builder_make(a)
	seen := make(map[rawptr]bool, 16, a)
	if enc_err := lua_to_json(L, 2, &b, 0, &seen, MAX_JSON_BYTES, a); enc_err != "" {
		ec.err = strings.clone(enc_err, ec.alloc)
		return 0
	}
	ec.out_json = strings.clone(strings.to_string(b), ec.alloc)
	return 0
}

// Runs a Lua 5.4 text chunk inside a fresh sandboxed VM.
run :: proc(source: string, chunk_name := "@script.lua", cfg := Config{}, allocator := context.allocator) -> (res: Run_Result) {
	sb := Sandbox{cfg = cfg}
	if sb.cfg.max_mem_bytes <= 0 do sb.cfg.max_mem_bytes = DEFAULT_MAX_MEM_BYTES
	if sb.cfg.max_instructions <= 0 do sb.cfg.max_instructions = DEFAULT_MAX_INSTRUCTIONS
	if sb.cfg.deadline <= 0 do sb.cfg.deadline = DEFAULT_DEADLINE
	sb.started = time.tick_now()

	// Reject binary bytecode before even handing it to Lua
	if len(source) > 0 && source[0] == 0x1b {
		res.error = strings.clone("binary bytecode chunks are not allowed in sandbox", allocator)
		return
	}

	L := lua_newstate(lua_alloc_cb, &sb)
	if L == nil {
		res.error = strings.clone(sb.mem_exceeded ? "memory limit exceeded" : "failed to create Lua state", allocator)
		return
	}
	defer {
		lua_close(L)
		res.instructions_used = sb.instructions
		res.peak_mem_bytes = sb.peak_mem
	}

	// Protected setup (open_safe_libs + install_deck_global) so OOM never calls abort()
	lua_pushcfunction(L, setup_cb)
	if setup_status := lua_pcall(L, 0, 0, 0); setup_status != LUA_OK || sb.mem_exceeded {
		msg := "memory limit exceeded during sandbox init"
		if setup_status != LUA_ERRMEM && !sb.mem_exceeded {
			if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 do msg = s
		}
		res.error = strings.clone(msg, allocator)
		return
	}

	// Load text chunk ONLY ("t")
	cname := strings.clone_to_cstring(chunk_name, context.temp_allocator)
	src_ptr: rawptr = len(source) > 0 ? raw_data(source) : nil
	load_status := luaL_loadbufferx(L, src_ptr, c.size_t(len(source)), cname, "t")
	if load_status != LUA_OK {
		msg := "failed to load Lua script"
		if load_status == LUA_ERRMEM || sb.mem_exceeded {
			msg = "memory limit exceeded"
		} else if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 {
			msg = s
		}
		res.error = strings.clone(msg, allocator)
		return
	}

	// Install instruction-count hook (also checks wall-clock deadline)
	sb.started = time.tick_now()
	lua_sethook(L, hook_cb, LUA_MASKCOUNT, HOOK_STEP)

	// Execute chunk, capturing 1 return value
	status := lua_pcall(L, 0, 1, 0)
	if sb.budget_exceeded {
		res.error = strings.clone(sb.budget_reason != "" ? sb.budget_reason : "instruction budget exceeded", allocator)
		return
	}
	if status != LUA_OK {
		msg := "Lua runtime error"
		if status == LUA_ERRMEM || sb.mem_exceeded {
			msg = "memory limit exceeded"
		} else if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 {
			msg = s
		}
		res.error = strings.clone(msg, allocator)
		return
	}

	// Protected result serialization to JSON (zero Lua allocations inside lua_to_json)
	ec := Encode_Ctx{alloc = allocator}
	lua_pushcfunction(L, encode_result_cb)
	lua_pushlightuserdata(L, &ec)
	lua_pushvalue(L, -3) // the script's return value
	enc_status := lua_pcall(L, 2, 0, 0)
	if enc_status != LUA_OK {
		msg := "memory limit exceeded"
		if enc_status != LUA_ERRMEM {
			if s, ok := lua_to_odin_string(L, -1); ok && len(s) > 0 do msg = s
		}
		res.error = strings.clone(msg, allocator)
		return
	}
	if ec.err != "" {
		res.error = ec.err
		return
	}
	res.ok = true
	res.result_json = ec.out_json
	return
}
