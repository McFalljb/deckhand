package js_sandbox

// Sandboxed JavaScript (QuickJS-NG, vendor/quickjs-ng) for `deckhand do <file.js>` (run) and
// supervised mods (mod_vm.odin, tools/deckhand-mod-host).
//
// What holds, whatever the script does:
// - It reaches the outside only through the host functions behind `deck.*` (prelude.js): the engine
//   is built without os, std or a module loader, `import` finds nothing, and eval and the Function
//   constructors throw, so only the source given here ever runs.
// - Memory: a hard cap. The first allocation past it ends the VM (guard.c): "memory limit exceeded".
// - Time: a step budget and a wall clock deadline per run, load or event, polled in script code, long
//   built-ins, the parser and queued jobs alike. Neither can be caught: a run that passed one fails
//   even if the script finished. Time spent waiting for the user's answer to a prompt is not counted.
// - console.log goes where deck.log goes; the caller's standard output never sees script text.
//
// Host callbacks run on the caller's thread with the caller's context. A callback into the engine can
// end by jumping out of it (guard.c), so everything Odin allocates while the engine runs is in the
// VM's scratch arena, emptied by the frame that entered it.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:time"
import "core:unicode/utf8"

DEFAULT_MAX_MEM_BYTES :: 16 * 1024 * 1024
DEFAULT_MAX_STEPS :: i64(100_000_000)
DEFAULT_DEADLINE :: 5 * time.Second
STACK_BYTES :: 256 * 1024 // within the smallest thread stack a host gives us (macOS: 512 KiB)

MAX_JSON_BYTES :: 256 * 1024 // a command out, a result back
MAX_LOG_LINE :: 4096
MAX_LOG_TOTAL :: 256 * 1024 // per run or event
MAX_ERROR_BYTES :: 2048

STEPS_PER_POLL :: 100 // JS_INTERRUPT_COUNTER_INIT (quickjs.c)

PRELUDE :: #load("prelude.js", string)
PRELUDE_NAME :: "deck:prelude"

Call_Fn :: #type proc(ud: rawptr, cmd_json: string) -> (reply_json: string, err: string)
Log_Fn :: #type proc(ud: rawptr, line: string)

Config :: struct {
	max_mem_bytes: int,
	max_steps:     i64, // calls and loop turns, about
	deadline:      time.Duration,
	args:          []string, // deck.args (run only)
	events:        Maybe([]string), // the manifest's [[events]] matchers (mods only); nil: none declared
	call_fn:       Call_Fn,
	call_ud:       rawptr,
	log_fn:        Log_Fn,
	log_ud:        rawptr,
}

Run_Result :: struct {
	ok:           bool,
	result_json:  string,
	error:        string,
	steps_used:   i64,
	peak_bytes:   int,
	leaked_bytes: int, // what the engine did not free by itself (0 unless memory ran out)
}

@(private)
Stop :: enum {
	None,
	Steps,
	Deadline,
	Memory,
}

@(private)
STOP_TEXT := [Stop]string {
	.None     = "",
	.Steps    = "instruction budget exceeded",
	.Deadline = "execution deadline exceeded",
	.Memory   = "memory limit exceeded",
}

@(private)
Rejection :: struct {
	promise, reason: Value,
}

@(private)
VM :: struct {
	guard:         ^Guard,
	js:            ^Context,
	rt:            ^Runtime,
	cfg:           Config,
	odin:          runtime.Context, // the caller's, for its callbacks
	scratch:       virtual.Arena,
	driver:        Value, // prelude.js's {loaded, dispatch}
	started:       time.Tick,
	steps:         i64,
	stop:          Stop, // sticky for the rest of the run
	log_bytes:     int,
	rejected:      [16]Rejection, // promises rejected with no handler yet
	rejected_n:    int,
	rejected_more: int, // beyond the table
	error:         string, // the run's first error (scratch)
}

@(private)
interrupt_cb :: proc "c" (js: ^Context, ud: rawptr) -> c.int {
	vm := (^VM)(ud)
	if vm.stop == .None {
		vm.steps += STEPS_PER_POLL
		if vm.steps > vm.cfg.max_steps do vm.stop = .Steps
		else do check_deadline(vm)
	}
	return vm.stop == .None ? 0 : 1
}

@(private)
check_deadline :: proc "contextless" (vm: ^VM) {
	if vm.stop == .None && time.tick_since(vm.started) > vm.cfg.deadline do vm.stop = .Deadline
}

@(private)
rejection_cb :: proc "c" (js: ^Context, promise, reason: Value, is_handled: bool, ud: rawptr) {
	vm := (^VM)(ud)
	if !is_handled {
		if vm.rejected_n == len(vm.rejected) {
			vm.rejected_more += 1
			return
		}
		vm.rejected[vm.rejected_n] = {JS_DupValue(js, promise), JS_DupValue(js, reason)}
		vm.rejected_n += 1
		return
	}
	for i in 0 ..< vm.rejected_n do if vm.rejected[i].promise == promise {
		JS_FreeValue(js, promise)
		JS_FreeValue(js, vm.rejected[i].reason)
		vm.rejected_n -= 1
		vm.rejected[i] = vm.rejected[vm.rejected_n]
		return
	}
}

// v as UTF-8 (scratch); ok = false when it has no string form (the exception is dropped).
@(private)
text_of :: proc(vm: ^VM, v: Value) -> (s: string, ok: bool) {
	n: c.size_t
	p := JS_ToCStringLen2(vm.js, &n, v, false)
	if p == nil {
		JS_FreeValue(vm.js, JS_GetException(vm.js))
		return "", false
	}
	defer JS_FreeCString(vm.js, p)
	return strings.to_valid_utf8(string(p[:n]), "\uFFFD"), true // a lone surrogate has no UTF-8
}

@(private)
string_value :: proc(vm: ^VM, s: string) -> Value {
	return JS_NewStringLen(vm.js, raw_data(s), c.size_t(len(s)))
}

@(private)
is_exception :: proc(v: Value) -> bool {return v.tag == TAG_EXCEPTION}

// What was thrown, as "TypeError: message" and the script's own stack frames (scratch). Takes e.
@(private)
error_text :: proc(vm: ^VM, e: Value) -> string {
	defer JS_FreeValue(vm.js, e)
	b := strings.builder_make()
	head, ok := text_of(vm, e)
	strings.write_string(&b, ok ? head : "uncaught exception")
	if JS_IsError(e) {
		stack := JS_GetPropertyStr(vm.js, e, "stack")
		defer JS_FreeValue(vm.js, stack)
		if is_exception(stack) do JS_FreeValue(vm.js, JS_GetException(vm.js))
		if stack.tag == TAG_STRING || stack.tag == TAG_STRING_ROPE {
			lines, _ := text_of(vm, stack)
			for line in strings.split_lines_iterator(&lines) {
				frame := strings.trim_space(line)
				if frame == "" || strings.contains(frame, PRELUDE_NAME) || strings.contains(frame, "(native)") do continue
				strings.write_string(&b, "\n    ")
				strings.write_string(&b, frame)
			}
		}
	}
	out := strings.to_string(b)
	if len(out) <= MAX_ERROR_BYTES do return out
	cut := MAX_ERROR_BYTES
	for cut > 0 && !utf8.rune_start(out[cut]) do cut -= 1
	return out[:cut]
}

// Records a pending exception as the run's error, unless it has one already.
@(private)
take_exception :: proc(vm: ^VM) {
	fail(vm, error_text(vm, JS_GetException(vm.js)))
}

@(private)
fail :: proc(vm: ^VM, why: string) {
	if vm.error == "" do vm.error = why
}

// host.call(json, waitsForUser)
@(private = "file")
host_call_cb :: proc "c" (js: ^Context, this: Value, argc: c.int, argv: [^]Value) -> Value {
	vm := (^VM)(JS_GetContextOpaque(js))
	context = scratch_context(vm)
	throw :: proc(vm: ^VM, why: string) -> Value {
		e := JS_NewError(vm.js)
		JS_SetPropertyStr(vm.js, e, "message", string_value(vm, why))
		return JS_Throw(vm.js, e)
	}
	if argc < 2 do return throw(vm, "expected (json, waitsForUser)")
	cmd, ok := text_of(vm, argv[0])
	if !ok || len(cmd) > MAX_JSON_BYTES do return throw(vm, "the command exceeds 256 KiB")
	if vm.cfg.call_fn == nil do return throw(vm, "not available")
	check_deadline(vm)
	if vm.stop != .None do return throw(vm, STOP_TEXT[vm.stop])
	reply, err: string
	before := time.tick_now()
	{
		context = vm.odin
		reply, err = vm.cfg.call_fn(vm.cfg.call_ud, cmd)
	}
	if JS_ToBool(js, argv[1]) == 1 do vm.started = time.tick_add(vm.started, time.tick_since(before))
	check_deadline(vm)
	if err != "" do return throw(vm, err)
	return string_value(vm, reply)
}

// host.log(line)
@(private = "file")
host_log_cb :: proc "c" (js: ^Context, this: Value, argc: c.int, argv: [^]Value) -> Value {
	vm := (^VM)(JS_GetContextOpaque(js))
	context = scratch_context(vm)
	if argc < 1 || vm.cfg.log_fn == nil || vm.log_bytes >= MAX_LOG_TOTAL do return UNDEFINED
	raw, _ := text_of(vm, argv[0])
	n := min(len(raw), MAX_LOG_LINE)
	for n > 0 && n < len(raw) && !utf8.rune_start(raw[n]) do n -= 1
	line := transmute([]u8)strings.clone(raw[:n])
	for &ch in line do if ch != '\t' && (ch < 0x20 || ch == 0x7f) do ch = ' '
	vm.log_bytes += len(line) + 1
	if vm.log_bytes <= MAX_LOG_TOTAL {
		context = vm.odin
		vm.cfg.log_fn(vm.cfg.log_ud, string(line))
	}
	return UNDEFINED
}

@(private)
scratch_context :: proc "contextless" (vm: ^VM) -> runtime.Context {
	ctx := vm.odin
	ctx.allocator = {virtual.arena_allocator_proc, &vm.scratch}
	ctx.temp_allocator = ctx.allocator
	return ctx
}

@(private)
vm_open :: proc(vm: ^VM, cfg: Config) -> (err: string) {
	vm.cfg = cfg
	if vm.cfg.max_mem_bytes <= 0 do vm.cfg.max_mem_bytes = DEFAULT_MAX_MEM_BYTES
	if vm.cfg.max_steps <= 0 do vm.cfg.max_steps = DEFAULT_MAX_STEPS
	if vm.cfg.deadline <= 0 do vm.cfg.deadline = DEFAULT_DEADLINE
	vm.driver = UNDEFINED
	if virtual.arena_init_growing(&vm.scratch, 64 * 1024) != nil do return "out of host memory"
	vm.guard = dh_js_new(c.size_t(vm.cfg.max_mem_bytes), STACK_BYTES, interrupt_cb, vm)
	if vm.guard == nil {
		virtual.arena_destroy(&vm.scratch)
		return STOP_TEXT[.Memory]
	}
	vm.js, vm.rt = dh_js_context(vm.guard), dh_js_runtime(vm.guard)
	JS_SetContextOpaque(vm.js, vm)
	JS_SetHostPromiseRejectionTracker(vm.rt, rejection_cb, vm)
	return ""
}

// Frees everything the VM holds; returns what the engine had leaked.
@(private)
vm_close :: proc(vm: ^VM) -> (leaked: int) {
	if vm.guard == nil do return 0
	if vm.stop != .Memory {
		drop_rejections(vm)
		JS_FreeValue(vm.js, vm.driver)
	}
	leaked = int(dh_js_free(vm.guard))
	vm.guard = nil
	virtual.arena_destroy(&vm.scratch)
	return
}

// One entry into the engine under a fresh budget: body, then the queued jobs, then what is left
// unhandled. Returns the error text ("" when it went well) in allocator. body's own allocations
// (context.allocator) are gone when this returns, so what it hands back goes through keep.
@(private)
vm_enter :: proc(vm: ^VM, data: rawptr, body: proc(vm: ^VM, data: rawptr), allocator: runtime.Allocator) -> (err: string) {
	if vm.stop == .Memory do return strings.clone(STOP_TEXT[.Memory], allocator)
	Entry :: struct {
		vm:   ^VM,
		data: rawptr,
		body: proc(vm: ^VM, data: rawptr),
	}
	vm.odin = context
	vm.stop, vm.steps, vm.log_bytes, vm.error = .None, 0, 0, ""
	vm.started = time.tick_now()
	JS_UpdateStackTop(vm.rt)
	entry := Entry{vm, data, body}
	alive := dh_js_run(vm.guard, proc "c" (ud: rawptr) {
		e := (^Entry)(ud)
		context = scratch_context(e.vm)
		e.body(e.vm, e.data)
		drain_jobs(e.vm)
		report_rejections(e.vm)
	}, &entry)
	check_deadline(vm)
	if !alive do vm.stop = .Memory
	why := vm.error
	if vm.stop != .None {
		// where it was, when the engine could still say ("InternalError: interrupted" and its frames)
		at := strings.index_byte(vm.error, '\n')
		why = strings.concatenate({STOP_TEXT[vm.stop], alive && at >= 0 ? vm.error[at:] : ""}, context.temp_allocator)
	}
	err = why == "" ? "" : strings.clone(why, allocator)
	virtual.arena_free_all(&vm.scratch)
	vm.error = ""
	return
}

// Runs the promise jobs the script queued, until none is left or the budget is gone. (Jobs left by a
// run that was stopped go first in the next one, on its budget.)
@(private)
drain_jobs :: proc(vm: ^VM) {
	for vm.stop == .None {
		js: ^Context
		r := JS_ExecutePendingJob(vm.rt, &js)
		if r == 0 do return
		if r < 0 do take_exception(vm)
	}
}

@(private)
report_rejections :: proc(vm: ^VM) {
	if vm.stop == .None && vm.rejected_n > 0 do fail(vm, error_text(vm, JS_DupValue(vm.js, vm.rejected[0].reason)))
	if vm.rejected_more > 0 do fail(vm, "too many unhandled promise rejections")
	drop_rejections(vm)
}

@(private)
drop_rejections :: proc(vm: ^VM) {
	for r in vm.rejected[:vm.rejected_n] {
		JS_FreeValue(vm.js, r.promise)
		JS_FreeValue(vm.js, r.reason)
	}
	vm.rejected_n, vm.rejected_more = 0, 0
}

@(private)
eval :: proc(vm: ^VM, source, name: string, flags: c.int) -> Value {
	return JS_Eval(vm.js, strings.clone_to_cstring(source), c.size_t(len(source)), strings.clone_to_cstring(name), flags)
}

// Installs prelude.js: the `deck` global, and vm.driver. False with the run's error set.
@(private)
install_prelude :: proc(vm: ^VM, is_mod: bool) -> bool {
	b := strings.builder_make()
	strings.write_string(&b, is_mod ? `{"mode":"mod","args":` : `{"mode":"script","args":`)
	json_strings(&b, vm.cfg.args)
	strings.write_string(&b, `,"events":`)
	if events, declared := vm.cfg.events.?; declared do json_strings(&b, events)
	else do strings.write_string(&b, "null")
	strings.write_byte(&b, '}')
	options := strings.to_string(b)

	js := vm.js
	make := eval(vm, PRELUDE, PRELUDE_NAME, EVAL_GLOBAL)
	host := JS_NewObject(js)
	JS_SetPropertyStr(js, host, "call", JS_NewCFunction2(js, host_call_cb, "call", 2, 0, 0))
	JS_SetPropertyStr(js, host, "log", JS_NewCFunction2(js, host_log_cb, "log", 1, 0, 0))
	argv := [2]Value{host, JS_ParseJSON(js, strings.clone_to_cstring(options), c.size_t(len(options)), "options")}
	if is_exception(make) || is_exception(argv[1]) do take_exception(vm)
	else do vm.driver = JS_Call(js, make, UNDEFINED, 2, &argv[0])
	for v in argv do JS_FreeValue(js, v)
	JS_FreeValue(js, make)
	if is_exception(vm.driver) {
		vm.driver = UNDEFINED
		take_exception(vm)
	}
	vm.steps = 0 // the budget is the script's
	return vm.error == ""
}

@(private)
json_strings :: proc(b: ^strings.Builder, items: []string) {
	strings.write_byte(b, '[')
	for s, i in items {
		if i > 0 do strings.write_byte(b, ',')
		strings.write_byte(b, '"')
		for r in s do switch r { // an invalid byte is U+FFFD
		case '"', '\\':
			strings.write_byte(b, '\\')
			strings.write_rune(b, r)
		case 0 ..< 0x20:
			fmt.sbprintf(b, `\u%04x`, int(r))
		case:
			strings.write_rune(b, r)
		}
		strings.write_byte(b, '"')
	}
	strings.write_byte(b, ']')
}

@(private = "file")
Script_Run :: struct {
	source, name: string,
	result:       string, // in out's allocator
	allocator:    runtime.Allocator,
}

// Runs source as the body of an async function (`await` and `return` work at its top level) in a VM
// of its own. Its result is what it returns, as JSON (undefined: null). name: for error locations.
run :: proc(source: string, name := "script.js", cfg := Config{}, allocator := context.allocator) -> (res: Run_Result) {
	vm: VM
	if why := vm_open(&vm, cfg); why != "" {
		res.error = strings.clone(why, allocator)
		return
	}
	s := Script_Run{source = source, name = name, allocator = allocator}
	res.error = vm_enter(&vm, &s, proc(vm: ^VM, data: rawptr) {
		s := (^Script_Run)(data)
		if !install_prelude(vm, false) do return
		// on the first line, so that line numbers are the file's
		shebang := strings.has_prefix(s.source, "#!") ? "//" : ""
		fn := eval(vm, strings.concatenate({`(async () => {"use strict";`, shebang, s.source, "\n})"}), s.name, EVAL_GLOBAL)
		if is_exception(fn) {
			take_exception(vm)
			return
		}
		promise := JS_Call(vm.js, fn, UNDEFINED, 0, nil)
		JS_FreeValue(vm.js, fn)
		defer JS_FreeValue(vm.js, promise)
		if is_exception(promise) {
			take_exception(vm)
			return
		}
		drain_jobs(vm)
		if vm.stop != .None do return
		switch JS_PromiseState(vm.js, promise) {
		case .Not_A_Promise, .Rejected: // rejected: reported with the other unhandled ones
		case .Pending:
			fail(vm, "the script waits for a promise that nothing will settle")
		case .Fulfilled:
			v := JS_PromiseResult(vm.js, promise)
			defer JS_FreeValue(vm.js, v)
			json := JS_JSONStringify(vm.js, v, UNDEFINED, UNDEFINED)
			defer JS_FreeValue(vm.js, json)
			if is_exception(json) {
				take_exception(vm)
				return
			}
			out := "null"
			if json.tag == TAG_UNDEFINED {
				if v.tag != TAG_UNDEFINED do fail(vm, "the script's result has no JSON form")
			} else {
				out, _ = text_of(vm, json)
			}
			if len(out) > MAX_JSON_BYTES do fail(vm, "the script's result exceeds 256 KiB")
			else do s.result = strings.clone(out, s.allocator)
		}
	}, allocator)
	res.steps_used = vm.steps
	res.peak_bytes = int(dh_js_peak(vm.guard))
	res.leaked_bytes = vm_close(&vm)
	if res.error == "" {
		res.ok = true
		res.result_json = s.result
	} else {
		delete(s.result, allocator)
	}
	return
}
