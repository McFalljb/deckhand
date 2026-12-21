package js_sandbox

// A mod's long-lived VM (tools/deckhand-mod-host): its worker/main.js runs once as an ES module, then
// each event runs the handlers it registered, every time under a fresh budget. A VM that ran out of
// memory is dead (mod_vm_dead): the host makes a new one from the same approved source.

import "base:runtime"
import "core:c"
import "core:strings"

Mod_VM :: struct {
	vm:       VM,
	last_ran: bool, // the last dispatch ran at least one handler
}

@(private = "file")
Module :: struct {
	source, name: string,
	run:          bool, // else only parsed
}

@(private = "file")
load_module :: proc(vm: ^VM, data: rawptr) {
	m := (^Module)(data)
	if m.run && !install_prelude(vm, true) do return
	// a compiled module belongs to its context: never freed on its own
	module := eval(vm, m.source, m.name, EVAL_MODULE | EVAL_COMPILE_ONLY)
	if is_exception(module) || JS_ResolveModule(vm.js, module) != 0 {
		take_exception(vm)
		return
	}
	if !m.run do return
	promise := JS_EvalFunction(vm.js, module)
	defer JS_FreeValue(vm.js, promise)
	if is_exception(promise) {
		take_exception(vm)
		return
	}
	drain_jobs(vm)
	if vm.stop != .None do return
	if JS_PromiseState(vm.js, promise) == .Pending do fail(vm, "the worker's top level waits for a promise that nothing will settle while it loads")
	loaded := JS_GetPropertyStr(vm.js, vm.driver, "loaded")
	JS_FreeValue(vm.js, JS_Call(vm.js, loaded, vm.driver, 0, nil))
	JS_FreeValue(vm.js, loaded)
}

// Loads a mod: nil and why when its source does not parse, throws, or passes a limit.
mod_vm_create :: proc(source, name: string, cfg := Config{}, allocator := context.allocator) -> (m: ^Mod_VM, err: string) {
	m = new(Mod_VM, runtime.heap_allocator())
	if why := vm_open(&m.vm, cfg); why != "" {
		free(m, runtime.heap_allocator())
		return nil, strings.clone(why, allocator)
	}
	module := Module{source, name, true}
	ok: bool
	if err, ok = vm_enter(&m.vm, &module, load_module, allocator); !ok {
		mod_vm_destroy(m)
		return nil, err
	}
	return m, ""
}

@(private = "file")
Dispatch :: struct {
	event_name, event_json, action_id: string,
	ran:                               i32,
}

// Whether a mod's worker gets the event: mod.toml's [[events]] match it (nil: it declares none, and
// nothing is filtered), or it is one sent to its mod alone. prelude.js refuses a deck.on for any
// other; this is what holds whatever the worker did to the VM.
event_declared :: proc(events: Maybe([]string), name: string) -> bool {
	matchers, declared := events.?
	if !declared || name == "mod.action" || name == "mod.exec.done" do return true
	for m in matchers {
		if m == name || strings.has_suffix(m, "*") && strings.has_prefix(name, m[:len(m) - 1]) do return true
	}
	return false
}

// Runs the handlers of one event (its JSON object); for mod.action, action_id's too. False with the
// first error: a handler that threw or rejected, or a limit. An event not declared runs nothing.
mod_vm_dispatch :: proc(m: ^Mod_VM, event_name, event_json: string, action_id := "", allocator := context.allocator) -> (ok: bool, err: string) {
	m.last_ran = false
	if !event_declared(m.vm.cfg.events, event_name) do return true, ""
	d := Dispatch{event_name = event_name, event_json = event_json, action_id = action_id}
	err, ok = vm_enter(&m.vm, &d, proc(vm: ^VM, data: rawptr) {
		d := (^Dispatch)(data)
		js := vm.js
		event := JS_ParseJSON(js, strings.clone_to_cstring(d.event_json), c.size_t(len(d.event_json)), "event")
		if is_exception(event) {
			take_exception(vm)
			return
		}
		d.ran = 1 // until the driver says none did
		argv := [3]Value{string_value(vm, d.event_name), event, string_value(vm, d.action_id)}
		dispatch := JS_GetPropertyStr(js, vm.driver, "dispatch")
		ran := JS_Call(js, dispatch, vm.driver, len(argv), &argv[0])
		JS_FreeValue(js, dispatch)
		for v in argv do JS_FreeValue(js, v)
		if is_exception(ran) do take_exception(vm)
		else do JS_ToInt32(js, &d.ran, ran)
		JS_FreeValue(js, ran)
	}, allocator)
	m.last_ran = d.ran > 0
	return
}

mod_vm_dead :: proc(m: ^Mod_VM) -> bool {
	return m.vm.stop == .Memory
}

// Returns the bytes the engine had not freed by itself (0 unless the VM was dead).
mod_vm_destroy :: proc(m: ^Mod_VM) -> (leaked: int) {
	if m == nil do return 0
	leaked = vm_close(&m.vm)
	free(m, runtime.heap_allocator())
	return
}

// Whether source parses as a worker (and imports nothing), without running any of it.
check_syntax :: proc(source, name: string, allocator := context.allocator) -> (ok: bool, err: string) {
	vm: VM
	if why := vm_open(&vm, {}); why != "" do return false, strings.clone(why, allocator)
	defer vm_close(&vm)
	module := Module{source, name, false}
	err, ok = vm_enter(&vm, &module, load_module, allocator)
	return
}
