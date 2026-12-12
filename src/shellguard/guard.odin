package shellguard

// Guard specs: what a guard matches, as data (literal words, numbers and globs; never a regex), and
// the one matcher every harness's adapter calls (match_guard). The four vetted command_guard rules
// are four built-in specs (builtin_guard); match_command_guard is a thin wrapper over them.

import "core:encoding/json"
import "core:strings"
import "core:unicode/utf8"

// The vetted tool classes. A harness's tool names map to them through tool_class.
Tool_Class :: enum u8 {
	Shell, // a foreground shell command
	Shell_Bg, // a shell command the harness runs in the background (pi bash_bg, Claude run_in_background)
	Read,
	Edit,
	Write,
	Search,
	Fetch,
	Subagent,
	Mcp,
}

TOOL_CLASS_NAMES := [Tool_Class]string {
	.Shell    = "shell",
	.Shell_Bg = "shell_bg",
	.Read     = "read",
	.Edit     = "edit",
	.Write    = "write",
	.Search   = "search",
	.Fetch    = "fetch",
	.Subagent = "subagent",
	.Mcp      = "mcp",
}

// A shell command, segment by segment (segment_matches). Empty lists and a zero duration are unset.
Shell_Spec :: struct {
	commands:        []string, // the command word's basename, after wrappers (env, sudo, timeout, xargs, …); required
	subcommand:      []string, // the first operand after the command's global flags (git: -C, -c, …)
	args_any:        []string, // at least one of these words among the arguments (up to a `--`)
	args_none:       []string, // none of these words among the arguments (up to a `--`)
	duration_min_s:  f64, // the arguments are a sleep-style duration this long or longer (`timeout N` caps it)
	foreground_only: bool, // skip segments, groups and loops a lone `&` backgrounds, and shell_bg calls
}

// What a guard matches: every condition that is set must hold.
Guard_Match :: struct {
	tools:         bit_set[Tool_Class], // the call's class is one of these; empty matches nothing
	shell:         Maybe(Shell_Spec), // only shell and shell_bg calls can match it
	path_globs:    []string, // one of the call's paths matches one of these (glob_match)
	arg_bytes_min: int, // the call's arguments are at least this many bytes
}

// One tool call as an adapter sees it.
Call_View :: struct {
	tool:      Tool_Class,
	command:   string, // shell and shell_bg: the command line
	paths:     []string, // read, edit and write: the path arguments, relative to the project root when the adapter can
	arg_bytes: int, // the arguments' size as the harness sent them
}

match_guard :: proc(m: Guard_Match, call: Call_View) -> bool {
	if call.tool not_in m.tools do return false
	if spec, ok := m.shell.?; ok {
		if call.tool != .Shell && call.tool != .Shell_Bg do return false
		if spec.foreground_only && call.tool == .Shell_Bg do return false
		if !match_shell(spec, call.command) do return false
	}
	if len(m.path_globs) > 0 {
		hit := false
		outer: for p in call.paths {
			for g in m.path_globs {
				if glob_match(g, p) {
					hit = true
					break outer
				}
			}
		}
		if !hit do return false
	}
	return call.arg_bytes >= m.arg_bytes_min
}

// ---- the built-in specs: the four vetted command_guard rules ----

@(private = "file")
Builtin :: struct {
	rule:  string,
	guard: Guard_Match,
}

@(private = "file")
BUILTINS := [?]Builtin {
	{RULE_PREFER_RG, {tools = {.Shell, .Shell_Bg}, shell = Shell_Spec{commands = {"grep", "egrep", "fgrep"}}}},
	{RULE_PREFER_FD, {tools = {.Shell, .Shell_Bg}, shell = Shell_Spec{commands = {"find"}}}},
	{RULE_TESTS_BEFORE_PUSH, {tools = {.Shell, .Shell_Bg}, shell = Shell_Spec{commands = {"git"}, subcommand = {"push"}, args_none = {"--dry-run", "-n"}}}},
	{RULE_NO_FOREGROUND_SLEEP, {tools = {.Shell}, shell = Shell_Spec{commands = {"sleep"}, duration_min_s = SLEEP_MIN_SECS, foreground_only = true}}},
}

// A vetted command_guard rule's spec. Not ok: no such rule.
builtin_guard :: proc(rule: string) -> (Guard_Match, bool) {
	for b in BUILTINS do if b.rule == rule do return b.guard, true
	return {}, false
}

// ---- tool classes ----

// A harness's tool name as a class. background: the call asks for the background (Claude Bash
// run_in_background). Not ok: a tool no guard can match.
tool_class :: proc(harness, name: string, background := false) -> (Tool_Class, bool) {
	switch harness {
	case "pi":
		switch name {
		case "bash": return .Shell, true
		case "bash_bg": return .Shell_Bg, true
		case "read": return .Read, true
		case "edit": return .Edit, true
		case "write": return .Write, true
		case "grep", "find", "ls": return .Search, true
		case "subagent": return .Subagent, true
		}
	case "claude":
		switch name {
		case "Bash": return background ? .Shell_Bg : .Shell, true
		case "Read": return .Read, true
		case "Edit", "MultiEdit": return .Edit, true
		case "Write": return .Write, true
		case "Grep", "Glob": return .Search, true
		case "WebFetch": return .Fetch, true
		case "Agent", "Task": return .Subagent, true
		}
		if strings.has_prefix(name, "mcp__") do return .Mcp, true
	case "codex":
		switch name {
		case "Bash", "exec_command": return .Shell, true
		case "apply_patch": return .Edit, true
		case "Agent": return .Subagent, true
		}
		if strings.has_prefix(name, "mcp__") do return .Mcp, true
	case "copilot":
		switch name {
		case "bash": return .Shell, true
		case "view": return .Read, true
		case "edit": return .Edit, true
		case "create": return .Write, true
		case "task": return .Subagent, true
		}
	case "agy":
		switch name {
		case "run_command": return .Shell, true
		case "view_file", "read_file": return .Read, true
		case "invoke_subagent": return .Subagent, true
		}
	}
	return {}, false
}

// ---- path globs ----

// A literal glob over a whole path: `*` is any run within one path segment, `?` one character but
// `/`, and a `**` segment is any number of segments (none included). Everything else is literal.
glob_match :: proc(pattern, path: string) -> bool {
	if pattern == "" do return path == ""
	pat := strings.split(pattern, "/", context.temp_allocator)
	segs := strings.split(path, "/", context.temp_allocator)
	// ok[j]: pat[:i] matches segs[:j], row by row
	ok := make([]bool, len(segs) + 1, context.temp_allocator)
	next := make([]bool, len(segs) + 1, context.temp_allocator)
	ok[0] = true
	for p in pat {
		for j in 0 ..= len(segs) {
			if p == "**" {
				next[j] = ok[j] || (j > 0 && next[j - 1])
			} else {
				next[j] = j > 0 && ok[j - 1] && segment_glob(p, segs[j - 1])
			}
		}
		ok, next = next, ok
	}
	return ok[len(segs)]
}

// One path segment: `*` any run, `?` one character, the rest literal (greedy, with one backtrack
// point at the last `*`).
@(private = "file")
segment_glob :: proc(p, s: string) -> bool {
	pi, si := 0, 0
	star_p, star_s := -1, 0
	for si < len(s) {
		if pi < len(p) && p[pi] == '*' {
			star_p, star_s = pi, si
			pi += 1
			continue
		}
		if pi < len(p) && p[pi] == '?' {
			_, w := utf8.decode_rune_in_string(s[si:])
			pi += 1
			si += w
			continue
		}
		if pi < len(p) && p[pi] == s[si] {
			pi += 1
			si += 1
			continue
		}
		if star_p < 0 do return false
		_, w := utf8.decode_rune_in_string(s[star_s:])
		star_s += w
		pi, si = star_p + 1, star_s
	}
	for pi < len(p) && p[pi] == '*' do pi += 1
	return pi == len(p)
}

// ---- the spec as JSON ----

GUARD_WORDS_MAX :: 32 // per list
GUARD_WORD_MAX :: 128 // bytes per word or glob
GUARD_ARG_BYTES_MAX :: 64 << 20
GUARD_DURATION_MAX_S :: 1e9

// A guard record's "match" object: {"tools": [...], "shell": {...}, "path": {"globs": [...]},
// "arg_bytes_min": N}. Strict: an unknown key, class or type, an empty or oversized list, or a word
// with a space or control character is an error. The strings are the parsed value's.
parse_guard_match :: proc(v: json.Value, allocator := context.allocator) -> (m: Guard_Match, err: string) {
	obj, is_obj := v.(json.Object)
	if !is_obj do return {}, "match is not an object"
	for k, val in obj {
		switch k {
		case "tools":
			arr, ok := val.(json.Array)
			if !ok || len(arr) == 0 do return {}, "match.tools is not a non-empty list"
			for t in arr {
				name, is_str := t.(json.String)
				found := false
				if is_str {
					for cn, c in TOOL_CLASS_NAMES {
						if cn == name {
							m.tools += {c}
							found = true
						}
					}
				}
				if !found do return {}, "match.tools has an unknown tool class"
			}
		case "shell":
			sh, ok := val.(json.Object)
			if !ok do return {}, "match.shell is not an object"
			spec: Shell_Spec
			for sk, sv in sh {
				switch sk {
				case "commands", "subcommand", "args_any", "args_none":
					words, werr := parse_words(sv, allocator)
					if werr != "" do return {}, werr
					switch sk {
					case "commands": spec.commands = words
					case "subcommand": spec.subcommand = words
					case "args_any": spec.args_any = words
					case "args_none": spec.args_none = words
					}
				case "duration_min_s":
					d, is_num := json_number(sv)
					if !is_num || d < 0 || d > GUARD_DURATION_MAX_S do return {}, "match.shell.duration_min_s is not a number in range"
					spec.duration_min_s = d
				case "foreground_only":
					b, is_bool := sv.(json.Boolean)
					if !is_bool do return {}, "match.shell.foreground_only is not a boolean"
					spec.foreground_only = b
				case:
					return {}, "match.shell has an unknown key"
				}
			}
			if len(spec.commands) == 0 do return {}, "match.shell.commands is empty"
			m.shell = spec
		case "path":
			po, ok := val.(json.Object)
			if !ok do return {}, "match.path is not an object"
			for pk, pv in po {
				if pk != "globs" do return {}, "match.path has an unknown key"
				globs, gerr := parse_words(pv, allocator)
				if gerr != "" do return {}, gerr
				m.path_globs = globs
			}
		case "arg_bytes_min":
			n, is_num := json_number(val)
			if !is_num || n < 0 || n > GUARD_ARG_BYTES_MAX || n != f64(int(n)) do return {}, "match.arg_bytes_min is not a whole number in range"
			m.arg_bytes_min = int(n)
		case:
			return {}, "match has an unknown key"
		}
	}
	if m.tools == {} do return {}, "match.tools is missing"
	if _, ok := m.shell.?; ok && m.tools & {.Shell, .Shell_Bg} == {} do return {}, "match.shell needs a shell tool class"
	if len(m.path_globs) > 0 && m.tools & {.Read, .Edit, .Write} == {} do return {}, "match.path needs a read, edit or write tool class"
	return m, ""
}

@(private = "file")
json_number :: proc(v: json.Value) -> (f64, bool) {
	#partial switch n in v {
	case json.Integer: return f64(n), true
	case json.Float: return f64(n), true
	}
	return 0, false
}

@(private = "file")
parse_words :: proc(v: json.Value, allocator := context.allocator) -> (words: []string, err: string) {
	arr, ok := v.(json.Array)
	if !ok || len(arr) == 0 || len(arr) > GUARD_WORDS_MAX do return nil, "a word list is not a list of 1 to 32 words"
	words = make([]string, len(arr), allocator)
	for w, i in arr {
		s, is_str := w.(json.String)
		if !is_str || s == "" || len(s) > GUARD_WORD_MAX || !utf8.valid_string(s) do return nil, "a word is not a string of 1 to 128 bytes"
		for c in transmute([]u8)s {
			if c <= ' ' || c == 0x7f do return nil, "a word has a space or a control character"
		}
		words[i] = s
	}
	return words, ""
}
