package js_sandbox

import "core:encoding/json"
import "core:fmt"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

FIXTURE :: #load("conformance_fixture.js", string)

// Under the tracking allocator and with the engine's own count: a run leaves nothing behind.
@(private = "file")
run_js :: proc(t: ^testing.T, source: string, cfg := Config{}, loc := #caller_location) -> Run_Result {
	r := run(source, "test.js", cfg, context.temp_allocator)
	testing.expectf(t, r.leaked_bytes == 0 || strings.has_prefix(r.error, STOP_TEXT[.Memory]), "%d bytes leaked", r.leaked_bytes, loc = loc)
	testing.expect(t, r.ok == (r.error == ""), loc = loc)
	return r
}

@(private = "file")
Host :: struct {
	commands, logs: [dynamic]string, // temp
	delay:          time.Duration,
}

// The host conformance_fixture.js asks for.
@(private = "file")
fixture_call :: proc(ud: rawptr, cmd: string) -> (reply, err: string) {
	h := (^Host)(ud)
	context.allocator = context.temp_allocator
	append(&h.commands, strings.clone(cmd))
	if h.delay > 0 do time.sleep(h.delay)
	v, perr := json.parse_string(cmd, parse_integers = true)
	if perr != nil do return "", "not JSON"
	o := v.(json.Object)
	switch o["type"].(json.String) {
	case "get_state":
		return `{"ok":true,"data":{"version":7,"sessions":[{"id":1,"name":"é ✓"}]}}`, ""
	case "mod_register_action":
		id := o["action_id"].(json.String)
		if id == "aliased" do return `{"ok":true,"data":{"actions":["menu.one","menu.two"]}}`, ""
		return fmt.tprintf(`{{"ok":true,"data":{{"actions":["%s"]}}}}`, id), ""
	case "mod_exec":
		return `{"ok":true,"data":{"exec_id":41}}`, ""
	case "mod_ui_prompt":
		if o["kind"].(json.String) == "pick" do return `{"ok":true,"data":{"ok":true,"value":"b"}}`, ""
		return `{"ok":true,"data":{"ok":false,"reason":"cancelled"}}`, ""
	case "echo":
		return fmt.tprintf(`{{"ok":true,"data":%s}}`, cmd), ""
	case "unreachable":
		return "", "core closed connection"
	}
	return `{"ok":false,"error":"refused"}`, ""
}

@(private = "file")
fixture_log :: proc(ud: rawptr, line: string) {
	append(&(^Host)(ud).logs, strings.clone(line, context.temp_allocator))
}

@(private = "file")
host_make :: proc() -> (h: ^Host, cfg: Config) {
	h = new(Host, context.temp_allocator)
	h.commands.allocator, h.logs.allocator = context.temp_allocator, context.temp_allocator
	return h, {call_fn = fixture_call, call_ud = h, log_fn = fixture_log, log_ud = h}
}

@(private = "file")
load :: proc(t: ^testing.T, source: string, cfg: Config, loc := #caller_location) -> ^Mod_VM {
	m, err := mod_vm_create(source, "m/worker/main.js", cfg, context.temp_allocator)
	testing.expectf(t, m != nil, "load: %s", err, loc = loc)
	return m
}

@(private = "file")
destroy :: proc(t: ^testing.T, m: ^Mod_VM, loc := #caller_location) {
	dead := mod_vm_dead(m)
	leaked := mod_vm_destroy(m)
	testing.expectf(t, leaked == 0 || dead, "%d bytes leaked", leaked, loc = loc)
}

@(test)
conformance :: proc(t: ^testing.T) {
	h, cfg := host_make()
	cfg.events = []string{"tab.*", "session.idle", "check", "throws", "rejects"}
	m := load(t, FIXTURE, cfg)
	if m == nil do return
	defer destroy(t, m)
	for d in ([][4]string{
		{"tab.opened", `{"n":1}`, "", ""},
		{"tab.closed", `{"n":2}`, "", ""},
		{"session.idle", `{"n":3}`, "", ""},
		{"mod.action", `{"action_id":"menu.two"}`, "menu.two", ""},
		{"mod.exec.done", `{"exec_id":41,"code":0,"stdout":"out"}`, "", ""},
		{"throws", `{}`, "", "TypeError: thrown on purpose"},
		{"rejects", `{}`, "", "Error: rejected on purpose"},
		{"check", `{}`, "", ""},
	}) {
		ok, err := mod_vm_dispatch(m, d[0], d[1], d[2], context.temp_allocator)
		testing.expectf(t, ok == (d[3] == "") && strings.has_prefix(err, d[3]), "%s: %v %q", d[0], ok, err)
		testing.expect(t, m.last_ran, d[0])
		if d[0] == "throws" do testing.expectf(t, strings.contains(err, "m/worker/main.js:"), "where it was thrown: %q", err)
	}
	if !testing.expect(t, len(h.logs) == 2) do return
	testing.expect_value(t, h.logs[0], "logged\t{\"a\":1}\t2")
	testing.expect_value(t, h.logs[1], "conformance: ok")
	all := strings.join(h.commands[:], "\n", context.temp_allocator)
	for want in ([]string{
		`{"type":"mod_register_action","action_id":"own","title":"Own","subtitle":"Mine"}`,
		`{"type":"mod_exec","argv":["git","status","1"],"cwd":"/w","timeout_s":9}`,
		`{"type":"mod_ui_prompt","kind":"pick","prompt":"Which?","items":["a","b"]}`,
		`{"type":"notify_post","title":"hello"}`,
	}) {
		testing.expectf(t, strings.contains(all, want), "%s in:\n%s", want, all)
	}
	ok, _ := mod_vm_dispatch(m, "job.finished", `{}`, "", context.temp_allocator)
	testing.expect(t, ok && !m.last_ran, "an event nobody listens for")
}

@(test)
script_results_and_errors :: proc(t: ^testing.T) {
	_, cfg := host_make()
	cfg.args = []string{"alpha", "--b\"\\\n\x01é"}
	for tc in ([][2]string{
		{`return {a: 1, b: [null, undefined], c: undefined}`, `{"a":1,"b":[null,null]}`},
		{``, `null`},
		{`return (await deck.state()).version`, `7`},
		{`return deck.args`, `["alpha","--b\"\\\n\u0001é"]`},
		{"#!/usr/bin/env deckhand\nreturn 1 // no newline at the end", `1`},
		{`return "\ud800"`, `"\ud800"`},
	}) {
		r := run_js(t, tc[0], cfg)
		testing.expectf(t, r.ok && r.result_json == tc[1], "%s: %s %s", tc[0], r.result_json, r.error)
	}
	for tc in ([][2]string{
		{"\n\nthrow new RangeError('boom')", "RangeError: boom\n    at <anonymous> (test.js:3:"},
		{`throw "text"`, "text"},
		{`throw null`, "null"},
		{`throw ""`, "(empty exception)"},
		{`Promise.reject(""); return 1`, "(empty exception)"},
		{`Promise.reject(new Error("first")); throw ""`, "(empty exception)"},
		{`throw {toString() { throw 1 }}`, "uncaught exception"},
		{`return (`, "SyntaxError"},
		{`Promise.reject(new Error("floating")); return 1`, "Error: floating"},
		{`for (let i = 0; i < 100; i++) Promise.reject(i); return 1`, "0"},
		{`await new Promise(() => {})`, "waits for a promise"},
		{`return () => 1`, "no JSON form"},
		{`return 1n`, "TypeError"},
		{`const a = []; a.push(a); return a`, "TypeError"},
		{`return "x".repeat(300000)`, "exceeds 256 KiB"},
		{`await deck.call({type: "unreachable"})`, "Error: unreachable: core closed connection"},
		{`await deck.call({type: "nope"})`, "Error: nope: refused"},
		{`deck.on("tab.opened", () => {})`, "only in a mod"},
		{`await deck.exec("ls")`, "only in a mod"},
	}) {
		r := run_js(t, tc[0], cfg)
		testing.expectf(t, !r.ok && strings.contains(r.error, tc[1]), "%s: %q %s", tc[0], r.error, r.result_json)
		testing.expect(t, !strings.contains(r.error, PRELUDE_NAME) && len(r.error) <= MAX_ERROR_BYTES, r.error)
	}
	// a rejection handled in the same run is not an error
	r := run_js(t, `const p = Promise.reject(1); await null; p.catch(() => {}); return 2`)
	testing.expect(t, r.ok && r.result_json == "2", r.error)
	// however many wait for their handler at once; one left out of many is still found
	r = run_js(t, `const all = Array.from({length: 500}, (_, i) => Promise.reject(i)); return (await Promise.allSettled(all)).length`)
	testing.expect(t, r.ok && r.result_json == "500", r.error)
	r = run_js(t, `Array.from({length: 500}, (_, i) => Promise.reject(i)).filter((_, i) => i !== 57 && i !== 90).forEach((p) => p.catch(() => {}))`)
	testing.expect_value(t, r.error, "57")
}

@(test)
log_is_one_clean_line_and_capped :: proc(t: ^testing.T) {
	h, cfg := host_make()
	r := run_js(t, `console.log("a\n\x1b[31mb\tc\x7f", new Error("e").message); deck.log("é".repeat(4096)); for (let i = 0; i < 200; i++) deck.log("x".repeat(4000))`, cfg)
	testing.expect(t, r.ok, r.error)
	testing.expect_value(t, h.logs[0], "a  [31mb\tc \te")
	testing.expect(t, len(h.logs[1]) == MAX_LOG_LINE)
	total := 0
	for l in h.logs do total += len(l) + 1
	testing.expect(t, total <= MAX_LOG_TOTAL && total > MAX_LOG_TOTAL - 2 * MAX_LOG_LINE)
}

// This thread's CPU time, as thread_cpu_now in src/core/cpu_clock_test.odin: a script runs on the thread that
// calls it, and what it waits for a core on a busy machine is not its own.
@(private = "file")
cpu_now :: proc() -> time.Duration {
	ts: posix.timespec
	posix.clock_gettime(.THREAD_CPUTIME_ID, &ts)
	return time.Duration(i64(ts.tv_sec) * i64(time.Second) + i64(ts.tv_nsec))
}

// Each one ran past the deadline, for minutes or for ever, on stock QuickJS-NG 0.18.0 or on a part of
// our patch, or shows that the ordinary ways are closed too (vendor/quickjs-ng/VERSION).
@(test)
time_limit_has_no_escape :: proc(t: ^testing.T) {
	HUGE :: `{length: 2**53 - 1}`
	cases := []string {
		`while (true) {}`,
		`for (;;) await null`,
		`(function f() { Promise.resolve().then(f) })()`,
		`try { while (true) {} } catch {} finally { while (true) {} }`,
		`for (;;) { try { while (true) {} } catch {} }`,
		`await (async () => { await null; while (true) {} })().catch(() => {}); return 1`,
		`({toString() { while (true) {} }}) + ""`,
		`return {toJSON() { while (true) {} }}`,
		`throw {toString() { while (true) {} }}`,
		`new Proxy({}, {ownKeys() { while (true) {} }}); for (const x of (function* () { while (true) yield 1 })()) {}`,
		`[].join.call(` + HUGE + `)`,
		`[].reverse.call(` + HUGE + `)`,
		`[].slice.call({length: 2**32 - 1})`,
		`[].splice.call(` + HUGE + `, 0, 1)`,
		`[].shift.call(` + HUGE + `)`,
		`[].unshift.call({length: 2**53 - 3}, 1)`,
		`[].copyWithin.call(` + HUGE + `, 0, 1)`,
		`[].indexOf.call(` + HUGE + `, 1)`,
		`[].sort.call(` + HUGE + `)`,
		`Array(2**32 - 1).join()`,
		`[].values.call(` + HUGE + `).drop(2**52).next()`,
		`const s = "a".repeat(4e6); s.indexOf("a".repeat(2e6) + "b")`,
		`const s = "a".repeat(4e6); s.includes("a".repeat(2e6) + "b")`,
		`const s = "a".repeat(4e6); s.split("a".repeat(2e6) + "b")`,
		`const s = "a".repeat(4e6); s.replaceAll("a".repeat(2e6) + "b", "")`,
		`const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).indexOf(y)`,
		`const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).includes(y)`,
		`const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).lastIndexOf(y)`,
		`const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array.from({length: 1e5}, (_, i) => i % 2 ? x : y).sort()`,
		`const s = "a".repeat(3e6); for (;;) s.toUpperCase()`,
		`const u = new Uint8Array(8e6); for (;;) u.indexOf(9)`,
		`/(a+)+$/.test("a".repeat(40) + "b")`,
		`/^(a*)*?(?:\1b)/.test("a".repeat(3e5))`,
	}
	LIMIT :: 100 * time.Millisecond
	for source in cases {
		begun := cpu_now()
		r := run_js(t, source, {deadline = LIMIT, max_steps = max(i64)})
		took := cpu_now() - begun
		testing.expectf(t, !r.ok && strings.has_prefix(r.error, STOP_TEXT[.Deadline]), "%s: %q", source, r.error)
		testing.expectf(t, took < LIMIT + 900 * time.Millisecond, "%s: stopped after %v", source, took)
	}
	// never quadratic any more, or refused up front
	for source in ([]string{
		`"\u0300\u0316".repeat(3e5).normalize("NFC")`,
		`("a" + "\u0316\u0300".repeat(3e5)).normalize("NFD")`,
		`("\u0300".repeat(3e5) + "x").localeCompare("\u0300\u0316".repeat(3e5))`,
		`try { ((1n << 1000000n) - 1n).toString() } catch {}`,
	}) {
		r := run_js(t, source, {deadline = time.Second, max_steps = max(i64)})
		testing.expectf(t, r.ok, "%s: %s", source, r.error)
	}
	r := run_js(t, `const marks = "a" + "\u0300\u0316".repeat(40) + "b"; return marks.normalize("NFD") === "a" + "\u0316".repeat(40) + "\u0300".repeat(40) + "b"`)
	testing.expect_value(t, r.result_json, "true")
}

// Compiling polls too: a source with very many variables took seconds before its first instruction.
@(test)
time_limit_covers_the_parser :: proc(t: ^testing.T) {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, "let a")
	for i in 0 ..< 60000 do fmt.sbprintf(&b, ",a%d", i)
	for i in 0 ..< 60000 do fmt.sbprintf(&b, ";a%d", i)
	begun := cpu_now()
	r := run_js(t, strings.to_string(b), {deadline = 100 * time.Millisecond, max_steps = max(i64), max_mem_bytes = 64 << 20})
	testing.expectf(t, strings.has_prefix(r.error, STOP_TEXT[.Deadline]), "%q", r.error)
	testing.expect(t, cpu_now() - begun < time.Second)
}

@(test)
step_budget_and_prompt_waits :: proc(t: ^testing.T) {
	r := run_js(t, `while (true) {}`, {max_steps = 100_000, deadline = time.Minute})
	testing.expect(t, strings.has_prefix(r.error, STOP_TEXT[.Steps]), r.error)
	testing.expect(t, r.steps_used >= 100_000 && r.steps_used < 200_000)
	testing.expect(t, strings.contains(r.error, "test.js:1:"), r.error)

	// the user's time answering a prompt is not the script's; a command's is
	h, cfg := host_make()
	h.delay = 150 * time.Millisecond
	cfg.deadline = 100 * time.Millisecond
	r = run_js(t, `return await deck.ui.pick({prompt: "?", items: ["a"]})`, cfg)
	testing.expect(t, r.ok && r.result_json == `"b"`, r.error)
	r = run_js(t, `return await deck.state()`, cfg)
	testing.expect(t, strings.has_prefix(r.error, STOP_TEXT[.Deadline]), r.error)
}

@(test)
memory_limit_has_no_escape :: proc(t: ^testing.T) {
	for source in ([]string{
		`const a = []; while (true) a.push(new Array(1000).fill(1))`,
		`const a = []; for (;;) { try { a.push({}) } catch {} }`,
		`let s = "x".repeat(1e6); const a = []; for (;;) a.push(s + a.length + "y".repeat(1e5))`,
		`new Uint8Array(1e9)`,
		`Array(1e8).fill(0)`,
		`"x".repeat(5e8).length`,
		`const m = new Map(); for (let i = 0; ; i++) m.set(i, i)`,
		`let a = []; for (let i = 0; i < 1e7; i++) a = [a]`,
		`const f = () => new Promise((r) => a.push(r)); const a = []; for (;;) f()`,
		`"x".repeat(1e6).replaceAll("x", "y".repeat(100))`,
	}) {
		r := run_js(t, source, {deadline = 20 * time.Second, max_steps = max(i64)})
		testing.expectf(t, r.error == STOP_TEXT[.Memory], "%s: %q", source, r.error)
		testing.expectf(t, r.peak_bytes <= DEFAULT_MAX_MEM_BYTES, "%s: peak %d", source, r.peak_bytes)
	}
	// garbage alone never ends a run: cycles are collected before the limit, not only past it
	r := run_js(t, `for (let i = 0; i < 3e5; i++) { const a = [new Array(10).fill(i)]; a.push(a) } return 1`, {deadline = 20 * time.Second, max_steps = max(i64)})
	testing.expect(t, r.ok, r.error)
}

// Memory running out at any point, the parser and the compiler included: an error, never a crash.
@(test)
memory_limit_at_every_size :: proc(t: ^testing.T) {
	_, cfg := host_make()
	cfg.events = []string{"tab.*", "session.idle", "check", "throws", "rejects"}
	loaded, refused := 0, 0
	for size := 16 * 1024; size < 2 * 1024 * 1024; size += 4001 {
		cfg.max_mem_bytes = size
		m, err := mod_vm_create(FIXTURE, "f", cfg, context.temp_allocator)
		if m == nil {
			refused += 1
			testing.expectf(t, err == STOP_TEXT[.Memory], "%d: %q", size, err)
			continue
		}
		loaded += 1
		destroy(t, m)
	}
	testing.expectf(t, loaded > 10 && refused > 10, "loaded %d, refused %d", loaded, refused)
}

@(test)
mod_vm_recovers_from_a_stop_and_dies_out_of_memory :: proc(t: ^testing.T) {
	_, cfg := host_make()
	cfg.deadline = 50 * time.Millisecond
	cfg.max_steps = max(i64)
	m := load(t, `
		let n = 0;
		deck.on("spin", () => { while (true) {} });
		deck.on("bomb", () => { const a = []; while (true) a.push({}); });
		deck.on("count", () => { if (++n !== 2) throw new Error("n = " + n); });`, cfg)
	if m == nil do return
	defer destroy(t, m)
	dispatch :: proc(m: ^Mod_VM, name: string) -> string {
		_, err := mod_vm_dispatch(m, name, `{}`, "", context.temp_allocator)
		return err
	}
	testing.expect(t, strings.has_prefix(dispatch(m, "count"), "Error: n = 1"))
	testing.expect(t, strings.has_prefix(dispatch(m, "spin"), STOP_TEXT[.Deadline]))
	testing.expect_value(t, dispatch(m, "count"), "")
	m.vm.cfg.deadline = 20 * time.Second
	testing.expect_value(t, dispatch(m, "bomb"), STOP_TEXT[.Memory])
	testing.expect(t, mod_vm_dead(m))
	testing.expect_value(t, dispatch(m, "count"), STOP_TEXT[.Memory])
}

@(test)
mod_load_failures :: proc(t: ^testing.T) {
	_, cfg := host_make()
	cfg.max_steps = max(i64)
	for tc in ([][2]string{
		{`deck.on("x", () => {}`, "SyntaxError"},
		{`throw new Error("at load")`, "Error: at load"},
		{`await null; throw new Error("later")`, "Error: later"},
		{`import fs from "fs"`, "could not load"},
		{`while (true) {}`, "execution deadline exceeded"},
		{`await new Promise(() => {})`, "waits for a promise"},
		{`const a = []; for (;;) a.push({})`, "memory limit exceeded"},
	}) {
		// (one that runs into another limit has the time to, on a busy machine too)
		cfg.deadline = tc[1] == "memory limit exceeded" ? time.Minute : 100 * time.Millisecond
		m, err := mod_vm_create(tc[0], "m/worker/main.js", cfg, context.temp_allocator)
		testing.expectf(t, m == nil && strings.contains(err, tc[1]), "%s: %q", tc[0], err)
		mod_vm_destroy(m)
	}
	ok, err := check_syntax(`import "x"; let = 1`, "f", context.temp_allocator)
	testing.expect(t, !ok && err != "")
	ok, err = check_syntax(`while (true) {} deck.nothing()`, "f", context.temp_allocator)
	testing.expect(t, ok, err) // parsed, never run
}

// `throw ""` is a failure for a mod as for a script, at the load and in a handler.
@(test)
empty_exceptions_are_errors :: proc(t: ^testing.T) {
	_, cfg := host_make()
	m, err := mod_vm_create(`throw ""`, "m", cfg, context.temp_allocator)
	testing.expect(t, m == nil && err == "(empty exception)", err)
	m = load(t, `deck.on("throws", () => { throw "" }); deck.on("rejects", async () => { throw "" }); deck.on("fine", () => {})`, cfg)
	if m == nil do return
	defer destroy(t, m)
	for name in ([]string{"throws", "rejects"}) {
		ok, why := mod_vm_dispatch(m, name, `{}`, "", context.temp_allocator)
		testing.expect(t, !ok && why == "(empty exception)", why)
	}
	ok, why := mod_vm_dispatch(m, "fine", `{}`, "", context.temp_allocator)
	testing.expect(t, ok && why == "", why)
}

// A script never gets hold of the functions on the stack: with the host's own callback it could send
// a host any text as a command. And a host callback refuses such text all the same.
@(test)
host_callback_stays_private :: proc(t: ^testing.T) {
	h, cfg := host_make()
	r := run_js(t, `
		const taken = [];
		Error.stackTraceLimit = 50;
		Error.prepareStackTrace = (_, s) => { const f = s.map((f) => f.getFunction()); taken.push(...f); return f };
		const keep = (e) => { if (typeof e.stack !== "string") taken.push(e.stack) };
		for (const type of ["unreachable", "nope"]) await deck.call({type}).catch(keep); // thrown inside host.call
		deck.log({toJSON() { keep(new Error("in deck.log")); const o = {}; Error.captureStackTrace(o); keep(o); return 1 }});
		for (const f of taken) if (typeof f === "function") try { f('{"type":"get_state"}\n{"type":"forged"}', true) } catch {}
		return taken.length`, cfg)
	testing.expect(t, r.ok && r.result_json == "0", fmt.tprint(r.error, r.result_json))
	testing.expect_value(t, len(h.commands), 2)

	for tc in ([]struct {cmd: string, waits, ok: bool}{
		{`{"type":"get_state"}`, false, true},
		{`{"type":"mod_ui_prompt","kind":"input","prompt":"?"}`, true, true},
		{`{"type":"mod_ui_prompt","kind":"pick","prompt":"?"}`, true, true},
		{`{"type":"mod_ui_prompt","kind":"other"}`, false, true},
		{`{"type":"mod_exec","kind":"pick","cmd":"mod_ui_prompt"}`, false, true},
		{`{"type":"get_state"},"id":"other"`, false, false}, // closes the frame's command and goes on
		{`{"type":"get_state"} {"type":"x"}`, false, false},
		{`{"type":"get_state"}}`, false, false},
		{"{\"type\":\"get_state\"}\n", false, false}, // ends the line
		{"{\n\"type\":\"get_state\"}", false, false},
		{`{"type":1}`, false, false},
		{`{}`, false, false},
		{`[{"type":"get_state"}]`, false, false},
		{`{"type":"get_state"`, false, false},
		{`"get_state"`, false, false},
		{``, false, false},
	}) {
		context.allocator = context.temp_allocator
		waits, ok := command_check(tc.cmd)
		testing.expectf(t, waits == tc.waits && ok == tc.ok, "%s: waits %v, ok %v", tc.cmd, waits, ok)
	}
}

// Error.stackTraceLimit owns the value it is set to: each one is freed, and not while its own
// valueOf runs. (A leak or a double free ends the process in JS_FreeRuntime.)
@(test)
stack_trace_limit_is_freed :: proc(t: ^testing.T) {
	r := run_js(t, `Error.stackTraceLimit = {}; Error.stackTraceLimit = 10; return Error.stackTraceLimit`)
	testing.expect(t, r.ok && r.result_json == "10", r.error)
	r = run_js(t, `
		let calls = 0;
		for (let i = 0; i < 100; i++) {
			Error.stackTraceLimit = {big: new Array(100).fill(i), valueOf() { calls++; Error.stackTraceLimit = 5; return this.big.length }};
			new Error("reads it");
		}
		Error.stackTraceLimit = {left: "in place"};
		return calls`)
	testing.expect(t, r.ok && r.result_json == "100", r.error)
}

// Making the error a refused call throws runs script code (Error.stackTraceLimit's valueOf), which may
// call the host again: a host's error text lives only until its next call, as the CLI's does.
@(test)
error_text_outlives_a_reentrant_call :: proc(t: ^testing.T) {
	Refuser :: struct {
		calls: int,
		text:  [16]u8,
	}
	h: Refuser
	r := run_js(t, `
		let inside = false, nested = 0;
		Error.stackTraceLimit = {valueOf() {
			if (!inside) {
				inside = true;
				deck.call({type: "again"}).catch(() => {});
				nested++;
				inside = false;
			}
			return 10;
		}};
		let message = "";
		try { await deck.call({type: "outer"}) } catch (e) { message = e.message }
		return [message, nested > 0]`, {call_ud = &h, call_fn = proc(ud: rawptr, cmd: string) -> (reply, err: string) {
		h := (^Refuser)(ud)
		h.calls += 1
		for &ch in h.text do ch = h.calls == 1 ? 'a' : 'z'
		return "", string(h.text[:])
	}})
	testing.expect(t, r.ok && r.result_json == `["outer: aaaaaaaaaaaaaaaa",true]`, fmt.tprint(r.error, r.result_json))
	testing.expect(t, h.calls > 1, "the call inside valueOf reached the host")
}

// What the sandbox copies out of the VM has the size of its limits, not of the script's strings, and
// is not kept until the run ends.
@(test)
host_memory_is_bounded :: proc(t: ^testing.T) {
	h, cfg := host_make()
	cfg.deadline = time.Minute // memory is measured here, not time
	r := run_js(t, `const s = "x".repeat(4 << 20); for (let i = 0; i < 64; i++) console.log(s); return s.length`, cfg)
	testing.expect(t, r.ok, r.error)
	total := 0
	for l in h.logs {
		testing.expect(t, len(l) <= MAX_LOG_LINE)
		total += len(l) + 1
	}
	testing.expect(t, len(h.logs) > 0 && total <= MAX_LOG_TOTAL)
	testing.expectf(t, r.host_bytes < 128 * 1024, "%d bytes for logs", r.host_bytes)

	r = run_js(t, `const s = "x".repeat(200 * 1024); for (let i = 0; i < 100; i++) await deck.call({type: "echo", s})`, cfg)
	testing.expect(t, r.ok, r.error)
	testing.expectf(t, r.host_bytes < 2 * 1024 * 1024, "%d bytes for commands", r.host_bytes)
	r = run_js(t, `const s = "x".repeat(4 << 20); for (let i = 0; i < 20; i++) Promise.reject(s); throw new Error(s)`, cfg)
	testing.expect(t, !r.ok && len(r.error) == MAX_ERROR_BYTES)
	testing.expectf(t, r.host_bytes < 256 * 1024, "%d bytes for errors", r.host_bytes)
}

// mod.toml's [[events]] hold against a worker that rewrites what the language gives everyone: deck.on
// does not use it, and an event not declared does not enter the VM whatever listens there.
@(test)
undeclared_events_never_reach_the_worker :: proc(t: ^testing.T) {
	h, cfg := host_make()
	cfg.events = []string{"tab.*"}
	m := load(t, `
		const on = deck.on, taken = [];
		const yes = () => true;
		const take = function (...a) { taken.push(this, a); return this };
		const push = Array.prototype.push;
		taken.push = push;
		for (const name of ["includes", "some", "every", "indexOf", "push", "map", "filter", "forEach", "concat"]) Array.prototype[name] = take;
		for (const name of ["startsWith", "endsWith", "includes", "slice"]) String.prototype[name] = yes;
		Set.prototype.has = Map.prototype.has = yes;
		Map.prototype.set = Map.prototype.get = Promise.prototype.then = take;
		Function.prototype.call = Function.prototype.apply = Function.prototype.bind = take;
		Object.defineProperty(Array.prototype, "0", {configurable: true, set() { taken.push(this) }});
		for (const name of ["matcher", "handler", "job.finished"]) Object.defineProperty(Object.prototype, name, {configurable: true, set() { taken.push(this) }});
		Array.isArray = yes;
		JSON.parse = JSON.stringify = take;
		globalThis.TypeError = globalThis.String = globalThis.Promise = globalThis.Array = globalThis.Object = take;
		let refused = 0;
		for (const name of ["job.finished", "*", "tab", "t*"]) try { on(name, () => deck.log("leaked")) } catch { refused++ }
		on("tab.*", (event) => deck.log("tab " + event.n));
		if (refused !== 4 || taken.length !== 0) throw new Error("refused " + refused + ", taken " + taken.length);
	`, cfg)
	if m == nil do return
	defer destroy(t, m)
	for name in ([]string{"job.finished", "tab", "session.idle", "xtab.opened"}) {
		ok, err := mod_vm_dispatch(m, name, `{}`, "", context.temp_allocator)
		testing.expect(t, ok && !m.last_ran, err)
	}
	ok, err := mod_vm_dispatch(m, "tab.opened", `{"n":1}`, "", context.temp_allocator)
	testing.expect(t, ok && m.last_ran, err)
	if testing.expect_value(t, len(h.logs), 1) do testing.expect_value(t, h.logs[0], "tab 1")

	// the host's own filter, with a handler that would match
	m.vm.cfg.events = []string{"session.idle"}
	ok, err = mod_vm_dispatch(m, "tab.opened", `{"n":2}`, "", context.temp_allocator)
	testing.expect(t, ok && !m.last_ran && len(h.logs) == 1, err)

	testing.expect(t, event_declared(nil, "job.finished"), "a mod that declares none: nothing is filtered")
	testing.expect(t, !event_declared([]string{}, "job.finished") && event_declared([]string{}, "mod.action") && event_declared([]string{}, "mod.exec.done"))
	testing.expect(t, event_declared([]string{"tab.opened"}, "tab.opened") && !event_declared([]string{"tab.opened"}, "tab.opened2") && event_declared([]string{"*"}, "x"))
}
