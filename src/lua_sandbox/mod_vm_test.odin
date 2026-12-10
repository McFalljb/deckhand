package lua_sandbox

import "core:fmt"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
mod_vm_load_time_only_and_dispatch :: proc(t: ^testing.T) {
	Call_Log :: struct {
		calls: [dynamic]string,
	}
	cl: Call_Log
	defer delete(cl.calls)

	call_fn :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
		c := (^Call_Log)(ud)
		append(&c.calls, strings.clone(cmd_json, context.temp_allocator))
		if strings.contains(cmd_json, `"mod_ui_prompt"`) {
			if strings.contains(cmd_json, `"cancel_me"`) {
				return `{"ok":true,"data":{"ok":false,"reason":"cancelled"}}`, ""
			}
			return `{"ok":true,"data":{"ok":true,"value":"chosen"}}`, ""
		}
		return `{"ok":true,"data":{"ok":true}}`, ""
	}

	src := `
deck.on("tab.status", function(ev)
  deck.call("mod.demo.seen", { status = ev.status })
end)
deck.action({
  id = "ask",
  title = "Ask User",
  handler = function(ev)
    local v, reason = deck.ui.input("Enter value")
    deck.call("mod.demo.got", { val = v, reason = reason })
    local v2, reason2 = deck.ui.pick("cancel_me", {"a", "b"})
    deck.call("mod.demo.got2", { val = v2, reason = reason2 })
  end
})
deck.action({
  id = "late_on",
  title = "Late On",
  handler = function(ev)
    deck.on("tab.status", function() end)
  end
})
`
	vm, err := mod_vm_create("demo", src, "@demo/init.lua", Config{
		call_fn = call_fn,
		call_ud = &cl,
	}, context.temp_allocator)
	testing.expectf(t, vm != nil && err == "", "mod_vm_create failed: %s", err)
	defer mod_vm_destroy(vm)

	// Two actions registered at load time
	testing.expect_value(t, len(cl.calls), 2)
	testing.expect(t, strings.contains(cl.calls[0], `"mod_register_action"`))

	// Dispatch tab.status event
	ok1, err1 := mod_vm_dispatch(vm, "tab.status", `{"event":"tab.status","status":"idle"}`, "", context.temp_allocator)
	testing.expectf(t, ok1, "tab.status dispatch failed: %s", err1)
	testing.expect(t, strings.contains(cl.calls[len(cl.calls) - 1], `"mod.demo.seen"`))

	// Dispatch mod.action "ask" -> exercises deck.ui.input (accept) and deck.ui.pick (cancelled)
	ok2, err2 := mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"ask"}`, "ask", context.temp_allocator)
	testing.expectf(t, ok2, "mod.action ask failed: %s", err2)
	testing.expect(t, strings.contains(cl.calls[len(cl.calls) - 1], `"cancelled"`))

	// Dispatch mod.action "late_on" -> MUST fail because deck.on is load-time only!
	ok3, err3 := mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"late_on"}`, "late_on", context.temp_allocator)
	testing.expect(t, !ok3 && strings.contains(err3, "during mod load"), "post-load deck.on must throw Lua error")
}

@(test)
mod_vm_ui_prompt_excludes_wait_from_deadline_and_syntax_check :: proc(t: ^testing.T) {
	// Syntax check accepts valid Lua and rejects syntax errors without executing code.
	ok_good, err_good := mod_vm_check_syntax("local x = 1 + 2\nreturn x\n", "@good.lua", context.temp_allocator)
	testing.expectf(t, ok_good && err_good == "", "valid syntax should pass: %s", err_good)
	ok_bad, err_bad := mod_vm_check_syntax("local x = (\n", "@bad.lua", context.temp_allocator)
	testing.expect(t, !ok_bad && err_bad != "", "syntax error must be rejected")

	// Simulate a user taking longer than the handler's execution deadline (120ms wait > 40ms deadline).
	slow_prompt_call :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
		if strings.contains(cmd_json, `"mod_ui_prompt"`) {
			time.sleep(120 * time.Millisecond)
			return `{"ok":true,"data":{"ok":true,"value":"late_answer"}}`, ""
		}
		return `{"ok":true,"data":{"ok":true}}`, ""
	}
	src := `
deck.action({
  id = "slow_ask",
  title = "Slow Ask",
  handler = function(ev)
    local v, reason = deck.ui.input("Take your time")
    assert(v == "late_answer" and reason == nil)
    -- Execute Lua loop after prompt returns to trigger hook_cb deadline check
    local sum = 0
    for i = 1, 5000 do sum = sum + i end
  end
})
`
	vm, err := mod_vm_create("slow_mod", src, "@slow/init.lua", Config{
		deadline = 40 * time.Millisecond,
		call_fn  = slow_prompt_call,
	}, context.temp_allocator)
	testing.expectf(t, vm != nil && err == "", "mod_vm_create failed: %s", err)
	defer mod_vm_destroy(vm)

	ok, derr := mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"slow_mod","action_id":"slow_ask"}`, "slow_ask", context.temp_allocator)
	testing.expectf(t, ok, "deck.ui.input wait must be excluded from execution deadline, got: %s", derr)
}

// deck.exec works after load (unlike deck.on): it calls mod_exec, and its callback runs once on
// that exec's mod.exec.done under the normal per-event budget; other execs' events do not run it.
@(test)
mod_vm_exec_callback_after_load :: proc(t: ^testing.T) {
	Call_Log :: struct {
		calls: [dynamic]string,
		next:  int,
	}
	cl: Call_Log
	defer delete(cl.calls)
	call_fn :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
		c := (^Call_Log)(ud)
		append(&c.calls, strings.clone(cmd_json, context.temp_allocator))
		if strings.contains(cmd_json, `"type":"mod_exec"`) {
			c.next += 1
			return fmt.tprintf(`{{"ok":true,"data":{{"exec_id":%d,"state":"running"}}}}`, 40 + c.next), ""
		}
		if strings.contains(cmd_json, `"type":"refuse_me"`) do return `{"ok":false,"error":"nope"}`, ""
		return `{"ok":true}`, ""
	}
	src := `
deck.action({
  id = "run",
  title = "Run",
  handler = function(ev)
    local id = deck.exec({ argv = { "git", "status" }, cwd = "/tmp", timeout_s = 5 }, function(done)
      deck.call("mod.demo.done", { id = done.exec_id, code = done.code, out = done.stdout })
    end)
    deck.call("mod.demo.started", { id = id })
    local bare = deck.exec({ cmd = "true" }) -- no callback: still an exec_id
    deck.call("mod.demo.bare", { id = bare })
  end
})
deck.action({
  id = "bad",
  title = "Bad",
  handler = function(ev) deck.exec("git status", function() end) end
})
deck.action({
  id = "boom",
  title = "Boom",
  handler = function(ev) deck.exec({ argv = { "x" } }, function() error("callback blew up") end) end
})
`
	vm, err := mod_vm_create("demo", src, "@demo/init.lua", Config{call_fn = call_fn, call_ud = &cl}, context.temp_allocator)
	testing.expectf(t, vm != nil && err == "", "mod_vm_create failed: %s", err)
	defer mod_vm_destroy(vm)

	ok, derr := mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"run"}`, "run", context.temp_allocator)
	testing.expectf(t, ok, "deck.exec after load: %s", derr)
	found_exec := false
	for c in cl.calls do if strings.contains(c, `"type":"mod_exec"`) && strings.contains(c, `"argv":["git","status"]`) && strings.contains(c, `"timeout_s":5`) do found_exec = true
	testing.expect(t, found_exec, "deck.exec sends mod_exec with the spec")
	started, bare := false, false
	for c in cl.calls {
		if strings.contains(c, `"mod.demo.started"`) && strings.contains(c, `"id":41`) do started = true
		if strings.contains(c, `"mod.demo.bare"`) && strings.contains(c, `"id":42`) do bare = true
	}
	testing.expect(t, started && bare, "deck.exec returns the exec_id")

	n := len(cl.calls)
	// another exec's end: no callback
	ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":42,"code":0,"stdout":"","stderr":""}`, "", context.temp_allocator)
	testing.expectf(t, ok, "dispatch 42: %s", derr)
	testing.expect_value(t, len(cl.calls), n)
	// its own end: the callback, with the event
	ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":41,"code":3,"signal":0,"timed_out":false,"stdout":"on main","stderr":"","truncated":false,"duration_ms":12}`, "", context.temp_allocator)
	testing.expectf(t, ok, "dispatch 41: %s", derr)
	testing.expect(t, vm.last_ran, "a callback ran")
	testing.expect_value(t, len(cl.calls), n + 1)
	last := cl.calls[len(cl.calls) - 1]
	testing.expect(t, strings.contains(last, `"mod.demo.done"`) && strings.contains(last, `"code":3`) && strings.contains(last, `"out":"on main"`) && strings.contains(last, `"id":41`), "the callback gets the event")
	// once only
	ok, _ = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":41,"code":3}`, "", context.temp_allocator)
	testing.expect(t, ok && len(cl.calls) == n + 1, "a callback runs once")

	// a bad spec is a Lua error in the handler
	ok, derr = mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"bad"}`, "bad", context.temp_allocator)
	testing.expect(t, !ok && strings.contains(derr, "deck.exec: expected a spec table"), "deck.exec wants a table")
	// a failing callback is the mod's error (reported like any handler's)
	ok, _ = mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"boom"}`, "boom", context.temp_allocator)
	testing.expect(t, ok, "boom starts")
	ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":43,"code":0}`, "", context.temp_allocator)
	testing.expect(t, !ok && strings.contains(derr, "callback blew up"), "a callback's error is reported")
}

// A failing deck.on("mod.exec.done") listener: the exec's deck.exec callback still runs (and is
// forgotten), and the listener's error is the one reported.
@(test)
mod_vm_exec_callback_runs_after_a_failing_listener :: proc(t: ^testing.T) {
	Calls :: struct {
		calls: [dynamic]string,
	}
	cl: Calls
	defer delete(cl.calls)
	call_fn :: proc(ud: rawptr, cmd_json: string) -> (string, string) {
		c := (^Calls)(ud)
		append(&c.calls, strings.clone(cmd_json, context.temp_allocator))
		if strings.contains(cmd_json, `"type":"mod_exec"`) do return `{"ok":true,"data":{"exec_id":7,"state":"running"}}`, ""
		return `{"ok":true}`, ""
	}
	src := `
deck.on("mod.exec.done", function(ev) error("listener blew up") end)
deck.action({
  id = "run",
  title = "Run",
  handler = function(ev)
    deck.exec({ argv = { "/usr/bin/true" } }, function(done) deck.call("mod.demo.cb", { id = done.exec_id }) end)
  end
})
`
	vm, err := mod_vm_create("demo", src, "@demo/init.lua", Config{call_fn = call_fn, call_ud = &cl}, context.temp_allocator)
	testing.expectf(t, vm != nil && err == "", "mod_vm_create failed: %s", err)
	defer mod_vm_destroy(vm)
	ok, derr := mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"run"}`, "run", context.temp_allocator)
	testing.expectf(t, ok, "run: %s", derr)

	ok, derr = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":7,"code":0}`, "", context.temp_allocator)
	testing.expect(t, !ok && strings.contains(derr, "listener blew up"), "the listener's error is reported (a strike)")
	cb := 0
	for c in cl.calls do if strings.contains(c, `"mod.demo.cb"`) && strings.contains(c, `"id":7`) do cb += 1
	testing.expect_value(t, cb, 1)
	// forgotten: a second done for that id runs no callback
	_, _ = mod_vm_dispatch(vm, "mod.exec.done", `{"event":"mod.exec.done","exec_id":7,"code":0}`, "", context.temp_allocator)
	cb = 0
	for c in cl.calls do if strings.contains(c, `"mod.demo.cb"`) do cb += 1
	testing.expect_value(t, cb, 1)
	// the Lua stack is balanced: actions still dispatch
	ok, derr = mod_vm_dispatch(vm, "mod.action", `{"event":"mod.action","mod_id":"demo","action_id":"run"}`, "run", context.temp_allocator)
	testing.expectf(t, ok, "run again: %s", derr)
}
