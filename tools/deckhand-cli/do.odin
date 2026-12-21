package deckhand_cli

// `deckhand do <file.js>`: run a sandboxed JavaScript file (src/js_sandbox) against Deckhand as
// Caller_Kind.Mod (never .Script), printing a single JSON object to stdout (#191 item 4).
//
// Usage:
//   deckhand do <file.js> [--cap <cap> ...] [--timeout SECONDS]
//               [--max-mem-mb N] [--max-instructions N] [--] [args...]
//
// Exit codes:
//   0  ok (`{"ok":true,"result":...}`)
//   1  script / sandbox / budget / command / transport error (`{"ok":false,"error":"..."}`)
//   2  usage / bad flag / missing or unsafe file (`{"ok":false,"error":"..."}`)

import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"
import js "../../src/js_sandbox"

DO_FILE_MAX :: 1 << 20 // 1 MiB cap on source files

DO_USAGE :: `Usage:
  deckhand do <file.js> [--cap <cap> ...] [--timeout SECONDS] [--max-mem-mb N] [--max-instructions N] [--] [args...]

The file is the body of an async function: return gives the result, await deck.call({type: "get_state"})
runs a command, deck.args holds the args, and console.log writes to standard error.

Capabilities (--cap, repeatable):
  display, read_state, focus, send_text, run_process, file_write, network, harness_overlay`

Do_Opts :: struct {
	file_path:        string,
	caps:             [dynamic]string,
	timeout_sec:      f64,
	max_mem_mb:       int,
	max_instructions: i64,
	script_args:      [dynamic]string,
}

@(private = "file")
valid_mod_cap :: proc(s: string) -> bool {
	switch s {
	case "display", "read_state", "focus", "send_text", "run_process", "file_write", "network", "harness_overlay":
		return true
	}
	return false
}

parse_do_cli :: proc(args: []string) -> (opts: Do_Opts, err: string) {
	opts.timeout_sec = 5.0
	opts.max_mem_mb = 16
	opts.max_instructions = js.DEFAULT_MAX_STEPS

	i := 0
	after_dashdash := false
	for i < len(args) {
		a := args[i]
		if !after_dashdash && a == "--" {
			after_dashdash = true
			i += 1
			continue
		}
		if !after_dashdash && strings.has_prefix(a, "-") && a != "-" {
			// Split --flag=value if present
			name, has_eq, val := strings.partition(a, "=")
			need_val :: proc(args: []string, idx: ^int, has_eq: bool, eq_val, flag: string) -> (string, string) {
				if has_eq do return eq_val, ""
				if idx^ + 1 >= len(args) do return "", fmt.aprintf("%s requires a value", flag)
				idx^ += 1
				return args[idx^], ""
			}
			switch name {
			case "--cap":
				v, verr := need_val(args, &i, has_eq != "", val, "--cap")
				if verr != "" do return opts, verr
				if !valid_mod_cap(v) do return opts, fmt.aprintf("unknown capability %q (expected display, read_state, focus, send_text, run_process, file_write, network, or harness_overlay)", v)
				append(&opts.caps, v)
			case "--timeout":
				v, verr := need_val(args, &i, has_eq != "", val, "--timeout")
				if verr != "" do return opts, verr
				n, ok := parse_number(v)
				if !ok || n <= 0 || n > 600 do return opts, "--timeout must be a number of seconds between 0 and 600"
				opts.timeout_sec = n
			case "--max-mem-mb":
				v, verr := need_val(args, &i, has_eq != "", val, "--max-mem-mb")
				if verr != "" do return opts, verr
				n, ok := strconv.parse_i64_of_base(strings.trim_space(v), 10)
				if !ok || n < 1 || n > 256 do return opts, "--max-mem-mb must be an integer between 1 and 256"
				opts.max_mem_mb = int(n)
			case "--max-instructions":
				v, verr := need_val(args, &i, has_eq != "", val, "--max-instructions")
				if verr != "" do return opts, verr
				n, ok := strconv.parse_i64_of_base(strings.trim_space(v), 10)
				if !ok || n < 1000 || n > 1_000_000_000 do return opts, "--max-instructions must be an integer between 1000 and 1000000000"
				opts.max_instructions = n
			case:
				return opts, fmt.aprintf("unknown flag %q", a)
			}
			i += 1
			continue
		}
		if opts.file_path == "" {
			opts.file_path = a
		} else {
			append(&opts.script_args, a)
		}
		i += 1
	}

	if strings.trim_space(opts.file_path) == "" {
		return opts, "FILE is required: `deckhand do <file.js> [options] [--] [args...]`"
	}
	return opts, ""
}

// Reads a regular, non-symlink script file up to DO_FILE_MAX bytes.
@(private = "file")
read_script_file :: proc(path: string) -> (src: string, err: string) {
	if strings.has_suffix(path, ".lua") do return "", fmt.aprintf("%q: `deckhand do` runs JavaScript, no longer Lua", path)
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	fd := posix.open(cpath, {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 {
		e := posix.errno()
		if e == .ELOOP do return "", fmt.aprintf("refusing symlink %q", path)
		if e == .ENOENT do return "", fmt.aprintf("file not found: %q", path)
		return "", fmt.aprintf("cannot open %q", path)
	}
	defer posix.close(fd)

	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK {
		return "", fmt.aprintf("cannot stat %q", path)
	}
	if !posix.S_ISREG(st.st_mode) {
		return "", fmt.aprintf("%q is not a regular file", path)
	}
	if st.st_size > DO_FILE_MAX {
		return "", fmt.aprintf("%q exceeds %d byte script limit", path, DO_FILE_MAX)
	}

	buf: [dynamic]u8
	chunk: [16 * 1024]u8
	for {
		n := posix.read(fd, raw_data(chunk[:]), len(chunk))
		if n < 0 && posix.errno() == .EINTR do continue
		if n < 0 do return "", fmt.aprintf("error reading %q", path)
		if n == 0 do break
		if len(buf) + int(n) > DO_FILE_MAX {
			return "", fmt.aprintf("%q exceeds %d byte script limit", path, DO_FILE_MAX)
		}
		append(&buf, ..chunk[:n])
	}
	return string(buf[:]), ""
}

// Auth & socket discovery for `deckhand do`: prefers DECKHAND_MOD_TOKEN first,
// then falls back to connect_env (DECKHAND_CONTROL_TOKEN / DECKHAND_TOKEN / etc.).
do_connect_env :: proc(c: ^Ctx) -> (path, token: string, claude_auth: bool) {
	if tok := c.getenv("DECKHAND_MOD_TOKEN"); tok != "" {
		sock := c.getenv("DECKHAND_SOCKET")
		if sock == "" do sock = default_core_socket(c)
		return sock, tok, false
	}
	return connect_env(c)
}

@(private = "file")
Do_Bridge :: struct {
	c:           ^Ctx,
	caps:        []string,
	started:     time.Tick,
	deadline_ms: int,
	call_arena:  virtual.Arena,
	arena_ready: bool,
}

@(private = "file")
do_remaining_ms :: proc(b: ^Do_Bridge) -> int {
	elapsed := int(time.duration_milliseconds(time.tick_since(b.started)))
	return b.deadline_ms - elapsed
}

@(private = "file")
do_transport :: proc(b: ^Do_Bridge, hello_ms: int) -> (^Transport, string) {
	if b.c.tr != nil {
		if !b.c.tr.open && b.c.tr.hello_ms > hello_ms do b.c.tr.hello_ms = hello_ms
		return b.c.tr, ""
	}
	path, token, claude_auth := do_connect_env(b.c)
	if path == "" || token == "" {
		return nil, "no Deckhand socket or token found (set DECKHAND_MOD_TOKEN, DECKHAND_CONTROL_TOKEN, or DECKHAND_TOKEN)"
	}
	t := new(Transport)
	t^ = real_mod_transport(path, token, b.caps, min(5000, max(1, hello_ms)), claude_auth)
	b.c.tr = t
	return t, ""
}

@(private = "file")
do_call_bridge :: proc(ud: rawptr, cmd_json: string) -> (reply_json: string, err: string) {
	b := (^Do_Bridge)(ud)
	rem := do_remaining_ms(b)
	if rem <= 0 do return "", "execution deadline exceeded"

	t, terr := do_transport(b, rem)
	if terr != "" do return "", terr

	rem = do_remaining_ms(b)
	if rem <= 0 do return "", "execution deadline exceeded"

	if b.arena_ready && t.call == sock_call {
		virtual.arena_free_all(&b.call_arena)
		context.allocator = virtual.arena_allocator(&b.call_arena)
		res, call_err := t.call(t, cmd_json, max(1, rem))
		if call_err != "" do return "", call_err
		return json_text(res), ""
	}
	res, call_err := t.call(t, strings.clone(cmd_json), max(1, rem))
	if call_err != "" do return "", call_err
	return json_text(res), ""
}

@(private = "file")
do_log_bridge :: proc(ud: rawptr, line: string) {
	c := (^Ctx)(ud)
	c.write_err(c, strings.concatenate({line, "\n"}))
}

@(private = "file")
do_error_json :: proc(err: string) -> string {
	w := jw_begin()
	jw_bool(&w, "ok", false)
	jw_str(&w, "error", err)
	return jw_end(&w)
}

run_do :: proc(c: ^Ctx, args: []string) -> int {
	if len(args) > 0 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help") {
		println_out(c, DO_USAGE)
		return 0
	}
	opts, uerr := parse_do_cli(args)
	if uerr != "" {
		println_out(c, do_error_json(uerr))
		return 2
	}
	src, ferr := read_script_file(opts.file_path)
	if ferr != "" {
		println_out(c, do_error_json(ferr))
		return 2
	}

	timeout_ms := int(math.round(clamp(opts.timeout_sec, 0.1, 600.0) * 1000.0))
	bridge := Do_Bridge{
		c           = c,
		caps        = opts.caps[:],
		started     = time.tick_now(),
		deadline_ms = timeout_ms,
	}
	if virtual.arena_init_growing(&bridge.call_arena) == nil {
		bridge.arena_ready = true
	}
	defer if bridge.arena_ready do virtual.arena_destroy(&bridge.call_arena)
	cfg := js.Config{
		max_mem_bytes = opts.max_mem_mb * 1024 * 1024,
		max_steps     = opts.max_instructions,
		deadline      = time.Duration(i64(timeout_ms)) * time.Millisecond,
		args          = opts.script_args[:],
		call_fn       = do_call_bridge,
		call_ud       = &bridge,
		log_fn        = do_log_bridge,
		log_ud        = c,
	}

	res := js.run(src, opts.file_path, cfg)
	if !res.ok {
		println_out(c, do_error_json(res.error))
		return 1
	}
	w := jw_begin()
	jw_bool(&w, "ok", true)
	jw_raw(&w, "result", res.result_json)
	println_out(c, jw_end(&w))
	return 0
}
