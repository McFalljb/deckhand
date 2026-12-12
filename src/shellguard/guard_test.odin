package shellguard

import "core:encoding/json"
import "core:slice"
import "core:strings"
import "core:testing"

@(private = "file")
GUARD_CASES :: #load("testdata/guards.json", string)

@(private = "file")
LEGACY_SLEEP_CASES :: #load("../../integrations/pi/test/fixtures/no-foreground-sleep.json", string)

@(private = "file")
load_cases :: proc(t: ^testing.T, text: string) -> json.Object {
	v, err := json.parse_string(text, .JSON, allocator = context.temp_allocator)
	testing.expectf(t, err == nil, "fixture: %v", err)
	return v.(json.Object)
}

@(private = "file")
class_named :: proc(name: string) -> (Tool_Class, bool) {
	for n, c in TOOL_CLASS_NAMES do if n == name do return c, true
	return {}, false
}

@(private = "file")
call_from_json :: proc(t: ^testing.T, v: json.Value) -> Call_View {
	o := v.(json.Object)
	call: Call_View
	ok: bool
	call.tool, ok = class_named(o["tool"].(json.String))
	testing.expectf(t, ok, "fixture: unknown tool %v", o["tool"])
	if c, has := o["command"]; has do call.command = c.(json.String)
	if ps, has := o["paths"]; has {
		paths := make([dynamic]string, context.temp_allocator)
		for p in ps.(json.Array) do append(&paths, p.(json.String))
		call.paths = paths[:]
	}
	if n, has := o["arg_bytes"]; has do call.arg_bytes = int(n.(json.Float))
	return call
}

@(private = "file")
same_guard :: proc(a, b: Guard_Match) -> bool {
	if a.tools != b.tools || a.arg_bytes_min != b.arg_bytes_min || !slice.equal(a.path_globs, b.path_globs) do return false
	sa, ha := a.shell.?
	sb, hb := b.shell.?
	if ha != hb do return false
	if !ha do return true
	return(
		slice.equal(sa.commands, sb.commands) &&
		slice.equal(sa.subcommand, sb.subcommand) &&
		slice.equal(sa.args_any, sb.args_any) &&
		slice.equal(sa.args_none, sb.args_none) &&
		sa.duration_min_s == sb.duration_min_s &&
		sa.foreground_only == sb.foreground_only \
	)
}

// The four vetted rules as guard records: each record's match object parses to the built-in spec,
// and its commands give the same answer through match_command_guard, the built-in spec and the
// parsed one. match_command_guard_table (shellguard_test.odin) runs its whole table both ways too.
@(test)
guard_builtin_specs :: proc(t: ^testing.T) {
	fx := load_cases(t, GUARD_CASES)
	seen := 0
	for item in fx["builtin"].(json.Array) {
		b := item.(json.Object)
		rule := b["rule"].(json.String)
		want, ok := builtin_guard(rule)
		testing.expectf(t, ok, "%s is not a built-in", rule)
		parsed, err := parse_guard_match(b["match"], context.temp_allocator)
		testing.expectf(t, err == "", "%s: %s", rule, err)
		testing.expectf(t, same_guard(parsed, want), "%s: the record's match is not the built-in spec", rule)
		for key in ([]string{"yes", "no"}) {
			want_hit := key == "yes"
			for c in b[key].(json.Array) {
				cmd := c.(json.String)
				call := Call_View{tool = .Shell, command = cmd}
				testing.expectf(t, match_command_guard(rule, cmd) == want_hit, "%s on %q: want %v", rule, cmd, want_hit)
				testing.expectf(t, match_guard(want, call) == want_hit, "built-in %s on %q: want %v", rule, cmd, want_hit)
				testing.expectf(t, match_guard(parsed, call) == want_hit, "parsed %s on %q: want %v", rule, cmd, want_hit)
			}
		}
		seen += 1
	}
	testing.expect_value(t, seen, 4)
	_, unknown := builtin_guard("prefer_cat_over_less")
	testing.expect(t, !unknown, "an unknown rule has no spec")

	// the shared no_foreground_sleep fixture, through the spec path
	sleep, _ := builtin_guard(RULE_NO_FOREGROUND_SLEEP)
	legacy := load_cases(t, LEGACY_SLEEP_CASES)
	for key in ([]string{"match", "no_match"}) {
		for c in legacy[key].(json.Array) {
			cmd := c.(json.String)
			testing.expectf(t, match_guard(sleep, {tool = .Shell, command = cmd}) == (key == "match"), "no_foreground_sleep on %q: want %s", cmd, key)
		}
	}

	// tool classes: the three search/push rules also watch a background shell (as the Claude hook does
	// today); the sleep rule never does; no rule watches another class
	for rule in ([]string{RULE_PREFER_RG, RULE_PREFER_FD, RULE_TESTS_BEFORE_PUSH, RULE_NO_FOREGROUND_SLEEP}) {
		g, _ := builtin_guard(rule)
		cmd := "grep x; find .; git push; sleep 60"
		testing.expectf(t, match_guard(g, {tool = .Shell, command = cmd}), "%s on a shell call", rule)
		testing.expectf(t, match_guard(g, {tool = .Shell_Bg, command = cmd}) == (rule != RULE_NO_FOREGROUND_SLEEP), "%s on a shell_bg call", rule)
		for c in Tool_Class do if c != .Shell && c != .Shell_Bg {
			testing.expectf(t, !match_guard(g, {tool = c, command = cmd}), "%s on a %v call", rule, c)
		}
	}
}

@(test)
guard_spec_cases :: proc(t: ^testing.T) {
	fx := load_cases(t, GUARD_CASES)
	n := 0
	for item in fx["specs"].(json.Array) {
		s := item.(json.Object)
		name := s["name"].(json.String)
		m, err := parse_guard_match(s["match"], context.temp_allocator)
		testing.expectf(t, err == "", "%s: %s", name, err)
		for c in s["cases"].(json.Array) {
			co := c.(json.Object)
			want := bool(co["want"].(json.Boolean))
			call := call_from_json(t, co["call"])
			testing.expectf(t, match_guard(m, call) == want, "%s on %v: want %v", name, call, want)
			n += 1
		}
	}
	testing.expect(t, n >= 40, "the fixture lost its spec cases")
}

@(test)
guard_invalid_specs :: proc(t: ^testing.T) {
	fx := load_cases(t, GUARD_CASES)
	for v, i in fx["invalid"].(json.Array) {
		_, err := parse_guard_match(v, context.temp_allocator)
		testing.expectf(t, err != "", "invalid match %d (%v) parsed", i, v)
	}
	// list and word caps
	parse_text :: proc(text: string) -> string {
		v, perr := json.parse_string(text, .JSON, allocator = context.temp_allocator)
		if perr != nil do return "not JSON"
		_, err := parse_guard_match(v, context.temp_allocator)
		return err
	}
	commands :: proc(list: string) -> string {
		return strings.concatenate({`{"tools":["shell"],"shell":{"commands":[`, list, `]}}`}, context.temp_allocator)
	}
	words := strings.repeat(`"w",`, 32, context.temp_allocator)
	testing.expect(t, parse_text(commands(strings.concatenate({words, `"w"`}, context.temp_allocator))) != "", "33 commands parsed")
	e32 := parse_text(commands(words[:len(words) - 1]))
	testing.expectf(t, e32 == "", "32 commands were refused: %s", e32)
	long := strings.repeat("a", GUARD_WORD_MAX + 1, context.temp_allocator)
	testing.expect(t, parse_text(commands(strings.concatenate({`"`, long, `"`}, context.temp_allocator))) != "", "a 129-byte word parsed")
	e128 := parse_text(commands(strings.concatenate({`"`, long[1:], `"`}, context.temp_allocator)))
	testing.expectf(t, e128 == "", "a 128-byte word was refused: %s", e128)

	// a non-finite number is refused even from a lenient (JSON5) parse; strict JSON has none
	for num in ([]string{"NaN", "Infinity", "-Infinity"}) {
		for text in ([]string {
				strings.concatenate({`{"tools":["shell"],"shell":{"commands":["sleep"],"duration_min_s":`, num, "}}"}, context.temp_allocator),
				strings.concatenate({`{"tools":["subagent"],"arg_bytes_min":`, num, "}"}, context.temp_allocator),
			}) {
			testing.expectf(t, parse_text(text) == "not JSON", "strict JSON parsed %s", text)
			v, perr := json.parse_string(text, .JSON5, allocator = context.temp_allocator)
			testing.expectf(t, perr == nil, "JSON5 refused %s: %v", text, perr)
			_, err := parse_guard_match(v, context.temp_allocator)
			testing.expectf(t, err != "", "a non-finite number parsed: %s", text)
		}
	}
}

@(test)
guard_glob_match :: proc(t: ^testing.T) {
	Case :: struct {
		glob, path: string,
		want:       bool,
	}
	cases := [?]Case {
		{"*.lock", "Cargo.lock", true},
		{"*.lock", "a/Cargo.lock", false}, // `*` stays in one segment
		{"**/*.lock", "Cargo.lock", true}, // `**` may be no segment
		{"**/*.lock", "a/b/c/Cargo.lock", true},
		{"src/**", "src", true},
		{"src/**", "src/a/b.odin", true},
		{"src/**", "srcx/a", false},
		{"src/**/test/*.odin", "src/test/a.odin", true},
		{"src/**/test/*.odin", "src/x/y/test/a.odin", true},
		{"src/**/test/*.odin", "src/x/y/test/a/b.odin", false},
		{"**", "", true},
		{"/**", "/abs/path", true},
		{"/etc/*", "/etc/hosts", true},
		{"/etc/*", "etc/hosts", false},
		// one lexical normalization of the path: ./, //, a trailing / and an inner .. (misses before)
		{"*.lock", "./Cargo.lock", true},
		{"src/*.lock", "src//a.lock", true},
		{"src/*.lock", "src/./a.lock", true},
		{"src/*.lock", "src/x/../a.lock", true},
		{"src/*", "src/a/", true},
		{"/etc/*", "/etc/../etc/hosts", true},
		{"/etc/*", "/../etc/hosts", true}, // `/..` is `/`
		{"/etc/*", "//etc/hosts", true},
		// a relative glob never matches an absolute path, nor one that leaves the root (overmatches before)
		{"**", "/abs/path", false},
		{"**/*.lock", "/etc/x.lock", false},
		{"*", "..", false},
		{"**", "../x", false},
		{"**/*.lock", "../x.lock", false},
		{"**/*.lock", "a/../../x.lock", false},
		{"src/**", "src/../../etc/passwd", false},
		{"**", "a/../..", false},
		{"**", "a/..", true}, // the root itself
		{"/**", "x", false}, // nor an absolute glob a relative path
		{"a?c", "abc", true},
		{"a?c", "a/c", false},
		{"a?c", "aéc", true}, // `?` is one character, not one byte
		{"a?c", "ac", false},
		{"a**b", "axxb", true}, // `**` inside a segment is `*`
		{"a**b", "ax/xb", false},
		{"[ab].txt", "a.txt", false}, // no classes: brackets are literal
		{"[ab].txt", "[ab].txt", true},
		{"*", "", false}, // the root has no segment
		{"", "", true},
		{"", "a", false},
		{"x", "", false},
		{"*a*a*a*a*a*b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", false},
		{"**/**/**/**/x", "a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p/q/r/s/t/u/v/w/x/y", false},
	}
	for c in cases {
		testing.expectf(t, glob_match(c.glob, c.path) == c.want, "%q on %q: want %v", c.glob, c.path, c.want)
	}
}

@(test)
guard_tool_classes :: proc(t: ^testing.T) {
	Case :: struct {
		harness, name: string,
		bg:            bool,
		want:          Tool_Class,
		ok:            bool,
	}
	cases := [?]Case {
		{"pi", "bash", false, .Shell, true},
		{"pi", "bash_bg", false, .Shell_Bg, true},
		{"pi", "read", false, .Read, true},
		{"pi", "grep", false, .Search, true},
		{"pi", "subagent", false, .Subagent, true},
		{"pi", "monitor", false, {}, false},
		{"claude", "Bash", false, .Shell, true},
		{"claude", "Bash", true, .Shell_Bg, true},
		{"claude", "MultiEdit", false, .Edit, true},
		{"claude", "Task", false, .Subagent, true},
		{"claude", "mcp__deckhand__open", false, .Mcp, true},
		{"claude", "Monitor", false, {}, false},
		{"claude", "bash", false, {}, false}, // names are exact
		{"codex", "exec_command", false, .Shell, true},
		{"codex", "apply_patch", false, .Edit, true},
		{"copilot", "create", false, .Write, true},
		{"copilot", "task", false, .Subagent, true},
		{"agy", "run_command", false, .Shell, true},
		{"agy", "view_file", false, .Read, true},
		{"agy", "write_to_file", false, {}, false}, // agy's edit and write names are not verified yet
		{"opencode", "bash", false, {}, false},
	}
	for c in cases {
		got, ok := tool_class(c.harness, c.name, c.bg)
		testing.expectf(t, ok == c.ok && got == c.want, "%s %s (bg %v): got %v %v, want %v %v", c.harness, c.name, c.bg, got, ok, c.want, c.ok)
	}
}
