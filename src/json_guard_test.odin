package main

// JSON from outside Deckhand must never crash it. core:encoding/json recurses
// per nesting level (100 KB of "[" overflows the stack) and its unquote writes
// 3 bytes per invalid UTF-8 byte into a buffer sized for the input (a bounds
// trap). Each hostile input runs in a forked child, so a crash fails the test
// instead of killing the test runner.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import "core"
import jg "jsonguard"

// Runs body in a forked child. ok: the child returned normally (exit 0);
// otherwise why (a signal or an exit code).
@(private = "file")
survives :: proc(body: proc()) -> (ok: bool, why: string) {
	pid := posix.fork()
	if pid == 0 {
		// the test runner's crash handlers wait for a runner thread the child does not have
		for sig in ([]posix.Signal{.SIGSEGV, .SIGBUS, .SIGILL, .SIGTRAP, .SIGABRT, .SIGFPE}) do posix.signal(sig, auto_cast posix.SIG_DFL)
		body()
		posix._exit(0)
	}
	if pid < 0 do return false, "fork failed"
	status: i32
	start := time.tick_now()
	for {
		r := posix.waitpid(pid, &status, {.NOHANG})
		if r == pid do break
		if r < 0 && posix.errno() != .EINTR do return false, "waitpid failed"
		if time.tick_since(start) > 30 * time.Second {
			posix.kill(pid, .SIGKILL)
			posix.waitpid(pid, &status, {})
			return false, "hung (killed after 30 s)"
		}
		time.sleep(5 * time.Millisecond)
	}
	if posix.WIFSIGNALED(status) do return false, fmt.tprintf("killed by signal %d", posix.WTERMSIG(status))
	if posix.WIFEXITED(status) && posix.WEXITSTATUS(status) != 0 do return false, fmt.tprintf("exit %d", posix.WEXITSTATUS(status))
	return true, ""
}

// Hostile lines: deep arrays, deep objects, and strings of invalid UTF-8
// (more than 4 bad bytes, enough to overrun unquote's slack).
HOSTILE_DEEP :: 100_000
@(private = "file")
hostile_deep_array :: proc() -> string {return strings.repeat("[", HOSTILE_DEEP, context.temp_allocator)}
@(private = "file")
hostile_deep_object :: proc() -> string {
	return strings.concatenate({strings.repeat(`{"a":`, HOSTILE_DEEP, context.temp_allocator), "1", strings.repeat("}", HOSTILE_DEEP, context.temp_allocator)}, context.temp_allocator)
}
HOSTILE_BAD_UTF8 :: "\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe\xff\xfe"
@(private = "file")
hostile_hello_bad_utf8 :: proc() -> string {
	return strings.concatenate({`{"id":"h","v":1,"type":"hello","token":"`, strings.repeat(HOSTILE_BAD_UTF8, 64, context.temp_allocator), `"}`}, context.temp_allocator)
}

// JSON5 inputs core:encoding/json's tokenizer reads differently from a naive
// scan. After "0x" it swallows the next rune unseen, whatever it is (a quote,
// a closer, a comment's '/'), and the parser ignores the Invalid_Number: a
// scan that saw that rune opens a string the parser never sees, or closes a
// level the parser keeps open. And it recurses once per comment in a row
// (get_token -> get_token), so a long run of comments overflows the stack.
HOSTILE_JSON5_N :: 60_000
@(private = "file")
hostile_json5 :: proc(n := HOSTILE_JSON5_N, comments := 1_000_000) -> [7]string {
	opens := strings.repeat("[", n, context.temp_allocator)
	return {
		strings.concatenate({`[0x"`, opens}, context.temp_allocator),
		strings.concatenate({`[0x'`, opens}, context.temp_allocator),
		strings.repeat("[0x]", n, context.temp_allocator),
		strings.repeat("[0x}", n, context.temp_allocator),
		strings.concatenate({"[0x/*", opens}, context.temp_allocator),
		strings.concatenate({"[", strings.repeat("/**/", comments / 10, context.temp_allocator), "1]"}, context.temp_allocator),
		strings.concatenate({"[", strings.repeat("//\n", comments, context.temp_allocator), "1]"}, context.temp_allocator),
	}
}

@(private = "file")
json5_now: int

@(test)
json_guard_json5_desyncs_are_refused :: proc(t: ^testing.T) {
	for s, i in hostile_json5() {
		testing.expectf(t, jg.check(s, spec = .JSON5) != .None, "JSON5 input %d passes the scan", i)
		json5_now = i
		ok, why := survives(proc() {
			s := hostile_json5()[json5_now]
			if _, err := jg.parse_string(s, .JSON5, allocator = context.temp_allocator); err == nil do posix._exit(3)
			if _, err := jg.parse_string(s, allocator = context.temp_allocator); err == nil do posix._exit(4) // the default spec
			R :: struct {extensions: []struct {name: string}}
			r: R
			wrapped := strings.concatenate({`{"extensions":`, s, "}"}, context.temp_allocator)
			if jg.unmarshal_string(wrapped, &r, .JSON5, context.temp_allocator) == nil do posix._exit(5)
			if jg.unmarshal_string(wrapped, &r, allocator = context.temp_allocator) == nil do posix._exit(6)
		})
		testing.expectf(t, ok, "JSON5 input %d: %s", i, why)
	}
}

@(test)
json_guard_parse_request_survives_hostile_lines :: proc(t: ^testing.T) {
	ok, why := survives(proc() {
		_, err := core.parse_request(hostile_deep_array(), context.temp_allocator)
		if err == "" do posix._exit(3)
	})
	testing.expectf(t, ok, "deep array through parse_request: %s", why)
	ok, why = survives(proc() {
		_, err := core.parse_request(hostile_deep_object(), context.temp_allocator)
		if err == "" do posix._exit(3)
	})
	testing.expectf(t, ok, "deep object through parse_request: %s", why)
	ok, why = survives(proc() {
		_, err := core.parse_request(hostile_hello_bad_utf8(), context.temp_allocator)
		if err == "" do posix._exit(3)
	})
	testing.expectf(t, ok, "invalid UTF-8 through parse_request: %s", why)
}

// The real entry: a local process connects to the control socket and sends
// one line before hello. Deckhand must answer with an error, not crash.
@(test)
json_guard_socket_survives_hostile_hello :: proc(t: ^testing.T) {
	for line, i in ([]string{hostile_deep_array(), hostile_hello_bad_utf8()}) {
		hostile_line = line
		ok, why := survives(proc() {
			dir := fmt.aprintf("%s/pd-jg-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
			os.set_env("DECKHAND_RUNTIME_DIR", dir)
			rdir, rok := core.sock_runtime_dir(context.temp_allocator)
			if !rok || !core.socket_start(rdir) do posix._exit(4)
			fd, cok := core.sock_connect(core.socket_path())
			if !cok do posix._exit(5)
			core.sock_write_all(fd, transmute([]u8)strings.concatenate({hostile_line, "\n"}, context.temp_allocator))
			buf: [dynamic]u8
			start := time.tick_now()
			for strings.index_byte(string(buf[:]), '\n') < 0 {
				if time.tick_since(start) > 5 * time.Second do posix._exit(6)
				if core.sock_wait_readable(fd, 20) {
					chunk: [4096]u8
					n := core.sock_read(fd, chunk[:])
					if n <= 0 do posix._exit(7)
					append(&buf, ..chunk[:n])
				}
			}
			reply := string(buf[:strings.index_byte(string(buf[:]), '\n')])
			if core.json_path(reply, "result.ok") != "false" do posix._exit(8)
		})
		testing.expectf(t, ok, "hostile hello %d through the control socket: %s", i, why)
	}
}

@(private = "file")
hostile_line: string

// ---- every entry point a test can reach: hostile input is refused like any bad JSON ----

@(private = "file")
Site :: struct {
	name:    string,
	refused: proc(text: string) -> bool, // true: handled as bad JSON
}

@(private = "file")
jg_tmp_file :: proc(name, text: string) -> string {
	dir := fmt.tprintf("%s/pd-jg-files-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), posix.getpid())
	os.make_directory_all(fmt.tprintf("%s/.deckhand", dir))
	path := fmt.tprintf("%s/%s", dir, name)
	_ = os.write_entire_file(path, transmute([]u8)text)
	return path
}

@(private = "file")
SITES := [?]Site {
	{"parse_request", proc(s: string) -> bool {_, err := core.parse_request(s, context.temp_allocator); return err != ""}},
	{"parse_command", proc(s: string) -> bool {_, err := core.parse_command(s, context.temp_allocator); return err != ""}},
	{"replica_apply (the window's state.full/state.delta)", proc(s: string) -> bool {r: core.State; return core.replica_apply(&r, s, context.temp_allocator) != ""}},
	{"window_msg_parse (the core's frames to the window)", proc(s: string) -> bool {_, err := core.window_msg_parse(s); return err != ""}},
	{"workspace_restore", proc(s: string) -> bool {return core.workspace_restore(s) != ""}},
	{"release_parse (update manifest)", proc(s: string) -> bool {_, err := core.release_parse(s, context.temp_allocator); return err != ""}},
	{"app_result_of (app tab reply)", proc(s: string) -> bool {_, ok := core.app_result_of(s); return !ok}},
	{"app_boxes_parse (app tab event)", proc(s: string) -> bool {_, ok := core.app_boxes_parse(s); return !ok}},
	{"app_input_event_check", proc(s: string) -> bool {return app_input_event_check(s) != ""}},
	{"json_members_raw", proc(s: string) -> bool {_, ok := core.json_members_raw(s); return !ok}},
	{"json_path (ctl, scenes)", proc(s: string) -> bool {return core.json_path(s, "id") == "<invalid json>"}},
	{"settings_digest (pi settings.json)", proc(s: string) -> bool {return core.settings_digest(jg_tmp_file("settings.json", s)) == ""}},
	{"pkg_version (package.json)", proc(s: string) -> bool {return core.pkg_version(jg_tmp_file("package.json", s)) == ""}},
	{"pkg_name (package.json)", proc(s: string) -> bool {return core.pkg_name(jg_tmp_file("package.json", s)) == ""}},
	{"header_cwd (pi session header)", proc(s: string) -> bool {return core.header_cwd(jg_tmp_file("s.jsonl", strings.concatenate({s, "\n"}, context.temp_allocator))) == ""}},
	{"session_facts_read (pi session header)", proc(s: string) -> bool {_, err := core.session_facts_read(jg_tmp_file("f.jsonl", strings.concatenate({s, "\n"}, context.temp_allocator))); return err != ""}},
	{"title_scan_file (pi session lines)", proc(s: string) -> bool {
		line := strings.concatenate({`{"type":"message","message":{"role":"user","content":`, s, "}}\n"}, context.temp_allocator)
		sc: core.Title_Scan
		core.title_scan_file(jg_tmp_file("t.jsonl", line), &sc, i64(len(line)))
		return sc.first_user == ""
	}},
	{"update_load (update.json)", proc(s: string) -> bool {
		core.home_root = strings.trim_suffix(jg_tmp_file("x", ""), "/x")
		_ = os.write_entire_file(fmt.tprintf("%s/%s", core.update_data_dir(), core.UPDATE_FILE), transmute([]u8)s)
		core.upd.checks_off = false
		core.update_load()
		return !core.upd.checks_off
	}},
	{"hints_load (claude-hints.json)", proc(s: string) -> bool {
		core.home_root = strings.trim_suffix(jg_tmp_file("x", ""), "/x")
		_ = os.write_entire_file(fmt.tprintf("%s/%s", core.update_data_dir(), core.CLAUDE_HINTS_FILE), transmute([]u8)s)
		core.claude_status_reset()
		tab := core.Tab{id = 1 << 40, kind = core.Claude_Tab{harness = .Claude}}
		tab.reload.version = "2.1.250" // older than CLAUDE_MIN_VERSION: the hint reads the file
		return core.claude_status_message(&tab) != ""
	}},
	{"manifest_load (pi integration extensions.json)", proc(s: string) -> bool {
		p := jg_tmp_file("extensions.json", s)
		core.pi_integration_override = strings.trim_suffix(p, "/extensions.json")
		core.pi_integration_forget()
		return len(core.pi_integration_optional()) == 0
	}},
	{"pi_package_find (pi settings.json, JSON5)", proc(s: string) -> bool {
		p := jg_tmp_file("settings.json", s)
		return !core.pi_package_find(strings.trim_suffix(p, "/settings.json"), "x").listed
	}},
	{"handover_parse (holder handover.json, after its MAC)", proc(s: string) -> bool {_, ok, _ := core.handover_parse(s); return !ok}},
	{"ledger_parse (shared ledger.json, after its MAC)", proc(s: string) -> bool {_, ok, _ := core.ledger_parse(s, context.temp_allocator); return !ok}},
	{"core.app_entries (.deckhand/apps.json)", proc(s: string) -> bool {
		p := jg_tmp_file(".deckhand/apps.json", s)
		return len(core.app_entries(strings.trim_suffix(p, "/.deckhand/apps.json"))) == 0
	}},
	{"web_push_vapid_decode (web_push_vapid.json)", proc(s: string) -> bool {_, _, ok := core.web_push_vapid_decode(s); return !ok}},
	{"web_push_subs_decode (web_push_subscriptions.json)", proc(s: string) -> bool {return len(core.web_push_subs_decode(s, context.temp_allocator)) == 0}},
	{"web_push_subscribe_parse (/api/push/subscribe)", proc(s: string) -> bool {_, _, _, ok := core.web_push_subscribe_parse(s); return !ok}},
	{"web_push_unsubscribe_parse (/api/push/unsubscribe)", proc(s: string) -> bool {_, ok := core.web_push_unsubscribe_parse(s); return !ok}},
}

@(private = "file")
site_now: int

@(test)
json_guard_every_reachable_site_refuses_hostile_json :: proc(t: ^testing.T) {
	inputs := [?]string {
		hostile_deep_array(),
		hostile_deep_object(),
		hostile_hello_bad_utf8(), // a string of invalid UTF-8 (the hello's shape: an object)
		strings.concatenate({`{"type":"x","a":"`, strings.repeat("\xc3", 64, context.temp_allocator), `"}`}, context.temp_allocator),
	}
	all := make([dynamic]string, context.temp_allocator)
	append(&all, ..inputs[:])
	json5 := hostile_json5(comments = 100_000)
	append(&all, ..json5[:])
	for site, i in SITES {
		for input, k in all {
			site_now, hostile_line = i, input
			ok, why := survives(proc() {
				if !SITES[site_now].refused(hostile_line) do posix._exit(3)
			})
			testing.expectf(t, ok, "%s, hostile input %d: %s", site.name, k, why == "exit 3" ? "accepted" : why)
		}
	}
}

// ---- the scan itself ----

@(test)
json_guard_check_refuses_what_the_parser_mishandles :: proc(t: ^testing.T) {
	R :: jg.Refusal
	cases := [?]struct {
		s:    string,
		spec: json.Specification,
		want: R,
	} {
		{`{"a":[1,{"b":"x"}]}`, .JSON, .None},
		{`{"a":"[[[[[[[[\"]]]"}`, .JSON, .None}, // brackets in strings do not count
		{"{\"a\":\"\xff\"}", .JSON, .Not_Utf8},
		{"{\"a\":\"x\ny\"}", .JSON, .Control_In_String}, // the tokenizer would end the string here
		{"{\"a\":\"x\ty\"}", .JSON, .Control_In_String},
		{`]]]]{"a":1}`, .JSON, .Unbalanced},
		// JSON5: comments and single quotes, scanned as the tokenizer scans them
		{"{a: 1 /* [[[[ */}", .JSON5, .None},
		{"{a: 1 // [[[[\n}", .JSON5, .None},
		{`{a: '[[[["'}`, .JSON5, .None},
		{`{a: '"', b: "'"}`, .JSON5, .None},
		// "**/" does not close: the tokenizer reads '*' then the byte after it as a pair
		{"/***/ [[[", .JSON5, .None},
		{"/* */ [[", .JSON5, .None},
	}
	for c in cases do testing.expectf(t, jg.check(c.s, 4, spec = c.spec) == c.want, "%q (%v): got %v, want %v", c.s, c.spec, jg.check(c.s, 4, spec = c.spec), c.want)
	// a quote inside a JSON5 comment cannot hide brackets after it
	testing.expect_value(t, jg.check("/* \" */ [[[[[", 4, spec = .JSON5), R.Too_Deep)
	testing.expect_value(t, jg.check("// \"\n[[[[[", 4, spec = .JSON5), R.Too_Deep)
	// JSON5 hex: "0x" then [0-9A-Za-z] parses; anything else after it is refused (the tokenizer swallows it unseen)
	for ok_s in ([]string{"{a: 0x1F, b: 0XaB, c: [0x0]}", "[0xg]", "{a: '0x\"'}", "// 0x\"\n[1]", "[10x]", "[-0x]", "{a0x: 1}", "[1e0x]", "0x"}) do testing.expectf(t, jg.check(ok_s, 4, spec = .JSON5) == .None, "%q: got %v", ok_s, jg.check(ok_s, 4, spec = .JSON5))
	for bad in ([]string{`[0x"]`, `[0x']`, "[0x]", "[0X}", "[0x/**/]", "[0x ]", "[0x,1]", "[0x\u00e9]"}) do testing.expectf(t, jg.check(bad, 4, spec = .JSON5) != .None, "%q passes", bad)
	testing.expect_value(t, jg.check(`["0x]"]`, 4, spec = .JSON), R.None) // strict JSON has no hex
	// JSON5 comments in a row (only whitespace between): the tokenizer recurses per comment
	run :: proc(n: int, sep: string) -> string {return strings.concatenate({"[", strings.repeat(sep, n, context.temp_allocator), "1]"}, context.temp_allocator)}
	testing.expect_value(t, jg.check(run(jg.MAX_COMMENT_RUN, "/**/ "), spec = .JSON5), R.None)
	testing.expect(t, jg.check(run(jg.MAX_COMMENT_RUN + 1, "/**/ "), spec = .JSON5) != .None, "a run of block comments")
	testing.expect(t, jg.check(run(jg.MAX_COMMENT_RUN + 1, "// x\n\t"), spec = .JSON5) != .None, "a run of line comments")
	testing.expect_value(t, jg.check(run(1000, "/**/ 1,"), spec = .JSON5), R.None) // a token between: no recursion
	// the default is strict JSON: JSON5 only when a caller asks
	testing.expect_value(t, jg.check("{a: 1 /* [[[[[ */}", 4), R.Too_Deep)
	_, derr := jg.parse_string("{a: 1}", allocator = context.temp_allocator)
	testing.expect(t, derr != nil, "the default refuses JSON5")
	_, derr = jg.parse_string("{a: 1}", .JSON5, allocator = context.temp_allocator)
	testing.expect_value(t, derr, json.Error.None)
	// in strict JSON a quote is only '"' (the tokenizer refuses ' and /)
	testing.expect_value(t, jg.check(`['  [[[[`, 4, spec = .JSON), R.Too_Deep)
	// depth: exactly the limit passes; the cap holds whatever is asked
	testing.expect_value(t, jg.check(strings.repeat("[", jg.MAX_DEPTH, context.temp_allocator)), R.None)
	testing.expect_value(t, jg.check(strings.repeat("[", jg.MAX_DEPTH + 1, context.temp_allocator)), R.Too_Deep)
	testing.expect_value(t, jg.check(strings.repeat("[", jg.DEPTH_CAP + 1, context.temp_allocator), 1 << 20), R.Too_Deep)
	// keys per object: unlimited for parse, limited for unmarshal
	many := strings.builder_make(context.temp_allocator)
	strings.write_byte(&many, '{')
	for i in 0 ..< jg.MAX_KEYS_UNMARSHAL + 1 do fmt.sbprintf(&many, `%s"k%d":1`, i > 0 ? "," : "", i)
	strings.write_byte(&many, '}')
	testing.expect_value(t, jg.check(strings.to_string(many)), R.None)
	testing.expect_value(t, jg.check(strings.to_string(many), max_keys = jg.MAX_KEYS_UNMARSHAL), R.Too_Many_Keys)
	S :: struct {k0: int}
	x: S
	testing.expect(t, jg.unmarshal_string(strings.to_string(many), &x) != nil, "unmarshal refuses an object of too many keys")
	// parse refuses with an error, like bad JSON; holderwire's API is unchanged
	v, err := jg.parse_string(strings.repeat("[", 100, context.temp_allocator), .JSON, true, context.temp_allocator)
	testing.expect(t, v == nil && err != nil, "refused as bad JSON")
	_, err = jg.parse_string(`{"a":[1,2]}`, .JSON, true, context.temp_allocator)
	testing.expect_value(t, err, json.Error.None)
	// fix_utf8 (titles): invalid bytes read as U+FFFD instead of refusing the line
	v, err = jg.parse_string(strings.concatenate({`{"a":"x`, HOSTILE_BAD_UTF8, `y"}`}, context.temp_allocator), .JSON, true, context.temp_allocator, fix_utf8 = true)
	testing.expect_value(t, err, json.Error.None)
	testing.expect_value(t, string(v.(json.Object)["a"].(json.String)), strings.concatenate({"x", strings.repeat("\uFFFD", len(HOSTILE_BAD_UTF8), context.temp_allocator), "y"}, context.temp_allocator))
}

// The limits are safe on the smallest stack a Deckhand thread gets (512 KiB:
// a secondary pthread's default; Odin threads take RLIMIT_STACK, normally 8
// MiB), in this unoptimised build, which uses more stack per level than the
// release build: parse plus marshal at MAX_DEPTH, parse at MAX_DEPTH_TRANSCRIPT.
@(test)
json_guard_limits_fit_a_small_thread_stack :: proc(t: ^testing.T) {
	ok, why := survives(proc() {
		attr: posix.pthread_attr_t
		posix.pthread_attr_init(&attr)
		posix.pthread_attr_setstacksize(&attr, 512 * 1024)
		th: posix.pthread_t
		posix.pthread_create(&th, &attr, proc "c" (_: rawptr) -> rawptr {
			context = runtime.default_context()
			deep :: proc(n: int) -> string {
				return strings.concatenate({strings.repeat(`{"a":[`, n / 2, context.temp_allocator), "1", strings.repeat("]}", n / 2, context.temp_allocator)}, context.temp_allocator)
			}
			v, err := jg.parse_string(deep(jg.MAX_DEPTH), .JSON, true, context.temp_allocator)
			if err != nil do posix._exit(3)
			if _, merr := json.marshal(v, {}, context.temp_allocator); merr != nil do posix._exit(4)
			_, err = jg.parse_string(deep(jg.MAX_DEPTH_TRANSCRIPT), .JSON, true, context.temp_allocator, max_depth = jg.MAX_DEPTH_TRANSCRIPT)
			if err != nil do posix._exit(5)
			return nil
		}, nil)
		posix.pthread_join(th, nil)
	})
	testing.expectf(t, ok, "parsing at the limits on a 512 KiB thread: %s", why)
}

// Every use of core:encoding/json's parser in Deckhand's own code (src/ and
// tools/, every package; not tests, not src/jsonguard) goes through jg, or
// sits right after a check that refuses the same inputs. A parser proc is any
// lowercase json.name but marshal and the value helpers: called or not (a
// proc value is a way around jg too). Comments and string contents do not
// count, for the calls or for the guards. A guard is `!check(ARG` with the
// call's own first argument, then a return, earlier in the same proc and at
// most 12 lines before (check: json_valid: strict RFC 8259, UTF-8, 64 deep;
// jg.shape_ok; holderwire's json_shape_ok, a jg.shape_ok). A call on a
// parser (&p) counts as guarded when its proc made that parser from guarded
// text. core:encoding/json imported under another name is refused outright.
// Each site is listed with its limit and spec, so one that moves or changes
// either is noticed too.
@(private = "file")
Parse_Site :: struct {file, proc_name, call, limit, spec: string}

@(private = "file")
JSON_SAFE := [?]string{"marshal", "marshal_to_builder", "marshal_to_writer", "destroy_value", "clone_value"}
@(private = "file")
JG_PARSERS := [?]string{"parse", "parse_string", "parse_bytes", "unmarshal", "unmarshal_string"}
@(private = "file")
JSON_GUARDS := [?]string{"json_valid", "jg.shape_ok", "json_shape_ok", "hw.json_shape_ok"}

// src with comments and the insides of string and rune literals blanked
// (newlines kept, so lines still line up).
@(private = "file")
code_only :: proc(src: string) -> string {
	b := make([]u8, len(src), context.temp_allocator)
	copy(b, src)
	blank :: proc(b: []u8, from, to: int) {for k in max(from, 0) ..< min(to, len(b)) do if b[k] != '\n' do b[k] = ' '}
	for i := 0; i < len(b); {
		c := b[i]
		next: u8 = i + 1 < len(b) ? b[i + 1] : 0
		switch {
		case c == '/' && next == '/':
			j := i
			for j < len(b) && b[j] != '\n' do j += 1
			blank(b, i, j)
			i = j
		case c == '/' && next == '*': // Odin's block comments nest
			depth, j := 0, i
			for j < len(b) {
				if j + 1 < len(b) && b[j] == '/' && b[j + 1] == '*' {depth += 1; j += 2}
				else if j + 1 < len(b) && b[j] == '*' && b[j + 1] == '/' {depth -= 1; j += 2; if depth == 0 do break}
				else do j += 1
			}
			blank(b, i, j)
			i = j
		case c == '"' || c == '\'':
			j := i + 1
			for j < len(b) && b[j] != c && b[j] != '\n' do j += b[j] == '\\' ? 2 : 1
			blank(b, i + 1, j)
			i = j + 1
		case c == '`':
			j := i + 1
			for j < len(b) && b[j] != '`' do j += 1
			blank(b, i + 1, j)
			i = j + 1
		case:
			i += 1
		}
	}
	return string(b)
}

@(private = "file")
ident_byte :: proc(c: u8) -> bool {return c == '_' || '0' <= c && c <= '9' || 'a' <= c && c <= 'z' || 'A' <= c && c <= 'Z'}

// The first argument of the call whose '(' is at s[open] (to the first comma
// or ')' at its own level), trimmed.
@(private = "file")
first_arg :: proc(s: string, open: int) -> string {
	depth := 0
	for k in open + 1 ..< len(s) {
		switch s[k] {
		case '(', '[', '{': depth += 1
		case ')', ']', '}':
			if depth == 0 do return strings.trim_space(s[open + 1:k])
			depth -= 1
		case ',': if depth == 0 do return strings.trim_space(s[open + 1:k])
		}
	}
	return strings.trim_space(s[open + 1:])
}

// The parse sites of one file; limit "UNGUARDED" (no guard), "ALIASED"
// (core:encoding/json imported under another name).
@(private = "file")
scan_source :: proc(file, text: string) -> []Parse_Site {
	got := make([dynamic]Parse_Site, context.temp_allocator)
	raw := strings.split_lines(text, context.temp_allocator)
	lines := strings.split_lines(code_only(text), context.temp_allocator)
	proc_name := "" // the top-level proc (the label)
	proc_start := 0 // the line of the innermost proc header (where guards stop)
	parser_guard := "" // the guard of a parser this proc made ("" = none)
	for code, i in lines {
		if colon := strings.index(code, " :: proc"); colon >= 0 {
			proc_start = i
			parser_guard = ""
			if len(code) > 0 && code[0] != ' ' && code[0] != '\t' do proc_name = strings.trim_space(code[:colon])
		}
		trimmed := strings.trim_space(code)
		if strings.has_prefix(trimmed, "import ") && strings.contains(raw[i], `"core:encoding/json"`) {
			name := strings.trim_space(strings.trim_prefix(strings.trim_space(raw[i][:strings.index(raw[i], `"`)]), "import"))
			if name != "" && name != "json" do append(&got, Parse_Site{file, proc_name, strings.concatenate({"import ", name}, context.temp_allocator), "ALIASED", ""})
			continue
		}
		for pkg in ([]string{"json.", "jg."}) {
			for at := 0; at < len(code); {
				k := strings.index(code[at:], pkg)
				if k < 0 do break
				k += at
				at = k + len(pkg)
				if k > 0 && (ident_byte(code[k - 1]) || code[k - 1] == '.') do continue
				e := at
				for e < len(code) && ident_byte(code[e]) do e += 1
				name := code[at:e]
				if name == "" || !('a' <= name[0] && name[0] <= 'z') do continue
				listed := false
				if pkg == "jg." {
					for n in JG_PARSERS do if n == name do listed = true
				} else {
					listed = true
					for n in JSON_SAFE do if n == name do listed = false
				}
				if !listed do continue
				call := strings.concatenate({pkg, name}, context.temp_allocator)
				rest := code[e:]
				open := e + (len(rest) - len(strings.trim_left_space(rest)))
				is_call := open < len(code) && code[open] == '('
				spec := ""
				if strings.contains(code, ".JSON5") || strings.contains(code, ".MJSON") || strings.contains(code, ".SJSON") do spec = "JSON5"
				limit := ""
				if pkg == "jg." {
					if strings.contains(code, "MAX_DEPTH_TRANSCRIPT") do limit = "transcript"
					else if strings.contains(code, "max_depth") do limit = "custom"
				} else if !is_call {
					limit = "UNGUARDED" // a proc value: a call through it is not seen
				} else {
					arg := first_arg(code, open)
					if strings.has_prefix(arg, "&") {
						limit = parser_guard != "" ? "parser" : "UNGUARDED"
					} else {
						if !strings.contains(code, ".JSON") do spec = "JSON5 (default)"
						limit = "UNGUARDED"
						guard: for j := i; j >= max(proc_start, i - 12); j -= 1 {
							for g in JSON_GUARDS {
								// holderwire's own (hw.json_shape_ok elsewhere), not another package's of that name
								if g == "json_shape_ok" && !strings.has_prefix(file, "src/holderwire/") do continue
								needle := strings.concatenate({"!", g, "(", arg}, context.temp_allocator)
								c := strings.index(lines[j], needle)
								if c < 0 do continue
								after := lines[j][c + len(needle):]
								if !strings.has_prefix(after, ")") && !strings.has_prefix(after, ",") do continue
								returns := strings.contains(lines[j][c:], "return")
								if !returns && strings.has_suffix(strings.trim_space(lines[j]), "{") {
									for m in j + 1 ..< min(j + 4, i) do if strings.contains(lines[m], "return") do returns = true
								}
								if !returns do continue
								limit = strings.trim_prefix(g, "hw.")
								break guard
							}
						}
						if name == "make_parser" || name == "make_parser_from_string" || name == "make_parser_from_bytes" {
							parser_guard = limit != "UNGUARDED" ? limit : ""
						}
					}
				}
				append(&got, Parse_Site{file, proc_name, call, limit, spec})
				break // one site per line
			}
		}
	}
	return got[:]
}

// Every .odin file under dir (not tests), as paths relative to the repo.
@(private = "file")
odin_sources :: proc(dir, rel: string, out: ^[dynamic][2]string) {
	entries, err := os.read_all_directory_by_path(dir, context.temp_allocator)
	if err != nil do return
	for e in entries {
		if strings.has_prefix(e.name, ".") || e.name == "node_modules" do continue
		r := strings.concatenate({rel, "/", e.name}, context.temp_allocator)
		if e.type == .Directory {
			if r != "src/jsonguard" do odin_sources(e.fullpath, r, out)
			continue
		}
		if !strings.has_suffix(e.name, ".odin") || strings.has_suffix(e.name, "_test.odin") do continue
		data, rerr := os.read_entire_file(e.fullpath, context.temp_allocator)
		if rerr == nil do append(out, [2]string{r, string(data)})
	}
}

// The scan catches the ways around it.
@(test)
json_guard_scan_sees_through_disguises :: proc(t: ^testing.T) {
	limit_of :: proc(src: string) -> string {
		got := scan_source("x.odin", src)
		if len(got) != 1 do return fmt.tprintf("%d sites", len(got))
		return got[0].limit
	}
	testing.expect_value(t, limit_of("import j \"core:encoding/json\"\n"), "ALIASED")
	testing.expect_value(t, limit_of("f :: proc() {\n\tp := json.parse_string\n}\n"), "UNGUARDED") // a proc value
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\tu := \"http://x\"; v, _ := json.parse(s)\n}\n"), "UNGUARDED") // after a // in a string
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\t// if !json_valid(s) do return\n\tv, _ := json.parse(s)\n}\n"), "UNGUARDED") // a guard in a comment
	testing.expect_value(t, limit_of("f :: proc(s, o: string) {\n\tif !json_valid(o) do return\n\tv, _ := json.parse(s)\n}\n"), "UNGUARDED") // another variable
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\tok := json_valid(s)\n\tv, _ := json.parse(s)\n}\n"), "UNGUARDED") // checked, not acted on
	testing.expect_value(t, limit_of("g :: proc(s: string) {\n\tif !json_valid(s) do return\n}\nf :: proc(s: string) {\n\tv, _ := json.parse(s)\n}\n"), "UNGUARDED") // another proc's guard
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\tif !json_valid(s) do return\n\tv, _ := json.parse(s, .JSON)\n}\n"), "json_valid")
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\tif !json_valid(s) {\n\t\tlog()\n\t\treturn\n\t}\n\tv, _ := json.parse(s, .JSON)\n}\n"), "json_valid")
	for name in ([]string{"is_valid", "parse_value", "validate_value", "unquote_string", "make_tokenizer", "get_token", "unmarshal_any"}) {
		testing.expectf(t, limit_of(fmt.tprintf("f :: proc(s: string) {{\n\tx := json.%s(s)\n}}\n", name)) == "UNGUARDED", "json.%s", name)
	}
	// json_shape_ok is holderwire's (a jg.shape_ok); a json_shape_ok of another package is not it
	testing.expect_value(t, limit_of("f :: proc(s: string) {\n\tif !json_shape_ok(s) do return\n\tv, _ := json.parse(s, .JSON)\n}\n"), "UNGUARDED")
	testing.expect_value(t, len(scan_source("src/holderwire/x.odin", "f :: proc(s: string) {\n\tif !json_shape_ok(s) do return\n\tv, _ := json.parse(s, .JSON)\n}\n")), 1)
	testing.expect_value(t, scan_source("src/holderwire/x.odin", "f :: proc(s: string) {\n\tif !json_shape_ok(s) do return\n\tv, _ := json.parse(s, .JSON)\n}\n")[0].limit, "json_shape_ok")
	testing.expect_value(t, limit_of("f :: proc(p: ^json.Parser) {\n\tv, _ := json.parse_value(p)\n}\n"), "UNGUARDED")
	testing.expect_value(t, limit_of("f :: proc() {\n\tb, _ := json.marshal(x)\n\to: json.Object\n}\n"), "0 sites")
	testing.expect_value(t, limit_of("f :: proc() {\n\ts := \"json.parse(x)\"\n}\n"), "0 sites")
}

@(test)
json_guard_every_parse_site_is_guarded :: proc(t: ^testing.T) {
	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src")
	files := make([dynamic][2]string, context.temp_allocator)
	odin_sources(strings.concatenate({root, "/src"}, context.temp_allocator), "src", &files)
	odin_sources(strings.concatenate({root, "/tools"}, context.temp_allocator), "tools", &files)
	testing.expectf(t, len(files) > 100, "found %d .odin files under src/ and tools/", len(files))
	// file, top-level proc, call, limit ("" = jg's default, jg.MAX_DEPTH), spec ("" = strict JSON)
	WANT := [?]Parse_Site {
		{"src/core/agent.odin", "json_field", "jg.parse_string", "transcript", ""}, // pi session lines
		{"src/app_tab.odin", "app_input_event_check", "jg.parse_string", "", ""},
		{"src/app_tab.odin", "app_mint_tick", "jg.parse_string", "", ""}, // a separate core's app token (App_Socket's answer)
		{"src/core/app_tab_core.odin", "app_entries", "jg.parse", "", ""},
		{"src/core/app_wire.odin", "json_string_of", "jg.parse_string", "", ""},
		{"src/core/app_wire.odin", "app_event_in", "json.make_parser", "json_valid", ""},
		{"src/core/app_wire.odin", "app_event_in", "json.parse_value", "parser", ""},
		{"src/core/app_wire.odin", "app_boxes_parse", "jg.parse_string", "", ""},
		{"src/browser.odin", "rlz_off", "jg.parse", "", ""},
		{"src/browser_act.odin", "act_step", "jg.parse_string", "", ""},
		{"src/browser_act.odin", "act_step", "jg.parse_string", "", ""},
		{"src/browser_act.odin", "act_result", "jg.parse_string", "", ""},
		{"src/browser_act.odin", "act_result", "jg.parse_string", "", ""},
		{"src/browser_act.odin", "act_result", "jg.parse_string", "", ""},
		{"src/browser_agent.odin", "browser_agent_devtools", "jg.parse", "", ""},
		{"src/browser_agent.odin", "browser_agent_devtools", "jg.parse", "", ""},
		{"src/browser_agent.odin", "op_step", "jg.parse_string", "", ""},
		{"src/browser_agent.odin", "op_step", "jg.parse_string", "", ""},
		{"src/browser_annotate.odin", "on_cef_devtools", "jg.parse", "", ""},
		{"src/browser_annotate.odin", "on_cef_devtools", "jg.parse", "", ""},
		{"src/browser_annotate.odin", "on_cef_devtools", "jg.parse_string", "", ""}, // a page's binding payload
		{"src/core/claude_disk.odin", "found_read", "jg.parse", "", ""}, // Claude transcripts (seen 16 deep)
		{"src/core/claude_disk.odin", "transcript_cwd", "jg.parse", "", ""},
		{"src/core/memory_parsers.odin", "memory_parse_jsonl_object", "jg.parse", "", ""}, // Claude/pi/Codex transcripts (CLAUDE_DISK_CHUNK cap + json_depth_ok first)
		{"src/core/codex_disk.odin", "codex_first_line", "jg.parse", "", ""}, // a Codex rollout's first line (64 KB cap, json_depth_ok first)
		{"src/core/codex_disk.odin", "codex_index_refresh", "jg.parse", "", ""}, // a Codex home's session_index.jsonl (16 KB a line, json_depth_ok first)
		{"src/core/usage_codex.odin", "usage_reply_id", "jg.parse_string", "", ""}, // a Codex app-server line (256 KB cap for the whole run)
		{"src/core/usage_codex.odin", "usage_codex_parse", "jg.parse_string", "", ""}, // its initialize reply
		{"src/core/usage_codex.odin", "usage_codex_parse", "jg.parse_string", "", ""}, // its account/rateLimits/read reply
		{"src/core/usage_claude.odin", "usage_settings_parse", "jg.parse_string", "", ""}, // a Claude settings file (a regular file of at most 1 MB) or a --settings flag's inline JSON (at most 1024 bytes: claude_args_check)
		{"src/core/usage_claude.odin", "usage_claude_response_id", "jg.parse_string", "", ""}, // a headless claude's stdout line (256 KB cap for the whole run)
		{"src/core/usage_claude.odin", "usage_claude_parse", "jg.parse_string", "", ""}, // its initialize and get_usage answers (one line each, of that run)
		{"src/core/usage_pi.odin", "pi_parse_file", "jg.parse", "transcript", ""}, // pi session .jsonl lines (capped at USAGE_PI_FILE_MAX)
		{"src/core/claude_reload.odin", "restart_keys_digest", "jg.parse", "", ""},
		{"src/core/claude_lists.odin", "read_plugins", "jg.parse", "", ""}, // a Claude settings.json's enabledPlugins (at most 4 MB, on a worker) // a Claude settings file's enabledPlugins (at most 4 MB; only once its stamp changed)
		{"src/core/ctl.odin", "ctl_main", "jg.parse_string", "", ""},
		{"src/core/ctl.odin", "json_path", "jg.parse_string", "", ""},
		{"src/core/files_ops.odin", "files_copy_result", "jg.parse_string", "", ""}, // fs_copy's finished data (the core's)
		{"src/core/files_ops.odin", "files_trash_result", "jg.parse_string", "", ""}, // delete_path's data (the core's)
		{"src/core/machine_install.odin", "core_tarball_release_size", "jg.parse_string", "", ""}, // the network (bounded: UPDATE_JSON_MAX)
		{"src/core/machines.odin", "hub_msg_type", "jg.parse_string", "", ""},
		{"src/core/machine_route.odin", "machine_term_frame", "jg.unmarshal", "", ""}, // a relayed RESIZE (≤ 512 bytes)
		{"src/core/machine_route.odin", "machine_term_json", "jg.parse_string", "", ""}, // term.attached, term.scroll from another machine
		{"src/core/machine_route.odin", "route_result", "jg.parse_string", "", ""}, // a forwarded claude_prompt result's data (inside a message already parsed whole), for its held id
		{"src/core/harness_manifest.odin", "pi_settings_sources", "jg.parse", "", "JSON5"}, // pi's settings.json: a person edits it
		{"src/core/jobs.odin", "job_load", "jg.parse", "", ""},
		{"src/core/jobs.odin", "job_load", "jg.parse", "", ""},
		{"src/core/jobs.odin", "ledger_ready", "jg.parse", "", ""},
		{"src/core/jobs_handoff.odin", "job_handoff_thread", "jg.parse", "", ""}, // a handoff's items (at most HANDOFF_JSON_MAX)
		{"src/core/jobs_run.odin", "run_event", "jg.parse_string", "transcript", ""}, // pi's JSON events
		{"src/core/json_read.odin", "json_members_raw", "json.make_parser", "jg.shape_ok", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.advance_token", "parser", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.expect_token", "parser", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.parse_object_key", "parser", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.expect_token", "parser", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.parse_value", "parser", ""},
		{"src/core/json_read.odin", "json_members_raw", "json.advance_token", "parser", ""},
		{"src/core/json_read.odin", "parse_command_as", "jg.parse_string", "", ""}, // parse_command and the window's parse_command_ui
		{"src/core/json_read.odin", "parse_request", "jg.parse_string", "", ""},
		{"src/core/state_read.odin", "replica_apply", "jg.parse_string", "", ""}, // the window's state stream (state.full, state.delta)
		{"src/core/window_link.odin", "window_msg_parse", "jg.parse_string", "", ""}, // the window reads the core's frames
		{"src/core/window_link.odin", "link_message", "jg.parse_string", "", ""}, // the core reads the window's frames
		{"src/core/window_link.odin", "window_request_parse", "jg.parse_string", "", ""}, // the window reads the core's window.request
		{"src/core/window_link.odin", "replica_facts_read", "jg.parse_string", "", ""}, // a separate core's window reads the facts it sent
		{"src/core/window_link.odin", "window_command_decode_for_test", "jg.parse_string", "", ""}, // tests
		{"src/core/window_link.odin", "json_diff_path", "jg.parse_string", "", ""}, // test mode: the core's own section texts
		{"src/core/window_link.odin", "json_diff_path", "jg.parse_string", "", ""}, // test mode: the core's own section texts
		{"src/core/tabhost_route.odin", "tab_host_call_parse", "jg.parse_string", "", ""}, // the window reads the core's tab_host.call
		{"src/term_view_stream.odin", "term_view_json", "jg.parse_string", "", ""}, // the window reads the core's term.* messages
		{"src/term_view_stream.odin", "view_resize", "jg.unmarshal", "", ""}, // a terminal stream's RESIZE
		{"src/core/persist.odin", "workspace_restore", "jg.parse_string", "", ""},
		{"src/core/pi_integration.odin", "manifest_load", "jg.unmarshal", "", ""},
		{"src/core/pi_provider_ext.odin", "pi_provider_static_ext", "jg.unmarshal", "", ""}, // bundled extensions.json providers
		{"src/core/pi_provider_ext.odin", "pi_prov_read_pkg_filters", "jg.parse_string", "", ""}, // user pi settings.json package filter keys
		{"src/core/reload.odin", "settings_digest", "jg.parse", "", ""},
		{"src/core/reload.odin", "pkg_version", "jg.parse", "", ""},
		{"src/core/agy_detect.odin", "agy_json", "jg.parse", "", ""}, // accounts.json's agyPath, agy-seen.json (size-checked first)
		{"src/core/agy_accounts.odin", "lock_read", "jg.parse", "", ""}, // accounts.json.lock's {"pid":N} (4 KB at most, checked first)
		{"src/core/agy_accounts.odin", "file_read", "jg.parse", "", ""}, // accounts.json (AGY_FILE_MAX, 256 KB, checked first)
		{"src/core/agy_accounts.odin", "models_of", "jg.parse", "", ""}, // agy-models.json (64 KB at most, checked first)
		{"src/core/agy_install.odin", "agy_manifest_parse", "jg.parse_string", "custom", ""}, // Google's agy manifest: 16 KiB at most (curl's cap, then checked), depth 4
		{"src/core/reload.odin", "pkg_name", "jg.parse", "", ""},
		{"src/core/reload.odin", "add_settings_paths", "jg.parse", "", ""},
		{"src/core/reload.odin", "add_local", "jg.parse", "", ""},
		{"src/core/session_info.odin", "session_facts_read", "jg.parse_string", "", ""},
		{"src/core/sessions.odin", "header_cwd", "jg.parse", "", ""},
		{"src/core/pi_handoff.odin", "handoff_header_fd", "jg.parse", "", ""}, // a transcript sent or taken: its first line, at most PI_HANDOFF_HEADER_MAX
		{"src/core/settings_files.odin", "settings_packages", "jg.parse", "", "JSON5"}, // pi's settings.json: a person edits it
		{"src/core/pi_models.odin", "pi_settings_models", "jg.parse", "", "JSON5"}, // pi's settings.json: defaultProvider, defaultModel, enabledModels only (4 MB cap checked first)
		{"src/core/snapshot.odin", "snapshot_unpack", "json.parse", "json_shape_ok", ""},
		{"src/core/snapshot.odin", "snapshot_unpack", "json.unmarshal", "json_shape_ok", ""},
		{"src/core/socket.odin", "app_conn_line", "json.parse_string", "json_valid", ""},
		{"src/core/titles.odin", "title_line", "jg.parse", "transcript", ""},
		{"src/core/claude_panels.odin", "extract_jsonl_entry", "jg.parse_string", "", ""}, // subagent transcript JSONL excerpt (bounded 256 KiB tail)
		{"src/core/web_http.odin", "web_pair_body", "jg.parse_string", "", ""}, // a browser's /api/pair body (at most WEB_BODY_MAX)
		{"src/core/web_http.odin", "web_hello_key", "jg.parse_string", "", ""}, // a browser's first WebSocket message (at most WEB_HELLO_MAX)
		{"src/core/web_http.odin", "web_ping_reply", "jg.parse_string", "", ""}, // a browser's channel 0 heartbeat ping (at most WEB_PING_MAX)
		{"src/core/web_push.odin", "web_push_subscribe_parse", "jg.parse_string", "", ""}, // /api/push/subscribe body (at most WEB_BODY_MAX)
		{"src/core/web_push.odin", "web_push_unsubscribe_parse", "jg.parse_string", "", ""}, // /api/push/unsubscribe body (at most WEB_BODY_MAX)
		{"src/core/update_core.odin", "release_parse", "jg.parse_string", "", ""}, // the network
		{"src/core/json_store.odin", "json_store_decode", "jg.unmarshal_string", "", ""}, // Deckhand's own files (machines.json, web-devices.json, web_push_*.json, update.json, claude-hints.json), size-capped
		{"src/core/holder_adopt.odin", "handover_parse", "jg.parse_string", "custom", ""}, // MAC'd, then json_shape_ok's item count
		{"src/core/holder_adopt.odin", "handover_parse", "jg.unmarshal_string", "custom", ""},
		{"src/core/ledger.odin", "ledger_parse", "jg.parse_string", "custom", ""}, // MAC'd, then json_shape_ok's item count
		{"src/core/mod_host.odin", "mod_state_load", "jg.parse_string", "", ""}, // <data_dir>/mod-state.json (0600, MOD_STATE_MAX)
		{"src/core/doc_service.odin", "doc_ops_parse", "jg.unmarshal_string", "", ""}, // doc_edit's ops: objects the command parser already read (a socket line, socket_line_max)
		{"src/core/doc_wire.odin", "doc_patch_parse", "jg.unmarshal_string", "", ""}, // the window reads a doc.patch frame (the link's frame cap, MAX_PAYLOAD)
		{"src/core/doc_wire.odin", "doc_open_reply_parse", "jg.unmarshal_string", "", ""}, // the window reads doc_open's data (a result frame of its core's)
		{"src/core/doc_journal.odin", "doc_journal_read", "jg.unmarshal_string", "", ""}, // a recovery journal's header line (<data_dir>/recovery, 0600, size checked first)
		{"src/core/doc_journal.odin", "doc_journal_read", "jg.parse_string", "", ""}, // a recovery journal's records (CRC-checked first)
		{"src/core/workspace_id.odin", "ws_reg_load", "jg.unmarshal", "", ""}, // <data_dir>/workspace-ids.json, the core's own
		{"src/core/dry_dock.odin", "dry_docks_load", "jg.unmarshal_string", "", ""}, // <data_dir>/dry_docks.json (0600, regular file, DRY_DOCKS_MAX_BYTES checked first)
		{"src/core/dry_dock.odin", "dry_dock_resources_parse", "jg.unmarshal_string", "", ""}, // a command's resources: objects the command parser already read (a socket line, socket_line_max)
		{"src/core/tool_catalog.odin", "catalog_load", "jg.unmarshal_string", "", ""}, // <data_dir>/tool-catalog.json (json_store_load size-capped)
		{"src/core/tool_catalog.odin", "instruction_evidence_load", "jg.unmarshal_string", "", ""}, // <data_dir>/instruction-plans/evidence.json (json_store_load size-capped)
		{"src/core/setup_templates.odin", "templates_load", "jg.unmarshal_string", "", ""}, // <data_dir>/setup-templates.json (json_store_load size-capped)
		{"src/core/mod_exec.odin", "mod_exec_env", "jg.parse_string", "", ""}, // mod_exec's env: an object the command parser already read (a socket line, socket_line_max)
		{"src/core/harness_overlay.odin", "overlay_store_load_locked", "jg.parse_string", "", ""}, // <data_dir>/harness-overlays.json (0600, HARNESS_OVERLAYS_MAX_BYTES)
		{"src/core/atlas_runner.odin", "review_budget_load", "jg.parse_string", "", ""}, // <data_dir>/metrics/review-budget.json (0600, REVIEW_BUDGET_FILE_MAX)
		{"src/core/atlas_case_sources.odin", "atlas_skill_uses_in_note", "jg.parse_string", "", ""}, // a Skill-tool call's argument object from an indexed transcript window (MEMORY_CHUNK_MAX_BYTES-bounded note)
		{"src/core/atlas_runner.odin", "atlas_classify_ndjson_error", "jg.parse_string", "", ""}, // structured NDJSON error events from runner stdout (REVIEW_RUN_STDOUT_CAP / INVESTIGATE_STDOUT_CAP)
		{"src/core/skills.odin", "skills_stats_load_locked", "jg.parse_string", "", ""}, // local metrics/skill-stats.json (0600, size-capped)
		{"src/core/skill_assets.odin", "skills_asset_manifests_load_locked", "jg.parse_string", "", ""}, // local <data_dir>/skill-asset-manifests.json (0600, size-capped)
		{"src/core/customization.odin", "adoption_parse_manifest", "jg.parse_string", "", ""}, // local adoption-backups/<id>/manifest.json (0600, size-capped)
		{"src/core/customization.odin", "instruction_read_overrides_map", "jg.parse_string", "", ""}, // local instructions/overrides.json (0600, size-capped)
		{"src/core/json_store.odin", "learning_store_read", "jg.parse_string", "", ""}, // local metrics (0600, O_NOFOLLOW, REJECTION_STORE_MAX_BYTES, PENDING_PROPOSALS_MAX_BYTES, ATLAS_CASES_MAX_BYTES)
		{"src/core/atlas_problems.odin", "atlas_problem_state_load_path", "jg.parse_string", "", ""}, // local metrics/problem-state.json (0600, O_NOFOLLOW, ATLAS_PROBLEM_STATE_MAX_BYTES)
		{"src/core/loop_candidates.odin", "loop_state_top5", "jg.parse_string", "", ""}, // local metrics/loop-candidates.json (0600, O_NOFOLLOW, LOOP_STATE_MAX_BYTES)
		{"src/core/loop_phone_merge.odin", "loop_gh_parse_pr_json", "jg.parse_string", "", ""}, // GitHub PR JSON (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_parse_pr_json", "jg.parse_string", "", ""}, // GitHub PR files JSON (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_parse_pr_json", "jg.parse_string", "", ""}, // GitHub PR reviews JSON (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_parse_pr_json", "jg.parse_string", "", ""}, // GitHub check-runs JSON (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_parse_pr_json", "jg.parse_string", "", ""}, // GitHub commit-status JSON (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_probe_pr", "jg.parse_string", "", ""}, // GitHub PR metadata pre-check (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_phone_merge.odin", "loop_gh_merge_pr", "jg.parse_string", "", ""}, // GitHub PR post-merge readback (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/loop_rpc.odin", "loop_gh_parse_open_pr_list", "jg.parse_string", "", ""}, // GitHub PR discovery on worker exit 0 (run_group LOOP_GH_OUTPUT_MAX cap)
		{"src/core/atlas_investigate.odin", "investigate_keep_ndjson_line", "jg.parse_string", "", ""}, // streaming investigator NDJSON filter (REVIEW_RUN_STDOUT_CAP)
		{"src/core/atlas_investigate.odin", "investigate_parse_pi_events", "jg.parse_string", "", ""}, // investigator pi --mode json NDJSON lines (REVIEW_RUN_STDOUT_CAP)
		{"src/core/atlas_investigate.odin", "investigate_parse_and_validate", "jg.unmarshal_string", "", ""}, // investigator finding JSON (INVESTIGATE_FINDING_MAX_BYTES)
		{"src/core/atlas_wire.odin", "atlas_wire_decode", "jg.unmarshal_string", "", ""}, // Atlas result payloads, written by the core itself
		{"src/core/runtime_policies.odin", "runtime_policies_load_locked", "jg.parse_string", "", ""}, // local <data_dir>/runtime-policies.json (0600, RUNTIME_POLICIES_MAX_BYTES)
		{"src/core/runtime_policies.odin", "runtime_policy_parse_snapshot_json", "jg.parse_string", "", ""}, // per-policy ledger backup snapshot (0600, LEDGER_BACKUP_MAX)
		{"src/core/socket.odin", "tokens_load", "jg.parse_string", "custom", ""}, // MAC'd, then json_shape_ok's item count
		{"src/holderwire/schema.odin", "schema_problems", "jg.parse_string", "", ""},
		{"src/holderwire/schema.odin", "schema_problems", "jg.parse_string", "", ""},
		{"src/holderwire/wire.odin", "decode", "json.parse", "json_shape_ok", ""},
		{"src/holderwire/wire.odin", "decode", "json.unmarshal", "json_shape_ok", ""},
		{"src/uiir/codec.odin", "canonical_json", "jg.parse_string", "", ""}, // action args (one Str, MAX_TEXT)
		{"src/uiir/codec.odin", "parse_message", "jg.parse_string", "", ""}, // ui.full / ui.patch (corewire MAX_PAYLOAD; patches 256 KiB)
		{"src/lua_sandbox/sandbox.odin", "deck_call_cb", "jg.parse_string", "", ""},
		{"src/lua_sandbox/mod_vm.odin", "deck_ui_prompt_call", "jg.parse_string", "", ""},
		{"src/lua_sandbox/mod_vm.odin", "mod_vm_dispatch", "jg.parse_string", "", ""},
		{"tools/deckhand-mod-host/main.odin", "parse_json_obj", "jg.parse_string", "", ""},
		{"src/lua_sandbox/ui_vm.odin", "ui_push_json", "jg.parse_string", "", ""}, // deck.view selector JSON (the core's own projections) into the UI VM
		{"src/uilua/package_load.odin", "package_from_json", "jg.parse_string", "", ""}, // the UI package over the config fd (UI_HOST_PACKAGE_MAX)
		{"src/uilua/reload.odin", "host_terminal_tab", "jg.parse_string", "", ""}, // the tabs projection (the core's own)
		{"src/uilua/host.odin", "host_state_load", "jg.parse_string", "", ""}, // saved ui.state (Deckhand's own file)
		{"src/uilua/host.odin", "host_query_fn", "jg.parse_string", "", ""}, // deck.ui.choose's {component, provider} (the UI VM's own JSON)
		{"src/uilua/inspect.odin", "host_winners_load", "jg.parse_string", "", ""}, // the pins (<data_dir>/ui/winners.json, UI_HOST_FILE_MAX)
		{"src/core/ui_supervisor.odin", "ui_supervisor_effect", "jg.parse_string", "", ""}, // the host's event batch (UI_HOST_LINE_MAX)
		{"src/core/ui_supervisor.odin", "ui_host_winners_json", "jg.parse_string", "", ""}, // the pins file (UI_HOST_FILE_MAX) for the host's config
		{"src/uilua/host.odin", "merge_args", "jg.parse_string", "", ""}, // a ui.event's args (in a headless line, UI_HOST_LINE_MAX)
		{"src/uilua/host.odin", "merge_args", "jg.parse_string", "", ""}, // the action's preset args (one Str, MAX_TEXT)
		{"src/uilua/host.odin", "host_set_view", "jg.parse_string", "", ""}, // a window/web_result view already canonicalised by uiir.canonical_json (the host's own selector)
		{"src/uilua/host.odin", "host_event", "jg.parse_string", "", ""}, // the job sheet's bundled save preset (one Str, MAX_TEXT)
		{"src/ui_host_bridge.odin", "ui_bridge_command", "jg.parse_string", "", ""}, // a bundled action's preset args (one Str, MAX_TEXT)
		{"src/ui_host_bridge.odin", "ui_bridge_drop_files", "jg.parse_string", "", ""}, // bundled drop target's preset args (one Str, MAX_TEXT), never a Finder payload
		{"src/ui_host_bridge.odin", "ui_bridge_effects", "jg.parse_string", "", ""}, // a ui.event's effect args (the UI VM's own JSON)
		{"src/uilua/headless.odin", "headless_handle", "jg.parse_string", "", ""}, // the core's view.* and relayed ui.* lines (UI_HOST_LINE_MAX)
		{"tools/deckhand-ui-host/main.odin", "main", "jg.parse_string", "", ""}, // the config fd (CONFIG_MAX_BYTES)
		{"tools/deckhand-cli/json_util.odin", "parse_obj", "jg.parse_string", "", ""}, // Claude Code's hook input (the read-only guard), Deckhand's replies
		{"tools/deckhand-cli/args.odin", "parse_cli", "jg.parse_string", "", ""}, // app input's EVENTS_JSON
		{"tools/deckhand-cli/api.odin", "parse_kv_value", "jg.parse_string", "", ""}, // deckhand api call key=value JSON values
	}
	got := make([dynamic]Parse_Site, context.temp_allocator)
	for f in files do append(&got, ..scan_source(f[0], f[1]))
	for g in got {
		if g.limit == "ALIASED" do testing.expectf(t, false, "%s: %s: import core:encoding/json as json (or use jg), so the scan can see its calls", g.file, g.call)
		else do testing.expectf(t, g.limit != "UNGUARDED", "%s %s: %s with no guard before it: use jg (src/jsonguard)", g.file, g.proc_name, g.call)
	}
	used := make([]bool, len(got), context.temp_allocator)
	for w in WANT {
		found := false
		for g, i in got do if !used[i] && g == w {used[i], found = true, true; break}
		testing.expectf(t, found, "expected site gone or changed: %v", w)
	}
	for g, i in got do testing.expectf(t, used[i], "new JSON parse site, not in the list: %v (add it, with its limit)", g)
}
