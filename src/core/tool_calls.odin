package core

// Deterministic tool-call telemetry normalization & extraction for Atlas Inbox Redesign (Step 1a).
//
// Extracts compact, privacy-safe tool-call records across pi (top-level + nested subagents)
// and Claude Code (Codex and Copilot extraction follow in a separate PR) into memory-index.db's
// `tool_calls` and `tool_sig_samples` tables:
//   - Zero raw arguments or raw tool output stored in `tool_calls` (only canonical `tool_name`,
//     command template `op_class`, 64-bit `arg_hash`, normalized `err_sig`, reliable duration,
//     consecutive retry position `retry_pos`, and prose-anchored `turn_idx`).
//   - At most one short redacted error sample line (<= 200B) per `(project_root, account_id,
//     harness, tool_name, err_sig)` in `tool_sig_samples`.
//   - Benign search misses (`rg`/`grep`/`egrep`/`fgrep`/`pgrep`/`git grep`/`git diff --quiet`
//     exiting 1 with no real error) are marked `is_benign_err = 1, is_error = 0` so they do not
//     inflate error counts or `session_stats.max_err_streak`.
//   - Error normalization runs a strong general fallback first (stripping ANSI, XML tags, paths,
//     UUIDs, hex hashes, task IDs, quoted payloads, numbers), backed by a small data-driven table
//     of canonical families where the fallback would otherwise split one bug or merge distinct ones.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:strconv"
import "core:strings"

// ---- constants ----

TOOL_CALLS_SCHEMA_VER :: 1
TOOL_CALLS_RETENTION_DAYS :: 60
TOOL_CALLS_MAX_PER_PARSE :: 5_000
TOOL_CALLS_MAX_PER_SESSION :: 50_000
TOOL_CALLS_MAX_ROWS :: 1_000_000
TOOL_CALL_MAX_RELIABLE_DURATION_MS :: i64(7_200_000) // 2 hours
TOOL_CALL_BRIDGE_ID_MIN_LEN :: 12
TOOL_OP_CLASS_MAX_BYTES :: 96
TOOL_ERR_SIG_MAX_BYTES :: 160
TOOL_SAMPLE_MAX_BYTES :: 200
TOOL_USER_WAIT_MIN_MS :: i64(30_000)
TOOL_USER_WAIT_MAX_MS :: i64(7_200_000)
TOOL_COMPACTION_STUB_MAX_TOKENS :: i64(5_000_000)
TOOL_SECRET_REDACTED_OP :: "<secret_redacted>"

// Overridable in unit tests so retention & per-session cap pruning can be tested deterministically.
@(private = "package")
tool_calls_retention_days := TOOL_CALLS_RETENTION_DAYS
@(private = "package")
tool_calls_max_per_parse := TOOL_CALLS_MAX_PER_PARSE
@(private = "package")
tool_calls_max_per_session := TOOL_CALLS_MAX_PER_SESSION
@(private = "package")
tool_calls_max_rows := TOOL_CALLS_MAX_ROWS

// ---- types ----

@(private = "package")
Tool_Call_Row :: struct {
	ts_ms:           i64,
	call_id_hash:    i64,    // 64-bit SHA-256 prefix of tool_call_id (0 if empty)
	is_bridge_id:    bool,   // len(tool_call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN
	model:           string, // normalized model at call time
	tool_name:       string, // canonical lowercase (mcp__custom-tools__ stripped)
	op_class:        string, // normalized command template (<= 96B)
	arg_hash:        i64,    // 64-bit SHA-256 prefix of normalized args (0 if empty/suppressed)
	is_error:        bool,   // actionable error (false for benign search misses)
	is_benign_err:   bool,   // true for rg/grep/pgrep/git-grep exit-1 no-match
	err_sig:         string, // normalized error signature ("" when !is_error)
	sample_line:     string, // redacted <= 200B error line ("" when !is_error or secret-suppressed)
	duration_ms:     i64,    // -1 when unavailable
	dur_reliable:    bool,   // true iff batch_size == 1 && 0 <= duration_ms <= 7_200_000
	retry_pos:       int,    // 1..N consecutive failing calls with same (tool_name, op_class, arg_hash)
	turn_idx:        int,    // prose-anchored turn index
	is_polling:      bool,   // true for sleep>=2 / while..sleep / until..sleep / tail -f
	in_tail_section: bool,   // true when parsed after a >64MB partial-scan gap
}

@(private = "file")
Pending_Call_Meta :: struct {
	call_ts_ms:      i64,
	turn_batch_n:    int,
	turn_idx:        int,
	model:           string,
	tool_name:       string,
	op_class:        string,
	arg_hash:        i64,
	is_polling:      bool,
	is_search_cmd:   bool,
	secret_redacted: bool,
	call_id_hash:    i64,
	is_bridge_id:    bool,
}

@(private = "package")
Tool_Call_Tracker :: struct {
	alloc:            runtime.Allocator,
	home:             string,
	real_home:        string,
	pending:          map[string]Pending_Call_Meta,
	rows:             [dynamic]Tool_Call_Row,
	has_bridge_tools: bool,
	past_gap:         bool,
	tail_min_ts_ms:   i64, // earliest ts_ms seen after a >64MB partial-scan gap
	last_fail_tool:   string,
	last_fail_op:     string,
	last_fail_arg:    i64,
	cur_retry_pos:    int,
	last_asst_ts_ms:  i64,
	user_wait_ms:     i64,
	user_wait_gaps:   int,
	compaction_count: int,
	ended_in_error:   bool,
	end_error_sig:    string,
}

@(private = "package")
tool_tracker_init :: proc(tr: ^Tool_Call_Tracker, home, real_home: string, alloc: runtime.Allocator) {
	tr.alloc = alloc
	tr.home = home
	tr.real_home = real_home
	tr.pending = make(map[string]Pending_Call_Meta, 16, alloc)
	tr.rows = make([dynamic]Tool_Call_Row, 0, 32, alloc)
}

@(private = "package")
tool_tracker_on_gap :: proc(tr: ^Tool_Call_Tracker, is_gap: bool) {
	tr.cur_retry_pos = 0
	tr.last_fail_tool = ""
	tr.last_fail_op = ""
	tr.last_fail_arg = 0
	if is_gap {
		tr.past_gap = true
		clear(&tr.pending)
		tr.last_asst_ts_ms = 0
	}
}

// ---- hashing & timestamp helpers ----

// Non-zero 64-bit FNV-1a + splitmix64 avalanche hash for compact integer storage/indexing of opaque IDs & normalized args.
@(private = "package")
tool_calls_hash64 :: proc(s: string) -> i64 {
	if s == "" do return 0
	v := hash.fnv64a(transmute([]u8)s)
	v ~= v >> 30
	v *= 0xbf58476d1ce4e5b9
	v ~= v >> 27
	v *= 0x94d049bb133111eb
	v ~= v >> 31
	if v == 0 do v = 1
	return i64(v)
}

@(private = "file")
tc_parse_digits :: proc(s: string) -> (val: i64, ok: bool) {
	if len(s) == 0 do return 0, false
	for i in 0 ..< len(s) {
		c := s[i]
		if c < '0' || c > '9' do return 0, false
		val = val * 10 + i64(c - '0')
	}
	return val, true
}

// Parses RFC3339 / ISO-8601 timestamp string into exact UTC epoch milliseconds (0 on parse failure).
@(private = "package")
tool_calls_parse_iso_ms :: proc(iso: string) -> i64 {
	// Minimum form: "YYYY-MM-DDTHH:MM:SS" (19 bytes)
	if len(iso) < 19 do return 0
	if iso[4] != '-' || iso[7] != '-' || (iso[10] != 'T' && iso[10] != 't' && iso[10] != ' ') || iso[13] != ':' || iso[16] != ':' {
		return 0
	}
	yr, ok1 := tc_parse_digits(iso[0:4])
	mo, ok2 := tc_parse_digits(iso[5:7])
	dy, ok3 := tc_parse_digits(iso[8:10])
	hr, ok4 := tc_parse_digits(iso[11:13])
	mi, ok5 := tc_parse_digits(iso[14:16])
	sc, ok6 := tc_parse_digits(iso[17:19])
	if !ok1 || !ok2 || !ok3 || !ok4 || !ok5 || !ok6 do return 0
	if mo < 1 || mo > 12 || dy < 1 || dy > 31 || hr > 23 || mi > 59 || sc > 60 do return 0

	pos := 19
	ms: i64 = 0
	if pos < len(iso) && (iso[pos] == '.' || iso[pos] == ',') {
		pos += 1
		mul: i64 = 100
		digits := 0
		for pos < len(iso) && iso[pos] >= '0' && iso[pos] <= '9' {
			if mul > 0 {
				ms += i64(iso[pos] - '0') * mul
				mul /= 10
			}
			digits += 1
			pos += 1
		}
		if digits == 0 do return 0
	}

	tz_off_sec: i64 = 0
	if pos < len(iso) {
		switch iso[pos] {
		case 'Z', 'z':
			pos += 1
		case '+', '-':
			sign: i64 = iso[pos] == '+' ? 1 : -1
			pos += 1
			if pos + 2 > len(iso) do return 0
			tzh, okh := tc_parse_digits(iso[pos:pos + 2])
			if !okh || tzh > 23 do return 0
			pos += 2
			if pos < len(iso) && iso[pos] == ':' do pos += 1
			tzm: i64 = 0
			if pos + 2 <= len(iso) {
				okm: bool
				tzm, okm = tc_parse_digits(iso[pos:pos + 2])
				if !okm || tzm > 59 do return 0
				pos += 2
			}
			tz_off_sec = sign * (tzh * 3600 + tzm * 60)
		case:
			return 0
		}
	}

	// Civil date to UTC days since 1970-01-01.
	y := yr - (mo <= 2 ? 1 : 0)
	era := (y >= 0 ? y : y - 399) / 400
	yoe := y - era * 400
	m_adj := mo + (mo > 2 ? -3 : 9)
	doy := (153 * m_adj + 2) / 5 + dy - 1
	doe := yoe * 365 + yoe / 4 - yoe / 100 + doy
	days := era * 146097 + doe - 719468
	secs := days * 86400 + hr * 3600 + mi * 60 + sc - tz_off_sec
	if secs < 0 do return 0
	return secs * 1000 + ms
}

@(private = "package")
tool_calls_norm_ts_ms :: proc(raw: i64) -> i64 {
	if raw <= 0 do return 0
	if raw > 1_000_000_000_000 do return raw
	return raw * 1000
}

// ---- canonical tool names & shell command templates ----

MCP_BRIDGE_PREFIX :: "mcp__custom-tools__"

// Lowercases tool name and strips the `mcp__custom-tools__` bridge prefix.
@(private = "package")
tool_calls_canonical_name :: proc(raw_name: string, alloc := context.temp_allocator) -> (canon: string, is_bridge: bool) {
	low := strings.to_lower(strings.trim_space(raw_name), context.temp_allocator)
	if low == "" do return "tool", false
	if strings.has_prefix(low, MCP_BRIDGE_PREFIX) {
		is_bridge = true
		low = low[len(MCP_BRIDGE_PREFIX):]
		if low == "" do low = "tool"
	}
	return strings.clone(low, alloc), is_bridge
}

@(private = "file")
tc_is_shell_tool :: proc(canon_name: string) -> bool {
	switch canon_name {
	case "bash", "shell", "shell_command", "exec_command", "local_shell", "container.exec", "run_command":
		return true
	}
	return false
}

@(private = "file")
tc_is_simple_verb :: proc(tok: string) -> bool {
	if len(tok) == 0 || len(tok) > 24 do return false
	if tok[0] == '-' || tok[0] == '/' || tok[0] == '.' do return false
	has_alpha := false
	for i in 0 ..< len(tok) {
		c := tok[i]
		if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') {
			has_alpha = true
		} else if (c >= '0' && c <= '9') || c == '-' || c == '_' {
			// ok
		} else {
			return false
		}
	}
	return has_alpha
}

@(private = "file")
tc_seg_is_setup :: proc(base: string) -> bool {
	switch base {
	case "cd", "pushd", "popd", "export", "unset", "set", "umask", "source", ".", "true":
		return true
	}
	return false
}

// Checks whether a shell command contains polling (`sleep >= 2`, `while`/`until` + `sleep`, or `tail -f/-F/--follow`).
@(private = "file")
tc_detect_polling :: proc(cmd: string, segs: []string) -> (is_polling: bool, op: string) {
	has_loop := false
	has_sleep := false
	sleep_ge_2 := false
	for seg in segs {
		toks := memory_shell_tokenize(seg)
		if len(toks) == 0 do continue
		for t in toks {
			lt := strings.to_lower(t, context.temp_allocator)
			if lt == "while" || lt == "until" do has_loop = true
		}
		fi := memory_shell_cmd_start_idx(toks[:])
		if fi >= len(toks) do continue
		// Handle `while ...; do sleep ...` where `do` precedes `sleep`
		for fi < len(toks) {
			lt := strings.to_lower(toks[fi], context.temp_allocator)
			if lt == "do" || lt == "then" || lt == "else" {
				fi += 1
				continue
			}
			break
		}
		if fi >= len(toks) do continue
		raw_exe := toks[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		args := toks[fi + 1:]
		if base == "sleep" {
			has_sleep = true
			if len(args) > 0 {
				num_s := strings.trim_right(args[0], "sSmMhHdD")
				if v, ok := strconv.parse_f64(num_s); ok && v >= 2.0 {
					sleep_ge_2 = true
				}
			}
		} else if base == "tail" {
			for a in args {
				if a == "--follow" || strings.has_prefix(a, "--follow=") || a == "-f" || a == "-F" {
					return true, "bash:tail-f"
				}
				if len(a) >= 2 && a[0] == '-' && a[1] != '-' {
					if strings.index_byte(a[1:], 'f') >= 0 || strings.index_byte(a[1:], 'F') >= 0 {
						return true, "bash:tail-f"
					}
				}
			}
		}
	}
	if sleep_ge_2 || (has_loop && has_sleep) {
		return true, "bash:sleep/poll"
	}
	_ = cmd
	return false, ""
}

// Skips env assignments, `env` (for op_class normalization only; secret denylist runs separately),
// `caffeinate`, and standard wrappers via memory_shell_cmd_start_idx.
@(private = "file")
tc_shell_effective_idx :: proc(toks: []string) -> int {
	i := 0
	for i < len(toks) {
		prev := i
		i += memory_shell_cmd_start_idx(toks[i:])
		if i >= len(toks) do break
		sl := strings.last_index_byte(toks[i], '/')
		base := strings.to_lower(sl >= 0 ? toks[i][sl + 1:] : toks[i], context.temp_allocator)
		switch base {
		case "env":
			i += 1
			for i < len(toks) {
				t := toks[i]
				if strings.has_prefix(t, "-") {
					i += 1
					if (t == "-u" || t == "-C" || t == "-S") && i < len(toks) do i += 1
					continue
				}
				if eq := strings.index_byte(t, '='); eq > 0 && !strings.has_prefix(t, "/") && !strings.has_prefix(t, ".") {
					i += 1
					continue
				}
				break
			}
		case "caffeinate":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if (f == "-t" || f == "-w") && i < len(toks) do i += 1
			}
		case "do", "then", "else", "!":
			i += 1
		}
		if i == prev do break
	}
	return i
}

// Extracts normalized shell operation class (`bash:<exe>[ <subcmd>]`), polling flag, and search-command flag.
// Strips all paths, flags with values, numbers, UUIDs, and arguments.
@(private = "package")
tool_calls_classify_shell :: proc(cmd: string, alloc := context.temp_allocator) -> (op_class: string, is_polling: bool, is_search_cmd: bool) {
	if strings.trim_space(cmd) == "" do return strings.clone("bash", alloc), false, false

	segs := make([dynamic]string, 0, 8, context.temp_allocator)
	memory_shell_extract_segments(cmd, &segs)
	if len(segs) == 0 do return strings.clone("bash", alloc), false, false

	// Polling check runs across ALL segments first so `cd x && until ...; do sleep 5; done` is caught.
	if poll, poll_op := tc_detect_polling(cmd, segs[:]); poll {
		return strings.clone(poll_op, alloc), true, false
	}

	// Pick the first non-setup segment for `op_class`, and inspect the final segment for search exit-1.
	chosen_exe := ""
	chosen_sub := ""
	last_is_search := false

	for seg in segs {
		toks := memory_shell_tokenize(seg)
		if len(toks) == 0 do continue
		fi := tc_shell_effective_idx(toks[:])
		if fi >= len(toks) do continue
		raw_exe := toks[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		args := toks[fi + 1:]

		// Determine if this segment is a search tool (used for benign exit-1 no-match filtering).
		seg_search := false
		switch base {
		case "rg", "grep", "egrep", "fgrep", "pgrep":
			seg_search = true
		case "git":
			ai := 0
			for ai < len(args) && strings.has_prefix(args[ai], "-") {
				f := args[ai]
				ai += 1
				if (f == "-C" || f == "-c" || f == "--git-dir" || f == "--work-tree") && ai < len(args) do ai += 1
			}
			if ai < len(args) {
				sub := strings.to_lower(args[ai], context.temp_allocator)
				if sub == "grep" {
					seg_search = true
				} else if sub == "diff" {
					for a in args[ai + 1:] {
						if a == "--quiet" || a == "-q" {
							seg_search = true
							break
						}
					}
				}
			}
		}
		last_is_search = seg_search

		if chosen_exe != "" || tc_seg_is_setup(base) do continue
		chosen_exe = base

		// Subcommand extraction for multi-verb CLIs & `.sh` runner scripts.
		switch base {
		case "git":
			ai := 0
			for ai < len(args) && strings.has_prefix(args[ai], "-") {
				f := args[ai]
				ai += 1
				if (f == "-C" || f == "-c" || f == "--git-dir" || f == "--work-tree" || f == "--namespace") && ai < len(args) {
					ai += 1
				}
			}
			if ai < len(args) && tc_is_simple_verb(args[ai]) {
				chosen_sub = strings.to_lower(args[ai], context.temp_allocator)
			}
		case "python", "python3":
			ai := 0
			for ai < len(args) {
				if args[ai] == "-m" && ai + 1 < len(args) && tc_is_simple_verb(args[ai + 1]) {
					chosen_sub = fmt.tprintf("-m %s", strings.to_lower(args[ai + 1], context.temp_allocator))
					break
				}
				if strings.has_prefix(args[ai], "-") {
					ai += 1
					continue
				}
				break
			}
		case "odin", "cargo", "go", "npm", "pnpm", "yarn", "bun", "npx", "uv",
		     "docker", "kubectl", "oc", "gh", "brew", "pi", "make", "just", "mix", "swift", "zig":
			for a in args {
				if strings.has_prefix(a, "-") do continue
				if tc_is_simple_verb(a) {
					chosen_sub = strings.to_lower(a, context.temp_allocator)
				}
				break
			}
		case:
			if strings.has_suffix(base, ".sh") {
				for a in args {
					if strings.has_prefix(a, "-") do continue
					if tc_is_simple_verb(a) {
						chosen_sub = strings.to_lower(a, context.temp_allocator)
					}
					break
				}
			}
		}
	}

	if chosen_exe == "" do return strings.clone("bash", alloc), false, last_is_search
	// Sanitize chosen_exe so arbitrary paths/tokens cannot bloat op_class.
	clean_exe := memory_sanitize_title(chosen_exe, context.temp_allocator)
	raw_op := chosen_sub != "" ? fmt.tprintf("bash:%s %s", clean_exe, chosen_sub) : fmt.tprintf("bash:%s", clean_exe)
	return strings.clone(cut_utf8(raw_op, TOOL_OP_CLASS_MAX_BYTES), alloc), false, last_is_search
}

// Derives canonical `op_class` for any tool call (shell or non-shell).
@(private = "package")
tool_calls_classify_op :: proc(
	canon_name: string,
	raw_inp: json.Value,
	home, real_home: string,
	alloc := context.temp_allocator,
) -> (op_class: string, arg_hash: i64, is_polling: bool, is_search_cmd: bool, secret_redacted: bool) {
	// Unwrap Codex JSON-encoded object strings into parsed json.Object.
	inp := raw_inp
	if sv, is_str := raw_inp.(json.String); is_str {
		trimmed := strings.trim_space(string(sv))
		if len(trimmed) >= 2 && trimmed[0] == '{' {
			if obj, ok := memory_parse_jsonl_object(trimmed, context.temp_allocator); ok {
				inp = obj
			}
		}
	}

	if tc_is_shell_tool(canon_name) {
		cmd_str := memory_tool_extract_shell_cmd(inp)
		if cmd_str != "" && (memory_shell_cmd_is_secret_denied(cmd_str) || memory_shell_cmd_has_secret_path(cmd_str, home, real_home)) {
			return strings.clone(TOOL_SECRET_REDACTED_OP, alloc), 0, false, false, true
		}
		op, poll, srch := tool_calls_classify_shell(cmd_str, alloc)
		ah := tool_calls_hash_normalized_args(canon_name, cmd_str, inp)
		return op, ah, poll, srch, false
	}

	// Any non-shell tool touching a secret path is suppressed.
	if memory_tool_json_has_secret_path(inp, home, real_home) {
		return strings.clone(TOOL_SECRET_REDACTED_OP, alloc), 0, false, false, true
	}

	// Non-shell tools with an `action` field (e.g. subagent, manage_task) include the verb.
	op_raw := canon_name
	if obj, ok := inp.(json.Object); ok {
		if act, aok := obj["action"].(json.String); aok && tc_is_simple_verb(string(act)) {
			op_raw = fmt.tprintf("%s:%s", canon_name, strings.to_lower(string(act), context.temp_allocator))
		}
	}
	ah := tool_calls_hash_normalized_args(canon_name, "", inp)
	return strings.clone(cut_utf8(op_raw, TOOL_OP_CLASS_MAX_BYTES), alloc), ah, false, false, false
}

// Produces a 64-bit hash of normalized arguments for consecutive retry-loop detection.
// Never stores raw arguments.
@(private = "file")
tool_calls_hash_normalized_args :: proc(canon_name, shell_cmd: string, inp: json.Value) -> i64 {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, canon_name)
	strings.write_byte(&b, '|')
	if shell_cmd != "" {
		red := memory_redact(shell_cmd, context.temp_allocator)
		in_ws := false
		for i in 0 ..< len(red) {
			ch := red[i]
			if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
				if !in_ws {
					strings.write_byte(&b, ' ')
					in_ws = true
				}
			} else {
				strings.write_byte(&b, ch)
				in_ws = false
			}
			if strings.builder_len(b) >= 512 do break
		}
	} else if inp != nil {
		// For file tools (read/edit/write), hash target path(s) so repeated failures on the same file match.
		if obj, ok := inp.(json.Object); ok {
			got_path := false
			for k in ([7]string{"path", "file_path", "filepath", "file", "target_file", "Path", "notebook_path"}) {
				if sv, sok := obj[k].(json.String); sok && len(sv) > 0 {
					strings.write_string(&b, memory_redact(strings.trim_space(string(sv)), context.temp_allocator))
					got_path = true
					break
				}
			}
			if !got_path {
				fmt_args := memory_tool_format_generic_args(inp, 256)
				strings.write_string(&b, fmt_args)
			}
		} else {
			fmt_args := memory_tool_format_generic_args(inp, 256)
			strings.write_string(&b, fmt_args)
		}
	}
	s := strings.to_string(b)
	if len(s) <= len(canon_name) + 1 do return 0
	return tool_calls_hash64(s)
}

// ---- benign search-miss detection ----

// Returns true when a search tool (`rg`, `grep`, `egrep`, `fgrep`, `pgrep`, `git grep`,
// `git diff --quiet`) failed purely with an exit-1 "no match" rather than a real error.
@(private = "package")
tool_calls_is_benign_search_miss :: proc(is_search_cmd: bool, out_text: string) -> bool {
	if !is_search_cmd do return false
	trimmed := strings.trim_space(out_text)
	if trimmed == "" do return true

	low := strings.to_lower(trimmed, context.temp_allocator)
	for bad in ([]string{
		"read-only session", "mutating commands are not allowed",
		"enoent", "no such file", "permission denied",
		"not a directory", "is a directory", "cannot open", "cannot read",
		"invalid option", "unrecognized option", "unknown option", "unknown flag",
		"unexpected argument", "regex", "fatal:", "usage:",
		"timed out", "killed", "segfault", "command not found",
		"error:", "panic:", "traceback",
		"exit code 2", "status 2", "code 2",
		"exit code 126", "status 126", "exit code 127", "status 127",
	}) {
		if strings.contains(low, bad) do return false
	}

	// Empty-output / exit-1 wrapper messages emitted by harnesses.
	if strings.contains(low, "no match") ||
	   strings.contains(low, "exit code 1") ||
	   strings.contains(low, "exited with code 1") ||
	   strings.contains(low, "exited with status 1") ||
	   strings.contains(low, "(no output)") {
		return true
	}
	return false
}

// ---- error signature normalization (fallback-first + small data-driven family table) ----

// Data-driven canonical error families. Each entry exists ONLY where the general token-stripping
// fallback would otherwise either split one root cause into many signatures ("anti-split") or
// collapse distinct failures ("anti-merge"). Zero user-specific strings.
@(private = "file")
Err_Sig_Family :: struct {
	name:      string, // canonical suffix after `<tool>:`
	needles:   []string, // all needles must appear (case-insensitive) in diagnostic text
	any_of:    []string, // if non-empty, at least one must appear (case-insensitive)
	override_tool: string, // optional fixed prefix ("" = use call's tool_name)
	rationale: string, // anti-split | anti-merge
}

@(private = "package")
ERR_SIG_FAMILIES := [?]Err_Sig_Family{
	// anti-split: read-only guard wording may vary slightly across versions/extensions
	{name = "read_only_blocked", needles = {"read-only session", "mutating commands"}, rationale = "anti-split"},
	// anti-split: different utilities prefix ENOENT differently (`ls: <path>: No such file` vs `ENOENT: ..., access '<path>'`)
	{name = "enoent", any_of = {"enoent", "no such file or directory"}, rationale = "anti-split"},
	// anti-split: wrong Python interpreter/venv fails with a different module name each time
	{name = "python_import_error", any_of = {"modulenotfounderror:", "importerror:"}, rationale = "anti-split"},
	// anti-split: timeout messages vary by elapsed duration and phrasing
	{name = "timeout", any_of = {"command timed out", "timed out after"}, rationale = "anti-split"},
	// anti-split: BSD sed -i syntax error includes varying line numbers, script text, and failing character code
	{name = "sed_invalid_command", needles = {"sed:", "invalid command code"}, rationale = "anti-split"},
	// anti-split: cwd deleted after worktree removal
	{name = "cwd_missing", needles = {"working directory no longer exists"}, rationale = "anti-split"},
	// anti-split: exact-match edit failure wording varies across harnesses (`Could not find the exact text` vs `old_string not found`)
	{name = "text_not_found", any_of = {"could not find the exact text", "old_string not found", "exact match not found"}, override_tool = "edit", rationale = "anti-split"},
	// anti-split: C/C++/ObjC compiler & linker errors vary by symbol/object filename
	{name = "compiler_linker_error", any_of = {"clang: error:", "undefined symbols for architecture", "ld: symbol(s) not found"}, rationale = "anti-split"},
}

@(private = "file")
tc_strip_ansi_and_xml :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	i := 0
	for i < len(s) {
		// Strip ANSI CSI sequences: ESC [ ... final_byte
		if s[i] == 0x1b && i + 1 < len(s) && s[i + 1] == '[' {
			i += 2
			for i < len(s) && !(s[i] >= 0x40 && s[i] <= 0x7e) do i += 1
			if i < len(s) do i += 1
			continue
		}
		// Strip known XML error wrapper tags (e.g. <tool_use_error>, </tool_use_error>)
		if s[i] == '<' {
			rest := s[i:]
			if strings.has_prefix(rest, "<tool_use_error>") {
				i += len("<tool_use_error>")
				continue
			}
			if strings.has_prefix(rest, "</tool_use_error>") {
				i += len("</tool_use_error>")
				continue
			}
		}
		strings.write_byte(&b, s[i])
		i += 1
	}
	return strings.trim_space(strings.to_string(b))
}

// Picks the single most diagnostic line from redacted tool error output.
// For Python tracebacks, prefers the final exception line (e.g. `ModuleNotFoundError: ...`,
// `SyntaxError: ...`, `ValueError: ...`).
@(private = "package")
tool_calls_pick_error_line :: proc(red_out: string) -> string {
	if red_out == "" do return ""
	saw_traceback := false
	last_non_empty := ""
	first_non_empty := ""
	best_diag := ""

	it := red_out
	for raw in strings.split_lines_iterator(&it) {
		t := tc_strip_ansi_and_xml(raw)
		if t == "" do continue
		if first_non_empty == "" do first_non_empty = t
		last_non_empty = t
		low := strings.to_lower(t, context.temp_allocator)
		if strings.contains(low, "traceback (most recent call last)") {
			saw_traceback = true
			continue
		}
		if best_diag == "" {
			for kw in ([]string{
				"read-only session", "no such tool available", "working directory no longer exists",
				"could not find the exact text", "old_string not found",
				"enoent", "no such file or directory", "permission denied",
				"modulenotfounderror", "importerror", "syntaxerror",
				"invalid command code", "timed out", "no running task",
				"fatal:", "error:", "clang: error:", "undefined symbols",
				"panic:", "exception", "failed", "cannot ", "unable to", "not found", "invalid ",
			}) {
				if strings.contains(low, kw) {
					best_diag = t
					break
				}
			}
		}
	}

	if saw_traceback && last_non_empty != "" {
		// If the final line is just a harness exit-code trailer, prefer the prior exception line.
		last_low := strings.to_lower(last_non_empty, context.temp_allocator)
		if strings.has_prefix(last_low, "command exited with") || strings.has_prefix(last_low, "exit code") {
			prev := ""
			it2 := red_out
			for raw in strings.split_lines_iterator(&it2) {
				t := tc_strip_ansi_and_xml(raw)
				if t == "" do continue
				if t == last_non_empty do break
				prev = t
			}
			if prev != "" do return prev
		}
		return last_non_empty
	}
	if best_diag != "" do return best_diag
	return first_non_empty
}

@(private = "file")
tc_is_hex :: proc(c: u8) -> bool {
	return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
}

@(private = "file")
tc_is_uuid_at :: proc(s: string, pos: int) -> bool {
	if pos + 36 > len(s) do return false
	for k in 0 ..< 36 {
		c := s[pos + k]
		if k == 8 || k == 13 || k == 18 || k == 23 {
			if c != '-' do return false
		} else if !tc_is_hex(c) {
			return false
		}
	}
	return true
}

// Strong general token-stripping normalizer: replaces UUIDs, paths, long/path quoted payloads,
// task IDs (`sh1`, `wk2`), hex literals/hashes, and numbers with canonical placeholders.
@(private = "package")
tool_calls_normalize_err_fallback :: proc(tool_name, op_class, diag_line: string, alloc := context.temp_allocator) -> string {
	clean := tc_strip_ansi_and_xml(diag_line)
	b := strings.builder_make(context.temp_allocator)

	i := 0
	in_ws := false
	write_tok :: proc(b: ^strings.Builder, tok: string, in_ws: ^bool) {
		strings.write_string(b, tok)
		in_ws^ = false
	}

	for i < len(clean) && strings.builder_len(b) < TOOL_ERR_SIG_MAX_BYTES * 2 {
		c := clean[i]
		// Collapse whitespace
		if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
			if !in_ws && strings.builder_len(b) > 0 {
				strings.write_byte(&b, ' ')
				in_ws = true
			}
			i += 1
			continue
		}

		// UUID: 8-4-4-4-12
		if tc_is_uuid_at(clean, i) {
			write_tok(&b, "<uuid>", &in_ws)
			i += 36
			continue
		}

		// Quoted strings: replace if >20 chars, contains '/', or is a UUID.
		if c == '"' || c == '\'' {
			q := c
			j := i + 1
			for j < len(clean) && clean[j] != q {
				if clean[j] == '\\' && j + 1 < len(clean) {
					j += 2
					continue
				}
				j += 1
			}
			if j < len(clean) {
				inner := clean[i + 1:j]
				if len(inner) > 20 || strings.index_byte(inner, '/') >= 0 || strings.index_byte(inner, '\\') >= 0 || tc_is_uuid_at(inner, 0) {
					write_tok(&b, "<str>", &in_ws)
					i = j + 1
					continue
				}
			}
		}

		// Filesystem paths starting with `/`, `~/`, `./`, `../`
		at_boundary := i == 0 || clean[i - 1] == ' ' || clean[i - 1] == '\t' || clean[i - 1] == '\'' || clean[i - 1] == '"' || clean[i - 1] == '(' || clean[i - 1] == '=' || clean[i - 1] == ':'
		if at_boundary && (c == '/' ||
		   (c == '~' && i + 1 < len(clean) && clean[i + 1] == '/') ||
		   (c == '.' && i + 1 < len(clean) && clean[i + 1] == '/') ||
		   (c == '.' && i + 2 < len(clean) && clean[i + 1] == '.' && clean[i + 2] == '/')) {
			j := i
			for j < len(clean) {
				ch := clean[j]
				if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' || ch == '\'' || ch == '"' || ch == ')' || ch == ']' || ch == ',' || ch == ';' {
					break
				}
				if ch == ':' && (j + 1 >= len(clean) || clean[j + 1] == ' ' || (clean[j + 1] >= '0' && clean[j + 1] <= '9')) {
					break
				}
				j += 1
			}
			if j > i + 1 {
				write_tok(&b, "<path>", &in_ws)
				i = j
				continue
			}
		}

		// Task / shell handle IDs (`sh1`, `sh42`, `wk3`) at word boundary
		if at_boundary && i + 2 < len(clean) &&
		   ((clean[i] == 's' && clean[i + 1] == 'h') || (clean[i] == 'w' && clean[i + 1] == 'k')) &&
		   (clean[i + 2] >= '0' && clean[i + 2] <= '9') {
			j := i + 2
			for j < len(clean) && clean[j] >= '0' && clean[j] <= '9' do j += 1
			if j == len(clean) || !((clean[j] >= 'a' && clean[j] <= 'z') || (clean[j] >= 'A' && clean[j] <= 'Z') || clean[j] == '_') {
				write_tok(&b, "<task>", &in_ws)
				i = j
				continue
			}
		}

		// Hex literal 0x...
		if at_boundary && c == '0' && i + 2 < len(clean) && (clean[i + 1] == 'x' || clean[i + 1] == 'X') && tc_is_hex(clean[i + 2]) {
			j := i + 2
			for j < len(clean) && tc_is_hex(clean[j]) do j += 1
			write_tok(&b, "<hex>", &in_ws)
			i = j
			continue
		}

		// Standalone hex hash (>= 7 hex chars containing both digit and a-f, or >= 12 hex chars)
		if at_boundary && tc_is_hex(c) {
			j := i
			has_dig := false
			has_af := false
			for j < len(clean) && tc_is_hex(clean[j]) {
				if clean[j] >= '0' && clean[j] <= '9' do has_dig = true
				else do has_af = true
				j += 1
			}
			word_end := j == len(clean) || !((clean[j] >= 'g' && clean[j] <= 'z') || (clean[j] >= 'G' && clean[j] <= 'Z') || clean[j] == '_')
			if word_end && ((j - i >= 7 && has_dig && has_af) || j - i >= 12) {
				write_tok(&b, "<hex>", &in_ws)
				i = j
				continue
			}
		}

		// Numbers (including line:col pairs)
		if c >= '0' && c <= '9' {
			prev_word := i > 0 && ((clean[i - 1] >= 'a' && clean[i - 1] <= 'z') || (clean[i - 1] >= 'A' && clean[i - 1] <= 'Z') || clean[i - 1] == '_')
			if !prev_word {
				j := i
				for j < len(clean) && ((clean[j] >= '0' && clean[j] <= '9') || clean[j] == '.') do j += 1
				write_tok(&b, "<n>", &in_ws)
				i = j
				continue
			}
		}

		// Lowercase ASCII
		if c >= 'A' && c <= 'Z' do c += 32
		strings.write_byte(&b, c)
		in_ws = false
		i += 1
	}

	norm := strings.trim(strings.to_string(b), " \t.:;-")

	// Bare exit-code / empty messages keep `op_class` so distinct failing scripts/commands never merge!
	is_bare_exit := norm == "" ||
		norm == "command exited with code <n>" ||
		norm == "command exited with status <n>" ||
		norm == "exited with code <n>" ||
		norm == "exited with status <n>" ||
		norm == "exit code <n>" ||
		norm == "exit status <n>" ||
		norm == "process exited with code <n>" ||
		strings.has_prefix(norm, "command failed with exit code <n>") ||
		strings.has_prefix(norm, "command exited with code <n>")
	if is_bare_exit {
		prefix := op_class != "" ? op_class : tool_name
		return strings.clone(cut_utf8(fmt.tprintf("%s:exit_nonzero", prefix), TOOL_ERR_SIG_MAX_BYTES), alloc)
	}

	// Preserve `no such tool available: <tool>` cleanly without merging different missing tools.
	if idx := strings.index(norm, "no such tool available:"); idx >= 0 {
		rest := strings.trim_space(norm[idx + len("no such tool available:"):])
		if sp := strings.index_any(rest, " \t,;."); sp >= 0 do rest = rest[:sp]
		if rest != "" {
			return strings.clone(cut_utf8(fmt.tprintf("tool_use_error:no_such_tool:%s", rest), TOOL_ERR_SIG_MAX_BYTES), alloc)
		}
	}

	return strings.clone(cut_utf8(fmt.tprintf("%s:%s", tool_name, norm), TOOL_ERR_SIG_MAX_BYTES), alloc)
}

// Normalizes redacted tool error output into a stable `err_sig` and short redacted `sample_line`.
@(private = "package")
tool_calls_normalize_error :: proc(
	tool_name, op_class, raw_out: string,
	secret_redacted: bool,
	alloc := context.temp_allocator,
) -> (err_sig: string, sample_line: string) {
	bounded := memory_tool_bound_output(raw_out)
	red_out := bounded != "" ? memory_redact(bounded, context.temp_allocator) : ""
	diag := tool_calls_pick_error_line(red_out)

	if !secret_redacted && diag != "" {
		sample_line = strings.clone(cut_utf8(memory_sanitize_title(diag, context.temp_allocator), TOOL_SAMPLE_MAX_BYTES), alloc)
	}

	// Check data-driven canonical families on the diagnostic line (and full bounded error text for multi-line matches).
	low_diag := strings.to_lower(diag, context.temp_allocator)
	low_full := red_out != "" ? strings.to_lower(cut_utf8(red_out, 2048), context.temp_allocator) : ""
	for fam in ERR_SIG_FAMILIES {
		matched := true
		for nd in fam.needles {
			if !strings.contains(low_diag, nd) && !strings.contains(low_full, nd) {
				matched = false
				break
			}
		}
		if matched && len(fam.any_of) > 0 {
			any_ok := false
			for nd in fam.any_of {
				if strings.contains(low_diag, nd) || strings.contains(low_full, nd) {
					any_ok = true
					break
				}
			}
			matched = any_ok
		}
		if matched {
			prefix := fam.override_tool != "" ? fam.override_tool : tool_name
			err_sig = strings.clone(cut_utf8(fmt.tprintf("%s:%s", prefix, fam.name), TOOL_ERR_SIG_MAX_BYTES), alloc)
			return err_sig, sample_line
		}
	}

	err_sig = tool_calls_normalize_err_fallback(tool_name, op_class, diag, alloc)
	return err_sig, sample_line
}

// ---- tracker recording helpers called by transcript parsers ----

@(private = "package")
tool_tracker_record_call :: proc(
	tr: ^Tool_Call_Tracker,
	call_id, raw_tool_name: string,
	inp: json.Value,
	call_ts_ms: i64,
	turn_batch_n: int,
	turn_idx: int,
	model: string,
) {
	if call_id == "" do return
	canon_name, is_bridge_prefix := tool_calls_canonical_name(raw_tool_name, tr.alloc)
	if is_bridge_prefix do tr.has_bridge_tools = true

	op_class, arg_hash, is_polling, is_search_cmd, secret_redacted := tool_calls_classify_op(
		canon_name, inp, tr.home, tr.real_home, tr.alloc,
	)

	if len(tr.pending) >= STATS_CALL_MAP_CAP {
		clear(&tr.pending)
	}
	tr.pending[strings.clone(call_id, tr.alloc)] = Pending_Call_Meta{
		call_ts_ms      = call_ts_ms,
		turn_batch_n    = max(turn_batch_n, 1),
		turn_idx        = turn_idx,
		model           = model != "" ? strings.clone(model, tr.alloc) : "",
		tool_name       = canon_name,
		op_class        = op_class,
		arg_hash        = arg_hash,
		is_polling      = is_polling,
		is_search_cmd   = is_search_cmd,
		secret_redacted = secret_redacted,
		call_id_hash    = tool_calls_hash64(call_id),
		is_bridge_id    = len(call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN,
	}
}

// Records a tool result in `tr` and returns `(is_actionable_error, is_benign_miss)` so the caller's
// `stats_record_tool_result` can exclude benign search misses from `session_stats.max_err_streak`.
@(private = "package")
tool_tracker_record_result :: proc(
	tr: ^Tool_Call_Tracker,
	call_id, fallback_tool_name: string,
	raw_is_err: bool,
	out_text: string,
	result_ts_ms: i64,
	turn_idx: int,
	fallback_model: string,
	codex_mode := false,
) -> (is_actionable_err: bool, is_benign_miss: bool) {
	meta: Pending_Call_Meta
	has_meta := false
	if call_id != "" {
		if m, ok := tr.pending[call_id]; ok {
			meta = m
			has_meta = true
			delete_key(&tr.pending, call_id)
		}
	}
	if !has_meta {
		canon_name, is_bridge_prefix := tool_calls_canonical_name(fallback_tool_name, tr.alloc)
		if is_bridge_prefix do tr.has_bridge_tools = true
		meta = Pending_Call_Meta{
			turn_idx     = turn_idx,
			model        = fallback_model != "" ? strings.clone(fallback_model, tr.alloc) : "",
			tool_name    = canon_name,
			op_class     = canon_name,
			call_id_hash = tool_calls_hash64(call_id),
			is_bridge_id = len(call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN,
		}
	}

	err_raw := raw_is_err || (codex_mode ? stats_codex_output_looks_error(out_text) : review_output_looks_error(out_text))
	if err_raw && tool_calls_is_benign_search_miss(meta.is_search_cmd, out_text) {
		is_benign_miss = true
		is_actionable_err = false
	} else {
		is_actionable_err = err_raw
	}

	err_sig := ""
	sample_line := ""
	if is_actionable_err {
		err_sig, sample_line = tool_calls_normalize_error(meta.tool_name, meta.op_class, out_text, meta.secret_redacted, tr.alloc)
	}

	// Consecutive identical-arg failing run (`retry_pos`).
	retry_pos := 0
	if is_actionable_err {
		if meta.arg_hash != 0 &&
		   tr.cur_retry_pos > 0 &&
		   meta.tool_name == tr.last_fail_tool &&
		   meta.op_class == tr.last_fail_op &&
		   meta.arg_hash == tr.last_fail_arg {
			tr.cur_retry_pos += 1
		} else {
			tr.cur_retry_pos = 1
			tr.last_fail_tool = meta.tool_name
			tr.last_fail_op = meta.op_class
			tr.last_fail_arg = meta.arg_hash
		}
		retry_pos = tr.cur_retry_pos
	} else {
		tr.cur_retry_pos = 0
		tr.last_fail_tool = ""
		tr.last_fail_op = ""
		tr.last_fail_arg = 0
	}

	// Reliable wall-clock duration: single-tool turn only, 0..2h sanity bound.
	dur_ms: i64 = -1
	dur_rel := false
	if has_meta && meta.call_ts_ms > 0 && result_ts_ms >= meta.call_ts_ms {
		d := result_ts_ms - meta.call_ts_ms
		dur_ms = d
		if meta.turn_batch_n == 1 && d <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
			dur_rel = true
		}
	}

	eff_ts := result_ts_ms > 0 ? result_ts_ms : meta.call_ts_ms
	if tr.past_gap && eff_ts > 0 {
		if tr.tail_min_ts_ms == 0 || eff_ts < tr.tail_min_ts_ms {
			tr.tail_min_ts_ms = eff_ts
		}
	}

	eff_model := meta.model != "" ? meta.model : fallback_model
	if eff_model != "" && meta.model == "" {
		eff_model = strings.clone(eff_model, tr.alloc)
	}

	append(&tr.rows, Tool_Call_Row{
		ts_ms           = eff_ts,
		call_id_hash    = meta.call_id_hash,
		is_bridge_id    = meta.is_bridge_id,
		model           = eff_model,
		tool_name       = meta.tool_name,
		op_class        = meta.op_class,
		arg_hash        = meta.arg_hash,
		is_error        = is_actionable_err,
		is_benign_err   = is_benign_miss,
		err_sig         = err_sig,
		sample_line     = sample_line,
		duration_ms     = dur_ms,
		dur_reliable    = dur_rel,
		retry_pos       = retry_pos,
		turn_idx        = has_meta ? meta.turn_idx : turn_idx,
		is_polling      = meta.is_polling,
		in_tail_section = tr.past_gap,
	})

	// Bound one parse pass to the most recent `tool_calls_max_per_parse` calls.
	cap_n := tool_calls_max_per_parse
	if cap_n > 0 && len(tr.rows) > cap_n * 2 {
		drop := len(tr.rows) - cap_n
		copy(tr.rows[:], tr.rows[drop:])
		resize(&tr.rows, cap_n)
	}
	return is_actionable_err, is_benign_miss
}

// Finalizes per-parse cap (keeping most recent `tool_calls_max_per_parse` rows).
@(private = "package")
tool_tracker_finalize :: proc(tr: ^Tool_Call_Tracker) {
	cap_n := tool_calls_max_per_parse
	if cap_n > 0 && len(tr.rows) > cap_n {
		drop := len(tr.rows) - cap_n
		copy(tr.rows[:], tr.rows[drop:])
		resize(&tr.rows, cap_n)
	}
}

// Records between-turn human wait gaps (30s..2h) in top-level sessions.
@(private = "package")
tool_tracker_record_user_turn :: proc(tr: ^Tool_Call_Tracker, ts_ms: i64, is_subagent: bool) {
	if is_subagent || ts_ms <= 0 do return
	if tr.last_asst_ts_ms > 0 && ts_ms > tr.last_asst_ts_ms {
		gap := ts_ms - tr.last_asst_ts_ms
		if gap >= TOOL_USER_WAIT_MIN_MS && gap <= TOOL_USER_WAIT_MAX_MS {
			tr.user_wait_ms += gap
			tr.user_wait_gaps += 1
		}
	}
	tr.last_asst_ts_ms = 0
}

@(private = "package")
tool_tracker_record_asst_turn :: proc(tr: ^Tool_Call_Tracker, ts_ms: i64, has_tool_calls: bool, stop_error: bool, err_msg: string) {
	if !has_tool_calls && ts_ms > 0 {
		tr.last_asst_ts_ms = ts_ms
	}
	if stop_error {
		tr.ended_in_error = true
		sig, _ := tool_calls_normalize_error("session", "session", err_msg != "" ? err_msg : "session ended in error", false, tr.alloc)
		tr.end_error_sig = sig
	} else {
		tr.ended_in_error = false
		tr.end_error_sig = ""
	}
}

@(private = "package")
tool_tracker_record_compaction :: proc(tr: ^Tool_Call_Tracker, tokens_before: i64, summary_text: string) {
	if tokens_before > TOOL_COMPACTION_STUB_MAX_TOKENS do return
	if strings.has_prefix(strings.trim_space(summary_text), "This conversation is held by Google Antigravity") {
		return
	}
	tr.compaction_count += 1
}
