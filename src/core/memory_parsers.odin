package core

// Transcript JSONL parsers for Atlas FTS5 search & session_stats (src/core/memory_index.odin):
//   - Claude Code:  <claude_dir>/projects/<slug>/*.jsonl
//   - pi:           <pi_agent_dir>/sessions/<encoded-cwd>/<timestamp>_<id>.jsonl
//   - Codex:        <codex_home>/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl
//   - Copilot CLI:  <copilot_home>/session-state/<uuid>/events.jsonl
//
// All parsers run inside the per-source scratch arena (context.temp_allocator bound to scratch),
// open regular non-symlink files via memory_open_regular_fd (O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC,
// S_ISREG, canonical root check, credential inode check), skip corrupt/oversized lines safely,
// and redact every turn with memory_redact BEFORE splitting into bounded chunks.
//
// Transcripts <= memory_max_transcript_bytes (16 MB) produce both FTS chunks and session_stats.
// Transcripts between memory_max_transcript_bytes (16 MB) and memory_max_stats_stream_bytes
// (64 MB) stream-scan in fixed line/chunk buffers to record session_stats while skipping FTS text
// chunks. Transcripts > memory_max_stats_stream_bytes (64 MB) scan the bounded 64 KiB leading
// header plus the recent 16 MiB tail (aligned on a JSONL line boundary) for session_stats so long
// loop-heavy sessions are never blind-spotted.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:mem/virtual"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"
import jg "../jsonguard"
import "../zstd"

// Per-session directly observable counters stored in memory-index.db's session_stats table.
// Zero prompt or tool output text is ever stored here.
@(private = "package")
Session_Stats_Row :: struct {
	valid:                     bool,
	harness:                   string,
	project_root:              string,
	model:                     string,
	title:                     string,
	date_ts:                   i64,
	turn_count:                int,  // prose user+assistant turns; -1 when >64 MB partial scan ran
	chunks_complete:           bool, // true iff collect_turns && !chunks_truncated && skipped_oversized_lines == 0
	skipped_oversized_lines:   int,
	tool_calls:                int,
	max_err_streak:            int,
	max_identical_call_streak: int,
	interrupts:                int,
	failed_then_succeeded:     int,
	repeated_prompts:          int,
	papercut_count:            int,
	episode_summary:           string, // deterministic $0 1-line summary (<= 200B, redacted, non-secret basenames only)
	ended_in_error:            bool,
	end_error_sig:             string,
	compaction_count:          int,
	user_wait_ms:              i64,
	user_wait_gaps:            int,
	agent_role:                string,
	input_tokens:              i64,
	output_tokens:             i64,
	cache_read_tokens:         i64,
	cost_usd:                  f64,
	duration_ms:               i64,
	outcome:                   string,
	partial_scan:              bool,
	tail_min_ts_ms:            i64,
	tool_call_rows:            [dynamic]Tool_Call_Row,
}

@(private = "file")
Memory_Turn :: struct {
	idx:  int,
	date: string,
	role: string, // "user" or "assistant"
	text: string,
}

@(private = "file")
Memory_Tool_Turn :: struct {
	turn_idx: int,    // prose-anchored turn index (0 if before turn 1)
	date:     string,
	body:     string, // redacted, bounded "Tool <name>: ..."
	is_error: bool,
}

@(private = "file")
Pending_Tool_Call :: struct {
	name:           string,
	arg_sig:        string, // redacted compact command/target signature (<= 240B)
	suppressed:     bool,   // true for read/list tools, secret paths, or denied secret shell commands
	is_high_signal: bool,
	is_sql:         bool,
	is_build_test:  bool,
}

@(private = "file")
TOOL_ERR_ARG_MAX_BYTES :: 200
@(private = "file")
TOOL_ERR_OUT_MAX_BYTES :: 360
@(private = "file")
TOOL_SIG_MAX_BYTES :: 240
@(private = "file")
TOOL_SUMMARY_MAX_BYTES :: 200

// Checks whether a token/path references a secret/credential file or directory.
// Pure (reads NO core globals or env vars), safe on the background sync worker.
@(private = "package")
memory_tool_path_is_secret :: proc(raw_tok, home, real_home: string) -> bool {
	check_one :: proc(raw, home, real_home: string) -> bool {
		t := strings.trim(raw, " \t\r\n\"'`()[]{},;:!?<>")
		t = strings.trim_right(t, ".")
		t = strings.trim_right(t, " \t\r\n\"'`()[]{},;:!?<>")
		if t == "" do return false

		expanded := t
		if home != "" && (t == "~" || strings.has_prefix(t, "~/")) {
			ht := strings.trim_right(home, "/")
			expanded = len(t) == 1 ? ht : strings.concatenate({ht, t[1:]}, context.temp_allocator)
		}
		if memory_is_secret_path_pure(expanded, home, real_home) do return true

		norm, _ := strings.replace_all(expanded, "\\", "/", context.temp_allocator)
		low := strings.to_lower(norm, context.temp_allocator)
		if strings.contains(low, "/library/keychains/") do return true
		if strings.has_suffix(low, "/.docker/config.json") || low == ".docker/config.json" do return true
		if strings.has_suffix(low, "/.config/gh/hosts.yml") || low == ".config/gh/hosts.yml" do return true

		for seg in strings.split(low, "/", context.temp_allocator) {
			switch seg {
			case ".ssh", ".aws", ".gnupg", ".kube":
				return true
			}
		}

		base := strings.to_lower(filepath.base(norm), context.temp_allocator)
		switch base {
		case ".env", ".envrc", ".netrc", ".npmrc", ".pypirc", ".htpasswd", ".git-credentials", ".pgpass",
		     "auth.json", "credentials.json", ".credentials.json", "tokens.json", "secrets.json",
		     ".claude.json", "oauth_creds.json", "acp_token.json", "google_accounts.json", "mcp-auth.json":
			return true
		}
		if strings.has_prefix(base, ".env.") || strings.has_prefix(base, ".claude.json.") do return true
		for pre in ([]string{"id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"}) {
			if strings.has_prefix(base, pre) do return true
		}
		for ext in ([]string{".env", ".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".keychain", ".keychain-db"}) {
			if strings.has_suffix(base, ext) do return true
		}
		return false
	}

	if check_one(raw_tok, home, real_home) do return true
	if eq := strings.index_byte(raw_tok, '='); eq >= 0 && eq + 1 < len(raw_tok) {
		if check_one(raw_tok[eq + 1:], home, real_home) do return true
	}
	return false
}

// Splits a shell command quote-aware into top-level segments (on `;`, `&&`, `||`, `|`, `&`, `\n`)
// and also extracts inner `$(...)` and backtick subshell commands (even inside double quotes).
@(private = "package")
memory_shell_extract_segments :: proc(cmd: string, out: ^[dynamic]string, depth := 0) {
	if cmd == "" || depth > 4 do return
	quote: u8 = 0
	start := 0
	i := 0
	push_seg :: proc(out: ^[dynamic]string, s: string) {
		t := strings.trim_space(s)
		if t != "" do append(out, t)
	}
	for i < len(cmd) {
		ch := cmd[i]
		if quote == '\'' {
			if ch == '\'' do quote = 0
			i += 1
			continue
		}
		if ch == '\\' && i + 1 < len(cmd) {
			i += 2
			continue
		}
		// Extract $(...) subshells both unquoted and inside double quotes.
		if ch == '$' && i + 1 < len(cmd) && cmd[i + 1] == '(' {
			j := i + 2
			nest := 1
			sq_in: u8 = 0
			for j < len(cmd) && nest > 0 {
				c2 := cmd[j]
				if sq_in == '\'' {
					if c2 == '\'' do sq_in = 0
					j += 1
					continue
				}
				if c2 == '\\' && j + 1 < len(cmd) { j += 2; continue }
				if sq_in == '"' {
					if c2 == '"' do sq_in = 0
					j += 1
					continue
				}
				if c2 == '\'' || c2 == '"' { sq_in = c2; j += 1; continue }
				if c2 == '(' do nest += 1
				else if c2 == ')' do nest -= 1
				j += 1
			}
			end_inner := nest == 0 ? j - 1 : j
			if end_inner > i + 2 {
				memory_shell_extract_segments(cmd[i + 2:end_inner], out, depth + 1)
			}
			i = j
			continue
		}
		// Extract `...` backtick subshells both unquoted and inside double quotes.
		if ch == '`' {
			j := i + 1
			for j < len(cmd) {
				if cmd[j] == '\\' && j + 1 < len(cmd) { j += 2; continue }
				if cmd[j] == '`' do break
				j += 1
			}
			if j > i + 1 {
				memory_shell_extract_segments(cmd[i + 1:j], out, depth + 1)
			}
			i = j < len(cmd) ? j + 1 : j
			continue
		}
		if quote == '"' {
			if ch == '"' do quote = 0
			i += 1
			continue
		}
		if ch == '\'' || ch == '"' {
			quote = ch
			i += 1
			continue
		}
		if ch == ';' || ch == '\n' {
			push_seg(out, cmd[start:i])
			i += 1
			start = i
			continue
		}
		if ch == '|' {
			step := (i + 1 < len(cmd) && cmd[i + 1] == '|') ? 2 : 1
			push_seg(out, cmd[start:i])
			i += step
			start = i
			continue
		}
		if ch == '&' {
			// Skip fd redirections like 2>&1 or >&2
			if i > 0 && (cmd[i - 1] == '>' || cmd[i - 1] == '<') {
				i += 1
				continue
			}
			step := (i + 1 < len(cmd) && cmd[i + 1] == '&') ? 2 : 1
			push_seg(out, cmd[start:i])
			i += step
			start = i
			continue
		}
		i += 1
	}
	push_seg(out, cmd[start:])
}

// Quote-aware tokenizer for a single shell segment.
@(private = "package")
memory_shell_tokenize :: proc(seg: string) -> [dynamic]string {
	toks := make([dynamic]string, 0, 8, context.temp_allocator)
	cur := strings.builder_make(context.temp_allocator)
	quote: u8 = 0
	has_tok := false
	for i := 0; i < len(seg); i += 1 {
		ch := seg[i]
		if quote != 0 {
			if ch == '\\' && quote == '"' && i + 1 < len(seg) {
				strings.write_byte(&cur, seg[i + 1])
				has_tok = true
				i += 1
				continue
			}
			if ch == quote { quote = 0; continue }
			strings.write_byte(&cur, ch)
			has_tok = true
			continue
		}
		if ch == '\\' && i + 1 < len(seg) {
			strings.write_byte(&cur, seg[i + 1])
			has_tok = true
			i += 1
			continue
		}
		if ch == '\'' || ch == '"' { quote = ch; has_tok = true; continue }
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
			if has_tok {
				append(&toks, strings.clone(strings.to_string(cur), context.temp_allocator))
				strings.builder_reset(&cur)
				has_tok = false
			}
			continue
		}
		strings.write_byte(&cur, ch)
		has_tok = true
	}
	if has_tok {
		append(&toks, strings.clone(strings.to_string(cur), context.temp_allocator))
	}
	return toks
}

// Skips leading VAR=VAL env assignments and shell wrappers (sudo, command, builtin, nohup, time, exec, xargs, timeout)
// to locate the effective command token index. Does NOT strip `env` so bare/wrapped `env` is always checked.
@(private = "package")
memory_shell_cmd_start_idx :: proc(toks: []string) -> int {
	i := 0
	for i < len(toks) {
		tok := toks[i]
		if tok == "" { i += 1; continue }
		// Skip leading VAR=VAL assignments
		if eq := strings.index_byte(tok, '='); eq > 0 && !strings.has_prefix(tok, "-") && !strings.has_prefix(tok, "/") && !strings.has_prefix(tok, ".") {
			i += 1
			continue
		}
		sl := strings.last_index_byte(tok, '/')
		base := strings.to_lower(sl >= 0 ? tok[sl + 1:] : tok, context.temp_allocator)
		switch base {
		case "sudo", "doas":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if f == "--" do break
				if (f == "-u" || f == "-g" || f == "-C" || f == "-p" || f == "-r" || f == "-t") && i < len(toks) {
					i += 1
				}
			}
			continue
		case "nice":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if f == "--" do break
				if (f == "-n" || f == "--adjustment") && i < len(toks) do i += 1
			}
			continue
		case "stdbuf":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if f == "--" do break
				if (f == "-i" || f == "-o" || f == "-e" || f == "--input" || f == "--output" || f == "--error") && i < len(toks) do i += 1
			}
			continue
		case "command", "builtin", "nohup", "time", "exec", "xargs":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if f == "--" do break
			}
			continue
		case "timeout":
			i += 1
			for i < len(toks) && strings.has_prefix(toks[i], "-") {
				f := toks[i]
				i += 1
				if f == "--" do break
				if (f == "-k" || f == "-s") && i < len(toks) do i += 1
			}
			if i < len(toks) do i += 1 // duration
			continue
		}
		break
	}
	return i
}

// Losslessly serializes one POSIX argv element so `memory_shell_tokenize` (and `tc_tokenize_shell`)
// round-trips every argv verbatim regardless of spaces, quotes, empty strings, or metacharacters.
@(private = "package")
memory_shell_quote_arg :: proc(b: ^strings.Builder, s: string) {
	if s == "" {
		strings.write_string(b, "''")
		return
	}
	safe := true
	for i in 0 ..< len(s) {
		c := s[i]
		is_safe := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
			c == '_' || c == '.' || c == '/' || c == ':' || c == '-' || c == '+' ||
			c == '@' || c == ',' || c == '=' || c == '%' || c == '~'
		if !is_safe {
			safe = false
			break
		}
	}
	if safe {
		strings.write_string(b, s)
		return
	}
	strings.write_byte(b, '\'')
	for i in 0 ..< len(s) {
		if s[i] == '\'' {
			strings.write_string(b, "'\\''")
		} else {
			strings.write_byte(b, s[i])
		}
	}
	strings.write_byte(b, '\'')
}

// Extracts the inner command from POSIX shell `-c` / `--command[=...]` (and fish `-C` / `--init-command[=...]`).
// Scans leading `-`/`+` options only and stops at the first positional operand so script arguments
// like `bash scripts/deploy.sh -c export` never false-positive.
// When `is_fish == true` and `all_cmds != nil`, every extracted fish command (`-C`, `--init-command`,
// `-c`, `--command`) is appended in order so callers can walk each independently.
@(private = "package")
memory_shell_extract_dash_c_cmd :: proc(args: []string, is_fish := false, all_cmds: ^[dynamic]string = nil) -> string {
	saw_dash_c := false
	local_cmds: [dynamic]string
	local_cmds.allocator = context.temp_allocator
	out_cmds := all_cmds != nil ? all_cmds : &local_cmds
	i := 0
	for i < len(args) {
		a := args[i]
		if a == "--" || a == "-" {
			i += 1
			break
		}
		if a == "" || (a[0] != '-' && a[0] != '+') {
			break
		}
		if a == "--command" {
			cmd := i + 1 < len(args) ? args[i + 1] : ""
			if is_fish {
				if cmd != "" do append(out_cmds, cmd)
				i += 2
				continue
			}
			return cmd
		}
		if strings.has_prefix(a, "--command=") {
			cmd := a[len("--command="):]
			if is_fish {
				if cmd != "" do append(out_cmds, cmd)
				i += 1
				continue
			}
			return cmd
		}
		if is_fish {
			if a == "--init-command" {
				if i + 1 < len(args) {
					if args[i + 1] != "" do append(out_cmds, args[i + 1])
					i += 2
					continue
				}
				break
			}
			if strings.has_prefix(a, "--init-command=") {
				if cmd := a[len("--init-command="):]; cmd != "" do append(out_cmds, cmd)
				i += 1
				continue
			}
		}
		if a == "-o" || a == "+o" || a == "-O" || a == "+O" || a == "--rcfile" || a == "--init-file" {
			i += 2
			continue
		}
		if strings.has_prefix(a, "--") {
			i += 1
			continue
		}
		if len(a) >= 2 {
			consumes_next := false
			for k := 1; k < len(a); k += 1 {
				switch a[k] {
				case 'o', 'O':
					if k + 1 == len(a) && i + 1 < len(args) {
						consumes_next = true
					}
					k = len(a) // remaining bytes are the attached option value (e.g. `-oerrexit`, `-Oextglob`)
				case 'c':
					if a[0] == '-' {
						if is_fish {
							if k + 1 < len(a) {
								append(out_cmds, a[k + 1:])
							} else if i + 1 < len(args) {
								if args[i + 1] != "" do append(out_cmds, args[i + 1])
								consumes_next = true
							}
							k = len(a)
						} else {
							saw_dash_c = true
						}
					}
				case 'C':
					if is_fish && a[0] == '-' {
						if k + 1 < len(a) {
							append(out_cmds, a[k + 1:])
						} else if i + 1 < len(args) {
							if args[i + 1] != "" do append(out_cmds, args[i + 1])
							consumes_next = true
						}
						k = len(a)
					}
				}
			}
			if consumes_next {
				i += 2
				continue
			}
		}
		i += 1
	}
	if is_fish {
		if len(out_cmds^) == 0 do return ""
		if len(out_cmds^) == 1 do return out_cmds^[0]
		return strings.join(out_cmds^[:], "; ", context.temp_allocator)
	}
	return (saw_dash_c && i < len(args)) ? args[i] : ""
}

// Extracts the inner command from `su` options (`-c`, `-lc`, `-mc`, attached `-c'cmd'`, `--command[=...]`).
// Stops at `--` and skips option values for `-s`/`--shell`/`-g`/`--group`/`-G`/`--supp-group`.
@(private = "package")
memory_shell_extract_su_cmd :: proc(args: []string) -> string {
	i := 0
	for i < len(args) {
		a := args[i]
		if a == "--" do break
		if a == "--command" {
			if i + 1 < len(args) do return args[i + 1]
			return ""
		}
		if strings.has_prefix(a, "--command=") {
			return a[len("--command="):]
		}
		if a == "--shell" || a == "--group" || a == "--supp-group" {
			i += 2
			continue
		}
		if len(a) >= 2 && a[0] == '-' && a[1] != '-' {
			for k := 1; k < len(a); k += 1 {
				switch a[k] {
				case 's', 'g', 'G':
					if k + 1 == len(a) && i + 1 < len(args) {
						i += 1
					}
					k = len(a)
				case 'c':
					if k + 1 < len(a) do return a[k + 1:]
					if i + 1 < len(args) do return args[i + 1]
					return ""
				}
			}
		}
		i += 1
	}
	return ""
}

// Extracts the remote command string from `ssh [flags] <host> <remote...>`.
@(private = "package")
memory_shell_extract_ssh_cmd :: proc(args: []string) -> string {
	i := 0
	for i < len(args) {
		a := args[i]
		if !strings.has_prefix(a, "-") || a == "-" do break
		i += 1
		if a == "--" do break
		// Single-letter flags that take a separate argument (when not attached like `-p22`).
		if len(a) == 2 {
			switch a[1] {
			case 'B', 'b', 'c', 'D', 'E', 'e', 'F', 'I', 'i', 'J', 'L', 'l', 'm', 'O', 'o', 'P', 'p', 'Q', 'R', 'S', 'W', 'w':
				if i < len(args) do i += 1
			}
		}
	}
	if i >= len(args) do return ""
	i += 1 // skip <host>
	if i >= len(args) do return ""
	if i + 1 == len(args) do return args[i]
	return strings.join(args[i:], " ", context.temp_allocator)
}

// Single shared recursive command walker across segments, `env` unwrapping, shells (`bash`/`sh`/`zsh`/
// `dash`/`ksh`/`ash`/`fish`), `su`, `ssh`, and `eval` (bounded by `depth <= 4`).
// Invokes `visit(toks, fi, base, args, ud)` before unwrapping each segment, including `fi >= len(toks)`
// segments (with `base == ""`) so env-only assignments like `KEY=~/.ssh/id_rsa` are still inspected.
@(private = "package")
memory_shell_walk_commands :: proc(
	cmd: string,
	visit: proc(toks: []string, fi: int, base: string, args: []string, ud: rawptr) -> bool,
	ud: rawptr,
	on_max_depth := false,
	depth := 0,
) -> bool {
	if cmd == "" do return false
	if depth > 4 do return on_max_depth
	segs := make([dynamic]string, 0, 8, context.temp_allocator)
	memory_shell_extract_segments(cmd, &segs)
	for seg in segs {
		toks := memory_shell_tokenize(seg)
		if len(toks) == 0 do continue
		fi := memory_shell_cmd_start_idx(toks[:])
		if fi >= len(toks) {
			if visit(toks[:], fi, "", nil, ud) do return true
			continue
		}
		raw_exe := toks[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		args := toks[fi + 1:]
		if visit(toks[:], fi, base, args, ud) do return true

		// Unwrap `env` in-place (kept intact by `memory_shell_cmd_start_idx` so visitors see `env` first).
		unwrapped_env := false
		for fi < len(toks) && base == "env" {
			unwrapped_env = true
			fi += 1
			for fi < len(toks) {
				a := toks[fi]
				if a == "--" {
					fi += 1
					break
				}
				if strings.has_prefix(a, "-") {
					fi += 1
					split_str := ""
					has_split := false
					if a == "-S" || a == "--split-string" {
						if fi < len(toks) {
							split_str = toks[fi]
							has_split = true
							fi += 1
						}
					} else if strings.has_prefix(a, "--split-string=") {
						split_str = a[len("--split-string="):]
						has_split = true
					} else if a == "--unset" || a == "--chdir" {
						if fi < len(toks) do fi += 1
					} else if !strings.has_prefix(a, "--") && len(a) >= 2 {
						// Short flags, including bundled forms like `-iS`, `-0S`, `-vS`, `-iS<str>`, `-uVAR`, `-CDIR`.
						for k := 1; k < len(a); k += 1 {
							switch a[k] {
							case 'S':
								has_split = true
								if k + 1 < len(a) {
									split_str = a[k + 1:]
								} else if fi < len(toks) {
									split_str = toks[fi]
									fi += 1
								}
								k = len(a)
							case 'u', 'C':
								if k + 1 == len(a) && fi < len(toks) {
									fi += 1
								}
								k = len(a)
							}
						}
					}
					if has_split && split_str != "" {
						sb := strings.builder_make(context.temp_allocator)
						strings.write_string(&sb, "env ")
						strings.write_string(&sb, split_str)
						for rem in toks[fi:] {
							strings.write_byte(&sb, ' ')
							memory_shell_quote_arg(&sb, rem)
						}
						if memory_shell_walk_commands(strings.to_string(sb), visit, ud, on_max_depth, depth + 1) do return true
						fi = len(toks)
						break
					}
					continue
				}
				if eq := strings.index_byte(a, '='); eq > 0 && !strings.has_prefix(a, "/") && !strings.has_prefix(a, ".") {
					fi += 1
					continue
				}
				break
			}
			if fi < len(toks) {
				fi += memory_shell_cmd_start_idx(toks[fi:])
			}
			if fi >= len(toks) {
				base = ""
				args = nil
				break
			}
			raw_exe = toks[fi]
			sl = strings.last_index_byte(raw_exe, '/')
			base = strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
			args = toks[fi + 1:]
		}
		if unwrapped_env && base != "" {
			if visit(toks[:], fi, base, args, ud) do return true
		}
		if base == "" do continue
		switch base {
		case "bash", "sh", "zsh", "dash", "ksh", "ash", "fish":
			if base == "fish" {
				fish_cmds: [dynamic]string
				fish_cmds.allocator = context.temp_allocator
				_ = memory_shell_extract_dash_c_cmd(args, is_fish = true, all_cmds = &fish_cmds)
				for inner in fish_cmds {
					if memory_shell_walk_commands(inner, visit, ud, on_max_depth, depth + 1) do return true
				}
			} else if inner := memory_shell_extract_dash_c_cmd(args); inner != "" {
				if memory_shell_walk_commands(inner, visit, ud, on_max_depth, depth + 1) do return true
			}
		case "su":
			if inner := memory_shell_extract_su_cmd(args); inner != "" {
				if memory_shell_walk_commands(inner, visit, ud, on_max_depth, depth + 1) do return true
			}
		case "ssh":
			if remote := memory_shell_extract_ssh_cmd(args); remote != "" {
				if memory_shell_walk_commands(remote, visit, ud, on_max_depth, depth + 1) do return true
			}
		case "eval":
			if len(args) > 0 {
				joined := strings.join(args, " ", context.temp_allocator)
				if memory_shell_walk_commands(joined, visit, ud, on_max_depth, depth + 1) do return true
			}
		}
	}
	return false
}

// Skips leading `-flag` / `--flag=val` / `-flag val` options without consuming tokens already in
// `subcmds`, and returns the index of the first non-option word iff it matches `subcmds` (entries
// ending in `-` match as prefixes, e.g. `"find-"`). Returns -1 on any other non-option word so
// English prose like `"Invalid op: cannot read file"` never false-positives.
@(private = "package")
memory_cli_find_subcmd :: proc(args, subcmds: []string) -> int {
	in_set :: proc(s: string, set: []string) -> bool {
		for x in set {
			if strings.has_suffix(x, "-") {
				if strings.has_prefix(s, x) do return true
			} else if s == x {
				return true
			}
		}
		return false
	}
	i := 0
	for i < len(args) {
		a := args[i]
		if a == "" { i += 1; continue }
		if a == "--" { i += 1; break }
		if strings.has_prefix(a, "-") && a != "-" {
			i += 1
			if strings.index_byte(a, '=') < 0 && i < len(args) {
				next := args[i]
				if next != "" && !strings.has_prefix(next, "-") {
					if !in_set(strings.to_lower(next, context.temp_allocator), subcmds) {
						i += 1
					}
				}
			}
			continue
		}
		if in_set(strings.to_lower(a, context.temp_allocator), subcmds) do return i
		return -1
	}
	if i < len(args) && in_set(strings.to_lower(args[i], context.temp_allocator), subcmds) do return i
	return -1
}

// Single source of truth for secret-access CLI matching shared by shell denylisting and prose/orphan
// error screening. Shell-only builtins (`env`/`export`/`eval`/bare `set`/`declare`/`typeset`) stay
// exclusively in `memory_shell_cmd_is_secret_denied`; unambiguous prose-only nouns (`sops` bare,
// `ssh-keygen`, `keychain`, `1password`) match only when `prose_mode == true`.
@(private = "package")
memory_secret_cli_matches :: proc(base: string, args: []string, prose_mode := false) -> bool {
	switch base {
	case "printenv":
		return true
	case "ssh-keygen", "keychain", "1password":
		return prose_mode
	case "sops":
		if prose_mode do return true
		for a in args {
			la := strings.to_lower(a, context.temp_allocator)
			if la == "-d" || la == "--decrypt" || la == "decrypt" do return true
			if len(la) >= 2 && la[0] == '-' && la[1] != '-' && strings.index_byte(la[1:], 'd') >= 0 do return true
		}
	case "security":
		return memory_cli_find_subcmd(args, {"find-", "dump-keychain"}) >= 0
	case "op":
		return memory_cli_find_subcmd(args, {"read", "item", "inject", "signin"}) >= 0
	case "gh":
		if idx := memory_cli_find_subcmd(args, {"auth"}); idx >= 0 {
			for a in args[idx + 1:] {
				la := strings.to_lower(a, context.temp_allocator)
				if la == "token" || la == "--show-token" || la == "-t" do return true
			}
		}
	case "vault":
		return memory_cli_find_subcmd(args, {"kv", "read"}) >= 0
	case "aws":
		return memory_cli_find_subcmd(args, {"sts", "secretsmanager", "ssm"}) >= 0
	case "kubectl", "oc":
		if idx := memory_cli_find_subcmd(args, {"get", "describe"}); idx >= 0 {
			for a in args[idx + 1:] {
				la := strings.to_lower(a, context.temp_allocator)
				if la == "secret" || la == "secrets" ||
				   strings.has_prefix(la, "secret/") || strings.has_prefix(la, "secrets/") ||
				   strings.has_prefix(la, "secret.") || strings.has_prefix(la, "secrets.") {
					return true
				}
				if strings.index_byte(la, ',') >= 0 {
					for part in strings.split(la, ",", context.temp_allocator) {
						if part == "secret" || part == "secrets" ||
						   strings.has_prefix(part, "secret/") || strings.has_prefix(part, "secrets/") ||
						   strings.has_prefix(part, "secret.") || strings.has_prefix(part, "secrets.") {
							return true
						}
					}
				}
			}
		}
	case "gpg", "gpg2":
		for a in args {
			la := strings.to_lower(a, context.temp_allocator)
			if la == "-d" || la == "--decrypt" || la == "decrypt" do return true
			if len(la) >= 2 && la[0] == '-' && la[1] != '-' && strings.index_byte(la[1:], 'd') >= 0 do return true
		}
	case "age":
		if prose_mode {
			i := 0
			for i < len(args) {
				la := strings.to_lower(args[i], context.temp_allocator)
				if la == "" { i += 1; continue }
				if la == "--" || !strings.has_prefix(la, "-") || la == "-" do break
				if la == "-d" || la == "--decrypt" do return true
				i += 1
				if strings.index_byte(la, '=') < 0 && i < len(args) && args[i] != "" && !strings.has_prefix(args[i], "-") {
					i += 1
				}
			}
			return false
		}
		for a in args {
			la := strings.to_lower(a, context.temp_allocator)
			if la == "-d" || la == "--decrypt" do return true
			if len(la) >= 2 && la[0] == '-' && la[1] != '-' && strings.index_byte(la[1:], 'd') >= 0 do return true
		}
	case "pass":
		return memory_cli_find_subcmd(args, {"show"}) >= 0
	}
	return false
}

// Defensive fail-closed denylist for secret-dumping shell commands across pipes, chains,
// subshells `$(...)` / `` `...` ``, wrappers (`sudo`, `doas`, `nice`, `stdbuf`, `su`, `ssh`, `command`),
// inline env dumps (`process.env`, `os.environ`, `ENV[`), and `sh`/`fish -c` scripts.
@(private = "package")
memory_shell_cmd_is_secret_denied :: proc(cmd: string, depth := 0) -> bool {
	if cmd == "" do return false
	if depth > 4 do return true
	if strings.contains(cmd, "process.env") || strings.contains(cmd, "os.environ") || strings.contains(cmd, "ENV[") {
		return true
	}
	visit :: proc(toks: []string, fi: int, base: string, args: []string, ud: rawptr) -> bool {
		if base == "" do return false
		switch base {
		case "env", "export", "eval":
			return true
		case "set":
			// Only bare `set` (no args) dumps all shell variables; allow `set -euo pipefail` / `set -e`.
			return len(args) == 0
		case "declare", "typeset":
			// Bare `declare`/`typeset` or `-p`/`-x` (e.g. `declare -px`, `typeset -x`) dumps env vars.
			if len(args) == 0 do return true
			for a in args {
				if a == "-p" || a == "-x" ||
				   (len(a) >= 2 && a[0] == '-' && a[1] != '-' && (strings.index_byte(a[1:], 'p') >= 0 || strings.index_byte(a[1:], 'x') >= 0)) {
					return true
				}
			}
			return false
		}
		return memory_secret_cli_matches(base, args, prose_mode = false)
	}
	return memory_shell_walk_commands(cmd, visit, nil, on_max_depth = true, depth = depth)
}

@(private = "package")
memory_shell_cmd_has_secret_path :: proc(cmd, home, real_home: string, depth := 0) -> bool {
	if cmd == "" || depth > 4 do return false
	Ctx :: struct {
		home, real_home: string,
	}
	ctx := Ctx{home = home, real_home = real_home}
	visit :: proc(toks: []string, fi: int, base: string, args: []string, ud: rawptr) -> bool {
		c := (^Ctx)(ud)
		for tok in toks {
			if memory_tool_path_is_secret(tok, c.home, c.real_home) do return true
		}
		return false
	}
	return memory_shell_walk_commands(cmd, visit, &ctx, on_max_depth = false, depth = depth)
}

@(private = "file")
memory_shell_cmd_is_pure_reader :: proc(cmd: string) -> bool {
	segs := make([dynamic]string, 0, 8, context.temp_allocator)
	memory_shell_extract_segments(cmd, &segs)
	if len(segs) == 0 do return false
	first_is_reader := false
	all_readers := true
	for seg, idx in segs {
		toks := memory_shell_tokenize(seg)
		fi := memory_shell_cmd_start_idx(toks[:])
		if fi >= len(toks) do continue
		raw_exe := toks[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		is_reader := false
		switch base {
		case "cat", "ls", "find", "glob", "head", "tail", "less", "more", "bat", "nl", "tree":
			is_reader = true
		}
		if idx == 0 do first_is_reader = is_reader
		if !is_reader do all_readers = false
	}
	if all_readers do return true
	if first_is_reader {
		hi, _, _ := memory_shell_cmd_classify(cmd)
		if !hi do return true
	}
	return false
}

@(private = "file")
memory_shell_cmd_classify :: proc(cmd: string) -> (is_high_signal, is_sql, is_build_test: bool) {
	if cmd == "" do return false, false, false
	up := strings.to_upper(cmd, context.temp_allocator)
	for kw in ([]string{"SELECT ", "CREATE TABLE", "ALTER TABLE", "DROP TABLE", "CREATE INDEX", "INSERT INTO", "PRAGMA ", ".SCHEMA"}) {
		if strings.contains(up, kw) {
			is_sql = true
			is_high_signal = true
			break
		}
	}

	segs := make([dynamic]string, 0, 8, context.temp_allocator)
	memory_shell_extract_segments(cmd, &segs)
	for seg in segs {
		toks := memory_shell_tokenize(seg)
		fi := memory_shell_cmd_start_idx(toks[:])
		if fi >= len(toks) do continue
		raw_exe := toks[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		arg1 := fi + 1 < len(toks) ? strings.to_lower(toks[fi + 1], context.temp_allocator) : ""
		arg2 := fi + 2 < len(toks) ? strings.to_lower(toks[fi + 2], context.temp_allocator) : ""

		switch base {
		case "sqlite3", "psql", "mysql", "mariadb", "duckdb", "clickhouse-client",
		     "alembic", "prisma", "flyway", "liquibase", "goose", "sqlx", "drizzle-kit":
			is_sql = true
			is_high_signal = true
		case "build.sh", "pytest", "jest", "vitest", "mocha", "rspec",
		     "make", "cmake", "ninja", "bazel", "gradle", "gradlew", "mvn", "xcodebuild", "just":
			is_build_test = true
			is_high_signal = true
		case "odin":
			if arg1 == "test" || arg1 == "build" || arg1 == "check" || arg1 == "run" {
				is_build_test = true
				is_high_signal = true
			}
		case "npm", "pnpm", "yarn", "bun":
			if arg1 == "run" || arg1 == "test" || arg1 == "build" || arg1 == "check" || arg1 == "lint" || arg1 == "typecheck" {
				is_build_test = true
				is_high_signal = true
			}
		case "npx":
			if arg1 == "prisma" || arg1 == "drizzle-kit" || arg1 == "knex" {
				is_sql = true
				is_high_signal = true
			} else if arg1 == "vitest" || arg1 == "jest" || arg1 == "tsc" || arg1 == "eslint" {
				is_build_test = true
				is_high_signal = true
			}
		case "node":
			for a in toks[fi + 1:] {
				if a == "--test" {
					is_build_test = true
					is_high_signal = true
					break
				}
			}
		case "python", "python3":
			if arg1 == "-m" && (arg2 == "pytest" || arg2 == "unittest") {
				is_build_test = true
				is_high_signal = true
			}
		case "cargo":
			if arg1 == "test" || arg1 == "build" || arg1 == "check" || arg1 == "clippy" || arg1 == "run" {
				is_build_test = true
				is_high_signal = true
			}
		case "go":
			if arg1 == "test" || arg1 == "build" || arg1 == "vet" || arg1 == "run" {
				is_build_test = true
				is_high_signal = true
			}
		case "zig":
			if arg1 == "build" || arg1 == "test" {
				is_build_test = true
				is_high_signal = true
			}
		case "swift":
			if arg1 == "test" || arg1 == "build" {
				is_build_test = true
				is_high_signal = true
			}
		case "mix":
			if arg1 == "test" || arg1 == "compile" {
				is_build_test = true
				is_high_signal = true
			}
		case "git":
			if arg1 != "" {
				is_high_signal = true
			}
		}
	}
	return is_high_signal, is_sql, is_build_test
}

@(private = "file")
memory_tool_is_skipped_read :: proc(tool_name: string) -> bool {
	tn := strings.to_lower(strings.trim_space(tool_name), context.temp_allocator)
	switch tn {
	case "read", "read_file", "view_file", "open_file", "cat", "glob", "find", "find_files", "ls", "list_dir",
	     "bashoutput", "bash_output", "write_stdin":
		return true
	}
	return false
}

@(private = "file")
memory_tool_is_shell :: proc(tool_name: string) -> bool {
	tn := strings.to_lower(strings.trim_space(tool_name), context.temp_allocator)
	switch tn {
	case "bash", "shell", "shell_command", "exec_command", "local_shell", "container.exec", "run_command":
		return true
	}
	return false
}

@(private = "file")
memory_tool_is_edit_write :: proc(tool_name: string) -> bool {
	tn := strings.to_lower(strings.trim_space(tool_name), context.temp_allocator)
	switch tn {
	case "edit", "edit_file", "write", "write_file", "apply_patch", "str_replace", "str_replace_editor", "multi_edit", "multiedit", "notebookedit":
		return true
	}
	return false
}

// Broadened secret-basename exclusion for deterministic L1 episode_summary:
// wraps memory_tool_path_is_secret and rejects secret/credential/token/key config & data basenames
// (e.g. secrets.yaml, token.txt, service-account.json, master.key.enc, *.p12, *.kdbx) while
// preserving ordinary source code files (e.g. tokenizer.odin, PasswordField.tsx, credentials_view.ts).
@(private = "package")
memory_basename_is_secret_for_summary :: proc(path, home, real_home: string) -> bool {
	if memory_tool_path_is_secret(path, home, real_home) do return true
	norm, _ := strings.replace_all(path, "\\", "/", context.temp_allocator)
	base := strings.trim_space(filepath.base(norm))
	if base == "" || base == "." || base == ".." do return true
	if memory_tool_path_is_secret(base, home, real_home) do return true
	low := strings.to_lower(base, context.temp_allocator)
	for ext in ([]string{".key", ".p12", ".pfx", ".jks", ".kdbx", ".netrc", ".token"}) {
		if strings.has_suffix(low, ext) do return true
	}
	// Ordinary source-code / doc files are not credential stores (already screened by memory_tool_path_is_secret).
	for code_ext in ([]string{
		".odin", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs",
		".py", ".go", ".rs", ".c", ".h", ".cc", ".cpp", ".hpp",
		".java", ".kt", ".swift", ".rb", ".cs", ".php", ".css", ".scss", ".html", ".md",
	}) {
		if strings.has_suffix(low, code_ext) do return false
	}
	// On config/data/extensionless files, match delimiter-separated secret tokens (not arbitrary substrings).
	if strings.contains(low, "service-account") || strings.contains(low, "service_account") || strings.contains(low, "master.key") || strings.contains(low, "private_key") || strings.contains(low, "private-key") {
		return true
	}
	i := 0
	for i < len(low) {
		for i < len(low) && !((low[i] >= 'a' && low[i] <= 'z') || (low[i] >= '0' && low[i] <= '9')) {
			i += 1
		}
		start := i
		for i < len(low) && ((low[i] >= 'a' && low[i] <= 'z') || (low[i] >= '0' && low[i] <= '9')) {
			i += 1
		}
		if i > start {
			tok := low[start:i]
			switch tok {
			case "secret", "secrets", "token", "tokens", "credential", "credentials", "passwd", "password", "passwords", "apikey", "keystore", "truststore":
				return true
			}
		}
	}
	return false
}

@(private = "package")
memory_tool_json_has_secret_path :: proc(v: json.Value, home, real_home: string, depth := 0) -> bool {
	if v == nil || depth > 8 do return false
	#partial switch x in v {
	case json.String:
		s := string(x)
		if memory_tool_path_is_secret(s, home, real_home) do return true
		// Check whitespace tokens inside path/command strings (bounded to first 4 KiB).
		scan := len(s) > 4096 ? s[:4096] : s
		for tok in strings.fields(scan, context.temp_allocator) {
			if memory_tool_path_is_secret(tok, home, real_home) do return true
		}
	case json.Array:
		for el in x {
			if memory_tool_json_has_secret_path(el, home, real_home, depth + 1) do return true
		}
	case json.Object:
		for k, val in x {
			lk := strings.to_lower(k, context.temp_allocator)
			// Skip huge file body fields when checking paths (file body is never indexed anyway).
			if lk == "content" || lk == "new_string" || lk == "old_string" || lk == "new_str" || lk == "old_str" || lk == "replacement" || lk == "target" {
				continue
			}
			if memory_tool_json_has_secret_path(val, home, real_home, depth + 1) do return true
		}
	}
	return false
}

@(private = "package")
memory_tool_extract_shell_cmd_with_key :: proc(v: json.Value) -> (cmd: string, key: string) {
	if v == nil do return "", ""
	extract_val :: proc(val: json.Value) -> string {
		#partial switch x in val {
		case json.String:
			return strings.trim_space(string(x))
		case json.Array:
			if len(x) == 3 {
				s0, ok0 := x[0].(json.String)
				s1, ok1 := x[1].(json.String)
				s2, ok2 := x[2].(json.String)
				if ok0 && ok1 && ok2 {
					sl := strings.last_index_byte(string(s0), '/')
					b0 := strings.to_lower(sl >= 0 ? string(s0)[sl + 1:] : string(s0), context.temp_allocator)
					f1 := strings.trim_space(string(s1))
					if (b0 == "bash" || b0 == "sh" || b0 == "zsh") && (f1 == "-c" || f1 == "-lc" || f1 == "-cl") {
						return strings.trim_space(string(s2))
					}
				}
			}
			has_non_empty := false
			for el in x {
				if sv, sok := el.(json.String); sok && strings.trim_space(string(sv)) != "" {
					has_non_empty = true
					break
				}
			}
			if !has_non_empty do return ""
			sb := strings.builder_make(context.temp_allocator)
			for el in x {
				if sv, sok := el.(json.String); sok {
					if strings.builder_len(sb) > 0 do strings.write_byte(&sb, ' ')
					memory_shell_quote_arg(&sb, string(sv))
				}
			}
			return strings.to_string(sb)
		}
		return ""
	}
	#partial switch x in v {
	case json.Object:
		for k in ([3]string{"command", "cmd", "CommandLine"}) {
			val, has := x[k]
			if !has do continue
			if c := extract_val(val); c != "" do return c, k
		}
		return "", ""
	case json.String:
		return strings.trim_space(string(x)), ""
	}
	return "", ""
}

@(private = "package")
memory_tool_extract_shell_cmd :: proc(v: json.Value) -> string {
	cmd, _ := memory_tool_extract_shell_cmd_with_key(v)
	return cmd
}

@(private = "file")
memory_tool_extract_edit_paths :: proc(v: json.Value) -> (paths: [dynamic]string) {
	paths = make([dynamic]string, 0, 4, context.temp_allocator)
	add_p :: proc(paths: ^[dynamic]string, raw: string) {
		t := strings.trim_space(raw)
		if t == "" do return
		for ex in paths^ do if ex == t do return
		append(paths, t)
	}
	scan_patch :: proc(paths: ^[dynamic]string, patch: string) {
		it := patch
		for line in strings.split_lines_iterator(&it) {
			t := strings.trim_space(line)
			for pre in ([]string{"*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "}) {
				if strings.has_prefix(t, pre) {
					add_p(paths, t[len(pre):])
					break
				}
			}
		}
	}
	#partial switch x in v {
	case json.Object:
		for k in ([7]string{"path", "file_path", "filepath", "file", "target_file", "Path", "notebook_path"}) {
			if sv, ok := x[k].(json.String); ok do add_p(&paths, string(sv))
		}
		for k in ([2]string{"patch", "input"}) {
			if sv, ok := x[k].(json.String); ok do scan_patch(&paths, string(sv))
		}
	case json.String:
		s := string(x)
		if strings.contains(s, "*** Update File:") || strings.contains(s, "*** Add File:") || strings.contains(s, "*** Delete File:") {
			scan_patch(&paths, s)
		} else {
			add_p(&paths, s)
		}
	}
	return paths
}

// Formats a parsed, JSON-unescaped tool argument value into a compact redacted single-line signature.
@(private = "package")
memory_tool_format_generic_args :: proc(v: json.Value, max_bytes: int) -> string {
	if v == nil do return ""
	b := strings.builder_make(context.temp_allocator)
	write_val :: proc(b: ^strings.Builder, v: json.Value, max_bytes: int, depth: int) {
		if strings.builder_len(b^) >= max_bytes || depth > 4 do return
		switch x in v {
		case json.Null:
			strings.write_string(b, "null")
		case json.Boolean:
			strings.write_string(b, x ? "true" : "false")
		case json.Integer:
			fmt.sbprintf(b, "%d", x)
		case json.Float:
			fmt.sbprintf(b, "%g", x)
		case json.String:
			// Redact the parsed, JSON-unescaped string FIRST so \"Bearer ...\" or \n PEM blocks are caught!
			red := memory_redact(string(x), context.temp_allocator)
			one := strings.trim_space(one_line(red, context.temp_allocator))
			rem := max_bytes - strings.builder_len(b^)
			if rem > 0 do strings.write_string(b, cut_utf8(one, rem))
		case json.Array:
			strings.write_byte(b, '[')
			for el, i in x {
				if strings.builder_len(b^) >= max_bytes do break
				if i > 0 do strings.write_string(b, ", ")
				write_val(b, el, max_bytes, depth + 1)
			}
			strings.write_byte(b, ']')
		case json.Object:
			keys := make([dynamic]string, 0, len(x), context.temp_allocator)
			for k in x do append(&keys, k)
			slice.sort(keys[:])
			written := 0
			for k in keys {
				if strings.builder_len(b^) >= max_bytes do break
				lk := strings.to_lower(k, context.temp_allocator)
				if lk == "content" || lk == "new_string" || lk == "old_string" || lk == "new_str" || lk == "old_str" || lk == "replacement" || lk == "target" {
					continue
				}
				if written > 0 do strings.write_string(b, ", ")
				strings.write_string(b, k)
				strings.write_byte(b, '=')
				write_val(b, x[k], max_bytes, depth + 1)
				written += 1
			}
		}
	}
	write_val(&b, v, max_bytes + 64, 0)
	// Final redaction pass on the joined key=value string catches e.g. `password=shortsecret` across key+value.
	final_red := memory_redact(strings.trim_space(one_line(strings.to_string(b), context.temp_allocator)), context.temp_allocator)
	return cut_utf8(final_red, max_bytes)
}

@(private = "file")
memory_tool_prepare_call :: proc(tool_name: string, raw_inp: json.Value, home, real_home: string, alloc: runtime.Allocator) -> Pending_Tool_Call {
	clean_name := strings.trim_space(tool_name)
	if clean_name == "" do clean_name = "tool"
	low_name := strings.to_lower(clean_name, context.temp_allocator)

	// Unwrap Codex JSON-encoded object strings into parsed json.Object so all strings are JSON-unescaped!
	inp := raw_inp
	if sv, is_str := raw_inp.(json.String); is_str {
		trimmed := strings.trim_space(string(sv))
		if len(trimmed) >= 2 && trimmed[0] == '{' {
			if obj, ok := memory_parse_jsonl_object(trimmed, context.temp_allocator); ok {
				inp = obj
			}
		}
	}

	// 1. NEVER index read/list tools (bulky source dumps or accidental .env reads).
	if memory_tool_is_skipped_read(clean_name) {
		return Pending_Tool_Call{name = strings.clone(clean_name, alloc), suppressed = true}
	}

	// 2. Shell tool classification & secret/read denylists.
	if memory_tool_is_shell(clean_name) {
		cmd_str := memory_tool_extract_shell_cmd(inp)
		if cmd_str == "" ||
		   memory_shell_cmd_is_secret_denied(cmd_str) ||
		   memory_shell_cmd_has_secret_path(cmd_str, home, real_home) ||
		   memory_shell_cmd_is_pure_reader(cmd_str) {
			return Pending_Tool_Call{name = strings.clone(clean_name, alloc), suppressed = true}
		}
		hi, is_sql, is_bt := memory_shell_cmd_classify(cmd_str)
		red_cmd := memory_redact(strings.trim_space(one_line(cmd_str, context.temp_allocator)), context.temp_allocator)
		return Pending_Tool_Call{
			name           = strings.clone(clean_name, alloc),
			arg_sig        = strings.clone(cut_utf8(red_cmd, TOOL_SIG_MAX_BYTES), alloc),
			suppressed     = false,
			is_high_signal = hi,
			is_sql         = is_sql,
			is_build_test  = is_bt,
		}
	}

	// 3. Edit / write tools: extract target file paths ONLY (never raw file contents!), check secret paths.
	if memory_tool_is_edit_write(clean_name) {
		paths := memory_tool_extract_edit_paths(inp)
		if len(paths) == 0 {
			return Pending_Tool_Call{name = strings.clone(clean_name, alloc), suppressed = true}
		}
		for p in paths {
			if memory_tool_path_is_secret(p, home, real_home) {
				return Pending_Tool_Call{name = strings.clone(clean_name, alloc), suppressed = true}
			}
		}
		joined := strings.join(paths[:], ", ", context.temp_allocator)
		red_p := memory_redact(strings.trim_space(one_line(joined, context.temp_allocator)), context.temp_allocator)
		return Pending_Tool_Call{
			name           = strings.clone(clean_name, alloc),
			arg_sig        = strings.clone(cut_utf8(red_p, TOOL_SIG_MAX_BYTES), alloc),
			suppressed     = false,
			is_high_signal = true,
			is_sql         = false,
			is_build_test  = false,
		}
	}

	// 4. Other tools: refuse any invocation referencing a secret path.
	if memory_tool_json_has_secret_path(inp, home, real_home) {
		return Pending_Tool_Call{name = strings.clone(clean_name, alloc), suppressed = true}
	}

	is_sql := strings.contains(low_name, "sql") || strings.contains(low_name, "migrat") || low_name == "query" || strings.has_prefix(low_name, "db_")
	arg_sig := memory_tool_format_generic_args(inp, TOOL_SIG_MAX_BYTES)
	return Pending_Tool_Call{
		name           = strings.clone(clean_name, alloc),
		arg_sig        = strings.clone(arg_sig, alloc),
		suppressed     = false,
		is_high_signal = is_sql,
		is_sql         = is_sql,
		is_build_test  = false,
	}
}

@(private = "file")
TOOL_OUT_REDACT_WINDOW :: 8192

// Bounds multi-MB tool output to first 8 KiB + last 8 KiB on newline / UTF-8 boundaries before running
// regex redaction so stale memory_open refreshes never stall on huge stdout dumps or slice a secret mid-line.
@(private = "package")
memory_tool_bound_output :: proc(out_text: string) -> string {
	if len(out_text) <= TOOL_OUT_REDACT_WINDOW * 2 do return out_text
	head := cut_utf8(out_text, TOOL_OUT_REDACT_WINDOW)
	if nl := strings.last_index_byte(head, '\n'); nl >= 0 {
		head = head[:nl]
	}
	tail_start := len(out_text) - TOOL_OUT_REDACT_WINDOW
	for tail_start < len(out_text) && (out_text[tail_start] & 0xC0) == 0x80 {
		tail_start += 1
	}
	tail := tail_start < len(out_text) ? out_text[tail_start:] : ""
	if nl := strings.index_byte(tail, '\n'); nl >= 0 && nl + 1 < len(tail) {
		tail = tail[nl + 1:]
	}
	return fmt.tprintf("%s\n%s", head, tail)
}

@(private = "file")
memory_tool_extract_error_lines :: proc(red_out: string, max_bytes := TOOL_ERR_OUT_MAX_BYTES) -> string {
	if red_out == "" do return ""
	first_non_empty := ""
	err_lines := make([dynamic]string, 0, 3, context.temp_allocator)
	it := red_out
	for raw in strings.split_lines_iterator(&it) {
		t := strings.trim_space(raw)
		if t == "" do continue
		if first_non_empty == "" do first_non_empty = t
		if len(err_lines) < 3 {
			low := strings.to_lower(t, context.temp_allocator)
			is_err_line := false
			for kw in ([]string{"error", "fatal", "panic", "exception", "traceback", "failed", "fail", "denied", "syntax", "errno", "exit code", "cannot", "unable", "not found", "undefined", "mismatch", "violation", "assert", "segfault", "oom", "timeout", "enoent", "eacces", "refused", "invalid", "conflict"}) {
				if strings.contains(low, kw) {
					is_err_line = true
					break
				}
			}
			if is_err_line do append(&err_lines, t)
		}
	}
	if len(err_lines) > 0 {
		joined := strings.join(err_lines[:], " | ", context.temp_allocator)
		return cut_utf8(joined, max_bytes)
	}
	if first_non_empty == "" do return ""
	// Zero lines matched an error/diagnostic keyword: emit at most 1 short redacted line (<=120B)
	// so noisy scripts cannot dump 360B of arbitrary stdout.
	return cut_utf8(first_non_empty, min(max_bytes, 120))
}

@(private = "file")
memory_tool_extract_summary_line :: proc(red_out: string, is_sql, is_build_test: bool, max_bytes := TOOL_SUMMARY_MAX_BYTES) -> string {
	if red_out == "" || (!is_sql && !is_build_test) do return ""
	if is_sql {
		it := red_out
		for raw in strings.split_lines_iterator(&it) {
			t := strings.trim_space(raw)
			if t == "" do continue
			low := strings.to_lower(t, context.temp_allocator)
			for kw in ([]string{"create table", "alter table", "create index", "schema", "migration", "migrated", "column", "table", "rows", "row", "|"}) {
				if strings.contains(low, kw) {
					return cut_utf8(t, max_bytes)
				}
			}
		}
		return ""
	}
	// Build / test summary: prefer the last matching line (test runners print summaries at the bottom).
	best := ""
	it := red_out
	for raw in strings.split_lines_iterator(&it) {
		t := strings.trim_space(raw)
		if t == "" do continue
		low := strings.to_lower(t, context.temp_allocator)
		for kw in ([]string{"passed", "failed", "ok", "pass", "fail", "tests", "assertions", "suites", "built", "compiled", "succeeded", "finished", "errors", "warnings"}) {
			if strings.contains(low, kw) {
				best = t
				break
			}
		}
	}
	return best != "" ? cut_utf8(best, max_bytes) : ""
}

@(private = "file")
memory_tool_record_call :: proc(pending: ^map[string]Pending_Tool_Call, call_id, tool_name: string, inp: json.Value, home, real_home: string, alloc: runtime.Allocator) {
	if call_id == "" do return
	if len(pending^) >= STATS_CALL_MAP_CAP {
		clear(pending)
	}
	pending^[strings.clone(call_id, alloc)] = memory_tool_prepare_call(tool_name, inp, home, real_home, alloc)
}

@(private = "file")
memory_tool_record_result :: proc(
	pending: ^map[string]Pending_Tool_Call,
	out_turns: ^[dynamic]Memory_Tool_Turn,
	call_id, fallback_tool_name: string,
	is_err: bool,
	out_text: string,
	turn_idx: int,
	ts_date: string,
	alloc: runtime.Allocator,
) {
	call: Pending_Tool_Call
	has_call := false
	if call_id != "" {
		if c, ok := pending^[call_id]; ok {
			call = c
			has_call = true
			delete_key(pending, call_id)
		}
	}
	if has_call {
		if call.suppressed do return
	} else {
		// Unpaired tool_result without its tool_call: never index read/list tools, and fail closed
		// for non-error unpaired results since we can't verify the command wasn't denylisted.
		if fallback_tool_name == "" || memory_tool_is_skipped_read(fallback_tool_name) || memory_tool_is_shell(fallback_tool_name) {
			return
		}
		call = Pending_Tool_Call{name = fallback_tool_name}
	}

	err_now := is_err || stats_codex_output_looks_error(out_text)
	if !err_now && !call.is_high_signal do return

	// Skip output redaction entirely when nothing from output will be indexed (e.g. non-error git/edit),
	// and bound multi-MB outputs to first 8 KiB + last 8 KiB before running regex redaction.
	need_out := len(out_text) > 0 && (err_now || call.is_sql || call.is_build_test)
	red_out := ""
	if need_out {
		red_out = memory_redact(memory_tool_bound_output(out_text), context.temp_allocator)
	}
	red_name := memory_redact(call.name, context.temp_allocator)

	body := ""
	if err_now {
		arg_part := cut_utf8(call.arg_sig, TOOL_ERR_ARG_MAX_BYTES)
		err_part := memory_tool_extract_error_lines(red_out, TOOL_ERR_OUT_MAX_BYTES)
		if arg_part != "" && err_part != "" {
			body = fmt.aprintf("Tool %s: %s -> [error] %s", red_name, arg_part, err_part, allocator = alloc)
		} else if arg_part != "" {
			body = fmt.aprintf("Tool %s: %s -> [error]", red_name, arg_part, allocator = alloc)
		} else if err_part != "" {
			body = fmt.aprintf("Tool %s -> [error] %s", red_name, err_part, allocator = alloc)
		} else {
			body = fmt.aprintf("Tool %s -> [error]", red_name, allocator = alloc)
		}
	} else {
		arg_part := cut_utf8(call.arg_sig, TOOL_SIG_MAX_BYTES)
		if arg_part == "" do return
		summary := memory_tool_extract_summary_line(red_out, call.is_sql, call.is_build_test, TOOL_SUMMARY_MAX_BYTES)
		if summary != "" {
			body = fmt.aprintf("Tool %s: %s -> %s", red_name, arg_part, summary, allocator = alloc)
		} else {
			body = fmt.aprintf("Tool %s: %s", red_name, arg_part, allocator = alloc)
		}
	}

	append(out_turns, Memory_Tool_Turn{
		turn_idx = turn_idx,
		date     = ts_date,
		body     = body,
		is_error = err_now,
	})
}

// Emits redacted, bounded `role = 'tool'` chunks with a separate MEMORY_TOOL_MAX_CHUNKS (200)
// budget per session (prioritizing error tool turns first, then recent high-signal tool calls,
// preserving chronological order). Anchors every tool chunk to its prose turn_idx with monotonic
// sub_idx and domain-separated chunk_id ("transcript_tool") so prose chunks/turn numbers never shift.
@(private = "file")
memory_emit_tool_chunks :: proc(
	src: Memory_Source,
	title: string,
	tool_turns: []Memory_Tool_Turn,
	dst: ^[dynamic]Memory_Chunk,
	alloc: runtime.Allocator,
) {
	if len(tool_turns) == 0 do return
	Tagged_Tool :: struct {
		chunk:    Memory_Chunk,
		is_error: bool,
	}
	tagged := make([dynamic]Tagged_Tool, 0, len(tool_turns), alloc)
	sub_by_turn := make(map[int]int, 16, context.temp_allocator)
	for tt in tool_turns {
		sub := sub_by_turn[tt.turn_idx]
		sub_by_turn[tt.turn_idx] = sub + 1
		body := cut_utf8(memory_redact(tt.body, alloc), MEMORY_CHUNK_MAX_BYTES)
		append(&tagged, Tagged_Tool{
			chunk = Memory_Chunk{
				chunk_id  = memory_chunk_id("transcript_tool", src.path, tt.turn_idx, tt.turn_idx, sub, alloc),
				role      = "tool",
				date      = tt.date,
				title     = title,
				start_pos = tt.turn_idx,
				end_pos   = tt.turn_idx,
				body      = body,
			},
			is_error = tt.is_error,
		})
	}

	if len(tagged) <= MEMORY_TOOL_MAX_CHUNKS {
		for tc in tagged do append(dst, tc.chunk)
		return
	}

	// Over budget: prioritize error tool turns first (most recent errors first), then fill remaining
	// budget with most recent non-error high-signal tool calls, preserving chronological order.
	keep := make([]bool, len(tagged), alloc)
	budget := MEMORY_TOOL_MAX_CHUNKS
	for i := len(tagged) - 1; i >= 0 && budget > 0; i -= 1 {
		if tagged[i].is_error {
			keep[i] = true
			budget -= 1
		}
	}
	for i := len(tagged) - 1; i >= 0 && budget > 0; i -= 1 {
		if !tagged[i].is_error {
			keep[i] = true
			budget -= 1
		}
	}
	for tc, i in tagged {
		if keep[i] do append(dst, tc.chunk)
	}
}

@(private = "package")
STATS_CALL_MAP_CAP :: 1024
@(private = "file")
STATS_FAILED_MAP_CAP :: 512
@(private = "file")
STATS_SIG_MAX_BYTES :: 256

@(private = "file")
EPISODE_SUMMARY_MAX_BYTES :: 200

@(private = "file")
Session_Stats_Acc :: struct {
	model:                       string,
	date_ts:                     i64,
	first_ts_ms:                 i64,
	last_ts_ms:                  i64,
	agent_role:                  string,
	input_tokens:                i64,
	output_tokens:               i64,
	cache_read_tokens:           i64,
	cost_usd:                    f64,
	tool_calls:                  int,
	tool_err_count:              int,
	cur_err_streak:              int,
	max_err_streak:              int,
	cur_ident_streak:            int,
	max_identical_call_streak:   int,
	interrupts:                     int,
	interrupt_counted_this_turn:    bool,
	had_tool_err_since_user_prompt: bool,
	failed_then_succeeded:          int,
	repeated_prompts:            int,
	edited_files:                [2]string,
	edited_file_count:           int,
	last_call_sig:               string,
	last_user_prompt:            string,
	call_sig_by_id:              map[string]string,
	failed_sigs:                 map[string]bool,
}

@(private = "file")
stats_acc_init :: proc(acc: ^Session_Stats_Acc, alloc: runtime.Allocator) {
	acc.call_sig_by_id = make(map[string]string, 32, alloc)
	acc.failed_sigs = make(map[string]bool, 16, alloc)
}

@(private = "package")
transcript_is_synthetic_model :: proc(raw: string) -> bool {
	return strings.equal_fold(strings.trim_space(raw), "<synthetic>")
}

@(private = "file")
stats_record_model :: proc(acc: ^Session_Stats_Acc, raw_model: string, alloc: runtime.Allocator) {
	if transcript_is_synthetic_model(raw_model) do return
	norm := scope_normalize_model(raw_model, alloc)
	if norm != "" {
		acc.model = norm
	}
}

@(private = "file")
stats_record_ts_ms_span :: proc(acc: ^Session_Stats_Acc, raw_ts: i64) {
	if raw_ts <= 0 do return
	ms := raw_ts > 1_000_000_000_000 ? raw_ts : raw_ts * 1000
	if ms <= 0 do return
	if acc.first_ts_ms == 0 || ms < acc.first_ts_ms do acc.first_ts_ms = ms
	if ms > acc.last_ts_ms do acc.last_ts_ms = ms
}

@(private = "file")
stats_record_ts_iso :: proc(acc: ^Session_Stats_Acc, iso: string, record_span := true) {
	if iso == "" do return
	t, consumed := time.rfc3339_to_time_utc(iso)
	if consumed <= 0 do return
	sec := time.time_to_unix(t)
	if sec > acc.date_ts {
		acc.date_ts = sec
	}
	if record_span {
		if ms := tool_calls_parse_iso_ms(iso); ms > 0 {
			stats_record_ts_ms_span(acc, ms)
		} else if sec > 0 {
			stats_record_ts_ms_span(acc, sec * 1000)
		}
	}
}

@(private = "file")
stats_record_ts_ms :: proc(acc: ^Session_Stats_Acc, ms: i64) {
	if ms <= 0 do return
	sec := ms > 1_000_000_000_000 ? ms / 1000 : ms
	if sec > acc.date_ts {
		acc.date_ts = sec
	}
	stats_record_ts_ms_span(acc, ms)
}

@(private = "file")
stats_json_i64 :: proc(o: json.Object, k: string) -> i64 {
	#partial switch x in o[k] {
	case json.Integer: return max(i64(x), 0)
	case json.Float:   return max(i64(x), 0)
	}
	return 0
}

@(private = "file")
stats_json_f64 :: proc(o: json.Object, k: string) -> f64 {
	#partial switch x in o[k] {
	case json.Integer: return max(f64(x), 0.0)
	case json.Float:   return max(f64(x), 0.0)
	}
	return 0.0
}

@(private = "file")
stats_record_usage :: proc(acc: ^Session_Stats_Acc, inp, outp, cache_read: i64, cost: f64) {
	if inp > 0 do acc.input_tokens += inp
	if outp > 0 do acc.output_tokens += outp
	if cache_read > 0 do acc.cache_read_tokens += cache_read
	if cost > 0 do acc.cost_usd += cost
}

// The model call behind pi's compaction or branch summary entry (its `usage`; agyActual preferred).
@(private = "file")
stats_record_summary_usage :: proc(acc: ^Session_Stats_Acc, o: json.Object) {
	u, ok := o["usage"].(json.Object)
	if !ok do return
	cost := 0.0
	if co, cok := u["cost"].(json.Object); cok do cost = stats_json_f64(co, "total")
	stats_record_usage(acc, usage_agy_actual(u, "input", stats_json_i64(u, "input")), usage_agy_actual(u, "output", stats_json_i64(u, "output")), usage_agy_actual(u, "cacheRead", stats_json_i64(u, "cacheRead")), cost)
}

// Normalizes a subagent role identifier (e.g. "deckhand.worker", "deckhand.reviewer",
// "blender-artist"). Returns "" if invalid or generic non-role token.
@(private = "package")
subagent_normalize_role_name :: proc(raw: string, alloc := context.temp_allocator) -> string {
	s := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	s = strings.trim(s, `"'` + "`<>()[]{}:;,")
	if len(s) == 0 || len(s) > 64 do return ""
	if strings.contains(s, "..") do return ""
	switch s {
	case "pi", "claude", "codex", "copilot", "system", "user", "assistant", "tool", "developer", "true", "false", "subagent":
		return ""
	}
	c0 := s[0]
	if !((c0 >= 'a' && c0 <= 'z') || (c0 >= '0' && c0 <= '9')) do return ""
	for i in 0 ..< len(s) {
		ch := s[i]
		ok := (ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch == '.' || ch == '-' || ch == '_'
		if !ok do return ""
	}
	return strings.clone(s, alloc)
}

// Extracts normalized agent role from `<active_agent name="..."/>` (or `name='...'`) inside text.
@(private = "package")
subagent_extract_active_agent_tag :: proc(text: string, alloc := context.temp_allocator) -> string {
	if len(text) < 15 || !strings.contains(text, "<active_agent") do return ""
	rest := text
	for {
		idx := strings.index(rest, "<active_agent")
		if idx < 0 do return ""
		after := rest[idx + len("<active_agent"):]
		gt := strings.index_byte(after, '>')
		if gt < 0 do return ""
		tag_body := after[:gt]
		nidx := strings.index(tag_body, "name=")
		if nidx >= 0 {
			val := strings.trim_left_space(tag_body[nidx + len("name="):])
			if len(val) >= 2 && (val[0] == '"' || val[0] == '\'') {
				q := val[0]
				end_q := strings.index_byte(val[1:], q)
				if end_q > 0 {
					if norm := subagent_normalize_role_name(val[1:1 + end_q], alloc); norm != "" {
						return norm
					}
				}
			}
		}
		rest = after[gt + 1:]
	}
}

// Extracts normalized subagent role from a JSON object's metadata fields (session header or custom entry).
@(private = "package")
subagent_extract_role_from_obj :: proc(o: json.Object, alloc := context.temp_allocator) -> string {
	for k in ([?]string{"agentRole", "agent_role", "subagentRole", "subagent_role", "subagent", "agent", "role"}) {
		if sv, ok := o[k].(json.String); ok {
			if norm := subagent_normalize_role_name(string(sv), alloc); norm != "" do return norm
		}
	}
	for k in ([?]string{"systemPrompt", "system_prompt", "customPrompt", "prompt"}) {
		if sv, ok := o[k].(json.String); ok {
			if norm := subagent_extract_active_agent_tag(string(sv), alloc); norm != "" do return norm
		}
	}
	return ""
}

// Fallback subagent role extraction from nested run folder metadata (e.g. "deckhand.worker/run-1" or "worker-run-1").
@(private = "package")
subagent_extract_role_from_path :: proc(path_or_rel: string, alloc := context.temp_allocator) -> string {
	if path_or_rel == "" do return ""
	low := strings.to_lower(path_or_rel, context.temp_allocator)
	for seg in strings.split(low, "/", context.temp_allocator) {
		s := strings.trim_space(seg)
		if s == "" || s == "session.jsonl" || strings.has_prefix(s, "run-") do continue
		if strings.has_prefix(s, "deckhand.") {
			if norm := subagent_normalize_role_name(s, alloc); norm != "" do return norm
		}
		switch s {
		case "worker", "reviewer", "researcher", "simplifier":
			return fmt.aprintf("deckhand.%s", s, allocator = alloc)
		}
		for role in ([?]string{"deckhand.worker", "deckhand.reviewer", "deckhand.researcher", "deckhand.simplifier"}) {
			if strings.contains(s, role) do return strings.clone(role, alloc)
		}
	}
	return ""
}

// Extracts structured final report outcome from the last assistant message or ending error flag.
// Recognized values: "done", "partial", "blocked", "approve", "approve-with-fixes", "block", "error", or "".
@(private = "package")
stats_extract_outcome :: proc(last_asst_text: string, ended_in_error: bool) -> string {
	if ended_in_error do return "error"
	if strings.trim_space(last_asst_text) == "" do return ""

	match_token :: proc(after_raw: string, candidates: []string) -> string {
		s := strings.trim_left(after_raw, " \t:*`-•>")
		if len(s) == 0 do return ""
		for cand in candidates {
			if len(s) >= len(cand) && strings.equal_fold(s[:len(cand)], cand) {
				rest := s[len(cand):]
				// Ensure word boundary (not matching "approve" inside "approved" or "approve-with-fixes")
				if len(rest) > 0 {
					c := rest[0]
					if (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-' || c == '_' {
						continue
					}
				}
				// Reject template instructions like "`done | partial | blocked`" or "approve | approve-with-fixes | block"
				rest_trim := strings.trim_left(rest, " \t`*_")
				if len(rest_trim) > 0 && rest_trim[0] == '|' do continue
				return cand
			}
		}
		return ""
	}

	low := strings.to_lower(last_asst_text, context.temp_allocator)
	verdict_cands := [?]string{"approve-with-fixes", "approve", "block"}
	result_cands := [?]string{"done", "partial", "blocked"}

	match_after_marker :: proc(ln, marker: string, cands: []string) -> string {
		// Scan every occurrence of marker on the line (right-to-left via repeated last_index)
		// so markdown like "2. **Verdict:** `VERDICT: approve`" matches the inner value cleanly.
		rest := ln
		for len(rest) >= len(marker) {
			idx := strings.last_index(rest, marker)
			if idx < 0 do break
			if tok := match_token(rest[idx + len(marker):], cands); tok != "" {
				return tok
			}
			rest = rest[:idx]
		}
		return ""
	}

	// Scan lines in reverse so the final report section wins over any earlier mentions.
	lines := strings.split_lines(low, context.temp_allocator)
	for i := len(lines) - 1; i >= 0; i -= 1 {
		ln := strings.trim_space(lines[i])
		if ln == "" do continue
		for mk in ([?]string{"verdict:", "verdict**:", "verdict:**"}) {
			if tok := match_after_marker(ln, mk, verdict_cands[:]); tok != "" {
				return tok
			}
		}
		for mk in ([?]string{"result:", "result**:", "result:**"}) {
			if tok := match_after_marker(ln, mk, result_cands[:]); tok != "" {
				return tok
			}
		}
		if ln == "## result" || ln == "### result" || ln == "# result" {
			for j := i + 1; j < len(lines) && j <= i + 3; j += 1 {
				next_ln := strings.trim_space(lines[j])
				if next_ln == "" do continue
				if tok := match_token(next_ln, result_cands[:]); tok != "" {
					return tok
				}
				break
			}
		}
	}
	return ""
}

// Structural harness interrupt markers ONLY — never generic substrings like "permission denied",
// so normal user prompts mentioning errors stay searchable in FTS and titles.
@(private = "package")
stats_is_interrupt_text :: proc(txt: string) -> bool {
	return strings.has_prefix(txt, "[Request interrupted") || strings.has_prefix(txt, "<turn_aborted>")
}

// User denial / interrupt markers in tool results ONLY — excludes generic shell "permission denied"
// errors (e.g. `ls: /root: Permission denied`) which are ordinary command failures, not user interrupts.
@(private = "file")
stats_err_has_interrupt_or_denial :: proc(out_text: string) -> bool {
	if out_text == "" do return false
	low := strings.to_lower(out_text, context.temp_allocator)
	return strings.contains(low, "user denied") ||
		strings.contains(low, "tool use was rejected") ||
		strings.contains(low, "interrupted by user") ||
		strings.contains(low, "rejected by user") ||
		strings.contains(low, "aborted by user")
}

// Deduplicates interrupts to at most 1 per turn (reset on the next real non-interrupt user prompt)
// so paired markers (e.g. tool_result denial + [Request interrupted...] or Codex turn_aborted event
// + <turn_aborted> message) never double-count.
@(private = "file")
stats_record_interrupt :: proc(acc: ^Session_Stats_Acc) {
	if !acc.interrupt_counted_this_turn {
		acc.interrupts += 1
		acc.interrupt_counted_this_turn = true
	}
}

// Detects JSON-style `"exit_code": N` (nonzero) in Codex tool outputs alongside review_output_looks_error.
@(private = "package")
stats_codex_output_looks_error :: proc(out_text: string) -> bool {
	if out_text == "" do return false
	if review_output_looks_error(out_text) do return true
	low := strings.to_lower(out_text, context.temp_allocator)
	rest := low
	needle := `"exit_code"`
	for {
		idx := strings.index(rest, needle)
		if idx < 0 do break
		after := rest[idx + len(needle):]
		rest = after
		i := 0
		for i < len(after) && (after[i] == ' ' || after[i] == ':' || after[i] == '\t') {
			i += 1
		}
		if i >= len(after) do continue
		sign := 1
		if after[i] == '-' {
			sign = -1
			i += 1
		}
		start := i
		for i < len(after) && after[i] >= '0' && after[i] <= '9' {
			i += 1
		}
		if i == start do continue
		if code, ok := strconv.parse_int(after[start:i]); ok && code * sign != 0 {
			return true
		}
	}
	return false
}

@(private = "file")
stats_normalize_prompt :: proc(raw: string, alloc: runtime.Allocator) -> string {
	low := strings.to_lower(strings.trim_space(raw), context.temp_allocator)
	if low == "" do return ""
	b := strings.builder_make(context.temp_allocator)
	in_ws := false
	for i in 0 ..< len(low) {
		ch := low[i]
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
			if !in_ws && strings.builder_len(b) > 0 {
				strings.write_byte(&b, ' ')
				in_ws = true
			}
		} else {
			strings.write_byte(&b, ch)
			in_ws = false
		}
		if strings.builder_len(b) >= STATS_SIG_MAX_BYTES do break
	}
	return strings.clone(strings.trim_space(strings.to_string(b)), alloc)
}

@(private = "file")
stats_prompt_is_concise_correction :: proc(raw_txt: string) -> bool {
	trimmed := strings.trim_space(raw_txt)
	if trimmed == "" || len(trimmed) > 280 do return false
	low := strings.to_lower(trimmed, context.temp_allocator)
	for pref in ([]string{
		"no,", "no ", "nope", "wrong", "don't ", "dont ", "do not ",
		"stop", "actually,", "actually ", "not that", "that's wrong", "thats wrong",
		"instead,", "instead ", "you missed", "you forgot",
	}) {
		if strings.has_prefix(low, pref) do return true
	}
	for sub in ([]string{
		"instead of", "wrong file", "wrong path", "wrong command", "try again",
	}) {
		if strings.contains(low, sub) do return true
	}
	return false
}

@(private = "file")
stats_record_user_prompt :: proc(acc: ^Session_Stats_Acc, raw_txt: string, alloc: runtime.Allocator) -> (is_correction: bool) {
	// A new real user prompt starts a fresh turn for interrupt deduplication.
	acc.interrupt_counted_this_turn = false
	had_err := acc.had_tool_err_since_user_prompt
	acc.had_tool_err_since_user_prompt = false
	norm := stats_normalize_prompt(raw_txt, alloc)
	if norm == "" do return false
	if acc.last_user_prompt != "" && norm == acc.last_user_prompt {
		acc.repeated_prompts += 1
		return true
	}
	acc.last_user_prompt = norm
	return had_err && stats_prompt_is_concise_correction(raw_txt)
}

@(private = "file")
stats_write_norm_val :: proc(b: ^strings.Builder, v: json.Value) {
	if strings.builder_len(b^) >= STATS_SIG_MAX_BYTES do return
	switch x in v {
	case json.Null:
		strings.write_string(b, "null")
	case json.Boolean:
		strings.write_string(b, x ? "true" : "false")
	case json.Integer:
		fmt.sbprintf(b, "%d", x)
	case json.Float:
		fmt.sbprintf(b, "%g", x)
	case json.String:
		one := strings.trim_space(one_line(string(x), context.temp_allocator))
		rem := STATS_SIG_MAX_BYTES - strings.builder_len(b^)
		if rem > 0 {
			strings.write_string(b, cut_utf8(one, rem))
		}
	case json.Array:
		strings.write_byte(b, '[')
		for el, i in x {
			if strings.builder_len(b^) >= STATS_SIG_MAX_BYTES do break
			if i > 0 do strings.write_byte(b, ',')
			stats_write_norm_val(b, el)
		}
		strings.write_byte(b, ']')
	case json.Object:
		keys := make([dynamic]string, 0, len(x), context.temp_allocator)
		for k in x do append(&keys, k)
		slice.sort(keys[:])
		strings.write_byte(b, '{')
		for k, i in keys {
			if strings.builder_len(b^) >= STATS_SIG_MAX_BYTES do break
			if i > 0 do strings.write_byte(b, ',')
			strings.write_string(b, k)
			strings.write_byte(b, '=')
			stats_write_norm_val(b, x[k])
		}
		strings.write_byte(b, '}')
	}
}

@(private = "file")
stats_canonical_tool_sig :: proc(tool_name: string, input_val: json.Value, alloc: runtime.Allocator) -> string {
	tn := strings.to_lower(strings.trim_space(tool_name), context.temp_allocator)
	if tn == "" do tn = "tool"
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, tn)
	strings.write_byte(&b, '|')
	if input_val != nil {
		stats_write_norm_val(&b, input_val)
	}
	return strings.clone(strings.to_string(b), alloc)
}

@(private = "file")
stats_record_tool_call :: proc(acc: ^Session_Stats_Acc, call_id, tool_name: string, input_val: json.Value, alloc: runtime.Allocator) {
	acc.tool_calls += 1
	sig := stats_canonical_tool_sig(tool_name, input_val, alloc)
	if sig == acc.last_call_sig {
		acc.cur_ident_streak += 1
	} else {
		acc.last_call_sig = sig
		acc.cur_ident_streak = 1
	}
	if acc.cur_ident_streak > acc.max_identical_call_streak {
		acc.max_identical_call_streak = acc.cur_ident_streak
	}
	if call_id != "" {
		if len(acc.call_sig_by_id) >= STATS_CALL_MAP_CAP {
			clear(&acc.call_sig_by_id)
		}
		acc.call_sig_by_id[strings.clone(call_id, alloc)] = sig
	}
}

@(private = "file")
stats_record_edited_files :: proc(acc: ^Session_Stats_Acc, tool_name: string, raw_inp: json.Value, home, real_home: string, alloc: runtime.Allocator) {
	if acc.edited_file_count >= len(acc.edited_files) do return
	if !memory_tool_is_edit_write(tool_name) do return
	inp := raw_inp
	if sv, is_str := raw_inp.(json.String); is_str {
		trimmed := strings.trim_space(string(sv))
		if len(trimmed) >= 2 && trimmed[0] == '{' {
			if obj, ok := memory_parse_jsonl_object(trimmed, context.temp_allocator); ok {
				inp = obj
			}
		}
	}
	paths := memory_tool_extract_edit_paths(inp)
	for p in paths {
		if acc.edited_file_count >= len(acc.edited_files) do break
		if memory_basename_is_secret_for_summary(p, home, real_home) do continue
		norm, _ := strings.replace_all(p, "\\", "/", context.temp_allocator)
		base := strings.trim_space(filepath.base(norm))
		if base == "" || base == "." || base == ".." do continue
		if memory_redact(base, context.temp_allocator) != base do continue
		clean_base := cut_utf8(memory_sanitize_title(base, context.temp_allocator), 48)
		if clean_base == "" do continue
		dup := false
		for i in 0 ..< acc.edited_file_count {
			if acc.edited_files[i] == clean_base {
				dup = true
				break
			}
		}
		if !dup {
			acc.edited_files[acc.edited_file_count] = strings.clone(clean_base, alloc)
			acc.edited_file_count += 1
		}
	}
}

// Deterministic $0 1-line episode summary (<= 200 bytes UTF-8, redacted, sanitized, strictly
// excluding secret-looking basenames) from first_prompt + up to 2 edited basenames + error count.
@(private = "package")
memory_build_episode_summary :: proc(
	first_prompt, fallback_title: string,
	edited_files: []string,
	tool_err_count: int,
	alloc := context.temp_allocator,
) -> string {
	raw_head := strings.trim_space(first_prompt)
	if raw_head == "" do raw_head = strings.trim_space(fallback_title)
	head := memory_sanitize_title(memory_redact(raw_head, context.temp_allocator), context.temp_allocator)

	n_files := min(len(edited_files), 2)
	files_str := n_files > 0 ? strings.join(edited_files[:n_files], ", ", context.temp_allocator) : ""
	err_str := ""
	if tool_err_count == 1 {
		err_str = "1 error"
	} else if tool_err_count > 1 {
		err_str = fmt.tprintf("%d errors", tool_err_count)
	}

	suffix := ""
	if files_str != "" && err_str != "" {
		suffix = fmt.tprintf(" [%s; %s]", files_str, err_str)
	} else if files_str != "" {
		suffix = fmt.tprintf(" [%s]", files_str)
	} else if err_str != "" {
		suffix = fmt.tprintf(" [%s]", err_str)
	}

	combined := ""
	if head == "" {
		combined = strings.trim_space(suffix)
	} else if suffix == "" {
		combined = cut_utf8(head, EPISODE_SUMMARY_MAX_BYTES)
	} else if len(head) + len(suffix) <= EPISODE_SUMMARY_MAX_BYTES {
		combined = fmt.tprintf("%s%s", head, suffix)
	} else if len(suffix) < EPISODE_SUMMARY_MAX_BYTES {
		head_budget := EPISODE_SUMMARY_MAX_BYTES - len(suffix)
		trimmed_head := strings.trim_right_space(cut_utf8(head, head_budget))
		combined = trimmed_head != "" ? fmt.tprintf("%s%s", trimmed_head, suffix) : strings.trim_space(suffix)
	} else {
		combined = cut_utf8(head, EPISODE_SUMMARY_MAX_BYTES)
	}

	final := cut_utf8(memory_sanitize_title(memory_redact(combined, context.temp_allocator), context.temp_allocator), EPISODE_SUMMARY_MAX_BYTES)
	if final == "" do return ""
	return strings.clone(final, alloc)
}

@(private = "file")
stats_record_tool_result :: proc(acc: ^Session_Stats_Acc, call_id, fallback_tool_name: string, is_err: bool, out_text: string, alloc: runtime.Allocator, codex_mode := false, benign_miss := false) -> (key: string) {
	err_now := !benign_miss && (is_err || (codex_mode ? stats_codex_output_looks_error(out_text) : review_output_looks_error(out_text)))
	if call_id != "" {
		key = acc.call_sig_by_id[call_id]
	}
	if key == "" && fallback_tool_name != "" {
		key = stats_canonical_tool_sig(fallback_tool_name, nil, alloc)
	}
	if err_now {
		acc.tool_err_count += 1
		acc.had_tool_err_since_user_prompt = true
		acc.cur_err_streak += 1
		if acc.cur_err_streak > acc.max_err_streak {
			acc.max_err_streak = acc.cur_err_streak
		}
		if key != "" && len(acc.failed_sigs) < STATS_FAILED_MAP_CAP {
			acc.failed_sigs[key] = true
		}
		if stats_err_has_interrupt_or_denial(out_text) {
			stats_record_interrupt(acc)
		}
	} else {
		acc.cur_err_streak = 0
		if key != "" && acc.failed_sigs[key] {
			delete_key(&acc.failed_sigs, key)
			acc.failed_then_succeeded += 1
		}
	}
	return key
}

// Recounts session_stats after `tool_tracker_finalize` demoted zero-cost probes, with the streaming
// path's rules: a demoted row counts like a benign miss, and failed_then_succeeded is keyed on
// `stats_canonical_tool_sig` (the `stats_key` stamped on each row).
@(private = "file")
stats_recompute_from_tracker :: proc(acc: ^Session_Stats_Acc, tr: ^Tool_Call_Tracker) {
	if tr.probes_demoted <= 0 do return
	// Exact: demotion only touches retained rows, each counted once as an error while streaming.
	acc.tool_err_count = max(acc.tool_err_count - tr.probes_demoted, 0)
	// Trimmed rows no longer cover the whole session, so keep the streaming streak and failed_then_succeeded values.
	if tr.rows_trimmed do return
	cur_streak := 0
	max_streak := 0
	fts := 0
	failed_sigs := make(map[string]bool, 16, context.temp_allocator)
	for r in tr.rows {
		if r.is_error {
			cur_streak += 1
			if cur_streak > max_streak do max_streak = cur_streak
			if r.stats_key != "" && len(failed_sigs) < STATS_FAILED_MAP_CAP {
				failed_sigs[r.stats_key] = true
			}
		} else {
			cur_streak = 0
			if r.stats_key != "" && failed_sigs[r.stats_key] {
				delete_key(&failed_sigs, r.stats_key)
				fts += 1
			}
		}
	}
	acc.failed_then_succeeded = fts
	// An overflow reset the streaming streak at a point rows don't record; keep the streaming streak then.
	if !tr.saw_overflow {
		acc.cur_err_streak = cur_streak
		acc.max_err_streak = max_streak
	}
}

@(private = "file")
stats_attach_tool_tracker :: proc(row: ^Session_Stats_Row, tr: ^Tool_Call_Tracker, partial_scan: bool) {
	row.ended_in_error = tr.ended_in_error
	row.end_error_sig = tr.end_error_sig
	row.compaction_count = tr.compaction_count
	row.user_wait_ms = tr.user_wait_ms
	row.user_wait_gaps = tr.user_wait_gaps
	row.partial_scan = partial_scan
	row.tail_min_ts_ms = tr.tail_min_ts_ms
	row.tool_call_rows = tr.rows
}

@(private = "file")
stats_finalize :: proc(acc: ^Session_Stats_Acc, harness, proj_path, title: string, file_mtime_ns: i64, alloc: runtime.Allocator) -> Session_Stats_Row {
	ts := acc.date_ts
	if ts <= 0 && file_mtime_ns > 0 {
		ts = file_mtime_ns / 1_000_000_000
	}
	proj_root := proj_path != "" ? scope_canonical_repo_root(proj_path, alloc) : ""
	dur_ms := (acc.first_ts_ms > 0 && acc.last_ts_ms >= acc.first_ts_ms) ? (acc.last_ts_ms - acc.first_ts_ms) : 0
	return Session_Stats_Row{
		valid                     = true,
		harness                   = harness,
		project_root              = proj_root,
		model                     = acc.model,
		title                     = title,
		date_ts                   = ts,
		tool_calls                = acc.tool_calls,
		max_err_streak            = acc.max_err_streak,
		max_identical_call_streak = acc.max_identical_call_streak,
		interrupts                = acc.interrupts,
		failed_then_succeeded     = acc.failed_then_succeeded,
		repeated_prompts          = acc.repeated_prompts,
		papercut_count            = 0,
		agent_role                = acc.agent_role,
		input_tokens              = acc.input_tokens,
		output_tokens             = acc.output_tokens,
		cache_read_tokens         = acc.cache_read_tokens,
		cost_usd                  = acc.cost_usd,
		duration_ms               = dur_ms,
	}
}

// Bounded streaming zstd decompressor for an already-opened regular FD (O_NOFOLLOW).
// Refuses frames requesting a window > 2^CODEX_ZST_WINDOW_LOG_MAX, rejects corrupt/truncated frames,
// and caps both compressed bytes read (max_in_bytes) and decompressed bytes produced (max_out_bytes).
// When header_cap > 0 && tail_cap > 0 && hard_out_cap > max_out_bytes, oversized valid streams
// keep complete leading header lines + a line-aligned rolling tail up to hard_out_cap.
@(private = "package")
memory_read_codex_zst_fd_bounded :: proc(
	fd: posix.FD,
	max_in_bytes: i64,
	max_out_bytes: i64,
	allocator := context.temp_allocator,
	header_cap: i64 = 0,
	tail_cap: i64 = 0,
	hard_out_cap: i64 = 0,
) -> (data: []u8, ok: bool) {
	if max_in_bytes <= 0 || max_out_bytes <= 0 do return nil, false
	d := zstd.dctx_create()
	if d == nil do return nil, false
	defer zstd.dctx_free(d)
	if zstd.is_error(zstd.dctx_set_parameter(d, zstd.D_WINDOW_LOG_MAX, CODEX_ZST_WINDOW_LOG_MAX)) != 0 {
		return nil, false
	}

	allow_oversized := header_cap > 0 && tail_cap > 0 && hard_out_cap > max_out_bytes
	eff_hard_out := allow_oversized ? hard_out_cap : max_out_bytes

	in_buf: [CODEX_ZST_READ]u8
	out_chunk: [32 * 1024]u8

	buf := make([dynamic]u8, 0, int(min(max_out_bytes, i64(64 * 1024))), allocator)
	oversized := false
	header_buf := make([dynamic]u8, 0, 0, context.temp_allocator)
	tail_buf := make([dynamic]u8, 0, 0, context.temp_allocator)

	total_in: i64 = 0
	total_out: i64 = 0
	last_r: uint = 0
	saw_any := false

	for {
		n := posix.read(fd, raw_data(in_buf[:]), len(in_buf))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			delete(buf)
			return nil, false
		}
		if n == 0 do break
		saw_any = true
		if total_in + i64(n) > max_in_bytes {
			delete(buf)
			return nil, false
		}
		total_in += i64(n)

		input := zstd.In_Buffer{raw_data(in_buf[:]), uint(n), 0}
		for input.pos < input.size {
			output := zstd.Out_Buffer{raw_data(out_chunk[:]), len(out_chunk), 0}
			before_in, before_out := input.pos, output.pos
			r := zstd.decompress_stream(d, &output, &input)
			if zstd.is_error(r) != 0 {
				delete(buf)
				return nil, false
			}
			last_r = r
			if output.pos > 0 {
				piece := out_chunk[:output.pos]
				if total_out + i64(len(piece)) > eff_hard_out {
					delete(buf)
					return nil, false
				}
				total_out += i64(len(piece))

				if !oversized {
					if i64(len(buf)) + i64(len(piece)) <= max_out_bytes {
						append(&buf, ..piece)
					} else if allow_oversized {
						oversized = true
						// Preserve leading header_cap bytes (complete lines) and rolling tail_cap bytes.
						h_take := int(min(i64(len(buf)), header_cap))
						append(&header_buf, ..buf[:h_take])
						t_keep := int(min(i64(len(buf)), tail_cap))
						if t_keep > 0 {
							append(&tail_buf, ..buf[len(buf) - t_keep:])
						}
						clear(&buf)
						append(&tail_buf, ..piece)
						if i64(len(tail_buf)) > tail_cap * 2 {
							drop := len(tail_buf) - int(tail_cap)
							copy(tail_buf[:], tail_buf[drop:])
							resize(&tail_buf, int(tail_cap))
						}
					} else {
						delete(buf)
						return nil, false
					}
				} else {
					append(&tail_buf, ..piece)
					if i64(len(tail_buf)) > tail_cap * 2 {
						drop := len(tail_buf) - int(tail_cap)
						copy(tail_buf[:], tail_buf[drop:])
						resize(&tail_buf, int(tail_cap))
					}
				}
			}
			if input.pos == before_in && output.pos == before_out {
				delete(buf)
				return nil, false
			}
		}
	}

	if saw_any && last_r != 0 {
		delete(buf)
		return nil, false
	}

	if !oversized {
		return buf[:], true
	}

	// Trim header to last complete newline and tail to first complete newline after trim.
	header_len := 0
	for i := len(header_buf) - 1; i >= 0; i -= 1 {
		if header_buf[i] == '\n' {
			header_len = i + 1
			break
		}
	}
	t_start := len(tail_buf) > int(tail_cap) ? len(tail_buf) - int(tail_cap) : 0
	tail_raw := tail_buf[t_start:]
	tail_slice: []u8
	for i in 0 ..< len(tail_raw) {
		if tail_raw[i] == '\n' {
			if i + 1 < len(tail_raw) do tail_slice = tail_raw[i + 1:]
			break
		}
	}
	if header_len > 0 do append(&buf, ..header_buf[:header_len])
	if len(tail_slice) > 0 do append(&buf, ..tail_slice)
	return buf[:], true
}

// Opens path safely (O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, S_ISREG, optional root/cred checks)
// and decompresses a zstd-compressed Codex rollout within strict input/output byte caps.
@(private = "package")
memory_read_codex_zst_bounded :: proc(
	path: string,
	max_in_bytes: i64,
	max_out_bytes: i64,
	check_cred := true,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
	expect_root_real := "",
	allocator := context.temp_allocator,
) -> (data: []u8, stamp: Disk_Stamp, ok: bool) {
	fd, st, open_ok := memory_open_regular_fd(path, check_cred, has_cred_snapshot, cred_ids, expect_root_real)
	if !open_ok do return nil, {}, false
	defer posix.close(fd)
	if st.size == 0 do return nil, st, true
	if st.size > max_in_bytes do return nil, {}, false
	dec, dok := memory_read_codex_zst_fd_bounded(fd, max_in_bytes, max_out_bytes, allocator)
	if !dok do return nil, {}, false
	return dec, st, true
}

// Streams a transcript file line-by-line with bounded memory:
// - Opens with O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, S_ISREG, root containment, and cred check.
// - Derives collect_turns directly from fstat's st.size at open (not discovery-time src.size).
// - If st.size <= memory_max_transcript_bytes, collect_turns is true and reads up to that cap.
// - If memory_max_transcript_bytes < st.size <= memory_max_stats_stream_bytes, collect_turns is
//   false (FTS chunks skipped) and streams up to memory_max_stats_stream_bytes (64 MB) in fixed
//   32 KiB chunks, discarding any single line > CLAUDE_DISK_CHUNK (calling transcript_overflow(out, false)
//   to reset active error streaks so skipped giant outputs never merge separate errors) and
//   rebinding context.temp_allocator to a per-line arena reclaimed after every line.
// - If st.size > memory_max_stats_stream_bytes (64 MB), collect_turns is false and streams the
//   bounded 64 KiB leading header (complete lines only) plus the recent 16 MiB tail aligned on a
//   JSONL line boundary, calling transcript_overflow(out, true) across the skipped middle to reset both
//   active error and identical-call streaks.
@(private = "file")
memory_stream_transcript_lines :: proc(
	src: Memory_Source,
	has_cred_snapshot: bool,
	cred_ids: []Cred_Id,
	user_data: rawptr,
	on_line: proc(user_data: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool,
	out: ^Transcript_Output,
) -> (read_stamp: Disk_Stamp, collect_turns: bool, partial_scan: bool, ok: bool) {
	fd, st, open_ok := memory_open_regular_fd(
		src.path,
		check_cred = true,
		has_cred_snapshot = has_cred_snapshot,
		cred_ids = cred_ids,
		expect_root_real = src.root_real,
	)
	if !open_ok do return {}, false, false, false
	defer posix.close(fd)

	read_stamp = st
	max_fts := memory_max_transcript_bytes
	max_stream := max(memory_max_stats_stream_bytes, max_fts)
	collect_turns = !src.is_subagent && !src.stats_only_backfill && st.size <= max_fts
	read_cap := collect_turns ? max_fts : max_stream

	if st.size == 0 do return read_stamp, collect_turns, false, true

	line_arena: virtual.Arena
	_ = virtual.arena_init_growing(&line_arena)
	defer virtual.arena_destroy(&line_arena)
	line_alloc := virtual.arena_allocator(&line_arena)

	line_buf := make([dynamic]u8, 0, 4096, runtime.heap_allocator())
	defer delete(line_buf)
	line_overflow := false

	chunk: [32 * 1024]u8
	total_read: i64 = 0
	keep_going := true

	dispatch_line :: proc(
		line_buf: ^[dynamic]u8,
		line_overflow: ^bool,
		line_arena: ^virtual.Arena,
		line_alloc: runtime.Allocator,
		collect_turns: bool,
		user_data: rawptr,
		on_line: proc(user_data: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool,
		out: ^Transcript_Output,
	) -> bool {
		defer {
			clear(line_buf)
			line_overflow^ = false
			virtual.arena_free_all(line_arena)
		}
		if line_overflow^ {
			transcript_overflow(out, false)
			return true
		}
		if len(line_buf^) == 0 do return true
		s := strings.trim_right(string(line_buf^[:]), "\r")
		if len(s) == 0 do return true
		prev_temp := context.temp_allocator
		context.temp_allocator = line_alloc
		defer context.temp_allocator = prev_temp
		return on_line(user_data, s, collect_turns, line_alloc)
	}

	if strings.has_suffix(strings.to_lower(src.path, context.temp_allocator), ".jsonl.zst") {
		d := zstd.dctx_create()
		if d == nil do return {}, false, false, false
		defer zstd.dctx_free(d)
		if zstd.is_error(zstd.dctx_set_parameter(d, zstd.D_WINDOW_LOG_MAX, CODEX_ZST_WINDOW_LOG_MAX)) != 0 {
			return {}, false, false, false
		}
		in_buf: [CODEX_ZST_READ]u8
		out_chunk: [32 * 1024]u8
		total_in: i64 = 0
		total_out: i64 = 0
		last_r: uint = 0
		saw_any := false
		cap_reached := false
		collect_turns = true
		for keep_going {
			in_rem := max_stream - total_in
			if in_rem <= 0 {
				cap_reached = true
				collect_turns = false
				keep_going = false
				break
			}
			want_in := int(min(i64(len(in_buf)), in_rem))
			n := posix.read(fd, raw_data(in_buf[:]), uint(want_in))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				return {}, false, false, false
			}
			if n == 0 do break
			saw_any = true
			total_in += i64(n)

			input := zstd.In_Buffer{raw_data(in_buf[:]), uint(n), 0}
			for input.pos < input.size && keep_going {
				output := zstd.Out_Buffer{raw_data(out_chunk[:]), len(out_chunk), 0}
				before_in, before_out := input.pos, output.pos
				r := zstd.decompress_stream(d, &output, &input)
				if zstd.is_error(r) != 0 do return {}, false, false, false
				last_r = r
				if output.pos > 0 {
					rem := max_stream - total_out
					if rem <= 0 {
						cap_reached = true
						collect_turns = false
						keep_going = false
						break
					}
					take := int(min(i64(output.pos), rem))
					hit_cap_now := i64(output.pos) > rem
					total_out += i64(take)
					if total_out > max_fts {
						collect_turns = false
					}
					data := out_chunk[:take]
					off := 0
					for off < len(data) && keep_going {
						nl := -1
						for i in off ..< len(data) {
							if data[i] == '\n' {
								nl = i
								break
							}
						}
						if nl < 0 {
							if !line_overflow {
								if len(line_buf) + (len(data) - off) > CLAUDE_DISK_CHUNK {
									line_overflow = true
									clear(&line_buf)
								} else {
									append(&line_buf, ..data[off:])
								}
							}
							break
						}
						if !line_overflow {
							seg := data[off:nl]
							if len(line_buf) + len(seg) > CLAUDE_DISK_CHUNK {
								line_overflow = true
								clear(&line_buf)
							} else {
								append(&line_buf, ..seg)
							}
						}
						keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, out)
						off = nl + 1
					}
					if hit_cap_now {
						cap_reached = true
						collect_turns = false
						keep_going = false
						clear(&line_buf)
						break
					}
				}
				if input.pos == before_in && output.pos == before_out do return {}, false, false, false
			}
		}
		if !cap_reached && keep_going && saw_any && last_r != 0 do return {}, false, false, false
		if !cap_reached && keep_going && (len(line_buf) > 0 || line_overflow) {
			_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, out)
		}
		return read_stamp, collect_turns, cap_reached, true
	}

	if st.size <= max_stream {
		for keep_going && total_read < read_cap {
			want := int(min(i64(len(chunk)), read_cap - total_read))
			n := posix.read(fd, raw_data(chunk[:]), uint(want))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				return {}, false, false, false
			}
			if n == 0 do break
			total_read += i64(n)

			data := chunk[:n]
			off := 0
			for off < len(data) && keep_going {
				nl := -1
				for i in off ..< len(data) {
					if data[i] == '\n' {
						nl = i
						break
					}
				}
				if nl < 0 {
					if !line_overflow {
						if len(line_buf) + (len(data) - off) > CLAUDE_DISK_CHUNK {
							line_overflow = true
							clear(&line_buf)
						} else {
							append(&line_buf, ..data[off:])
						}
					}
					break
				}
				if !line_overflow {
					seg := data[off:nl]
					if len(line_buf) + len(seg) > CLAUDE_DISK_CHUNK {
						line_overflow = true
						clear(&line_buf)
					} else {
						append(&line_buf, ..seg)
					}
				}
				keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, out)
				off = nl + 1
			}
		}

		if keep_going && (len(line_buf) > 0 || line_overflow) {
			_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, out)
		}
		return read_stamp, collect_turns, false, true
	}

	// Oversized transcript (> max_stream): never collect FTS chunks; stream a bounded leading header
	// (complete lines only) for session metadata/cwd, reset streaks across the skipped middle,
	// then seek and stream the recent tail aligned to a clean JSONL line boundary.
	collect_turns = false
	partial_scan = true
	header_cap := min(i64(64 * 1024), max_stream)
	header_read: i64 = 0
	header_end: i64 = 0
	for keep_going && header_read < header_cap {
		want := int(min(i64(len(chunk)), header_cap - header_read))
		n := posix.read(fd, raw_data(chunk[:]), uint(want))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return {}, false, false, false
		}
		if n == 0 do break
		chunk_start := header_read
		header_read += i64(n)

		data := chunk[:n]
		off := 0
		for off < len(data) && keep_going {
			nl := -1
			for i in off ..< len(data) {
				if data[i] == '\n' {
					nl = i
					break
				}
			}
			if nl < 0 {
				if !line_overflow {
					if len(line_buf) + (len(data) - off) > CLAUDE_DISK_CHUNK {
						line_overflow = true
						clear(&line_buf)
					} else {
						append(&line_buf, ..data[off:])
					}
				}
				break
			}
			if !line_overflow {
				seg := data[off:nl]
				if len(line_buf) + len(seg) > CLAUDE_DISK_CHUNK {
					line_overflow = true
					clear(&line_buf)
				} else {
					append(&line_buf, ..seg)
				}
			}
			keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, out)
			header_end = chunk_start + i64(nl + 1)
			off = nl + 1
		}
	}
	clear(&line_buf)
	line_overflow = false
	if !keep_going do return read_stamp, false, partial_scan, true

	tail_cap := min(max_stream, max_fts)
	if tail_cap <= 0 do return read_stamp, false, partial_scan, true
	tail_offset := max(header_end, st.size - tail_cap)
	skip_first_line := false
	if tail_offset > header_end {
		transcript_overflow(out, true)
		skip_first_line = true
	}
	if posix.lseek(fd, posix.off_t(tail_offset), .SET) < 0 {
		return {}, false, false, false
	}

	tail_read: i64 = 0
	for keep_going && tail_read < tail_cap {
		want := int(min(i64(len(chunk)), tail_cap - tail_read))
		n := posix.read(fd, raw_data(chunk[:]), uint(want))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return {}, false, false, false
		}
		if n == 0 do break
		tail_read += i64(n)

		data := chunk[:n]
		off := 0
		if skip_first_line {
			nl := -1
			for i in 0 ..< len(data) {
				if data[i] == '\n' {
					nl = i
					break
				}
			}
			if nl < 0 do continue
			off = nl + 1
			skip_first_line = false
		}
		for off < len(data) && keep_going {
			nl := -1
			for i in off ..< len(data) {
				if data[i] == '\n' {
					nl = i
					break
				}
			}
			if nl < 0 {
				if !line_overflow {
					if len(line_buf) + (len(data) - off) > CLAUDE_DISK_CHUNK {
						line_overflow = true
						clear(&line_buf)
					} else {
						append(&line_buf, ..data[off:])
					}
				}
				break
			}
			if !line_overflow {
				seg := data[off:nl]
				if len(line_buf) + len(seg) > CLAUDE_DISK_CHUNK {
					line_overflow = true
					clear(&line_buf)
				} else {
					append(&line_buf, ..seg)
				}
			}
			keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, out)
			off = nl + 1
		}
	}

	if keep_going && !skip_first_line && (len(line_buf) > 0 || line_overflow) {
		_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, out)
	}
	return read_stamp, false, partial_scan, true
}

// Emits redacted, bounded chunks for a parsed sequence of conversation turns, capped at
// MEMORY_TRANSCRIPT_MAX_CHUNKS (keeping all/recent user turns + bounded recent assistant turns
// in original chronological order so giant transcripts never bloat the DB).
// Redacts each turn with memory_redact BEFORE splitting into bounded sub-chunks so secrets
// or PEM blocks spanning sub-chunk boundaries never leak.
@(private = "file")
memory_emit_turn_chunks :: proc(
	src: Memory_Source,
	title: string,
	turns: []Memory_Turn,
	alloc: runtime.Allocator,
) -> (chunks: [dynamic]Memory_Chunk, truncated: bool) {
	Tagged_Chunk :: struct {
		chunk:   Memory_Chunk,
		is_user: bool,
	}
	tagged := make([dynamic]Tagged_Chunk, 0, min(len(turns), MEMORY_TRANSCRIPT_MAX_CHUNKS), alloc)
	for tr in turns {
		is_user := tr.role == "user"
		role_str := is_user ? "user" : "assistant"
		prefix := is_user ? "User: " : "Assistant: "
		full := memory_redact(strings.concatenate({prefix, tr.text}, alloc), alloc)
		if len(full) <= MEMORY_CHUNK_MAX_BYTES {
			append(&tagged, Tagged_Chunk{
				chunk = Memory_Chunk{
					chunk_id  = memory_chunk_id(src.kind, src.path, tr.idx, tr.idx, 0, alloc),
					role      = role_str,
					date      = tr.date,
					title     = title,
					start_pos = tr.idx,
					end_pos   = tr.idx,
					body      = full,
				},
				is_user = is_user,
			})
		} else {
			sub := 0
			off := 0
			for off < len(full) {
				piece := cut_utf8(full[off:], MEMORY_CHUNK_MAX_BYTES)
				if len(piece) == 0 do break
				append(&tagged, Tagged_Chunk{
					chunk = Memory_Chunk{
						chunk_id  = memory_chunk_id(src.kind, src.path, tr.idx, tr.idx, sub, alloc),
						role      = role_str,
						date      = tr.date,
						title     = title,
						start_pos = tr.idx,
						end_pos   = tr.idx,
						body      = piece,
					},
					is_user = is_user,
				})
				off += len(piece)
				sub += 1
			}
		}
	}

	if len(tagged) <= MEMORY_TRANSCRIPT_MAX_CHUNKS {
		chunks = make([dynamic]Memory_Chunk, 0, len(tagged), alloc)
		for tc in tagged do append(&chunks, tc.chunk)
		return chunks, false
	}

	// Over cap: prioritize all/recent user turns first, then fill remaining budget with recent
	// assistant turns, preserving original chronological order.
	keep := make([]bool, len(tagged), alloc)
	budget := MEMORY_TRANSCRIPT_MAX_CHUNKS
	for i := len(tagged) - 1; i >= 0 && budget > 0; i -= 1 {
		if tagged[i].is_user {
			keep[i] = true
			budget -= 1
		}
	}
	for i := len(tagged) - 1; i >= 0 && budget > 0; i -= 1 {
		if !tagged[i].is_user {
			keep[i] = true
			budget -= 1
		}
	}

	chunks = make([dynamic]Memory_Chunk, 0, MEMORY_TRANSCRIPT_MAX_CHUNKS, alloc)
	for tc, i in tagged {
		if keep[i] do append(&chunks, tc.chunk)
	}
	return chunks, true
}

// Shared guarded JSON object parser for transcript JSONL lines (line cap + depth check first).
@(private = "package")
memory_parse_jsonl_object :: proc(line: string, alloc: runtime.Allocator) -> (o: json.Object, ok: bool) {
	if len(line) < 2 || line[0] != '{' do return nil, false
	if len(line) > CLAUDE_DISK_CHUNK || !json_depth_ok(line) do return nil, false
	v, perr := jg.parse(transmute([]u8)line, .JSON, false, alloc)
	if perr != nil do return nil, false
	o, ok = v.(json.Object)
	return o, ok
}

// Canonicalizes a transcript's cwd into a project_path (falling back to raw cwd if missing on disk).
@(private = "file")
memory_canonical_cwd :: proc(cwd: string, alloc: runtime.Allocator) -> string {
	if cwd == "" do return ""
	real := fs_real(cwd, alloc)
	return real != "" ? real : cwd
}

// Extracts the first line of a user message for fallback session titles.
@(private = "file")
memory_first_line :: proc(s: string) -> string {
	if nl := strings.index_byte(s, '\n'); nl >= 0 do return s[:nl]
	return s
}

// Unified automated-notice & boilerplate filter shared across Claude, pi, and Codex parsers,
// review digest extraction, and pattern synthesis.
@(private = "package")
transcript_is_automated_notice :: proc(txt: string) -> bool {
	t := strings.trim_space(txt)
	if t == "" do return false
	for pre in ([]string{
		// Claude boilerplate
		"<command-name>", "<command-message>", "<command-args>",
		"<local-command-stdout>", "<local-command-stderr>", "<local-command-caveat>",
		"<bash-input>", "<bash-stdout>", "<bash-stderr>",
		"<system-reminder>", "<user-memory-input>", "Caveat:",
		// Automated extension / shell / subagent / compaction notices
		"<pi_subagents_notice", "Background shell ", "**From subagent-control**",
		"<SYSTEM_MESSAGE>", "<CONTEXT_SUMMARY>", "<task-notification>",
		"The conversation history before this point was compacted",
	}) {
		if strings.has_prefix(t, pre) do return true
	}
	return codex_user_boilerplate(t)
}

// Stateful provenance tracker for Claude transcripts so non-human detection only looks at
// opening real conversation lines (non-meta, non-compact, non-attachment user/assistant turns).
// Real human CLI sessions frequently contain later `type:"attachment"` lines with `entrypoint:"sdk-ts"`;
// those must NEVER cause a human session to be dropped. `userType` is intentionally ignored
// (it distinguishes account types like "ant" vs "external", not human vs agent).
@(private = "package")
Claude_Session_Provenance :: struct {
	decided_sc:   bool,
	is_sidechain: bool,
	decided_ep:   bool,
	is_sdk_only:  bool,
}

@(private = "package")
claude_session_check_provenance :: proc(p: ^Claude_Session_Provenance, o: json.Object) -> (stop_session: bool, skip_line: bool) {
	if sc, has_sc := o["isSidechain"].(json.Boolean); has_sc {
		if !p.decided_sc {
			p.decided_sc = true
			p.is_sidechain = bool(sc)
			if p.is_sidechain do return true, true
		}
		if bool(sc) do return false, true
	}

	typ, _ := o["type"].(json.String)
	is_conv := (typ == "user" || typ == "assistant")
	if is_conv {
		if m, _ := o["isMeta"].(json.Boolean); m do is_conv = false
		if m, _ := o["isCompactSummary"].(json.Boolean); m do is_conv = false
	}
	if is_conv {
		if ep, has_ep := o["entrypoint"].(json.String); has_ep && string(ep) != "" {
			if !p.decided_ep {
				p.decided_ep = true
				p.is_sdk_only = (string(ep) == "sdk-ts")
			} else if p.is_sdk_only && string(ep) != "sdk-ts" {
				p.is_sdk_only = false
			}
		} else if !p.decided_ep {
			p.decided_ep = true
			p.is_sdk_only = false
		}
	}
	return false, false
}

@(private = "package")
claude_session_is_non_human :: proc(p: Claude_Session_Provenance) -> bool {
	return p.is_sidechain || p.is_sdk_only
}

// The per-source output outlives the per-line arena. Keep only cloned text, dates already
// owned by alloc, and literal roles. Pi and Claude also supply a tool-call tracker.
@(private = "file")
Transcript_Output :: struct {
	alloc:                   runtime.Allocator,
	home:                    string,
	real_home:               string,
	file_date:               string,
	cwd:                     string,
	first_prompt:            string,
	last_asst_text:          string,
	turns:                   [dynamic]Memory_Turn,
	tool_turns:              [dynamic]Memory_Tool_Turn,
	pending_tools:           map[string]Pending_Tool_Call,
	turn_idx:                int,
	skipped_oversized_lines: int,
	acc:                     Session_Stats_Acc,
	tools:                   ^Tool_Call_Tracker,
}

@(private = "file")
transcript_output :: proc(src: Memory_Source, alloc: runtime.Allocator, home, real_home: string, tools: ^Tool_Call_Tracker) -> Transcript_Output {
	out := Transcript_Output{
		alloc         = alloc,
		home          = home,
		real_home     = real_home,
		file_date     = strings.clone(date_from_ns(src.mtime_ns), alloc),
		turns         = make([dynamic]Memory_Turn, alloc),
		tool_turns    = make([dynamic]Memory_Tool_Turn, alloc),
		pending_tools = make(map[string]Pending_Tool_Call, 16, alloc),
		tools         = tools,
	}
	stats_acc_init(&out.acc, alloc)
	if tools != nil do tool_tracker_init(tools, home, real_home, alloc)
	return out
}

@(private = "file")
transcript_overflow :: proc(out: ^Transcript_Output, is_gap: bool) {
	out.acc.cur_err_streak = 0
	if out.tools != nil do tool_tracker_on_gap(out.tools, is_gap)
	if is_gap {
		out.acc.cur_ident_streak = 0
		out.acc.last_call_sig = ""
	} else {
		out.skipped_oversized_lines += 1
	}
}

@(private = "file")
transcript_accept_prompt :: proc(out: ^Transcript_Output, txt: string) -> bool {
	if stats_is_interrupt_text(txt) {
		stats_record_interrupt(&out.acc)
		if tr := out.tools; tr != nil {
			tool_tracker_record_user_interrupt(tr, tr.saw_user_turn ? tr.cur_user_turn_idx : out.turn_idx)
			tr.ended_in_error = false
			tr.end_error_sig = ""
		}
		return false
	}
	return !transcript_is_automated_notice(txt)
}

// Only harnesses that extract a report outcome retain the last non-empty assistant tail.
@(private = "file")
transcript_record_answer :: proc(out: ^Transcript_Output, txt: string) {
	if txt == "" do return
	tail := len(txt) > 4096 ? txt[len(txt) - 4096:] : txt
	out.last_asst_text = strings.clone(tail, out.alloc)
}

// Count accepted prose even in stats-only scans: tool results anchor to this index.
@(private = "file")
transcript_record_turn :: proc(out: ^Transcript_Output, role, txt, ts_date: string, collect_turns: bool) {
	if role == "user" {
		correction := stats_record_user_prompt(&out.acc, txt, out.alloc)
		if correction && out.tools != nil {
			tool_tracker_record_user_correction(out.tools, out.tools.cur_user_turn_idx)
		}
		if out.first_prompt == "" do out.first_prompt = strings.clone(memory_first_line(txt), out.alloc)
	}
	out.turn_idx += 1
	if collect_turns {
		append(&out.turns, Memory_Turn{
			idx  = out.turn_idx,
			date = ts_date,
			role = role == "user" ? "user" : "assistant",
			text = strings.clone(txt, out.alloc),
		})
	}
}

// Stats and timing still need every call/result when FTS collection is off.
@(private = "file")
transcript_record_tool_call :: proc(
	out: ^Transcript_Output,
	id, name: string,
	inp: json.Value,
	collect_turns: bool,
	ts_ms: i64 = 0,
	batch := 0,
	assistant := true,
) {
	stats_record_tool_call(&out.acc, id, name, inp, out.alloc)
	stats_record_edited_files(&out.acc, name, inp, out.home, out.real_home, out.alloc)
	if out.tools != nil {
		tool_tracker_record_call(out.tools, id, name, inp, ts_ms, batch, out.turn_idx, out.acc.model, assistant)
	}
	if collect_turns {
		memory_tool_record_call(&out.pending_tools, id, name, inp, out.home, out.real_home, out.alloc)
	}
}

@(private = "file")
transcript_record_tool_result :: proc(
	out: ^Transcript_Output,
	id, fallback_name: string,
	is_err: bool,
	text, ts_date: string,
	collect_turns: bool,
	ts_ms: i64 = 0,
	explicit_dur_ms: i64 = -1,
	has_status := false,
) {
	if tr := out.tools; tr != nil {
		_, benign_miss := tool_tracker_record_result(tr, id, fallback_name, is_err, text, ts_ms, out.turn_idx, out.acc.model, explicit_dur_ms, has_status)
		if stats_err_has_interrupt_or_denial(text) {
			tool_tracker_record_user_interrupt(tr, tr.saw_user_turn ? tr.cur_user_turn_idx : out.turn_idx)
		}
		key := stats_record_tool_result(&out.acc, id, fallback_name, is_err, text, out.alloc, benign_miss = benign_miss)
		if n := len(tr.rows); n > 0 do tr.rows[n - 1].stats_key = key
	} else {
		// Codex and Copilot infer errors from output without a tool-call tracker.
		stats_record_tool_result(&out.acc, id, fallback_name, is_err, text, out.alloc, codex_mode = true)
	}
	if collect_turns {
		memory_tool_record_result(&out.pending_tools, &out.tool_turns, id, fallback_name, is_err, text, out.turn_idx, ts_date, out.alloc)
	}
}

@(private = "file")
transcript_finish :: proc(
	out: ^Transcript_Output,
	src: Memory_Source,
	stamp: Disk_Stamp,
	collect_turns, partial_scan: bool,
	harness, raw_title, fallback_title: string,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, row: Session_Stats_Row, read_ok: bool) {
	alloc := out.alloc
	title = cut_utf8(memory_sanitize_title(raw_title, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = fallback_title
	project_path = memory_canonical_cwd(out.cwd, alloc)
	chunks_truncated := false
	if collect_turns {
		actual_file_date := strings.clone(date_from_ns(stamp.mtime), alloc)
		// Only Claude fills undated prose from the opened file's stamp.
		if harness == "claude" {
			for &tr in out.turns {
				if tr.date == "" do tr.date = actual_file_date
			}
		}
		for &tt in out.tool_turns {
			if tt.date == "" do tt.date = actual_file_date
		}
		chunks, chunks_truncated = memory_emit_turn_chunks(src, title, out.turns[:], alloc)
		memory_emit_tool_chunks(src, title, out.tool_turns[:], &chunks, alloc)
	}
	acc := &out.acc
	if out.tools != nil {
		tool_tracker_finalize(out.tools)
		stats_recompute_from_tracker(acc, out.tools)
	}
	row = stats_finalize(acc, harness, project_path, title, stamp.mtime, alloc)
	row.turn_count = partial_scan ? -1 : out.turn_idx
	row.skipped_oversized_lines = out.skipped_oversized_lines
	row.chunks_complete = collect_turns && !chunks_truncated && out.skipped_oversized_lines == 0
	row.episode_summary = memory_build_episode_summary(out.first_prompt, title, acc.edited_files[:acc.edited_file_count], acc.tool_err_count, alloc)
	if out.tools != nil do stats_attach_tool_tracker(&row, out.tools, partial_scan)
	row.outcome = stats_extract_outcome(out.last_asst_text, row.ended_in_error)
	return chunks, title, project_path, stamp, row, true
}

// ---- Claude Code JSONL parser ----

@(private = "package")
memory_chunk_claude_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
	home := "",
	real_home := "",
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		using output:     Transcript_Output,
		custom_title:     string,
		ai_title:         string,
		summary_title:    string,
		prov:             Claude_Session_Provenance,
		is_subagent:      bool,
		cur_msg_id:       string,
		cur_msg_call_ids: [dynamic]string,
	}

	tools: Tool_Call_Tracker
	ctx := Ctx{
		output           = transcript_output(src, alloc, home, real_home, &tools),
		is_subagent      = src.is_subagent,
		cur_msg_call_ids = make([dynamic]string, 0, 8, alloc),
	}

	on_line :: proc(ud: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok do return true

		if cwd_v, cok := o["cwd"].(json.String); cok && c.cwd == "" {
			c.cwd = strings.clone(string(cwd_v), c.alloc)
		}
		stop_sess, skip_ln := claude_session_check_provenance(&c.prov, o)
		if stop_sess do return false
		if skip_ln do return true

		line_ts_ms: i64 = 0
		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts))
			line_ts_ms = tool_calls_parse_iso_ms(string(ts))
		}
		if m, mok := o["model"].(json.String); mok && m != "" {
			stats_record_model(&c.acc, string(m), c.alloc)
		}

		typ, _ := o["type"].(json.String)
		switch typ {
		case "custom-title":
			if t, tok := o["customTitle"].(json.String); tok do c.custom_title = strings.clone(string(t), c.alloc)
			return true
		case "ai-title":
			if t, tok := o["aiTitle"].(json.String); tok do c.ai_title = strings.clone(string(t), c.alloc)
			return true
		case "summary":
			if t, tok := o["summary"].(json.String); tok do c.summary_title = strings.clone(string(t), c.alloc)
			return true
		case "system":
			if sub, sok := o["subtype"].(json.String); sok && sub == "compact_boundary" {
				tool_tracker_record_compaction(c.tools, 0, "")
			}
			return true
		}
		if typ != "user" && typ != "assistant" do return true
		if m, _ := o["isMeta"].(json.Boolean); m do return true
		if m, _ := o["isCompactSummary"].(json.Boolean); m do return true

		msg, msg_ok := o["message"].(json.Object)
		if !msg_ok do return true
		if m, mok := msg["model"].(json.String); mok && m != "" {
			stats_record_model(&c.acc, string(m), c.alloc)
		}
		role, _ := msg["role"].(json.String)
		if role != "user" && role != "assistant" do return true

		ts_date := c.file_date
		if ts, tok := o["timestamp"].(json.String); tok {
			if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, c.alloc)
		}

		is_assistant := typ == "assistant" && role == "assistant"
		msg_id := ""
		if is_assistant {
			if mid, mok := msg["id"].(json.String); mok do msg_id = string(mid)
			if msg_id == "" || msg_id != c.cur_msg_id do tool_tracker_clear_batch(c.tools)
		}
		tool_use_batch := 0
		if arr, aok := msg["content"].(json.Array); aok {
			for part in arr {
				if po, pok := part.(json.Object); pok {
					if pt, _ := po["type"].(json.String); pt == "tool_use" {
						tool_use_batch += 1
						if is_assistant do tool_tracker_batch_target(c.tools, po, track_reads = msg_id != "")
					}
				}
			}
		}

		// Claude Code writes each parallel tool_use on its own JSONL line sharing `message.id`.
		// Track calls per `message.id` so parallel calls never get `dur_reliable = true`.
		eff_batch := tool_use_batch
		if is_assistant {
			if tool_use_batch > 0 && msg_id != "" {
				if msg_id == c.cur_msg_id {
					eff_batch = len(c.cur_msg_call_ids) + tool_use_batch
					if eff_batch > 1 && len(c.cur_msg_call_ids) > 0 {
						tool_tracker_mark_batch_multi(c.tools, c.cur_msg_call_ids[:])
					}
				} else {
					c.cur_msg_id = strings.clone(msg_id, c.alloc)
					clear(&c.cur_msg_call_ids)
				}
			}
		}

		tb := strings.builder_make(line_alloc)
		#partial switch content in msg["content"] {
		case json.String:
			strings.write_string(&tb, string(content))
		case json.Array:
			for part in content {
				po, pok := part.(json.Object)
				if !pok do continue
				pt, _ := po["type"].(json.String)
				switch pt {
				case "text":
					if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
						if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
						strings.write_string(&tb, string(txt))
					}
				case "tool_use":
					tid, _ := po["id"].(json.String)
					tname, _ := po["name"].(json.String)
					if is_assistant && msg_id != "" && string(tid) != "" {
						append(&c.cur_msg_call_ids, strings.clone(string(tid), c.alloc))
					}
					transcript_record_tool_call(&c.output, string(tid), string(tname), po["input"], collect_turns, line_ts_ms, eff_batch, is_assistant)
				case "tool_result":
					tid, _ := po["tool_use_id"].(json.String)
					is_err, has_status := po["is_error"].(json.Boolean)
					out_txt := ""
					#partial switch rc in po["content"] {
					case json.String:
						out_txt = string(rc)
					case json.Array:
						rb := strings.builder_make(line_alloc)
						for rp in rc {
							if rpo, rpok := rp.(json.Object); rpok {
								if rpt, rptok := rpo["text"].(json.String); rptok {
									if strings.builder_len(rb) > 0 do strings.write_byte(&rb, '\n')
									strings.write_string(&rb, string(rpt))
								}
							}
						}
						out_txt = strings.to_string(rb)
					}
					transcript_record_tool_result(&c.output, string(tid), "", bool(is_err), out_txt, ts_date, collect_turns, line_ts_ms, has_status = has_status && typ == "user" && role == "user")
				}
			}
		}
		txt := strings.trim_space(strings.to_string(tb))
		if role == "assistant" {
			if u, uok := msg["usage"].(json.Object); uok {
				inp := stats_json_i64(u, "input_tokens")
				outp := stats_json_i64(u, "output_tokens")
				cr := stats_json_i64(u, "cache_read_input_tokens")
				cost := stats_json_f64(o, "costUSD")
				if cost <= 0 do cost = stats_json_f64(msg, "costUSD")
				stats_record_usage(&c.acc, inp, outp, cr, cost)
			}
			is_api_err, _ := o["isApiErrorMessage"].(json.Boolean)
			err_s, _ := o["error"].(json.String)
			stop_r, _ := msg["stop_reason"].(json.String)
			err_detail := string(err_s) != "" ? string(err_s) : txt
			// Known Claude Code interrupt shapes: `[Request interrupted...]` user lines (below) and
			// assistant error/interrupted messages carrying interrupt/abort text (Claude's API has no stop_reason:"aborted").
			is_abort := stats_is_interrupt_text(err_detail) || stats_err_has_interrupt_or_denial(err_detail)
			if is_abort {
				tool_tracker_record_user_interrupt(c.tools, c.tools.saw_user_turn ? c.tools.cur_user_turn_idx : c.turn_idx)
			}
			stop_err := !is_abort && (bool(is_api_err) || string(err_s) != "" || string(stop_r) == "error")
			tool_tracker_record_asst_turn(c.tools, line_ts_ms, tool_use_batch > 0, stop_err, err_detail, c.turn_idx)
			transcript_record_answer(&c.output, txt)
		}
		if txt == "" do return true

		if role == "user" {
			if !transcript_accept_prompt(&c.output, txt) do return true
			tool_tracker_record_user_turn(c.tools, line_ts_ms, c.is_subagent)
		}
		transcript_record_turn(&c.output, role, txt, ts_date, collect_turns)
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, &ctx.output)
	if !ok do return nil, "", "", {}, {}, false

	if claude_session_is_non_human(ctx.prov) do return nil, "", "", st, {}, true

	raw_title := ctx.custom_title
	if raw_title == "" do raw_title = ctx.first_prompt
	if raw_title == "" do raw_title = ctx.ai_title
	if raw_title == "" do raw_title = ctx.summary_title
	return transcript_finish(&ctx.output, src, st, collect_turns, partial_scan, "claude", raw_title, "Claude session")
}

// ---- pi JSONL parser ----

@(private = "package")
memory_chunk_pi_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
	home := "",
	real_home := "",
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		using output: Transcript_Output,
		header_date:  string,
		session_name: string,
		goal_title:   string,
		is_subagent:  bool,
	}

	tools: Tool_Call_Tracker
	ctx := Ctx{
		output      = transcript_output(src, alloc, home, real_home, &tools),
		is_subagent = src.is_subagent,
	}

	on_line :: proc(ud: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok do return true

		typ, _ := o["type"].(json.String)
		outer_ts_ms: i64 = 0
		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts), typ != "session")
			outer_ts_ms = tool_calls_parse_iso_ms(string(ts))
		}
		switch typ {
		case "session":
			if cwd_v, cok := o["cwd"].(json.String); cok && c.cwd == "" {
				c.cwd = strings.clone(string(cwd_v), c.alloc)
			}
			if ts, tok := o["timestamp"].(json.String); tok && c.header_date == "" {
				if d := date_from_str(string(ts)); d != "" do c.header_date = strings.clone(d, c.alloc)
			}
			if c.is_subagent && c.acc.agent_role == "" {
				if r := subagent_extract_role_from_obj(o, c.alloc); r != "" {
					c.acc.agent_role = r
				}
			}
			return true
		case "compaction":
			tok_before: i64 = 0
			#partial switch tbv in o["tokensBefore"] {
			case json.Integer: tok_before = i64(tbv)
			case json.Float:   tok_before = i64(tbv)
			}
			sum_s, _ := o["summary"].(json.String)
			tool_tracker_record_compaction(c.tools, tok_before, string(sum_s))
			stats_record_summary_usage(&c.acc, o)
			return true
		case "branch_summary":
			stats_record_summary_usage(&c.acc, o)
			return true
		case "model_change":
			mid, _ := o["modelId"].(json.String)
			prov, _ := o["provider"].(json.String)
			if mid != "" {
				raw := prov != "" ? fmt.tprintf("%s/%s", string(prov), string(mid)) : string(mid)
				stats_record_model(&c.acc, raw, c.alloc)
			}
			return true
		case "session_info":
			// Latest session_info entry wins; an empty name clears an earlier name (matches titles.odin).
			if n, nok := o["name"].(json.String); nok {
				c.session_name = strings.clone(strings.trim_space(string(n)), c.alloc)
			}
			return true
		case "custom":
			if c.is_subagent && c.acc.agent_role == "" {
				if d, dok := o["data"].(json.Object); dok {
					if r := subagent_extract_role_from_obj(d, c.alloc); r != "" {
						c.acc.agent_role = r
					}
				}
			}
			if c.goal_title == "" {
				if ct, _ := o["customType"].(json.String); ct == "pi-goal" {
					if d, dok := o["data"].(json.Object); dok {
						if g, gok := d["goal"].(json.Object); gok {
							if obj, ook := g["objective"].(json.String); ook {
								c.goal_title = strings.clone(strings.trim_space(string(obj)), c.alloc)
							}
						}
					}
				}
			}
			return true
		case "message":
			msg, msg_ok := o["message"].(json.Object)
			if !msg_ok do return true
			if m, mok := msg["model"].(json.String); mok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}
			if sr, srok := msg["stopReason"].(json.String); srok && sr == "aborted" {
				stats_record_interrupt(&c.acc)
				tool_tracker_record_user_interrupt(c.tools, c.tools.saw_user_turn ? c.tools.cur_user_turn_idx : c.turn_idx)
			}

			ms: i64 = 0
			#partial switch x in msg["timestamp"] {
			case json.Integer: ms = i64(x)
			case json.Float:   ms = i64(x)
			}
			if ms > 0 {
				stats_record_ts_ms(&c.acc, ms)
			}
			// For pi timing (tool durations & user_wait), prefer the entry's outer ISO timestamp
			// (written when the entry finished/flushed), NOT `message.timestamp` (which is when
			// model generation started and would include LLM thinking/generation time).
			entry_ts_ms := outer_ts_ms > 0 ? outer_ts_ms : (ms > 0 ? tool_calls_norm_ts_ms(ms) : 0)

			ts_date := ""
			if ts, tok := o["timestamp"].(json.String); tok {
				if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, c.alloc)
			}
			if ts_date == "" && ms > 0 {
				ns := ms > 1_000_000_000_000 ? ms * 1_000_000 : ms * 1_000_000_000
				if d := date_from_ns(ns); d != "" do ts_date = strings.clone(d, c.alloc)
			}
			if ts_date == "" do ts_date = c.header_date != "" ? c.header_date : c.file_date

			role, _ := msg["role"].(json.String)
			switch role {
			case "system", "developer":
				if c.is_subagent && c.acc.agent_role == "" {
					#partial switch content in msg["content"] {
					case json.String:
						if r := subagent_extract_active_agent_tag(string(content), c.alloc); r != "" {
							c.acc.agent_role = r
						}
					case json.Array:
						for part in content {
							if po, pok := part.(json.Object); pok {
								if txt, tok := po["text"].(json.String); tok {
									if r := subagent_extract_active_agent_tag(string(txt), c.alloc); r != "" {
										c.acc.agent_role = r
										break
									}
								}
							}
						}
					}
				}
			case "user", "assistant":
				call_batch := 0
				if role == "assistant" {
					tool_tracker_clear_batch(c.tools)
					if arr, aok := msg["content"].(json.Array); aok {
						for part in arr {
							if po, pok := part.(json.Object); pok {
								if pt, _ := po["type"].(json.String); pt == "toolCall" || pt == "tool_use" {
									call_batch += 1
									tool_tracker_batch_target(c.tools, po)
								}
							}
						}
					}
				}
				tb := strings.builder_make(line_alloc)
				#partial switch content in msg["content"] {
				case json.String:
					strings.write_string(&tb, string(content))
				case json.Array:
					for part in content {
						po, pok := part.(json.Object)
						if !pok do continue
						pt, _ := po["type"].(json.String)
						switch pt {
						case "text":
							if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
								if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
								strings.write_string(&tb, string(txt))
							}
						case "toolCall", "tool_use":
							if role == "assistant" {
								tid, _ := po["id"].(json.String)
								tname, _ := po["name"].(json.String)
								inp := po["arguments"]
								if inp == nil do inp = po["input"]
								transcript_record_tool_call(&c.output, string(tid), string(tname), inp, collect_turns, entry_ts_ms, call_batch)
							}
						}
					}
				}
				txt := strings.trim_space(strings.to_string(tb))
				if role == "assistant" {
					if u, uok := msg["usage"].(json.Object); uok {
						inp := stats_json_i64(u, "input")
						if inp == 0 do inp = stats_json_i64(u, "input_tokens")
						outp := stats_json_i64(u, "output")
						if outp == 0 do outp = stats_json_i64(u, "output_tokens")
						cr := stats_json_i64(u, "cacheRead")
						if cr == 0 do cr = stats_json_i64(u, "cache_read_input_tokens")
						// Antigravity's real counts when the visible ones are not (usage_pi.odin usage_agy_actual)
						inp = usage_agy_actual(u, "input", inp)
						outp = usage_agy_actual(u, "output", outp)
						cr = usage_agy_actual(u, "cacheRead", cr)
						cost := 0.0
						if co, cok := u["cost"].(json.Object); cok {
							cost = stats_json_f64(co, "total")
						}
						if cost <= 0 do cost = stats_json_f64(u, "costUSD")
						if cost <= 0 do cost = stats_json_f64(msg, "costUSD")
						stats_record_usage(&c.acc, inp, outp, cr, cost)
					}
					sr, _ := msg["stopReason"].(json.String)
					err_msg, _ := msg["errorMessage"].(json.String)
					stop_err := string(sr) != "aborted" && (string(sr) == "error" || strings.trim_space(string(err_msg)) != "")
					tool_tracker_record_asst_turn(c.tools, entry_ts_ms, call_batch > 0, stop_err, string(err_msg), c.turn_idx)
					transcript_record_answer(&c.output, txt)
				}
				if txt == "" do return true

				if role == "user" {
					if c.is_subagent && c.acc.agent_role == "" {
						if r := subagent_extract_active_agent_tag(txt, c.alloc); r != "" {
							c.acc.agent_role = r
						}
					}
					if !transcript_accept_prompt(&c.output, txt) do return true
					tool_tracker_record_user_turn(c.tools, entry_ts_ms, c.is_subagent)
				}
				transcript_record_turn(&c.output, role, txt, ts_date, collect_turns)

			case "toolResult":
				tid, _ := msg["toolCallId"].(json.String)
				tname, _ := msg["toolName"].(json.String)
				is_err, has_status := msg["isError"].(json.Boolean)
				explicit_dur_ms: i64 = -1
				#partial switch dv in msg["durationMs"] {
				case json.Integer:
					if i64(dv) >= 0 do explicit_dur_ms = i64(dv)
				case json.Float:
					if dv >= 0 do explicit_dur_ms = i64(dv)
				}
				if explicit_dur_ms < 0 {
					if det, dok := msg["details"].(json.Object); dok {
						#partial switch dv in det["durationMs"] {
						case json.Integer:
							if i64(dv) >= 0 do explicit_dur_ms = i64(dv)
						case json.Float:
							if dv >= 0 do explicit_dur_ms = i64(dv)
						}
					}
				}
				out_txt := ""
				#partial switch rc in msg["content"] {
				case json.String:
					out_txt = string(rc)
				case json.Array:
					rb := strings.builder_make(line_alloc)
					for rp in rc {
						if rpo, rpok := rp.(json.Object); rpok {
							if rpt, rptok := rpo["text"].(json.String); rptok {
								if strings.builder_len(rb) > 0 do strings.write_byte(&rb, '\n')
								strings.write_string(&rb, string(rpt))
							}
						}
					}
					out_txt = strings.to_string(rb)
				}
				transcript_record_tool_result(&c.output, string(tid), string(tname), bool(is_err), out_txt, ts_date, collect_turns, entry_ts_ms, explicit_dur_ms, has_status)
			}
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, &ctx.output)
	if !ok do return nil, "", "", {}, {}, false

	raw_title := ctx.session_name
	if raw_title == "" do raw_title = ctx.first_prompt
	if raw_title == "" do raw_title = ctx.goal_title
	if ctx.is_subagent && ctx.acc.agent_role == "" {
		ctx.acc.agent_role = subagent_extract_role_from_path(src.subagent_run != "" ? src.subagent_run : src.path, alloc)
	}
	return transcript_finish(&ctx.output, src, st, collect_turns, partial_scan, "pi", raw_title, "Pi session")
}

// ---- Codex rollout JSONL parser ----

@(private = "package")
codex_user_boilerplate :: proc(txt: string) -> bool {
	for pre in ([]string{
		"<environment_context>",
		"<INSTRUCTIONS>",
		"# AGENTS.md instructions for ",
		"<turn_aborted>",
		"<permissions instructions>",
		"<collaboration_mode>",
	}) {
		if strings.has_prefix(txt, pre) do return true
	}
	return false
}

// ---- Codex managed skill usage extraction helpers ----

@(private = "file")
CODEX_MAX_USED_SKILLS :: 32

@(private = "file")
codex_append_unique_slug :: proc(dst: ^[dynamic]string, slug: string, alloc: runtime.Allocator) {
	if len(dst^) >= CODEX_MAX_USED_SKILLS || !skill_name_ok(slug) do return
	for ex in dst^ {
		if ex == slug do return
	}
	append(dst, strings.clone(slug, alloc))
}

@(private = "file")
codex_is_path_left_delim :: proc(c: u8) -> bool {
	switch c {
	case ' ', '\t', '\n', '\r', '"', '\'', '`', '(', '[', '{', '=', ':', ',', ';':
		return true
	}
	return false
}

@(private = "file")
codex_is_path_right_delim :: proc(c: u8) -> bool {
	switch c {
	case ' ', '\t', '\n', '\r', '"', '\'', '`', ')', ']', '}', ',', ';', '&', '|', '>', '<', ':', '\\':
		return true
	}
	return false
}

// Extracts validated Deckhand-managed skill slugs strictly under `<notes_root>/skills/<slug>/SKILL.md`
// or `<harness-skills>/codex/<slug>/SKILL.md`. Rejects arbitrary repo `skills/`, wrong harnesses,
// and any path traversal (`..`). Handles spaces in macOS paths (e.g. "Application Support").
@(private = "package")
codex_extract_managed_skill_reads :: proc(text: string, roots: []string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
	if text == "" || len(roots) == 0 || len(dst^) >= CODEX_MAX_USED_SKILLS do return
	for root in roots {
		if root == "" do continue
		needle := fmt.tprintf("%s/", root)
		pos := 0
		for pos < len(text) && len(dst^) < CODEX_MAX_USED_SKILLS {
			rel := strings.index(text[pos:], needle)
			if rel < 0 do break
			idx := pos + rel
			pos = idx + len(needle)

			if idx > 0 && !codex_is_path_left_delim(text[idx - 1]) do continue
			after := text[idx + len(needle):]
			slash := strings.index_byte(after, '/')
			if slash <= 0 do continue
			slug := after[:slash]
			if !skill_name_ok(slug) do continue
			tail := after[slash + 1:]
			if len(tail) < 8 || !strings.equal_fold(tail[:8], "SKILL.md") do continue
			if len(tail) > 8 && !codex_is_path_right_delim(tail[8]) do continue
			codex_append_unique_slug(dst, slug, alloc)
		}
	}
}

// Extracts exact `$<slug>` skill invocations from non-boilerplate Codex user messages.
// Skips fenced code blocks, inline backtick code spans, and shell code/loop contexts (e.g.
// `for x in $slug`, `echo $slug`, `export X=$slug`). Downstream recording also verifies the slug
// actually exists under <notes_root>/skills/<slug>/SKILL.md.
@(private = "file")
codex_extract_dollar_skill_invocations :: proc(txt: string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
	if txt == "" || len(dst^) >= CODEX_MAX_USED_SKILLS do return

	in_fence := false
	fence_marker := ""
	for raw_line in strings.split_lines(txt, context.temp_allocator) {
		if len(dst^) >= CODEX_MAX_USED_SKILLS do break
		t := strings.trim_space(raw_line)
		if !in_fence && (strings.has_prefix(t, "```") || strings.has_prefix(t, "~~~")) {
			in_fence = true
			fence_marker = t[:3]
			continue
		}
		if in_fence {
			if strings.has_prefix(t, fence_marker) {
				in_fence = false
				fence_marker = ""
			}
			continue
		}

		// Strip inline backtick code spans on this line before scanning for `$<slug>`.
		i := 0
		for i < len(raw_line) && len(dst^) < CODEX_MAX_USED_SKILLS {
			if raw_line[i] == '`' {
				open_end := i
				for open_end < len(raw_line) && raw_line[open_end] == '`' do open_end += 1
				ticks := open_end - i
				close_start := -1
				k := open_end
				for k < len(raw_line) {
					if raw_line[k] == '`' {
						re := k
						for re < len(raw_line) && raw_line[re] == '`' do re += 1
						if re - k == ticks {
							close_start = k
							break
						}
						k = re
						continue
					}
					k += 1
				}
				if close_start >= 0 {
					i = close_start + ticks
				} else {
					i = open_end
				}
				continue
			}
			if raw_line[i] != '$' {
				i += 1
				continue
			}
			if i > 0 {
				prev := raw_line[i - 1]
				switch prev {
				case ' ', '\t', '(', '[', '{', '"', '\'', ',', ';', ':':
				case:
					i += 1
					continue
				}
			}

			// Skip shell code/loop contexts immediately preceding `$<slug>` on this line.
			// Bound the lowercased window to <= 24 bytes so huge minified lines stay linear.
			trim_end := i
			for trim_end > 0 && (raw_line[trim_end - 1] == ' ' || raw_line[trim_end - 1] == '\t') {
				trim_end -= 1
			}
			win_start := max(0, trim_end - 24)
			for win_start < trim_end && (raw_line[win_start] & 0xC0) == 0x80 {
				win_start += 1
			}
			before_low := strings.to_lower(raw_line[win_start:trim_end], context.temp_allocator)
			is_shell_ctx := false
			if strings.has_suffix(before_low, "=") || strings.has_suffix(before_low, "echo") ||
			   strings.has_suffix(before_low, "printf") || strings.has_suffix(before_low, "export") ||
			   strings.has_suffix(before_low, "test") || strings.has_suffix(before_low, "[") ||
			   strings.has_suffix(before_low, "[[") {
				is_shell_ctx = true
			} else if strings.has_suffix(before_low, " in") && strings.contains(before_low, "for ") {
				is_shell_ctx = true
			}

			j := i + 1
			has_alpha := false
			for j < len(raw_line) {
				c := raw_line[j]
				if c >= 'a' && c <= 'z' {
					has_alpha = true
					j += 1
				} else if (c >= '0' && c <= '9') || c == '-' || c == '_' {
					j += 1
				} else {
					break
				}
			}
			if !is_shell_ctx && j > i + 1 && has_alpha {
				right_ok := j == len(raw_line)
				if !right_ok {
					switch raw_line[j] {
					case ' ', '\t', '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'':
						right_ok = true
					}
				}
				// Reject `for ... in $slug; do` style shell loops even if `for` had extra words.
				if right_ok && j < len(raw_line) {
					k := j
					for k < len(raw_line) && (raw_line[k] == ' ' || raw_line[k] == '\t') {
						k += 1
					}
					if k < len(raw_line) && raw_line[k] == ';' {
						after_low := strings.to_lower(raw_line[k:min(len(raw_line), k + 8)], context.temp_allocator)
						if strings.has_prefix(after_low, "; do") || strings.has_prefix(after_low, ";do") {
							right_ok = false
						}
					}
				}
				if right_ok {
					slug := raw_line[i + 1:j]
					if skill_name_ok(slug) {
						codex_append_unique_slug(dst, slug, alloc)
					}
				}
			}
			i = max(j, i + 1)
		}
	}
}

@(private = "file")
codex_tool_kind_for_skill_read :: proc(tool_name: string) -> (is_read: bool, is_shell: bool) {
	tn := strings.to_lower(strings.trim_space(tool_name), context.temp_allocator)
	switch tn {
	case "read", "read_file", "view_file", "open_file", "memory_read":
		return true, false
	case "shell", "shell_command", "exec_command", "local_shell", "bash", "container.exec":
		return false, true
	}
	return false, false
}

@(private = "file")
codex_is_ascii_digits :: proc(s: string) -> bool {
	if len(s) == 0 do return false
	for i in 0 ..< len(s) {
		if s[i] < '0' || s[i] > '9' do return false
	}
	return true
}

// Matches strictly read-only line/range print expressions (`<N>p`, `<N>,<M>p`, or `<N>,$p`).
@(private = "file")
codex_sed_is_readonly_print_expr :: proc(expr: string) -> bool {
	if len(expr) < 2 || expr[len(expr) - 1] != 'p' do return false
	body := expr[:len(expr) - 1]
	comma := strings.index_byte(body, ',')
	if comma < 0 {
		return codex_is_ascii_digits(body)
	}
	left := body[:comma]
	right := body[comma + 1:]
	if !codex_is_ascii_digits(left) do return false
	return right == "$" || codex_is_ascii_digits(right)
}

// Checks whether a single shell command segment is strictly a read-only file viewer
// (cat, head, tail, less, more, bat, nl, or sed in strict read-only print form
// `sed -n '<N>[,<M>]p' <path>`) with no unquoted output redirection (`>` / `>>`).
@(private = "package")
codex_shell_seg_is_readonly_viewer :: proc(seg: string) -> bool {
	s := strings.trim_space(seg)
	if s == "" do return false

	// Reject any unquoted output redirection (`>`, `>>`, `1>`, etc.).
	quote: u8 = 0
	for i := 0; i < len(s); i += 1 {
		ch := s[i]
		if quote != 0 {
			if ch == '\\' && quote == '"' && i + 1 < len(s) { i += 1; continue }
			if ch == quote do quote = 0
			continue
		}
		if ch == '\\' && i + 1 < len(s) { i += 1; continue }
		if ch == '\'' || ch == '"' { quote = ch; continue }
		if ch == '>' do return false
	}

	// Tokenize quote-aware to find executable and flags.
	toks := make([dynamic]string, 0, 8, context.temp_allocator)
	cur := strings.builder_make(context.temp_allocator)
	quote = 0
	for i := 0; i < len(s); i += 1 {
		ch := s[i]
		if quote != 0 {
			if ch == '\\' && quote == '"' && i + 1 < len(s) {
				strings.write_byte(&cur, s[i + 1])
				i += 1
				continue
			}
			if ch == quote { quote = 0; continue }
			strings.write_byte(&cur, ch)
			continue
		}
		if ch == '\'' || ch == '"' { quote = ch; continue }
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
			if strings.builder_len(cur) > 0 {
				append(&toks, strings.clone(strings.to_string(cur), context.temp_allocator))
				strings.builder_reset(&cur)
			}
			continue
		}
		strings.write_byte(&cur, ch)
	}
	if strings.builder_len(cur) > 0 {
		append(&toks, strings.clone(strings.to_string(cur), context.temp_allocator))
	}
	if len(toks) < 2 do return false

	fi := 0
	for fi < len(toks) {
		tok := toks[fi]
		eq := strings.index_byte(tok, '=')
		if eq > 0 && !strings.has_prefix(tok, "-") && !strings.has_prefix(tok, "/") && !strings.has_prefix(tok, "./") {
			fi += 1
			continue
		}
		if tok == "env" && fi + 1 < len(toks) {
			fi += 1
			continue
		}
		break
	}
	if fi >= len(toks) do return false

	raw_exe := toks[fi]
	slash := strings.last_index_byte(raw_exe, '/')
	base := strings.to_lower(slash >= 0 ? raw_exe[slash + 1:] : raw_exe, context.temp_allocator)
	switch base {
	case "cat", "head", "tail", "less", "more", "bat", "nl":
		return true
	case "sed":
		// Strict allowlist: accept ONLY read-only print form `sed -n '<N>[,<M>]p' [--] <path>`
		// (rejects -I, -i, -i.bak, `s/x/y/w ...`, GNU `e`, extra flags, etc.).
		args := toks[fi + 1:]
		path_arg := ""
		if len(args) == 3 && args[0] == "-n" && codex_sed_is_readonly_print_expr(args[1]) {
			path_arg = args[2]
		} else if len(args) == 4 && args[0] == "-n" && codex_sed_is_readonly_print_expr(args[1]) && args[2] == "--" {
			path_arg = args[3]
		}
		if path_arg == "" || strings.has_prefix(path_arg, "-") do return false
		return true
	}
	return false
}

// Splits a Codex shell command quote-aware on `;`, `&&`, `||`, `|`, `\n` and extracts managed
// SKILL.md reads ONLY from segments running an allowlisted read-only viewer.
@(private = "file")
codex_extract_shell_readonly_skill_reads :: proc(cmd: string, roots: []string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
	if cmd == "" || len(roots) == 0 || len(dst^) >= CODEX_MAX_USED_SKILLS do return
	quote: u8 = 0
	start := 0
	i := 0
	flush := proc(seg: string, roots: []string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
		if codex_shell_seg_is_readonly_viewer(seg) {
			codex_extract_managed_skill_reads(seg, roots, dst, alloc)
		}
	}
	for i < len(cmd) {
		ch := cmd[i]
		if quote != 0 {
			if ch == '\\' && quote == '"' && i + 1 < len(cmd) { i += 2; continue }
			if ch == quote do quote = 0
			i += 1
			continue
		}
		if ch == '\\' && i + 1 < len(cmd) { i += 2; continue }
		if ch == '\'' || ch == '"' { quote = ch; i += 1; continue }
		if ch == ';' || ch == '\n' {
			flush(cmd[start:i], roots, dst, alloc)
			i += 1
			start = i
			continue
		}
		if ch == '|' {
			step := (i + 1 < len(cmd) && cmd[i + 1] == '|') ? 2 : 1
			flush(cmd[start:i], roots, dst, alloc)
			i += step
			start = i
			continue
		}
		if ch == '&' && i + 1 < len(cmd) && cmd[i + 1] == '&' {
			flush(cmd[start:i], roots, dst, alloc)
			i += 2
			start = i
			continue
		}
		i += 1
	}
	flush(cmd[start:], roots, dst, alloc)
}

@(private = "file")
codex_extract_tool_skill_reads :: proc(tool_name: string, inp: json.Value, roots: []string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
	if inp == nil || len(roots) == 0 do return
	is_read, is_shell := codex_tool_kind_for_skill_read(tool_name)
	if !is_read && !is_shell do return

	scan_obj :: proc(o: json.Object, is_read, is_shell: bool, roots: []string, dst: ^[dynamic]string, alloc: runtime.Allocator) {
		if is_read {
			for k in ([5]string{"path", "file_path", "filepath", "file", "target_file"}) {
				if sv, ok := o[k].(json.String); ok {
					s := strings.trim_space(string(sv))
					if s != "" && !skills_path_has_dotdot(s) {
						codex_extract_managed_skill_reads(s, roots, dst, alloc)
					}
				}
			}
		}
		if is_shell {
			for k in ([2]string{"command", "cmd"}) {
				v, has := o[k]
				if !has do continue
				#partial switch x in v {
				case json.String:
					s := strings.trim_space(string(x))
					if s != "" {
						codex_extract_shell_readonly_skill_reads(s, roots, dst, alloc)
					}
				case json.Array:
					if len(x) >= 3 {
						s0, ok0 := x[0].(json.String)
						s1, ok1 := x[1].(json.String)
						s2, ok2 := x[2].(json.String)
						if ok0 && ok1 && ok2 {
							sl := strings.last_index_byte(string(s0), '/')
							b0 := strings.to_lower(sl >= 0 ? string(s0)[sl + 1:] : string(s0), context.temp_allocator)
							f1 := strings.trim_space(string(s1))
							if (b0 == "bash" || b0 == "sh" || b0 == "zsh") && (f1 == "-c" || f1 == "-lc" || f1 == "-cl") {
								codex_extract_shell_readonly_skill_reads(string(s2), roots, dst, alloc)
								continue
							}
						}
					}
					sb := strings.builder_make(context.temp_allocator)
					for el in x {
						if sv, sok := el.(json.String); sok {
							t := strings.trim_space(string(sv))
							if t == "" do continue
							if strings.builder_len(sb) > 0 do strings.write_byte(&sb, ' ')
							if strings.contains_any(t, " \t") {
								strings.write_byte(&sb, '"')
								strings.write_string(&sb, t)
								strings.write_byte(&sb, '"')
							} else {
								strings.write_string(&sb, t)
							}
						}
					}
					joined := strings.trim_space(strings.to_string(sb))
					if joined != "" {
						codex_extract_shell_readonly_skill_reads(joined, roots, dst, alloc)
					}
				}
			}
		}
	}

	#partial switch v in inp {
	case json.Object:
		scan_obj(v, is_read, is_shell, roots, dst, alloc)
	case json.String:
		raw := strings.trim_space(string(v))
		if raw == "" do return
		if ao, aok := memory_parse_jsonl_object(raw, context.temp_allocator); aok {
			scan_obj(ao, is_read, is_shell, roots, dst, alloc)
		} else if is_shell {
			codex_extract_shell_readonly_skill_reads(raw, roots, dst, alloc)
		} else if is_read && !skills_path_has_dotdot(raw) {
			codex_extract_managed_skill_reads(raw, roots, dst, alloc)
		}
	}
}

// Indexes both plain `.jsonl` and zstd-compressed `.jsonl.zst` Codex rollouts.
@(private = "package")
memory_chunk_codex_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
	home := "",
	real_home := "",
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		using output:        Transcript_Output,
		header_date:         string,
		session_id:          string,
		saw_session_meta:    bool,
		is_subagent:         bool,
		abort_parse:         bool,
		last_role:           string,
		last_text_hash:      u64,
		last_text_len:       int,
		last_from_event:     bool,
		last_paired:         bool,
		track_skills:        bool,
		managed_roots:       []string,
		pending_skill_reads: map[string][dynamic]string,
		used_skills:         [dynamic]string,
	}

	track_skills := agent_memory_enabled()
	ctx := Ctx{
		output       = transcript_output(src, alloc, home, real_home, nil),
		track_skills = track_skills,
	}
	if track_skills {
		ctx.managed_roots = skills_codex_managed_roots(alloc)
		ctx.pending_skill_reads = make(map[string][dynamic]string, 8, alloc)
		ctx.used_skills = make([dynamic]string, 0, 4, alloc)
	}

	add_turn :: proc(c: ^Ctx, role, txt, ts_date: string, from_event: bool, collect_turns: bool) {
		if txt == "" do return
		if role == "user" && !transcript_accept_prompt(&c.output, txt) do return
		h := hash.fnv64a(transmute([]u8)txt)
		if c.last_role != "" && c.last_role == role && c.last_text_len == len(txt) && c.last_text_hash == h && !c.last_paired && c.last_from_event != from_event {
			c.last_paired = true
			return
		}
		if role == "user" && c.track_skills {
			codex_extract_dollar_skill_invocations(txt, &c.used_skills, c.alloc)
		}
		if role == "assistant" do transcript_record_answer(&c.output, txt)
		c.last_role = role == "user" ? "user" : "assistant"
		c.last_text_hash = h
		c.last_text_len = len(txt)
		c.last_from_event = from_event
		c.last_paired = false
		transcript_record_turn(&c.output, role, txt, ts_date, collect_turns)
	}

	on_line :: proc(ud: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		if len(strings.trim_space(line)) == 0 do return true
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok {
			if !c.saw_session_meta {
				c.abort_parse = true
				return false
			}
			return true
		}

		typ, _ := o["type"].(json.String)
		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts), typ != "session_meta")
		}
		pl, pl_ok := o["payload"].(json.Object)
		if !pl_ok {
			if typ == "session_meta" {
				c.abort_parse = true
				return false
			}
			return true
		}

		entry_date := ""
		if ts, tok := o["timestamp"].(json.String); tok {
			if d := date_from_str(string(ts)); d != "" do entry_date = strings.clone(d, c.alloc)
		}
		ts_date := entry_date != "" ? entry_date : (c.header_date != "" ? c.header_date : c.file_date)

		switch typ {
		case "session_meta":
			c.saw_session_meta = true
			if sid_v, sok := pl["id"].(json.String); sok && c.session_id == "" {
				sid_clean := strings.trim_space(string(sid_v))
				if sid_clean != "" {
					c.session_id = strings.clone(sid_clean, c.alloc)
				}
			}
			if cwd_v, cok := pl["cwd"].(json.String); cok && c.cwd == "" {
				c.cwd = strings.clone(string(cwd_v), c.alloc)
			}
			if m, mok := pl["model"].(json.String); mok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}
			if c.header_date == "" {
				if entry_date != "" {
					c.header_date = entry_date
				} else if ts, tok := pl["timestamp"].(json.String); tok {
					stats_record_ts_iso(&c.acc, string(ts), false)
					if d := date_from_str(string(ts)); d != "" do c.header_date = strings.clone(d, c.alloc)
				}
			}
			// A non-string source (e.g. {"subagent": ...}) is a subagent rollout: skip cleanly.
			if src_val, has_src := pl["source"]; has_src {
				if _, is_str := src_val.(json.String); !is_str {
					c.is_subagent = true
					return false
				}
			}

		case "turn_context":
			if m, mok := pl["model"].(json.String); mok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}

		case "response_item":
			if m, mok := pl["model"].(json.String); mok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}
			pt, _ := pl["type"].(json.String)
			switch pt {
			case "message":
				role, _ := pl["role"].(json.String)
				if role != "user" && role != "assistant" do return true

				tb := strings.builder_make(line_alloc)
				#partial switch content in pl["content"] {
				case json.String:
					strings.write_string(&tb, string(content))
				case json.Array:
					for part in content {
						po, pok := part.(json.Object)
						if !pok do continue
						part_type, _ := po["type"].(json.String)
						if part_type != "input_text" && part_type != "output_text" && part_type != "text" do continue
						if txt, tok := po["text"].(json.String); tok && len(txt) > 0 {
							if strings.builder_len(tb) > 0 do strings.write_byte(&tb, '\n')
							strings.write_string(&tb, string(txt))
						}
					}
				}
				txt := strings.trim_space(strings.to_string(tb))
				add_turn(c, role, txt, ts_date, from_event = false, collect_turns = collect_turns)

			case "function_call", "custom_tool_call":
				cid, _ := pl["call_id"].(json.String)
				fname, _ := pl["name"].(json.String)
				inp := pl["arguments"]
				if inp == nil do inp = pl["input"]
				transcript_record_tool_call(&c.output, string(cid), string(fname), inp, collect_turns)
				if c.track_skills && len(c.managed_roots) > 0 && cid != "" {
					found := make([dynamic]string, 0, 2, c.alloc)
					codex_extract_tool_skill_reads(string(fname), inp, c.managed_roots, &found, c.alloc)
					if len(found) > 0 {
						if len(c.pending_skill_reads) >= STATS_CALL_MAP_CAP {
							clear(&c.pending_skill_reads)
						}
						c.pending_skill_reads[strings.clone(string(cid), c.alloc)] = found
					}
				}

			case "function_call_output", "custom_tool_call_output":
				cid, _ := pl["call_id"].(json.String)
				out_s, _ := pl["output"].(json.String)
				transcript_record_tool_result(&c.output, string(cid), "", false, string(out_s), ts_date, collect_turns)
				if c.track_skills && cid != "" {
					if slugs, has := c.pending_skill_reads[string(cid)]; has {
						if !stats_codex_output_looks_error(string(out_s)) {
							for sl in slugs {
								codex_append_unique_slug(&c.used_skills, sl, c.alloc)
							}
						}
						delete_key(&c.pending_skill_reads, string(cid))
					}
				}
			}

		case "event_msg":
			pt, _ := pl["type"].(json.String)
			if pt == "token_count" {
				if info, iok := pl["info"].(json.Object); iok {
					if tot, tok := info["total_token_usage"].(json.Object); tok {
						inp := stats_json_i64(tot, "input_tokens")
						outp := stats_json_i64(tot, "output_tokens")
						cr := stats_json_i64(tot, "cached_input_tokens")
						if inp > c.acc.input_tokens do c.acc.input_tokens = inp
						if outp > c.acc.output_tokens do c.acc.output_tokens = outp
						if cr > c.acc.cache_read_tokens do c.acc.cache_read_tokens = cr
					}
				}
				return true
			}
			if pt == "turn_aborted" {
				stats_record_interrupt(&c.acc)
				return true
			}
			role := ""
			if pt == "user_message" do role = "user"
			else if pt == "agent_message" do role = "assistant"
			else do return true

			msg_str, mok := pl["message"].(json.String)
			if !mok do return true
			txt := strings.trim_space(string(msg_str))
			add_turn(c, role, txt, ts_date, from_event = true, collect_turns = collect_turns)
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, &ctx.output)
	if !ok do return nil, "", "", {}, {}, false

	if ctx.is_subagent || !ctx.saw_session_meta || ctx.abort_parse {
		return nil, "", "", st, {}, true
	}

	if ctx.track_skills && len(ctx.used_skills) > 0 {
		sid := ctx.session_id
		if sid == "" {
			sid = memory_session_id(src.path, alloc)
		}
		_ = skills_record_codex_session_uses(sid, ctx.used_skills[:])
	}

	return transcript_finish(&ctx.output, src, st, collect_turns, partial_scan, "codex", ctx.first_prompt, "Codex session")
}

// ---- Copilot CLI: <COPILOT_HOME>/session-state/<uuid>/events.jsonl ----
//
// One JSON event per line: {"type": "...", "data": {...}, "id", "timestamp", "parentId"}. Read only
// by this indexer (copilot_credential keeps denying session-state/ to the editor, Files, uploads and
// agents). Every line is parsed defensively: malformed, truncated, oversized or unknown events are
// skipped without ending the file. Indexed: user.message, assistant.message (not a subagent's),
// tool.execution_start / tool.execution_complete (the same tool_fts rules as Claude, Codex and pi),
// and skill.invoked (skill usage, deduplicated per session and slug).

COPILOT_WORKSPACE_MAX_BYTES :: 64 * 1024

// Copilot's tool names mapped onto the names the shared tool rules know (view is a read, create
// writes a file, read_bash/write_bash poll or type into a shell, powershell is a shell).
@(private = "file")
copilot_tool_name :: proc(name: string) -> string {
	switch strings.to_lower(strings.trim_space(name), context.temp_allocator) {
	case "view":       return "view_file"
	case "create":     return "write_file"
	case "read_bash":  return "bash_output"
	case "write_bash": return "write_stdin"
	case "powershell": return "shell"
	}
	return name
}

// The cwd in a Copilot session's workspace.yaml (a top-level `cwd:` line), read through the same
// no-symlink, inside-session-state, credential-checked open as events.jsonl. "" = none.
@(private = "file")
copilot_workspace_cwd :: proc(events_path, root_real: string, has_cred_snapshot: bool, cred_ids: []Cred_Id, alloc: runtime.Allocator) -> string {
	if events_path == "" || root_real == "" do return ""
	ws := strings.concatenate({filepath.dir(events_path), "/workspace.yaml"}, context.temp_allocator)
	data, _, ok := memory_read_regular_file(ws, COPILOT_WORKSPACE_MAX_BYTES, check_cred = true, has_cred_snapshot = has_cred_snapshot, cred_ids = cred_ids, expect_root_real = root_real, allocator = context.temp_allocator)
	if !ok || len(data) == 0 do return ""
	it := string(data)
	for line in strings.split_lines_iterator(&it) {
		if !strings.has_prefix(line, "cwd:") do continue
		v := strings.trim_space(line[len("cwd:"):])
		if len(v) >= 2 && (v[0] == '"' || v[0] == '\'') && v[len(v) - 1] == v[0] {
			v = v[1:len(v) - 1]
			if strings.contains_rune(v, '\\') do return "" // escaped YAML: not worth guessing
		}
		if !strings.has_prefix(v, "/") do return ""
		for i in 0 ..< len(v) do if v[i] < 0x20 || v[i] == 0x7f do return ""
		return strings.clone(v, alloc)
	}
	return ""
}

// Whether a skill.invoked path names the Deckhand-managed SKILL.md of skill `name`: exactly
// <notes>/skills/<name>/SKILL.md, <harness-skills>/<harness>/<name>/SKILL.md,
// <harness-skills>/<plugin>/skills/<name>/SKILL.md, or
// <harness-skills>/copilot-projects/<hash>/skills/<name>/SKILL.md. When the path resolves, its
// real path must match too (a symlink out of the managed roots is refused), so a native Copilot
// skill that only shares a managed skill's name is never counted.
@(private = "file")
copilot_skill_path_managed :: proc(path, name: string, notes_roots, export_roots: []string) -> bool {
	shape_ok :: proc(p, name: string, notes_roots, export_roots: []string) -> bool {
		for r in notes_roots {
			if r == "" || len(p) <= len(r) + 1 || !path_under(p, r) do continue
			if p[len(r) + 1:] == strings.concatenate({name, "/SKILL.md"}, context.temp_allocator) do return true
		}
		for r in export_roots {
			if r == "" || len(p) <= len(r) + 1 || !path_under(p, r) do continue
			parts := strings.split(p[len(r) + 1:], "/", context.temp_allocator)
			if len(parts) == 3 && parts[0] != "" && parts[1] == name && parts[2] == "SKILL.md" do return true
			if len(parts) == 4 && parts[0] != "" && parts[1] == "skills" && parts[2] == name && parts[3] == "SKILL.md" do return true
			if len(parts) == 5 && parts[0] == "copilot-projects" && parts[1] != "" && parts[2] == "skills" && parts[3] == name && parts[4] == "SKILL.md" do return true
		}
		return false
	}
	n := strings.trim_space(name)
	p := strings.trim_space(path)
	if n == "" || p == "" do return false
	// Refuse ".." before cleaning: <root>/ext/../<slug> with ext a symlink must not collapse lexically.
	if skills_path_has_dotdot(p) do return false
	p, _ = filepath.clean(p, context.temp_allocator)
	if !shape_ok(p, n, notes_roots, export_roots) do return false
	// fs_real treats "~/..." as relative to cwd; resolve it against HOME instead.
	abs := p
	if strings.has_prefix(p, "~/") {
		home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
		if home == "" do return false
		abs = strings.concatenate({home, p[1:]}, context.temp_allocator)
	}
	if real := fs_real(abs); real != "" {
		return shape_ok(real, n, notes_roots, export_roots)
	}
	return true
}

@(private = "package")
memory_chunk_copilot_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
	home := "",
	real_home := "",
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		using output: Transcript_Output,
		header_date:  string,
		session_id:   string,
		track_skills: bool,
		notes_roots:  []string,
		export_roots: []string,
		used_skills:  [dynamic]string,
	}

	track_skills := agent_memory_enabled()
	ctx := Ctx{
		output       = transcript_output(src, alloc, home, real_home, nil),
		track_skills = track_skills,
	}
	if track_skills {
		ctx.notes_roots, ctx.export_roots = skills_copilot_managed_roots(alloc)
		ctx.used_skills = make([dynamic]string, 0, 4, alloc)
	}

	// A context's cwd: data.context.cwd, else data.cwd (absolute only).
	event_cwd :: proc(data: json.Object) -> string {
		if cx, ok := data["context"].(json.Object); ok {
			if s, sok := cx["cwd"].(json.String); sok && strings.has_prefix(string(s), "/") do return string(s)
		}
		if s, sok := data["cwd"].(json.String); sok && strings.has_prefix(string(s), "/") do return string(s)
		return ""
	}

	on_line :: proc(ud: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		if len(strings.trim_space(line)) == 0 do return true
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok do return true // malformed / truncated / too deep: skip the line, keep the file
		typ, _ := o["type"].(json.String)
		data, data_ok := o["data"].(json.Object)
		if typ == "" || !data_ok do return true

		entry_date := ""
		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts), typ != "session.start" && typ != "session.resume")
			if d := date_from_str(string(ts)); d != "" do entry_date = strings.clone(d, c.alloc)
		}
		ts_date := entry_date != "" ? entry_date : (c.header_date != "" ? c.header_date : c.file_date)

		switch string(typ) {
		case "session.start", "session.resume":
			if typ == "session.start" && c.session_id == "" {
				if sid, ok := data["sessionId"].(json.String); ok {
					if t := strings.trim_space(string(sid)); t != "" do c.session_id = strings.clone(t, c.alloc)
				}
			}
			if c.cwd == "" {
				if cwd := event_cwd(data); cwd != "" do c.cwd = strings.clone(cwd, c.alloc)
			}
			if m, ok := data["selectedModel"].(json.String); ok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}
			if c.header_date == "" {
				if entry_date != "" {
					c.header_date = entry_date
				} else if st, ok := data["startTime"].(json.String); ok {
					stats_record_ts_iso(&c.acc, string(st), false)
					if d := date_from_str(string(st)); d != "" do c.header_date = strings.clone(d, c.alloc)
				}
			}

		case "session.model_change":
			if m, ok := data["newModel"].(json.String); ok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}

		case "abort":
			stats_record_interrupt(&c.acc)

		case "user.message":
			s, ok := data["content"].(json.String)
			if !ok do return true
			txt := strings.trim_space(string(s))
			if txt == "" do return true
			if !transcript_accept_prompt(&c.output, txt) do return true
			transcript_record_turn(&c.output, "user", txt, ts_date, collect_turns)

		case "assistant.message":
			// A subagent's reply (inside a task tool call) is not this session's conversation.
			if p, ok := data["parentToolCallId"].(json.String); ok && p != "" do return true
			if m, ok := data["model"].(json.String); ok && m != "" {
				stats_record_model(&c.acc, string(m), c.alloc)
			}
			s, ok := data["content"].(json.String)
			if !ok do return true
			txt := strings.trim_space(string(s))
			if txt == "" do return true
			transcript_record_turn(&c.output, "assistant", txt, ts_date, collect_turns)

		case "tool.execution_start":
			cid, _ := data["toolCallId"].(json.String)
			raw_name, _ := data["toolName"].(json.String)
			if raw_name == "" do raw_name, _ = data["name"].(json.String)
			name := copilot_tool_name(string(raw_name))
			inp := data["arguments"]
			transcript_record_tool_call(&c.output, string(cid), name, inp, collect_turns)

		case "tool.execution_complete":
			cid, _ := data["toolCallId"].(json.String)
			is_err := false
			if ok_v, has := data["success"].(json.Boolean); has do is_err = !bool(ok_v)
			out := ""
			if res, ok := data["result"].(json.Object); ok {
				if s, sok := res["content"].(json.String); sok do out = string(s)
			} else if s, sok := data["result"].(json.String); sok {
				out = string(s)
			}
			if eo, ok := data["error"].(json.Object); ok {
				is_err = true
				if m, mok := eo["message"].(json.String); mok && m != "" do out = string(m)
			} else if es, ok := data["error"].(json.String); ok && es != "" {
				is_err = true
				out = string(es)
			}
			transcript_record_tool_result(&c.output, string(cid), "", is_err, out, ts_date, collect_turns)

		case "skill.invoked":
			if !c.track_skills do return true
			name, ok := data["name"].(json.String)
			if !ok do return true
			// Fail closed on where the skill came from: a missing, empty, null or non-string path,
			// or one that is not this managed skill's own SKILL.md, is never counted.
			p, pok := data["path"].(json.String)
			if !pok || p == "" || !copilot_skill_path_managed(string(p), string(name), c.notes_roots, c.export_roots) do return true
			codex_append_unique_slug(&c.used_skills, strings.trim_space(string(name)), c.alloc)
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, &ctx.output)
	if !ok do return nil, "", "", {}, {}, false

	if ctx.cwd == "" {
		ctx.cwd = copilot_workspace_cwd(src.path, src.root_real, has_cred_snapshot, cred_ids, alloc)
	}

	if ctx.track_skills && len(ctx.used_skills) > 0 {
		sid := ctx.session_id
		if sid == "" do sid = memory_session_id(src.path, alloc)
		// "copilot:" keeps Copilot's seen keys apart from Codex session ids.
		_ = skills_record_codex_session_uses(fmt.tprintf("copilot:%s", sid), ctx.used_skills[:], harness = "copilot")
	}

	return transcript_finish(&ctx.output, src, st, collect_turns, partial_scan, "copilot", ctx.first_prompt, "Copilot session")
}

@(private = "file")
review_has_nonzero_exit_code :: proc(low: string) -> bool {
	prefixes := [?]string{
		"exited with status",
		"exited with code",
		"exit status",
		"exit code",
	}
	for pre in prefixes {
		rest := low
		for {
			idx := strings.index(rest, pre)
			if idx < 0 do break
			after := rest[idx + len(pre):]
			rest = after
			i := 0
			for i < len(after) && (after[i] == ' ' || after[i] == ':' || after[i] == '=' || after[i] == '\t') {
				i += 1
			}
			if i >= len(after) do continue
			sign := 1
			if after[i] == '-' {
				sign = -1
				i += 1
			}
			start := i
			for i < len(after) && after[i] >= '0' && after[i] <= '9' {
				i += 1
			}
			if i == start do continue
			if code, ok := strconv.parse_int(after[start:i]); ok && code * sign != 0 {
				return true
			}
		}
	}
	return false
}

@(private = "package")
review_output_looks_error :: proc(s: string) -> bool {
	low := strings.to_lower(s, context.temp_allocator)
	if strings.contains(low, "permission denied") || strings.contains(low, "user denied") do return true
	if review_has_nonzero_exit_code(low) do return true
	if strings.has_prefix(low, "error:") || strings.contains(low, "\nerror:") do return true
	return false
}
