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
// - What a script hands the host is cut to its limit before it is copied out of the VM, and one call's
//   copies are gone at the next call: a run cannot make the host hold more than a few of them.
// - call_fn gets one JSON command object on one line (command_check), never other script text.
//
// Host callbacks run on the caller's thread with the caller's context. A callback into the engine can
// end by jumping out of it (guard.c), so everything Odin allocates while the engine runs is in one of
// the VM's arenas: scratch, emptied by the frame that entered the engine, or call, a host callback's
// own, emptied as the next one starts.

import "base:runtime"
import "core:c"
import "core:encoding/json"
import "core:fmt"
import "core:mem/virtual"
import "core:strings"
import "core:time"
import "core:unicode/utf8"
import jg "../jsonguard"

DEFAULT_MAX_MEM_BYTES :: 16 * 1024 * 1024
DEFAULT_MAX_STEPS :: i64(100_000_000)
DEFAULT_DEADLINE :: 5 * time.Second
STACK_BYTES :: 256 * 1024 // within the smallest thread stack a host gives us (macOS: 512 KiB)

MAX_JSON_BYTES :: 256 * 1024 // a command out, a result back
MAX_LOG_LINE :: 4096
MAX_LOG_TOTAL :: 256 * 1024 // per run or event
MAX_ERROR_BYTES :: 2048
MAX_STACK_TEXT :: 16 * 1024 // of an error's stack, before its frames are filtered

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
	error:        string, // never empty when ok is false
	steps_used:   i64,
	peak_bytes:   int,
	host_bytes:   int, // the most the sandbox held outside the VM at once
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
	promise, reason: Value, // held: what bounds the table is the VM's memory
	seq:             int,
}

@(private)
VM :: struct {
	guard:         ^Guard,
	js:            ^Context,
	rt:            ^Runtime,
	cfg:           Config,
	odin:          runtime.Context, // the caller's, for its callbacks
	scratch, call: virtual.Arena, // see the top
	host_peak:     int, // bytes, of both
	driver:        Value, // prelude.js's {loaded, dispatch}
	started:       time.Tick,
	steps:         i64,
	stop:          Stop, // sticky for the rest of the run
	log_bytes:     int,
	rejected:      map[u64]Rejection, // promises rejected with no handler yet, by address (heap)
	rejected_seq:  int,
	failed:        bool,
	error:         string, // the run's first error, never empty when failed (scratch)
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
	context = vm.odin
	if !is_handled {
		vm.rejected_seq += 1
		vm.rejected[promise.u] = {JS_DupValue(js, promise), JS_DupValue(js, reason), vm.rejected_seq}
	} else if r, waiting := vm.rejected[promise.u]; waiting {
		delete_key(&vm.rejected, promise.u)
		JS_FreeValue(js, r.promise)
		JS_FreeValue(js, r.reason)
	}
}

// At most limit bytes of s, ending between two characters.
@(private)
clip :: proc(s: string, limit: int) -> string {
	if len(s) <= limit do return s
	n := limit
	for n > 0 && !utf8.rune_start(s[n]) do n -= 1
	return s[:n]
}

// v as UTF-8 (context.allocator), its first limit bytes: no more is ever copied. whole: that is all
// of it. ok = false when it has no string form (the exception is dropped).
@(private)
text_of :: proc(vm: ^VM, v: Value, limit: int) -> (s: string, whole, ok: bool) {
	n: c.size_t
	p := JS_ToCStringLen2(vm.js, &n, v, false)
	if p == nil {
		JS_FreeValue(vm.js, JS_GetException(vm.js))
		return "", false, false
	}
	defer JS_FreeCString(vm.js, p)
	s = strings.to_valid_utf8(clip(string(p[:n]), limit), "\uFFFD") // a lone surrogate has no UTF-8
	return clip(s, limit), int(n) <= limit && len(s) <= limit, true
}

@(private)
string_value :: proc(vm: ^VM, s: string) -> Value {
	return JS_NewStringLen(vm.js, raw_data(s), c.size_t(len(s)))
}

@(private)
is_exception :: proc(v: Value) -> bool {return v.tag == TAG_EXCEPTION}

@(private)
is_string :: proc(v: Value) -> bool {return v.tag == TAG_STRING || v.tag == TAG_STRING_ROPE}

// What was thrown, as "TypeError: message" and the script's own stack frames (scratch). Takes e.
@(private)
error_text :: proc(vm: ^VM, e: Value) -> string {
	defer JS_FreeValue(vm.js, e)
	b := strings.builder_make()
	head, _, ok := text_of(vm, e, MAX_ERROR_BYTES)
	strings.write_string(&b, ok ? head : "uncaught exception")
	if JS_IsError(e) {
		stack := JS_GetPropertyStr(vm.js, e, "stack")
		defer JS_FreeValue(vm.js, stack)
		if is_exception(stack) do JS_FreeValue(vm.js, JS_GetException(vm.js))
		if is_string(stack) {
			lines, _, _ := text_of(vm, stack, MAX_STACK_TEXT)
			for line in strings.split_lines_iterator(&lines) {
				frame := strings.trim_space(line)
				if frame == "" || strings.contains(frame, PRELUDE_NAME) || strings.contains(frame, "(native)") do continue
				strings.write_string(&b, "\n    ")
				strings.write_string(&b, frame)
			}
		}
	}
	return clip(strings.to_string(b), MAX_ERROR_BYTES)
}

// Records a pending exception as the run's error, unless it has one already.
@(private)
take_exception :: proc(vm: ^VM) {
	fail_with(vm, JS_GetException(vm.js))
}

// Records what was thrown as the run's error, unless it has one already. Takes e.
@(private)
fail_with :: proc(vm: ^VM, e: Value) {
	if vm.failed do JS_FreeValue(vm.js, e)
	else do fail(vm, error_text(vm, e))
}

@(private)
fail :: proc(vm: ^VM, why: string) {
	if vm.failed do return
	vm.failed = true
	vm.error = why == "" ? "(empty exception)" : why // `throw ""`
}

// Whether cmd is exactly one command object, {"type": ..., ...}, on one line: what a host may put in
// a wire frame as it is. waits: it is deck.ui.input or deck.ui.pick, whose wait is the user's time,
// not the script's: read from the command, so a script cannot claim it for another one.
@(private)
command_check :: proc(cmd: string) -> (waits, ok: bool) {
	for i in 0 ..< len(cmd) do if cmd[i] < 0x20 do return // JSON.stringify writes none
	if jg.check(cmd) != .None do return
	p := json.make_parser(cmd, .JSON, true)
	v, err := json.parse_value(&p)
	if err != nil || p.curr_token.kind != .EOF do return // .EOF: nothing after the object
	o := v.(json.Object) or_return
	type := o["type"].(json.String) or_return
	kind, _ := o["kind"].(json.String)
	return type == "mod_ui_prompt" && (kind == "input" || kind == "pick"), true
}

// host.call(json)
@(private = "file")
host_call_cb :: proc "c" (js: ^Context, this: Value, argc: c.int, argv: [^]Value) -> Value {
	vm := (^VM)(JS_GetContextOpaque(js))
	context = call_context(vm)
	throw :: proc(vm: ^VM, why: string) -> Value {
		// copied first: JS_NewError reads Error.stackTraceLimit, whose valueOf may call the host again
		message := string_value(vm, why)
		e := JS_NewError(vm.js)
		JS_SetPropertyStr(vm.js, e, "message", message)
		return JS_Throw(vm.js, e)
	}
	if argc < 1 || !is_string(argv[0]) do return throw(vm, "expected a command's JSON")
	cmd, whole, _ := text_of(vm, argv[0], MAX_JSON_BYTES)
	if !whole do return throw(vm, "the command exceeds 256 KiB")
	waits, valid := command_check(cmd)
	if !valid do return throw(vm, "expected a command's JSON")
	if vm.cfg.call_fn == nil do return throw(vm, "not available")
	check_deadline(vm)
	if vm.stop != .None do return throw(vm, STOP_TEXT[vm.stop])
	reply, err: string
	before := time.tick_now()
	{
		context = vm.odin
		reply, err = vm.cfg.call_fn(vm.cfg.call_ud, cmd)
	}
	if waits do vm.started = time.tick_add(vm.started, time.tick_since(before))
	check_deadline(vm)
	if err != "" do return throw(vm, err)
	return string_value(vm, reply)
}

// host.log(line)
@(private = "file")
host_log_cb :: proc "c" (js: ^Context, this: Value, argc: c.int, argv: [^]Value) -> Value {
	vm := (^VM)(JS_GetContextOpaque(js))
	context = call_context(vm)
	if argc < 1 || !is_string(argv[0]) || vm.cfg.log_fn == nil || vm.log_bytes >= MAX_LOG_TOTAL do return UNDEFINED
	text, _, _ := text_of(vm, argv[0], MAX_LOG_LINE)
	line := transmute([]u8)strings.clone(text)
	for &ch in line do if ch != '\t' && (ch < 0x20 || ch == 0x7f) do ch = ' '
	vm.log_bytes += len(line) + 1
	if vm.log_bytes <= MAX_LOG_TOTAL {
		context = vm.odin
		vm.cfg.log_fn(vm.cfg.log_ud, string(line))
	}
	return UNDEFINED
}

@(private)
arena_context :: proc "contextless" (vm: ^VM, arena: ^virtual.Arena) -> runtime.Context {
	ctx := vm.odin
	ctx.allocator = {virtual.arena_allocator_proc, arena}
	ctx.temp_allocator = ctx.allocator
	return ctx
}

// A host callback's context. Its arguments are strings already, so no script code runs inside one
// while it uses what it copied: the last callback's copies can go.
@(private)
call_context :: proc "contextless" (vm: ^VM) -> runtime.Context {
	context = vm.odin
	note_host_bytes(vm)
	virtual.arena_free_all(&vm.call)
	return arena_context(vm, &vm.call)
}

@(private)
note_host_bytes :: proc(vm: ^VM) {
	vm.host_peak = max(vm.host_peak, int(vm.scratch.total_used + vm.call.total_used))
}

@(private)
vm_open :: proc(vm: ^VM, cfg: Config) -> (err: string) {
	vm.cfg = cfg
	if vm.cfg.max_mem_bytes <= 0 do vm.cfg.max_mem_bytes = DEFAULT_MAX_MEM_BYTES
	if vm.cfg.max_steps <= 0 do vm.cfg.max_steps = DEFAULT_MAX_STEPS
	if vm.cfg.deadline <= 0 do vm.cfg.deadline = DEFAULT_DEADLINE
	vm.driver = UNDEFINED
	if virtual.arena_init_growing(&vm.scratch, 64 * 1024) != nil do return "out of host memory"
	if virtual.arena_init_growing(&vm.call, 64 * 1024) != nil {
		virtual.arena_destroy(&vm.scratch)
		return "out of host memory"
	}
	vm.guard = dh_js_new(c.size_t(vm.cfg.max_mem_bytes), STACK_BYTES, interrupt_cb, vm)
	if vm.guard == nil {
		virtual.arena_destroy(&vm.scratch)
		virtual.arena_destroy(&vm.call)
		return STOP_TEXT[.Memory]
	}
	vm.rejected = make(map[u64]Rejection, runtime.heap_allocator())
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
	delete(vm.rejected)
	virtual.arena_destroy(&vm.scratch)
	virtual.arena_destroy(&vm.call)
	return
}

// One entry into the engine under a fresh budget: body, then the queued jobs, then what is left
// unhandled. ok, or the error text (never empty) in allocator. body's own allocations
// (context.allocator) are gone when this returns, so what it hands back goes through keep.
@(private)
vm_enter :: proc(vm: ^VM, data: rawptr, body: proc(vm: ^VM, data: rawptr), allocator: runtime.Allocator) -> (err: string, ok: bool) {
	if vm.stop == .Memory do return strings.clone(STOP_TEXT[.Memory], allocator), false
	Entry :: struct {
		vm:   ^VM,
		data: rawptr,
		body: proc(vm: ^VM, data: rawptr),
	}
	vm.odin = context
	vm.stop, vm.steps, vm.log_bytes, vm.failed, vm.error = .None, 0, 0, false, ""
	vm.started = time.tick_now()
	JS_UpdateStackTop(vm.rt)
	entry := Entry{vm, data, body}
	alive := dh_js_run(vm.guard, proc "c" (ud: rawptr) {
		e := (^Entry)(ud)
		context = arena_context(e.vm, &e.vm.scratch)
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
	ok = !vm.failed && vm.stop == .None
	if !ok do err = strings.clone(why, allocator)
	note_host_bytes(vm)
	virtual.arena_free_all(&vm.scratch)
	virtual.arena_free_all(&vm.call)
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
	if vm.stop == .None && len(vm.rejected) > 0 {
		first := Rejection{seq = max(int)}
		for _, r in vm.rejected do if r.seq < first.seq do first = r
		fail_with(vm, JS_DupValue(vm.js, first.reason))
	}
	drop_rejections(vm)
}

@(private)
drop_rejections :: proc(vm: ^VM) {
	for _, r in vm.rejected {
		JS_FreeValue(vm.js, r.promise)
		JS_FreeValue(vm.js, r.reason)
	}
	clear(&vm.rejected)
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
	return !vm.failed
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
	res.error, res.ok = vm_enter(&vm, &s, proc(vm: ^VM, data: rawptr) {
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
		case .Not_A_Promise, .Rejected:
			fail_with(vm, JS_PromiseResult(vm.js, promise))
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
			out, whole := "null", true
			if json.tag == TAG_UNDEFINED {
				if v.tag != TAG_UNDEFINED do fail(vm, "the script's result has no JSON form")
			} else {
				out, whole, _ = text_of(vm, json, MAX_JSON_BYTES)
			}
			if !whole do fail(vm, "the script's result exceeds 256 KiB")
			else do s.result = strings.clone(out, s.allocator)
		}
	}, allocator)
	res.steps_used = vm.steps
	res.peak_bytes = int(dh_js_peak(vm.guard))
	res.host_bytes = vm.host_peak
	res.leaked_bytes = vm_close(&vm)
	if res.ok do res.result_json = s.result
	else do delete(s.result, allocator)
	return
}
