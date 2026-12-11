package lua_sandbox

import "base:runtime"
import "core:fmt"
import "core:os"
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

@(test)
mod_vm_dogfood_examples_and_wrappers :: proc(t: ^testing.T) {
	Rec :: struct {
		calls:         [dynamic]string,
		wt_mode:       int, // 0 = normal, 1 = loading, 2 = 70 worktrees + long path
		picked_label:  string,
	}
	call_cb :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
		rec := (^Rec)(ud)
		a := runtime.heap_allocator()
		if rec.calls.allocator.procedure == nil do rec.calls = make([dynamic]string, 0, 8, a)
		append(&rec.calls, strings.clone(cmd_json, a))
		if strings.contains(cmd_json, `"type":"get_state"`) {
			return `{"ok":true,"data":{"selected_project":1,"projects":[{"id":1,"cwd":"/repo"}],"open_sessions":[{"id":12,"title":"Fix tests"}]}}`, ""
		}
		if strings.contains(cmd_json, `"type":"list_worktrees"`) {
			if rec.wt_mode == 1 {
				return `{"ok":true,"data":{"loading":true,"worktrees":[]}}`, ""
			}
			if rec.wt_mode == 2 {
				b := strings.builder_make(context.temp_allocator)
				strings.write_string(&b, `{"ok":true,"data":{"loading":false,"worktrees":[`)
				long_path := "/repo/very/deep/nested/directory/structure/that/keeps/going/on/and/on/and/on/and/on/past/two/hundred/bytes/so/that/mod_sanitize_label/would/truncate/it/if/the/mod/did/not/truncate/first/wt-long-0"
				fmt.sbprintf(&b, `{{"path":"%s","branch":"feat/long-branch-name-extra-padding","missing":false}}`, long_path)
				for i in 1 ..< 70 {
					fmt.sbprintf(&b, `,{{"path":"/repo/wt-%d","branch":"feat/b-%d","missing":false}}`, i, i)
				}
				strings.write_string(&b, `]}}`)
				return strings.to_string(b), ""
			}
			return `{"ok":true,"data":{"worktrees":[{"path":"/repo/wt-feat","branch":"feat/x","missing":false}]}}`, ""
		}
		if strings.contains(cmd_json, `"type":"mod_ui_prompt"`) {
			if rec.picked_label != "" {
				return fmt.tprintf(`{{"ok":true,"data":{{"ok":true,"value":"%s"}}}}`, rec.picked_label), ""
			}
			return `{"ok":true,"data":{"ok":true,"value":"feat/x — /repo/wt-feat"}}`, ""
		}
		if strings.contains(cmd_json, `"type":"worktree_session"`) {
			return `{"ok":true,"created_id":77}`, ""
		}
		return `{"ok":true}`, ""
	}

	// 1. Check syntax of all 3 example mods
	for id in ([]string{"blocked-permission-bell", "worktree-session", "finished-sessions-panel", "git-fetch-all"}) {
		src, rerr := os.read_entire_file(fmt.tprintf("examples/mods/%s/init.lua", id), context.temp_allocator)
		testing.expectf(t, rerr == nil, "failed reading examples/mods/%s/init.lua", id)
		sok, serr := mod_vm_check_syntax(string(src), fmt.tprintf("@%s/init.lua", id), context.temp_allocator)
		testing.expectf(t, sok, "%s syntax check failed: %s", id, serr)
	}

	// 2. Run blocked-permission-bell end-to-end with REAL event_json() payloads
	{
		rec: Rec
		defer { for c in rec.calls do delete(c, runtime.heap_allocator()); delete(rec.calls) }
		src, _ := os.read_entire_file("examples/mods/blocked-permission-bell/init.lua", context.temp_allocator)
		vm, err := mod_vm_create("blocked-permission-bell", string(src), "@init.lua", Config{call_fn = call_cb, call_ud = &rec}, context.temp_allocator)
		testing.expectf(t, vm != nil, "blocked-permission-bell load failed: %s", err)
		defer mod_vm_destroy(vm)

		ok1, e1 := mod_vm_dispatch(vm, "tab.status_changed", `{"v":1,"type":"event","event":"tab.status_changed","seq":1,"session_id":5,"tab_id":10,"harness":"pi","from":"working","to":"waiting","reason":"permission","ts":"2026-11-29T00:00:00Z","ts_unix":1000}`, "", context.temp_allocator)
		testing.expectf(t, ok1, "dispatch 1 failed: %s", e1)
		testing.expect_value(t, len(rec.calls), 0) // not yet >= 300s

		ok2, e2 := mod_vm_dispatch(vm, "core.tick", `{"v":1,"type":"event","event":"core.tick","seq":2,"ts_unix":1305,"ts":"2026-11-29T00:05:05Z"}`, "", context.temp_allocator)
		testing.expectf(t, ok2, "dispatch 2 (core.tick) failed: %s", e2)
		has_bar, has_notify := false, false
		for c in rec.calls {
			if strings.contains(c, `"type":"bar.set"`) do has_bar = true
			if strings.contains(c, `"type":"notify_post"`) do has_notify = true
		}
		testing.expect(t, has_bar && has_notify, "blocked-permission-bell must emit bar.set and notify_post after 300s on core.tick")

		ok3, e3 := mod_vm_dispatch(vm, "tab.status_changed", `{"v":1,"type":"event","event":"tab.status_changed","seq":3,"session_id":5,"tab_id":10,"harness":"pi","from":"waiting","to":"working","reason":"bridge","ts":"2026-11-29T00:05:10Z","ts_unix":1310}`, "", context.temp_allocator)
		testing.expectf(t, ok3, "dispatch 3 failed: %s", e3)
		has_remove := false
		for c in rec.calls do if strings.contains(c, `"type":"bar.remove"`) do has_remove = true
		testing.expect(t, has_remove, "blocked-permission-bell must clear bar on resume")
	}

	// 3. Run worktree-session end-to-end: normal, loading=true, and >64 worktrees + long path
	{
		rec: Rec
		defer { for c in rec.calls do delete(c, runtime.heap_allocator()); delete(rec.calls) }
		src, _ := os.read_entire_file("examples/mods/worktree-session/init.lua", context.temp_allocator)
		vm, err := mod_vm_create("worktree-session", string(src), "@init.lua", Config{call_fn = call_cb, call_ud = &rec}, context.temp_allocator)
		testing.expectf(t, vm != nil, "worktree-session load failed: %s", err)
		defer mod_vm_destroy(vm)

		// 3a. loading == true handled cleanly
		rec.wt_mode = 1
		ok_load, err_load := mod_vm_dispatch(vm, "mod.action", `{"v":1,"type":"event","event":"mod.action","seq":1,"mod_id":"worktree-session","action_id":"new_worktree_session","caller":"ui"}`, "new_worktree_session", context.temp_allocator)
		testing.expectf(t, ok_load, "worktree-session loading=true failed: %s", err_load)
		has_loading_bar, has_prompt_during_load := false, false
		for c in rec.calls {
			if strings.contains(c, `"type":"bar.set"`) && strings.contains(c, "Loading worktrees") do has_loading_bar = true
			if strings.contains(c, `"type":"mod_ui_prompt"`) do has_prompt_during_load = true
		}
		testing.expect(t, has_loading_bar && !has_prompt_during_load, "worktree-session must show loading bar and not prompt when loading=true")

		// 3b. >64 worktrees + >200-byte label truncated before lookup
		for c in rec.calls do delete(c, runtime.heap_allocator())
		clear(&rec.calls)
		rec.wt_mode = 2
		long_path := "/repo/very/deep/nested/directory/structure/that/keeps/going/on/and/on/and/on/and/on/past/two/hundred/bytes/so/that/mod_sanitize_label/would/truncate/it/if/the/mod/did/not/truncate/first/wt-long-0"
		raw_lbl := fmt.tprintf("feat/long-branch-name-extra-padding — %s", long_path)
		rec.picked_label = raw_lbl[:200] // pure ASCII after em-dash at byte 36..39, so byte 200 is ASCII
		ok_big, err_big := mod_vm_dispatch(vm, "mod.action", `{"v":1,"type":"event","event":"mod.action","seq":2,"mod_id":"worktree-session","action_id":"new_worktree_session","caller":"ui"}`, "new_worktree_session", context.temp_allocator)
		testing.expectf(t, ok_big, "worktree-session >64/long failed: %s", err_big)
		has_capped, has_full_path, has_focus := false, false, false
		for c in rec.calls {
			if strings.contains(c, `"type":"mod_ui_prompt"`) {
				// 64th item (wt-63) included, 65th (wt-64) excluded
				has_capped = strings.contains(c, "wt-63") && !strings.contains(c, "wt-64")
			}
			if strings.contains(c, `"type":"worktree_session"`) && strings.contains(c, long_path) do has_full_path = true
			if strings.contains(c, `"type":"focus_session"`) && strings.contains(c, `"session":77`) do has_focus = true
		}
		testing.expect(t, has_capped, "worktree-session must cap pick list to 64 items")
		testing.expect(t, has_full_path && has_focus, "worktree-session must map truncated label back to full path and focus")
	}

	// 4. Run finished-sessions-panel end-to-end with REAL event_json() payloads
	{
		rec: Rec
		defer { for c in rec.calls do delete(c, runtime.heap_allocator()); delete(rec.calls) }
		src, _ := os.read_entire_file("examples/mods/finished-sessions-panel/init.lua", context.temp_allocator)
		vm, err := mod_vm_create("finished-sessions-panel", string(src), "@init.lua", Config{call_fn = call_cb, call_ud = &rec}, context.temp_allocator)
		testing.expectf(t, vm != nil, "finished-sessions-panel load failed: %s", err)
		defer mod_vm_destroy(vm)

		ok1, e1 := mod_vm_dispatch(vm, "turn.finished", `{"v":1,"type":"event","event":"turn.finished","seq":10,"session_id":12,"tab_id":20,"harness":"pi","status":"idle","ts":"2026-11-29T00:00:00Z"}`, "", context.temp_allocator)
		testing.expectf(t, ok1, "turn.finished dispatch failed: %s", e1)
		has_set_titled := false
		for c in rec.calls {
			if strings.contains(c, `"type":"mod_panel_set"`) && strings.contains(c, "Fix tests") do has_set_titled = true
		}
		testing.expect(t, has_set_titled, "finished-sessions-panel must resolve real session title via get_state")

		// Focusing the session via real session.focused event clears the panel!
		ok2, e2 := mod_vm_dispatch(vm, "session.focused", `{"v":1,"type":"event","event":"session.focused","seq":11,"session_id":12,"title":"Fix tests","ts":"2026-11-29T00:00:05Z"}`, "", context.temp_allocator)
		testing.expectf(t, ok2, "session.focused dispatch failed: %s", e2)
		has_removed := false
		for c in rec.calls {
			if strings.contains(c, `"type":"mod_panel_remove"`) do has_removed = true
		}
		testing.expect(t, has_removed, "finished-sessions-panel must remove panel when session.focused arrives")

		// Re-add on turn.finished, then click via mod.action -> calls focus_session(12)
		ok3, e3 := mod_vm_dispatch(vm, "turn.finished", `{"v":1,"type":"event","event":"turn.finished","seq":12,"session_id":12,"tab_id":20,"harness":"pi","status":"idle","ts":"2026-11-29T00:00:10Z"}`, "", context.temp_allocator)
		testing.expectf(t, ok3, "turn.finished 2 failed: %s", e3)
		ok4, e4 := mod_vm_dispatch(vm, "mod.action", `{"v":1,"type":"event","event":"mod.action","seq":13,"mod_id":"finished-sessions-panel","panel_id":"finished_sessions","action_id":"jump_12","caller":"ui"}`, "jump_12", context.temp_allocator)
		testing.expectf(t, ok4, "mod.action dispatch failed: %s", e4)
		has_focus := false
		for c in rec.calls {
			if strings.contains(c, `"type":"focus_session"`) && strings.contains(c, `"session":12`) do has_focus = true
		}
		testing.expect(t, has_focus, "finished-sessions-panel must focus session on button click")
	}

	// 5. Run git-fetch-all end-to-end: deck.exec per repository project, a panel filled by the callbacks
	{
		Fetch_Rec :: struct {
			calls: [dynamic]string,
			next:  int,
		}
		fetch_cb :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
			rec := (^Fetch_Rec)(ud)
			a := runtime.heap_allocator()
			if rec.calls.allocator.procedure == nil do rec.calls = make([dynamic]string, 0, 8, a)
			append(&rec.calls, strings.clone(cmd_json, a))
			if strings.contains(cmd_json, `"type":"get_state"`) {
				return `{"ok":true,"data":{"projects":[{"id":1,"cwd":"/repo/a","name":"Alpha","repo":true},{"id":2,"cwd":"/notes","label":"notes"},{"id":3,"cwd":"/repo/b","label":"b","repo":true},{"id":4,"cwd":"/repo/gone","repo":true,"missing":true},{"id":5,"cwd":"/remote","repo":true,"machine":"mini"}]}}`, ""
			}
			if strings.contains(cmd_json, `"type":"mod_exec"`) {
				rec.next += 1
				return fmt.tprintf(`{{"ok":true,"data":{{"exec_id":%d,"state":"running"}}}}`, rec.next), ""
			}
			return `{"ok":true}`, ""
		}
		rec: Fetch_Rec
		defer { for c in rec.calls do delete(c, runtime.heap_allocator()); delete(rec.calls) }
		src, _ := os.read_entire_file("examples/mods/git-fetch-all/init.lua", context.temp_allocator)
		vm, err := mod_vm_create("git-fetch-all", string(src), "@init.lua", Config{call_fn = fetch_cb, call_ud = &rec}, context.temp_allocator)
		testing.expectf(t, vm != nil, "git-fetch-all load failed: %s", err)
		defer mod_vm_destroy(vm)

		ok, derr := mod_vm_dispatch(vm, "mod.action", `{"v":1,"type":"event","event":"mod.action","seq":1,"mod_id":"git-fetch-all","action_id":"git_fetch_all","caller":"ui"}`, "git_fetch_all", context.temp_allocator)
		testing.expectf(t, ok, "git-fetch-all action failed: %s", derr)
		execs, first_panel := 0, ""
		for c in rec.calls {
			if strings.contains(c, `"type":"mod_exec"`) {
				execs += 1
				testing.expectf(t, strings.contains(c, `"argv":["git","-C","/repo/`) && strings.contains(c, `"fetch","--all","--prune"]`), "a git fetch argv: %s", c)
			}
			if first_panel == "" && strings.contains(c, `"type":"mod_panel_set"`) do first_panel = c
		}
		testing.expect_value(t, execs, 2) // the two local, present repositories only
		testing.expect(t, strings.contains(first_panel, "Alpha") && strings.contains(first_panel, "fetching") && strings.contains(first_panel, "2 running"), "the panel lists the fetches as they start")

		// the callbacks fill the panel as each mod.exec.done arrives
		ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"v":1,"type":"event","event":"mod.exec.done","seq":2,"exec_id":1,"code":0,"signal":0,"timed_out":false,"cancelled":false,"truncated":false,"duration_ms":40,"stdout":"","stderr":""}`, "", context.temp_allocator)
		testing.expectf(t, ok, "done 1: %s", derr)
		ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"v":1,"type":"event","event":"mod.exec.done","seq":3,"exec_id":2,"code":128,"signal":0,"timed_out":false,"cancelled":false,"truncated":false,"duration_ms":40,"stdout":"","stderr":"fatal: could not read from remote repository\nmore"}`, "", context.temp_allocator)
		testing.expectf(t, ok, "done 2: %s", derr)
		last := ""
		for c in rec.calls do if strings.contains(c, `"type":"mod_panel_set"`) do last = c
		testing.expectf(t, strings.contains(last, `"fetched"`) && strings.contains(last, "failed: fatal: could not read from remote repository") && strings.contains(last, "Git fetch: done"), "the panel shows each result: %s", last)
	}
}
