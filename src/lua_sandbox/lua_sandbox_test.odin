package lua_sandbox

import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
lua_sandbox_basic_return_and_safe_libs :: proc(t: ^testing.T) {
	r := run(`
		local parts = {"a", "b", "c"}
		local co = coroutine.create(function() coroutine.yield(42) end)
		local ok, v = coroutine.resume(co)
		return {
			joined = table.concat(parts, "-"),
			upper = string.upper("hi"),
			sq = math.floor(math.sqrt(81)),
			ulen = utf8.len("héllo"),
			co_ok = ok,
			co_val = v,
		}
	`)
	testing.expectf(t, r.ok, "expected ok, got error: %s", r.error)
	testing.expect_value(t, r.result_json, `{"co_ok":true,"co_val":42,"joined":"a-b-c","sq":9,"ulen":5,"upper":"HI"}`)

	// Nil / no return -> null
	r2 := run(`local x = 1 + 2`)
	testing.expect(t, r2.ok, r2.error)
	testing.expect_value(t, r2.result_json, "null")
}

@(test)
lua_sandbox_dangerous_globals_removed :: proc(t: ^testing.T) {
	r := run(`
		local blocked = {
			io = io,
			os = os,
			package = package,
			debug = debug,
			require = require,
			dofile = dofile,
			loadfile = loadfile,
			loadlib = loadlib,
			collectgarbage = collectgarbage,
			string_dump = string.dump,
		}
		local found = {}
		for k, v in pairs(blocked) do
			if v ~= nil then found[k] = type(v) end
		end
		return found
	`)
	testing.expectf(t, r.ok, "expected ok, got error: %s", r.error)
	testing.expect_value(t, r.result_json, "{}")
}

@(test)
lua_sandbox_rejects_binary_bytecode :: proc(t: ^testing.T) {
	// Top-level binary chunk
	r := run("\x1bLua\x54\x00\x19\x93\r\n\x1a\n")
	testing.expect(t, !r.ok, "top-level bytecode must be rejected")

	// load() with binary chunk
	r2 := run(`
		local fn, err = load("\x1bLua\x54\x00")
		return {fn = fn, has_err = (err ~= nil)}
	`)
	testing.expectf(t, r2.ok, "expected ok, got: %s", r2.error)
	testing.expect_value(t, r2.result_json, `{"has_err":true}`)

	// load() with mode "b" or "bt"
	r3 := run(`
		local f1, e1 = load("return 1", "x", "b")
		local f2, e2 = load("return 1", "x", "bt")
		local f3, e3 = load("return 40 + 2", "x", "t")
		return {b_blocked = (f1 == nil and e1 ~= nil), bt_blocked = (f2 == nil and e2 ~= nil), t_val = f3()}
	`)
	testing.expectf(t, r3.ok, "expected ok, got: %s", r3.error)
	testing.expect_value(t, r3.result_json, `{"b_blocked":true,"bt_blocked":true,"t_val":42}`)
}

@(test)
lua_sandbox_instruction_budget_kills_infinite_loop_and_pcall :: proc(t: ^testing.T) {
	cfg := Config{max_instructions = 20_000, deadline = 5 * time.Second}

	// Plain infinite loop
	r1 := run(`while true do end`, "@loop.lua", cfg)
	testing.expect(t, !r1.ok, "infinite loop must fail")
	testing.expect(t, strings.contains(r1.error, "instruction budget"), r1.error)

	// Nested pcall-wrapped infinite loop
	r2 := run(`while true do pcall(function() while true do end end) end`, "@pcall_loop.lua", cfg)
	testing.expect(t, !r2.ok, "pcall infinite loop must fail")
	testing.expect(t, strings.contains(r2.error, "instruction budget"), r2.error)

	// Attempting to catch budget error and return normally
	r3 := run(`pcall(function() while true do end end); return "escaped"`, "@pcall_escape.lua", cfg)
	testing.expect(t, !r3.ok, "pcall cannot swallow budget error")
	testing.expect(t, strings.contains(r3.error, "instruction budget"), r3.error)
}

@(test)
lua_sandbox_memory_cap_kills_bomb :: proc(t: ^testing.T) {
	cfg := Config{
		max_mem_bytes    = 2 * 1024 * 1024, // 2 MiB
		max_instructions = 5_000_000,
		deadline         = 5 * time.Second,
	}
	r := run(`
		local t = {}
		local s = string.rep("x", 65536)
		for i = 1, 200 do
			t[i] = s .. tostring(i)
		end
		return #t
	`, "@mem_bomb.lua", cfg)
	testing.expect(t, !r.ok, "memory bomb must fail cleanly")
	testing.expect(t, strings.contains(r.error, "memory"), r.error)
}

@(test)
lua_sandbox_deadline_kills_slow_script :: proc(t: ^testing.T) {
	cfg := Config{
		max_instructions = 1_000_000_000,
		deadline         = 50 * time.Millisecond,
	}
	r := run(`
		local n = 0
		while true do
			n = n + 1
		end
	`, "@slow.lua", cfg)
	testing.expect(t, !r.ok, "slow script must hit deadline")
	testing.expect(t, strings.contains(r.error, "deadline"), r.error)
}

@(test)
lua_sandbox_deck_readonly :: proc(t: ^testing.T) {
	r := run(`
		local ok1 = pcall(function() deck.foo = 1 end)
		local ok2 = pcall(function() deck.call = nil end)
		local ok3 = pcall(function() deck.args[1] = "hack" end)
		local ok4 = pcall(function() setmetatable(deck, {}) end)
		local ok5 = pcall(function() setmetatable(deck.args, {}) end)
		return {ok1 = ok1, ok2 = ok2, ok3 = ok3, ok4 = ok4, ok5 = ok5}
	`, "@ro.lua", Config{args = {"one", "two"}})
	testing.expectf(t, r.ok, "expected ok, got: %s", r.error)
	testing.expect_value(t, r.result_json, `{"ok1":false,"ok2":false,"ok3":false,"ok4":false,"ok5":false}`)
}

@(test)
lua_sandbox_deck_args_and_log :: proc(t: ^testing.T) {
	logs := strings.builder_make()
	defer strings.builder_destroy(&logs)

	cfg := Config{
		args   = {"alpha", "beta", "gamma"},
		log_ud = &logs,
		log_fn = proc(ud: rawptr, line: string) {
			b := (^strings.Builder)(ud)
			strings.write_string(b, line)
			strings.write_byte(b, '\n')
		},
	}
	r := run(`
		deck.log("hello", 123, true, nil)
		deck.log("ctrl\x01\x02\nend")
		print("via_print", #deck.args)
		local out = {}
		for i, v in ipairs(deck.args) do
			out[i] = v
		end
		return out
	`, "@args_log.lua", cfg)
	testing.expectf(t, r.ok, "expected ok, got: %s", r.error)
	testing.expect_value(t, r.result_json, `["alpha","beta","gamma"]`)
	got_logs := strings.to_string(logs)
	testing.expect(t, strings.contains(got_logs, "hello\t123\ttrue\tnil\n"), got_logs)
	testing.expect(t, strings.contains(got_logs, "ctrl   end\n"), got_logs)
	testing.expect(t, strings.contains(got_logs, "via_print\t3\n"), got_logs)
}

@(test)
lua_sandbox_deck_call_roundtrip_and_errors :: proc(t: ^testing.T) {
	Mock :: struct {
		last_cmd: string,
	}
	mock: Mock
	cfg := Config{
		call_ud = &mock,
		call_fn = proc(ud: rawptr, cmd_json: string) -> (string, string) {
			m := (^Mock)(ud)
			m.last_cmd = strings.clone(cmd_json)
			if strings.contains(cmd_json, `"fail_cmd"`) {
				return `{"ok":false,"error":"permission denied"}`, ""
			}
			if strings.contains(cmd_json, `"transport_err"`) {
				return "", "socket disconnected"
			}
			return `{"ok":true,"data":{"count":3,"items":["x","y","z"]}}`, ""
		},
	}

	r := run(`
		local res = deck.call("list_commands", {limit = 5, nested = {flag = true}})
		local ok_fail, err_fail = pcall(deck.call, "fail_cmd")
		local ok_tr, err_tr = pcall(deck.call, "transport_err")
		local ok_type = pcall(deck.call, "foo", {type = "evil"})
		return {
			count = res.data.count,
			second = res.data.items[2],
			fail_caught = (not ok_fail) and (string.find(err_fail, "permission denied", 1, true) ~= nil),
			tr_caught = (not ok_tr) and (string.find(err_tr, "socket disconnected", 1, true) ~= nil),
			type_rejected = not ok_type,
		}
	`, "@call.lua", cfg)
	testing.expectf(t, r.ok, "expected ok, got: %s", r.error)
	testing.expect_value(t, r.result_json, `{"count":3,"fail_caught":true,"second":"y","tr_caught":true,"type_rejected":true}`)
}

@(test)
lua_sandbox_json_codec_edge_cases :: proc(t: ^testing.T) {
	// Cycle rejected
	r1 := run(`local a = {}; a.self = a; return a`)
	testing.expect(t, !r1.ok && strings.contains(r1.error, "cyclic"), r1.error)

	// NaN rejected
	r2 := run(`return 0/0`)
	testing.expect(t, !r2.ok && strings.contains(r2.error, "NaN"), r2.error)

	// Infinity rejected
	r3 := run(`return 1/0`)
	testing.expect(t, !r3.ok && strings.contains(r3.error, "Infinity"), r3.error)

	// Function rejected
	r4 := run(`return function() end`)
	testing.expect(t, !r4.ok && strings.contains(r4.error, "function"), r4.error)

	// Mixed string + int keys rejected
	r5 := run(`return {1, 2, a = 3}`)
	testing.expect(t, !r5.ok && strings.contains(r5.error, "mixed"), r5.error)

	// Sparse array rejected
	r6 := run(`return {[1] = "a", [3] = "c"}`)
	testing.expect(t, !r6.ok && strings.contains(r6.error, "sparse"), r6.error)

	// Nesting depth > 32 rejected
	r7 := run(`
		local t = {}
		local cur = t
		for i = 1, 40 do
			cur.next = {}
			cur = cur.next
		end
		return t
	`)
	testing.expect(t, !r7.ok && strings.contains(r7.error, "depth"), r7.error)

	// Valid array + nested object
	r8 := run(`return {arr = {10, 20, 30}, empty = {}, flt = 1.5, b = false}`)
	testing.expectf(t, r8.ok, "expected ok, got: %s", r8.error)
	testing.expect_value(t, r8.result_json, `{"arr":[10,20,30],"b":false,"empty":{},"flt":1.5}`)

	// Invalid UTF-8 string value and key rejected (Fix 4)
	r9 := run(`return "\255"`)
	testing.expect(t, !r9.ok && strings.contains(r9.error, "invalid UTF-8"), r9.error)
	r10 := run(`return {["\255"] = 1}`)
	testing.expect(t, !r10.ok && strings.contains(r10.error, "invalid UTF-8"), r10.error)
}

@(test)
lua_sandbox_gc_finalizer_disabled :: proc(t: ^testing.T) {
	// Fix 1: __gc metamethod cannot hang lua_close
	t0 := time.tick_now()
	r := run(`setmetatable({}, {__gc = function() while true do end end}); return 1`)
	elapsed := time.tick_since(t0)
	testing.expect(t, !r.ok, "__gc metatable must be refused")
	testing.expect(t, strings.contains(r.error, "__gc"), r.error)
	testing.expect(t, elapsed < 2 * time.Second, "must fail promptly without hanging")

	// Normal metatables without __gc still work
	r2 := run(`
		local mt = {__index = {x = 99}}
		local o = setmetatable({}, mt)
		return o.x
	`)
	testing.expectf(t, r2.ok, "normal setmetatable should work, got: %s", r2.error)
	testing.expect_value(t, r2.result_json, "99")
}

@(test)
lua_sandbox_pattern_backtracking_bounded :: proc(t: ^testing.T) {
	// Fix 2: exponential backtracking in lstrlib.c fails cleanly in milliseconds
	t0 := time.tick_now()
	r := run(`return string.find(string.rep("a", 64), string.rep("a*", 40) .. "b")`)
	elapsed := time.tick_since(t0)
	testing.expect(t, !r.ok, "catastrophic pattern must fail")
	testing.expect(t, strings.contains(r.error, "step limit"), r.error)
	testing.expect(t, elapsed < 2 * time.Second, "must abort promptly")

	// R2 Fix 1a: %b() quadratic bomb rejected quickly
	t1 := time.tick_now()
	r_bal := run(`return string.find(string.rep("(", 20000), "%b()")`)
	testing.expect(t, !r_bal.ok && strings.contains(r_bal.error, "step limit"), r_bal.error)
	testing.expect(t, time.tick_since(t1) < 2 * time.Second, "%b() bomb must abort promptly")

	// R2 Fix 1b: plain lmemfind quadratic bomb rejected quickly
	t2 := time.tick_now()
	r_plain := run(`return string.find(string.rep("a", 50000), string.rep("a", 25000) .. "b", 1, true)`)
	testing.expect(t, !r_plain.ok && strings.contains(r_plain.error, "step limit"), r_plain.error)
	testing.expect(t, time.tick_since(t2) < 2 * time.Second, "lmemfind bomb must abort promptly")

	// R2 Fix 1c: ordinary 1.1 MB linear scan succeeds
	r_lin := run(`return string.rep("x", 1100000):find("%d")`)
	testing.expectf(t, r_lin.ok, "1.1 MB linear scan must succeed, got: %s", r_lin.error)
	testing.expect_value(t, r_lin.result_json, "null")
}

@(test)
lua_sandbox_near_memory_cap_setup_and_encode :: proc(t: ^testing.T) {
	// Fix 3a: tiny memory cap during setup returns clean error (no abort)
	r_tiny := run(`return 1`, "@tiny.lua", Config{max_mem_bytes = 4096})
	testing.expect(t, !r_tiny.ok, "tiny memory cap must fail cleanly")
	testing.expect(t, strings.contains(r_tiny.error, "memory"), r_tiny.error)

	// Fix 3b: script fills memory inside pcall near cap and returns a table with long keys
	cfg := Config{max_mem_bytes = 512 * 1024, max_instructions = 5_000_000, deadline = 5 * time.Second}
	r_near := run(`
		local out = {}
		local long_key = string.rep("k", 2048)
		out[long_key] = "ok"
		local junk = {}
		pcall(function()
			local s = string.rep("z", 4096)
			for i = 1, 200 do
				junk[i] = s .. tostring(i)
			end
		end)
		return out
	`, "@near_cap.lua", cfg)
	// Must exit cleanly (either ok with encoded table or clean memory error — never SIGABRT)
	testing.expect(t, r_near.ok || strings.contains(r_near.error, "memory"), r_near.error)
}
