package main

// The window's own log: <run>/window.log, beside the core's core.log. The app's stderr is
// /dev/null when it starts from the Dock or Finder, so what the window says about its core (a
// lost connection and the transport's reason, each reconnect and its result, a give-up, a
// takeover) and about its file watcher would otherwise go nowhere. Lines are stamped and redacted
// as core.log_file_write does (core/log_line.odin), and still go to stderr too (a terminal run, a
// scene's log). Opened at init with a separate core (init_separate); before that, or without a
// run dir, lines go to stderr only.

import "core:fmt"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:time"

import "core"
import "uilua"

WINDOW_LOG :: "window.log"

window_log: core.Log_File

// Opens <run>/window.log (the run dir core.sock is in). Main thread, at init.
window_log_open :: proc() {
	run, why := core.sock_runtime_dir_why(context.temp_allocator)
	if why != "" do return
	if !core.log_file_open(&window_log, fmt.tprintf("%s/%s", run, WINDOW_LOG)) do fmt.eprintln("Deckhand: cannot open", WINDOW_LOG, "in", run)
	// the flip's data dir move ran before this log was open (main.odin init): its outcome, kept
	if core.data_dir_migrate_note != "" do wlog(core.data_dir_migrate_note)
}

// Where the window's log is ("" = not open).
window_log_path :: proc() -> string {return window_log.path}

// A line for the window's log (and stderr), as fmt.println joins its args. "Deckhand: " in front.
wlog :: proc(args: ..any) {
	text := fmt.tprint(..args, sep = " ")
	if !strings.has_prefix(text, "Deckhand") do text = fmt.tprintf("Deckhand: %s", text)
	line := core.log_file_write(&window_log, text)
	if line != "" do fmt.eprint(line)
	else do fmt.eprintln(core.redact_secrets(text))
}

// Native window diagnostics. Only static names and numeric measurements cross
// this boundary: commands, field values, paths and raw errors can contain secrets.
Desk_Op :: enum {Frame, ViewSync, ControlPlane, Compose, Layout, Dispatch, Paint, InputToCommit}
Desk_Stamp :: struct {at: time.Tick, cpu: time.Duration, rss, lua: i64}
Desk_Cost :: struct {
	calls, wall_us, cpu_us, worst_us, worst_cpu_us, rss_kib, rss_gain_kib, lua_kib, lua_gain_kib: i64,
	file: string,
	line: int,
}
desk_log: core.Log_File
desk_costs: [Desk_Op]Desk_Cost
desk_last_flush: time.Tick
desk_input: Desk_Stamp

desk_log_open :: proc() {
	when ODIN_TEST do return
	run, why := core.sock_runtime_dir_why(context.temp_allocator)
	if why != "" || !core.log_file_open(&desk_log, fmt.tprintf("%s/diagnostics.log", run)) do return
	uilua.diag_observer = desk_lua_issue
	desk_last_flush = time.tick_now()
}

desk_stamp :: proc() -> Desk_Stamp {
	if desk_log.f == nil do return {}
	ts: posix.timespec
	posix.clock_gettime(.THREAD_CPUTIME_ID, &ts)
	r: Rusage_Info_V0
	proc_pid_rusage(i32(posix.getpid()), 0, &r)
	lua: i64
	if b := ui_bridge_live; b != nil && b.host.cur != nil {
		if vm := b.host.cur.vms[uilua.VM_BUNDLED]; vm != nil do lua = i64(vm.sb.mem_used)
	}
	return {time.tick_now(), time.Duration(i64(ts.tv_sec)*1e9 + i64(ts.tv_nsec)), i64(r.resident_size), lua}
}

// Aggregate on the main thread, not a file write on each frame. The last two
// sizes are observations, not allocations: another thread or GC can change them.
desk_measure :: proc(op: Desk_Op, start: Desk_Stamp, loc := #caller_location) {
	if start.at == {} do return
	end := desk_stamp()
	wall := i64(time.tick_diff(start.at, end.at)/time.Microsecond)
	cpu := i64((end.cpu-start.cpu)/time.Microsecond)
	c := &desk_costs[op]
	c.file, c.line = loc.file_path, int(loc.line)
	c.calls += 1
	c.wall_us += wall
	c.cpu_us += cpu
	c.worst_us, c.worst_cpu_us = max(c.worst_us, wall), max(c.worst_cpu_us, cpu)
	c.rss_kib, c.lua_kib = max(c.rss_kib, end.rss/1024), max(c.lua_kib, end.lua/1024)
	c.rss_gain_kib = max(c.rss_gain_kib, (end.rss-start.rss)/1024)
	c.lua_gain_kib = max(c.lua_gain_kib, (end.lua-start.lua)/1024)
}

desk_flush :: proc(force := false) {
	if desk_log.f == nil || (!force && time.tick_since(desk_last_flush) < 10*time.Second) do return
	desk_last_flush = time.tick_now()
	for &c, op in desk_costs {
		if c.calls == 0 do continue
		core.log_file_write(&desk_log, fmt.tprintf("perf %v %s:%d %d %d %d %d %d %d %d %d %d", op, filepath.base(c.file), c.line, c.calls, c.wall_us, c.cpu_us, c.worst_us, c.worst_cpu_us, c.rss_kib, c.rss_gain_kib, c.lua_kib, c.lua_gain_kib))
		c = {}
	}
}

desk_error :: proc(code: string, loc := #caller_location) {
	if desk_log.f != nil do core.log_file_write(&desk_log, fmt.tprintf("error %s %s:%d native", code, filepath.base(loc.file_path), loc.line))
}

desk_lua_issue :: proc(d: ^uilua.Diag, file: string) {
	if desk_log.f == nil || d.level < uilua.DIAG_WARN do return
	code := "ui_diagnostic"
	for pair in ([][2]string{{"memory limit", "lua_memory_limit"}, {"instruction budget", "lua_instruction_budget"}, {"deadline", "lua_deadline"}, {"safe mode", "ui_safe_mode"}, {"quarantined", "ui_quarantine"}, {"does not validate", "ui_validation"}, {"duplicate", "duplicate_key"}, {"nil value", "lua_nil"}}) {
		if strings.contains(d.text, pair[0]) {code = pair[1]; break}
	}
	// Only bundled component IDs come from our own manifest. Never log paths
	// parsed from Lua error messages or names supplied by third-party mods.
	component, source := "external", "ui"
	if d.provider == uilua.BUNDLED_PROVIDER && strings.has_prefix(d.component, "deckhand.") {
		component = d.component
		if strings.has_suffix(file, ".lua") do source = filepath.base(file)
	} else if d.provider == "" do component = "host"
	if d.line > 0 do source = fmt.tprintf("%s:%d", source, d.line)
	core.log_file_write(&desk_log, fmt.tprintf("%s %s %s %s", d.level == uilua.DIAG_ERROR ? "error" : "warning", code, source, component))
}
