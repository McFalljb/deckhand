package lua_sandbox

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
