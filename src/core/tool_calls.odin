package core

// Deterministic tool-call telemetry normalization & extraction for Atlas Inbox Redesign (Step 1a).
//
// Extracts compact, privacy-safe tool-call records across pi (top-level + nested subagents)
// and Claude Code (Codex and Copilot extraction follow in a separate PR) into memory-index.db's
// `tool_calls` and `tool_strings` tables:
//   - `tool_calls` stores no raw arguments or output (only canonical `tool_name`, command template
//     `op_class`, 64-bit `arg_hash`, normalized `err_sig`, reliable duration, consecutive retry
//     position `retry_pos`, prose-anchored `turn_idx`, and `batch_id`). Evidence is located by
//     `source_id` and `turn_idx`; excerpts are read from transcripts on disk later.
//   - `call_text` (loop v4 step 1) holds what the investigator reads: every call's command or
//     argument text, and the head and tail of the output of errors and their ±3 neighbours (30
//     days), both home-scrubbed and redacted with memory_redact. It stays in the local index and is
//     never loaded into an agent's context.
//   - Shell chains skip leading setup (`cd`/`export`/etc.) and a closed prep list when a later
//     non-prep command exists: housekeeping (`echo`/`printf`/`mkdir`/`rm`/`cp`/`mv`/`touch`/
//     `chmod`/`ln`/`cat`/`date`/`uptime`/`ls`/`pwd`, `sed -i`, `git status|add|rev-parse|
//     checkout|switch`) plus read-only viewers/searchers (`sed` without `-i`/`-I`/`--in-place`,
//     `grep`/`egrep`/`fgrep`, `rg`, `head`, `tail` without `-f`/`-F`/`--follow`, `wc`, `awk`
//     without `-i`/`--include`, and `git diff|log|show`). Timeout wrappers include `timeout N cmd`
//     and the macOS perl idiom `perl -e 'alarm N; exec @ARGV' [--] cmd` (plus the `alarm shift`
//     form `perl -e 'alarm shift; exec @ARGV' N cmd`).
//   - Benign exit-1 search/check misses (`rg`/`grep`/`egrep`/`fgrep`/`pgrep`/`git grep`/
//     `git diff --quiet`/`git diff --exit-code`/`diff`/`cmp`/`which`/`command -v`/`test`/`[`
//     exiting with numeric code 1 and no real error or tool diagnostic line, only when every
//     non-setup segment is a search/check or read-only prep) are marked
//     `is_benign_err = 1, is_error = 0` so they do not inflate error counts or
//     `session_stats.max_err_streak`.
//   - Error normalization scrubs ANSI escapes and home paths before redaction, picks the real
//     diagnostic line (skipping wrapper exit trailers), matches canonical families on that line,
//     and falls back to token-stripping (`<uuid>`, `<path>`, `<host>`, `<task>`, `<hex>`, `<n>`).
//   - Note on `retry_pos`: resets on any non-failing call in between (including a read/inspect step).
//
// Stopping rule for op_class / err_sig. These fields only RANK candidates; the investigating
// model reads the transcripts. Change the normaliser only when:
//  1. a stored field carries private data (home path, account name, host name, or a
//     free-form or secret-shaped argument value); or
//  2. on a real-data sample, the change moves which groups are in a detector's top 10,
//     because one problem was SPLIT across groups or ATTRIBUTED to the wrong command; or
//  3. it stops real failures being hidden (an actionable error marked benign).
// A MERGE that keeps one real problem in one group (python3, a test-runner summary line,
// a wrapper target) is not a defect. A new command shape, wrapper, wording or family is
// not added because an example exists. It is added when a 1b detector's top 10 on real
// data shows the need, with a TOOL_CALLS_NORMALIZER_VER and TOOL_CALLS_SCHEMA_VER bump (the
// retention window is re-normalised in the background; transcripts stay on disk).
//
// The shell tokenizer below stays separate from memory_shell_tokenize/memory_shell_extract_segments
// so normaliser changes can never perturb secret-detection parsing.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:strconv"
import "core:strings"

// ---- constants ----

// What a row means (the normaliser above). Cases and problem state key on it, so it moves only
// when rows change meaning; TOOL_CALLS_SCHEMA_VER (sources.tool_calls_ver) also moves when only
// what is kept changes, so the indexer re-reads what it skipped.
TOOL_CALLS_NORMALIZER_VER :: 2
// 3: retention went from 60 to 180 days. A transcript stamped 2 that started before the cutoff of
// then (now - 60 days) is re-read for its older calls; one that started after is only restamped.
// 4: batch_id and call_text. A transcript stamped 3 is re-read when modified in the last
// TOOL_CALLS_V4_REREAD_DAYS (the windows the loop ranks over); an older one is only restamped.
TOOL_CALLS_SCHEMA_VER :: 4
TOOL_CALLS_V4_REREAD_DAYS :: 30
#assert(TOOL_CALLS_SCHEMA_VER >= TOOL_CALLS_NORMALIZER_VER) // a normaliser bump re-reads, so it bumps both
TOOL_CALLS_V2_RETENTION_DAYS :: 60
// Long enough to replay the loop's eval at a past cutoff. After the 60 -> 180 change, until the
// one-time backfill of the older calls finishes, readers of the whole window (investigate's older
// window, the loop eval) may see only about 60 days: reindexing keys on the normaliser, not on this.
TOOL_CALLS_RETENTION_DAYS :: 180
TOOL_CALLS_MAX_PER_PARSE :: 5_000
TOOL_CALLS_MAX_ROWS :: 3_000_000 // about 180 days at 100k calls a week, about 450 MB (149 B a row with its indexes)
TOOL_CALL_MAX_RELIABLE_DURATION_MS :: i64(7_200_000) // 2 hours
TOOL_CALL_BRIDGE_ID_MIN_LEN :: 12
TOOL_OP_CLASS_MAX_BYTES :: 96
TOOL_ERR_SIG_MAX_BYTES :: 160
TOOL_USER_WAIT_MIN_MS :: i64(30_000)
TOOL_USER_WAIT_MAX_MS :: i64(7_200_000)
TOOL_COMPACTION_STUB_MAX_TOKENS :: i64(5_000_000)
TOOL_SECRET_REDACTED_OP :: "<secret_redacted>"
CALL_TEXT_ARGS_MAX_BYTES :: 1024
CALL_TEXT_RESULT_HALF_BYTES :: 1024 // a kept result is its first and last KB: 2 KB in all
CALL_TEXT_NEIGHBOURS :: 3 // results kept on each side of an error
CALL_TEXT_RESULT_DAYS :: 30 // results expire after this
CALL_TEXT_ARGS_DAYS :: 60 // the argument text expires after this (the loop's windows are 28 days)

// Read-time bridge deduplication predicate for 1b call-level detectors (expects `tool_calls tc`
// joined to `sources s ON s.source_id = tc.source_id`). Uses the partial index on
// `tool_calls(call_id_hash) WHERE is_bridge_id = 1` via the literal `is_bridge_id = 1`.
TOOL_CALLS_DEDUP_PREDICATE_SQL :: `NOT (s.harness = 'claude' AND tc.is_bridge_id = 1 AND EXISTS (
	SELECT 1 FROM tool_calls p JOIN sources ps ON ps.source_id = p.source_id
	WHERE p.is_bridge_id = 1 AND p.call_id_hash = tc.call_id_hash AND ps.harness = 'pi'))`

// Read-time bridge mirror predicate for 1b session-level detectors (expects `sources s`).
// True when a Claude source has bridge rows and at least half have a matching pi twin.
TOOL_CALLS_MIRROR_SESSION_PREDICATE_SQL :: `(s.harness = 'claude' AND EXISTS (
	SELECT 1 FROM tool_calls tc
	WHERE tc.source_id = s.source_id AND tc.is_bridge_id = 1
	GROUP BY tc.source_id
	HAVING SUM(CASE WHEN EXISTS (
		SELECT 1 FROM tool_calls p JOIN sources ps ON ps.source_id = p.source_id
		WHERE p.is_bridge_id = 1 AND p.call_id_hash = tc.call_id_hash AND ps.harness = 'pi'
	) THEN 1 ELSE 0 END) * 2 >= COUNT(*)))`

// Overridable in unit tests so retention & global cap pruning can be tested deterministically.
@(private = "package")
tool_calls_retention_days := TOOL_CALLS_RETENTION_DAYS
@(private = "package")
tool_calls_max_per_parse := TOOL_CALLS_MAX_PER_PARSE
@(private = "package")
tool_calls_max_rows := TOOL_CALLS_MAX_ROWS

// ---- types ----

@(private = "package")
Tool_Call_Row :: struct {
	ts_ms:           i64,
	batch_id:        i64,    // time (ms) of the assistant message that made the call: siblings share it (0 unknown)
	args:            string, // call_text.args: redacted command or argument text
	result:          string, // call_text.result: redacted output head and tail, only near an error
	call_id_hash:    i64,    // 64-bit FNV-1a + splitmix64 hash of tool_call_id (0 if empty)
	is_bridge_id:    bool,   // len(tool_call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN
	model:           string, // normalized model at call time
	tool_name:       string, // canonical lowercase (`mcp__<server>__` stripped)
	op_class:        string, // normalized command template (<= 96B)
	arg_hash:        i64,    // 64-bit hash of normalized args (0 if empty/secret-path)
	is_error:        bool,   // actionable error (false for benign search misses)
	is_benign_err:   bool,   // true for benign exit-1 search/check misses
	err_sig:         string, // normalized error signature ("" when !is_error)
	duration_ms:     i64,    // -1 when unavailable
	dur_reliable:    bool,   // true iff non-background && (explicit durationMs or batch==1) && 0..2h
	retry_pos:       int,    // 1..N consecutive failing calls with same (tool_name, op_class, arg_hash)
	turn_idx:        int,    // prose-anchored turn index
	user_turn_idx:   int,    // real user-turn index (in-memory only; never persisted to SQLite)
	is_polling:      bool,   // true for sleep>=2s / loop..sleep / tail -f / gh run watch / wait
	in_tail_section: bool,   // true when parsed after a >64MB partial-scan gap
	stats_key:       string, // session_stats failed_then_succeeded key (stats_canonical_tool_sig; in-memory only)
}

@(private = "file")
Pending_Call_Meta :: struct {
	call_ts_ms:      i64,
	batch_id:        i64,
	args:            string,
	turn_batch_n:    int,
	turn_idx:        int,
	user_turn_idx:   int,
	model:           string,
	tool_name:       string,
	op_class:        string,
	arg_hash:        i64,
	is_polling:      bool,
	is_search_cmd:   bool,
	is_bg_launch:    bool,
	is_local_target: bool,
	call_id_hash:    i64,
	is_bridge_id:    bool,
}

@(private = "package")
Tool_Call_Tracker :: struct {
	alloc:             runtime.Allocator,
	home:              string,
	real_home:         string,
	pending:           map[string]Pending_Call_Meta,
	rows:              [dynamic]Tool_Call_Row,
	past_gap:          bool,
	tail_min_ts_ms:    i64, // earliest ts_ms among KEPT rows after a >64MB partial-scan gap
	last_fail_tool:    string,
	last_fail_op:      string,
	last_fail_arg:     i64,
	cur_retry_pos:     int,
	last_asst_ts_ms:   i64,
	user_wait_ms:      i64,
	user_wait_gaps:    int,
	compaction_count:  int,
	ended_in_error:    bool,
	end_error_sig:     string,
	cur_user_turn_idx: int,
	saw_user_turn:     bool,
	probes_demoted:    int,  // rows `tool_tracker_finalize` demoted to zero-cost probes
	rows_trimmed:      bool, // true once the per-parse cap dropped rows
	saw_overflow:      bool, // true once a skipped oversized line or partial-scan gap reset streaks
	interrupt_turns:   map[int]struct{},
	correction_turns:  map[int]struct{},
	error_end_turns:   map[int]struct{},
	cur_batch_id:      i64,
	// The bounded raw output of the latest rows with no result text yet, so an error can give its
	// earlier neighbours theirs; text_after counts the later neighbours still to get it.
	text_ring:         [CALL_TEXT_NEIGHBOURS]struct {
		row: int,
		raw: [dynamic]u8,
	},
	text_ring_n:       int,
	text_after:        int,
}

@(private = "package")
tool_tracker_init :: proc(tr: ^Tool_Call_Tracker, home, real_home: string, alloc: runtime.Allocator) {
	tr.alloc = alloc
	tr.home = home
	tr.real_home = real_home
	tr.pending = make(map[string]Pending_Call_Meta, 16, alloc)
	tr.rows = make([dynamic]Tool_Call_Row, 0, 32, alloc)
	tr.interrupt_turns = make(map[int]struct{}, 4, alloc)
	tr.correction_turns = make(map[int]struct{}, 4, alloc)
	tr.error_end_turns = make(map[int]struct{}, 4, alloc)
}

@(private = "package")
tool_tracker_on_gap :: proc(tr: ^Tool_Call_Tracker, is_gap: bool) {
	tr.saw_overflow = true
	tr.cur_retry_pos = 0
	tr.last_fail_tool = ""
	tr.last_fail_op = ""
	tr.last_fail_arg = 0
	if is_gap {
		tr.past_gap = true
		clear(&tr.pending)
		tr.last_asst_ts_ms = 0
		tr.text_ring_n = 0
		tr.text_after = 0
	}
}

// Starts a batch: the calls of one assistant message (parsers call it once per message that has
// tool calls, Claude Code's once per message.id). batch_id is the message's time (ms), so it is the
// same on every re-read. It is unique only within a source: consumers key on (source_id, batch_id).
// Two messages in one source with the same ms, or with no time (0), share one; and a partial scan
// gives a batch split by its tail boundary two (the rows before it keep batch_id 0).
@(private = "package")
tool_tracker_begin_batch :: proc(tr: ^Tool_Call_Tracker, ts_ms: i64) {
	tr.cur_batch_id = max(ts_ms, 0)
}

// Marks earlier calls belonging to the same multi-line parallel assistant message (Claude Code
// writes each parallel `tool_use` on its own JSONL line with the same `message.id`) as batch > 1.
@(private = "package")
tool_tracker_mark_batch_multi :: proc(tr: ^Tool_Call_Tracker, call_ids: []string) {
	for cid in call_ids {
		if cid == "" do continue
		if m, ok := &tr.pending[cid]; ok {
			if m.turn_batch_n < 2 do m.turn_batch_n = 2
		}
		h := tool_calls_hash64(cid)
		if h != 0 {
			for i := len(tr.rows) - 1; i >= 0; i -= 1 {
				if tr.rows[i].call_id_hash == h {
					tr.rows[i].dur_reliable = false
					break
				}
			}
		}
	}
}

// ---- hashing & exact millisecond timestamp parsing ----

// Non-zero 64-bit FNV-1a + splitmix64 avalanche hash for compact integer storage/indexing.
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

// Exact integer RFC3339 / ISO-8601 parser returning UTC epoch milliseconds (0 on parse failure).
// Kept over `time.rfc3339_to_time_utc` because Odin's stdlib loses sub-10ms precision on fractional seconds.
@(private = "package")
tool_calls_parse_iso_ms :: proc(iso: string) -> i64 {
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

// Lowercases tool name and strips any `mcp__<server>__` prefix generically so MCP tools match across
// pi and Claude Code (`mcp__fff__ffgrep` == `ffgrep`). Flags `is_bridge` specifically for `mcp__custom-tools__`.
@(private = "package")
tool_calls_canonical_name :: proc(raw_name: string, alloc := context.temp_allocator) -> (canon: string, is_bridge: bool) {
	low := strings.to_lower(strings.trim_space(raw_name), context.temp_allocator)
	if low == "" do return "tool", false
	if strings.has_prefix(low, MCP_BRIDGE_PREFIX) {
		is_bridge = true
		low = low[len(MCP_BRIDGE_PREFIX):]
	} else if strings.has_prefix(low, "mcp__") {
		rest := low[len("mcp__"):]
		if sep := strings.index(rest, "__"); sep > 0 && sep + 2 < len(rest) {
			low = rest[sep + 2:]
		}
	}
	if low == "" do low = "tool"
	return strings.clone(low, alloc), is_bridge
}

// Canonical shell-execution tool names shared by normaliser and slow_step SQL detector.
@(private = "package")
TOOL_CALLS_SHELL_TOOLS := [?]string{"bash", "shell", "run_command", "bash_bg"}

@(private = "package")
tc_is_shell_tool :: proc(canon_name: string) -> bool {
	for t in TOOL_CALLS_SHELL_TOOLS {
		if canon_name == t do return true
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

// Strict `[a-z]{2,12}` check for local `.sh` script sub-commands so argument values (hostnames,
// branch slugs, tokens, case names with digits/hyphens/underscores) never become op_class values.
@(private = "file")
tc_is_script_subcmd :: proc(tok: string) -> bool {
	if len(tok) < 2 || len(tok) > 12 do return false
	for i in 0 ..< len(tok) {
		if tok[i] < 'a' || tok[i] > 'z' do return false
	}
	return true
}

@(private = "file")
tc_seg_is_setup :: proc(base: string) -> bool {
	switch base {
	case "cd", "pushd", "popd", "export", "unset", "set", "umask", "source", ".", "true":
		return true
	}
	return false
}

@(private = "file")
tc_sed_is_inplace :: proc(args: []string) -> bool {
	for a in args {
		if a == "--" do break
		if a == "-i" || strings.has_prefix(a, "-i") || a == "-I" || strings.has_prefix(a, "-I") ||
		   a == "--in-place" || strings.has_prefix(a, "--in-place=") {
			return true
		}
		if len(a) >= 2 && a[0] == '-' && a[1] != '-' {
			// Combined short flags before an option that takes an attached argument (`-e`, `-f`).
			for j in 1 ..< len(a) {
				ch := a[j]
				if ch == 'i' || ch == 'I' do return true
				if ch == 'e' || ch == 'f' do break
			}
		}
	}
	return false
}

@(private = "file")
tc_tail_is_follow :: proc(args: []string) -> bool {
	for a in args {
		if a == "--" do break
		if a == "--follow" || strings.has_prefix(a, "--follow=") || a == "-f" || a == "-F" {
			return true
		}
		if len(a) >= 2 && a[0] == '-' && a[1] != '-' {
			if strings.index_byte(a[1:], 'f') >= 0 || strings.index_byte(a[1:], 'F') >= 0 {
				return true
			}
		}
	}
	return false
}

// Read-only prep/viewer/search commands allowed alongside a search/check segment (e.g.
// `cat x | grep foo`, `grep x f | head`) without turning the chain into a mutating command for
// benign-miss suppression, and skipped when a later non-prep command exists in the same shell call.
@(private = "file")
tc_body_is_readonly_prep :: proc(body, base: string, args: []string) -> bool {
	switch body {
	case "echo", "printf", "cat", "ls", "pwd", "date", "uptime",
	     "sed", "grep", "egrep", "fgrep", "rg", "head", "wc",
	     "git status", "git rev-parse", "git diff", "git log", "git show":
		return true
	case "tail":
		return base == "tail" && !tc_tail_is_follow(args)
	case "awk":
		if base != "awk" do return false
		for a in args {
			if a == "--" do break
			if a == "-i" || strings.has_prefix(a, "-i") || a == "--include" || strings.has_prefix(a, "--include=") do return false
		}
		return true
	}
	return false
}

// Closed list of trivial prep/housekeeping/read-only-viewer commands skipped when a later non-prep
// command exists in the same shell call (falls back to search/first prep body if nothing else exists).
@(private = "file")
tc_body_is_prep :: proc(body, base: string, args: []string) -> bool {
	if tc_body_is_readonly_prep(body, base, args) do return true
	switch body {
	case "mkdir", "rm", "cp", "mv", "touch", "chmod", "ln",
	     "sed -i", "git add", "git checkout", "git switch":
		return true
	}
	return false
}

// Strips heredoc bodies (`<<DELIM`, `<<'DELIM'`, `<<"DELIM"`, `<<-DELIM`, NOT `<<<` here-strings)
// before segment splitting so embedded scripts/code inside heredocs are never parsed as shell commands.
@(private = "file")
tc_strip_heredocs :: proc(cmd: string) -> string {
	if !strings.contains(cmd, "<<") do return cmd
	b := strings.builder_make(context.temp_allocator)
	delims := make([dynamic]string, 0, 2, context.temp_allocator)
	strip_tabs := make([dynamic]bool, 0, 2, context.temp_allocator)
	cur_idx := 0

	it := cmd
	first_out := true
	for line in strings.split_lines_iterator(&it) {
		if cur_idx < len(delims) {
			chk := strip_tabs[cur_idx] ? strings.trim_left(line, "\t") : line
			chk = strings.trim_right(chk, "\r")
			if chk == delims[cur_idx] {
				cur_idx += 1
				if cur_idx == len(delims) {
					clear(&delims)
					clear(&strip_tabs)
					cur_idx = 0
				}
			}
			continue
		}
		if !first_out do strings.write_byte(&b, '\n')
		strings.write_string(&b, line)
		first_out = false

		// Scan this command line (quote-aware) for `<<` / `<<-` heredoc openers.
		q: u8 = 0
		for i := 0; i < len(line); i += 1 {
			c := line[i]
			if q == '\'' {
				if c == '\'' do q = 0
				continue
			}
			if c == '\\' && i + 1 < len(line) { i += 1; continue }
			if q == '"' {
				if c == '"' do q = 0
				continue
			}
			if c == '\'' || c == '"' { q = c; continue }
			if c == '#' && (i == 0 || line[i - 1] == ' ' || line[i - 1] == '\t') do break
			if c == '<' && i + 1 < len(line) && line[i + 1] == '<' {
				if i + 2 < len(line) && line[i + 2] == '<' {
					i += 2 // here-string `<<<`, not a heredoc
					continue
				}
				j := i + 2
				st := false
				if j < len(line) && line[j] == '-' {
					st = true
					j += 1
				}
				for j < len(line) && (line[j] == ' ' || line[j] == '\t') do j += 1
				if j < len(line) {
					db := strings.builder_make(context.temp_allocator)
					dq: u8 = 0
					for j < len(line) {
						ch := line[j]
						if dq != 0 {
							if ch == dq { dq = 0; j += 1; continue }
							strings.write_byte(&db, ch)
							j += 1
							continue
						}
						if ch == '\'' || ch == '"' { dq = ch; j += 1; continue }
						if ch == '\\' && j + 1 < len(line) { strings.write_byte(&db, line[j + 1]); j += 2; continue }
						if ch == ' ' || ch == '\t' || ch == '\r' || ch == ';' || ch == '&' || ch == '|' || ch == '>' || ch == '<' || ch == ')' {
							break
						}
						strings.write_byte(&db, ch)
						j += 1
					}
					d := strings.to_string(db)
					if d != "" {
						append(&delims, strings.clone(d, context.temp_allocator))
						append(&strip_tabs, st)
					}
				}
				i = j - 1
			}
		}
	}
	return strings.to_string(b)
}

// Splits a heredoc-stripped shell command into TOP-LEVEL segments only (`;`, `\n`, `|`, `||`, `&`, `&&`).
// Skips over `$(...)` and backtick substitutions intact so inner commands never win `op_class`.
@(private = "file")
tc_split_top_segments :: proc(cmd: string) -> [dynamic]string {
	out := make([dynamic]string, 0, 8, context.temp_allocator)
	push := proc(out: ^[dynamic]string, s: string) {
		t := strings.trim_space(s)
		if t != "" && t[0] != '#' do append(out, t)
	}
	start := 0
	quote: u8 = 0
	i := 0
	for i < len(cmd) {
		ch := cmd[i]
		if quote == '\'' {
			if ch == '\'' do quote = 0
			i += 1
			continue
		}
		if ch == '\\' && i + 1 < len(cmd) { i += 2; continue }
		// Skip $(...) intact (both unquoted and inside double quotes).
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
			i = j
			continue
		}
		// Skip `...` backtick substitution intact.
		if ch == '`' {
			j := i + 1
			for j < len(cmd) {
				if cmd[j] == '\\' && j + 1 < len(cmd) { j += 2; continue }
				if cmd[j] == '`' { j += 1; break }
				j += 1
			}
			i = j
			continue
		}
		if quote == '"' {
			if ch == '"' do quote = 0
			i += 1
			continue
		}
		if ch == '\'' || ch == '"' { quote = ch; i += 1; continue }
		if ch == ';' || ch == '\n' {
			push(&out, cmd[start:i])
			i += 1
			start = i
			continue
		}
		if ch == '|' {
			step := (i + 1 < len(cmd) && cmd[i + 1] == '|') ? 2 : 1
			push(&out, cmd[start:i])
			i += step
			start = i
			continue
		}
		if ch == '&' {
			if i > 0 && (cmd[i - 1] == '>' || cmd[i - 1] == '<') { i += 1; continue }
			step := (i + 1 < len(cmd) && cmd[i + 1] == '&') ? 2 : 1
			push(&out, cmd[start:i])
			i += step
			start = i
			continue
		}
		i += 1
	}
	push(&out, cmd[start:])
	return out
}

@(private = "file")
Tc_Tok :: struct {
	text:   string,
	quoted: bool,
}

// Quote- and substitution-aware tokenizer for a single top-level segment: keeps `$(...)` and
// `` `...` `` intact inside tokens (so `FOO=$(git rev-parse HEAD)` stays ONE VAR=VAL assignment)
// and records whether each token was quoted (so `"while"` never triggers loop detection).
@(private = "file")
tc_tokenize_shell :: proc(seg: string) -> [dynamic]Tc_Tok {
	toks := make([dynamic]Tc_Tok, 0, 8, context.temp_allocator)
	cur := strings.builder_make(context.temp_allocator)
	quote: u8 = 0
	was_quoted := false
	has_tok := false

	flush := proc(toks: ^[dynamic]Tc_Tok, cur: ^strings.Builder, was_quoted, has_tok: ^bool) {
		if has_tok^ {
			append(toks, Tc_Tok{
				text   = strings.clone(strings.to_string(cur^), context.temp_allocator),
				quoted = was_quoted^,
			})
			strings.builder_reset(cur)
			was_quoted^ = false
			has_tok^ = false
		}
	}

	i := 0
	for i < len(seg) {
		ch := seg[i]
		if quote == '\'' {
			if ch == '\'' { quote = 0; i += 1; continue }
			strings.write_byte(&cur, ch)
			has_tok = true
			i += 1
			continue
		}
		if ch == '$' && i + 1 < len(seg) && seg[i + 1] == '(' {
			j := i + 2
			nest := 1
			sq_in: u8 = 0
			for j < len(seg) && nest > 0 {
				c2 := seg[j]
				if sq_in == '\'' {
					if c2 == '\'' do sq_in = 0
					j += 1; continue
				}
				if c2 == '\\' && j + 1 < len(seg) { j += 2; continue }
				if sq_in == '"' {
					if c2 == '"' do sq_in = 0
					j += 1; continue
				}
				if c2 == '\'' || c2 == '"' { sq_in = c2; j += 1; continue }
				if c2 == '(' do nest += 1
				else if c2 == ')' do nest -= 1
				j += 1
			}
			strings.write_string(&cur, seg[i:j])
			has_tok = true
			i = j
			continue
		}
		if ch == '`' {
			j := i + 1
			for j < len(seg) {
				if seg[j] == '\\' && j + 1 < len(seg) { j += 2; continue }
				if seg[j] == '`' { j += 1; break }
				j += 1
			}
			strings.write_string(&cur, seg[i:j])
			has_tok = true
			i = j
			continue
		}
		if quote == '"' {
			if ch == '\\' && i + 1 < len(seg) {
				strings.write_byte(&cur, seg[i + 1])
				has_tok = true
				i += 2
				continue
			}
			if ch == '"' { quote = 0; i += 1; continue }
			strings.write_byte(&cur, ch)
			has_tok = true
			i += 1
			continue
		}
		if ch == '\\' && i + 1 < len(seg) {
			strings.write_byte(&cur, seg[i + 1])
			has_tok = true
			i += 2
			continue
		}
		if ch == '\'' || ch == '"' {
			quote = ch
			was_quoted = true
			has_tok = true
			i += 1
			continue
		}
		if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' {
			flush(&toks, &cur, &was_quoted, &has_tok)
			i += 1
			continue
		}
		// Stop at comment start when unquoted at token start
		if ch == '#' && !has_tok do break
		strings.write_byte(&cur, ch)
		has_tok = true
		i += 1
	}
	flush(&toks, &cur, &was_quoted, &has_tok)
	return toks
}

// Extracts token texts, stripping unquoted subshell grouping parens (leading bare `(` or attached
// `(cmd`, and trailing bare `)` or unbalanced trailing `)` on the final token).
@(private = "file")
tc_tok_texts :: proc(toks: []Tc_Tok) -> []string {
	start := 0
	for start < len(toks) && !toks[start].quoted && toks[start].text == "(" {
		start += 1
	}
	end := len(toks)
	for end > start && !toks[end - 1].quoted && toks[end - 1].text == ")" {
		end -= 1
	}
	out := make([]string, end - start, context.temp_allocator)
	for i in start ..< end do out[i - start] = toks[i].text
	if len(out) > 0 && !toks[start].quoted {
		first := strings.trim_left(out[0], "(")
		if first == "" do out = out[1:]
		else do out[0] = first
	}
	if len(out) > 0 && !toks[end - 1].quoted {
		last := out[len(out) - 1]
		for len(last) > 0 && last[len(last) - 1] == ')' && strings.count(last, ")") > strings.count(last, "(") {
			last = last[:len(last) - 1]
		}
		if last == "" do out = out[:len(out) - 1]
		else do out[len(out) - 1] = last
	}
	return out
}

// Single helper for git global-flag skipping (`-C`, `-c`, `--git-dir`, `--work-tree`, `--namespace`,
// plus boolean global flags like `--no-pager`). Used for both search detection and subcommand extraction.
@(private = "file")
tc_git_subcmd_idx :: proc(args: []string) -> int {
	ai := 0
	for ai < len(args) && strings.has_prefix(args[ai], "-") {
		f := args[ai]
		ai += 1
		if (f == "-C" || f == "-c" || f == "--git-dir" || f == "--work-tree" || f == "--namespace" || f == "--config-env") && ai < len(args) {
			ai += 1
		}
	}
	return ai
}

@(private = "file")
tc_parse_sleep_seconds :: proc(arg: string) -> (secs: f64, ok: bool) {
	if arg == "" do return 0, false
	mult := 1.0
	num_s := arg
	last := arg[len(arg) - 1]
	switch last {
	case 's', 'S': mult = 1.0; num_s = arg[:len(arg) - 1]
	case 'm', 'M': mult = 60.0; num_s = arg[:len(arg) - 1]
	case 'h', 'H': mult = 3600.0; num_s = arg[:len(arg) - 1]
	case 'd', 'D': mult = 86400.0; num_s = arg[:len(arg) - 1]
	}
	v, pok := strconv.parse_f64(num_s)
	if !pok || v < 0 do return 0, false
	return v * mult, true
}

@(private = "file")
tc_is_known_runner :: proc(raw_exe: string) -> bool {
	if raw_exe == "" || strings.has_prefix(raw_exe, "-") do return false
	sl := strings.last_index_byte(raw_exe, '/')
	base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
	if strings.has_suffix(base, ".sh") {
		return true
	}
	switch base {
	case "devbox", "uv", "npm", "pnpm", "yarn", "npx", "bun", "deno", "node",
	     "bash", "sh", "zsh", "ssh", "env", "timeout", "nice", "time", "xargs", "sudo", "doas",
	     "python", "python3", "pytest", "cargo", "go", "odin", "make", "just", "mix", "swift", "zig",
	     "docker", "kubectl", "oc", "git", "gh", "brew":
		return true
	}
	return false
}

@(private = "file")
tc_is_perl_alarm_num :: proc(s: string) -> bool {
	if len(s) == 0 || s[0] < '0' || s[0] > '9' do return false
	v, ok := strconv.parse_f64(s)
	return ok && v >= 0
}

// Returns true when a lowered perl script has an inline numeric timeout (e.g. `alarm 600`, `alarm(600)`).
@(private = "file")
tc_script_has_alarm_num :: proc(low_script: string) -> bool {
	idx := 0
	for idx < len(low_script) {
		rel := strings.index(low_script[idx:], "alarm")
		if rel < 0 do return false
		p := idx + rel + len("alarm")
		for p < len(low_script) && (low_script[p] == ' ' || low_script[p] == '\t' || low_script[p] == '(') {
			p += 1
		}
		if p < len(low_script) && low_script[p] >= '0' && low_script[p] <= '9' {
			return true
		}
		idx = idx + rel + len("alarm")
	}
	return false
}

// Recognises the macOS timeout wrapper `perl -e 'alarm N; exec @ARGV' [--] <command...>` (the
// main inline-timeout form) and `perl -e 'alarm shift; exec @ARGV' [--] <number> [--] <command...>`
// where <script> contains both `alarm` and `exec`. Returns tokens to skip, or 0 otherwise.
@(private = "file")
tc_perl_alarm_skip :: proc(toks: []string) -> int {
	if len(toks) < 3 do return 0
	j := 1
	script := ""
	if toks[j] == "-e" {
		if j + 1 >= len(toks) do return 0
		script = toks[j + 1]
		j += 2
	} else if len(toks[j]) > 2 && strings.has_prefix(toks[j], "-e") {
		script = toks[j][2:]
		j += 1
	} else {
		return 0
	}
	low := strings.to_lower(script, context.temp_allocator)
	if !strings.contains(low, "alarm") || !strings.contains(low, "exec") do return 0
	if j < len(toks) && toks[j] == "--" do j += 1
	if j >= len(toks) do return 0
	if tc_is_perl_alarm_num(toks[j]) {
		j += 1
		if j < len(toks) && toks[j] == "--" do j += 1
		if j >= len(toks) do return 0
		return j
	}
	if tc_script_has_alarm_num(low) {
		return j
	}
	return 0
}

// Skips leading VAR=VAL assignments, control-flow prefixes (`do`, `then`, `else`, `while`, `until`,
// `if`, `elif`, `!`, `(`), `env`, `caffeinate`, the `perl -e 'alarm N; exec @ARGV'` /
// `alarm shift ... N` timeout wrapper, and standard prefix wrappers (`sudo`, `nice`, `timeout`,
// `time`, `xargs`, `nohup`, `exec`, `stdbuf`, `builtin`, `command` when not `-v`/`-V`).
@(private = "file")
tc_shell_effective_idx :: proc(toks: []string) -> int {
	i := 0
	perl_wraps := 0
	for i < len(toks) {
		prev := i
		if i >= len(toks) do break
		tok := toks[i]
		if tok == "" { i += 1; continue }
		// Preserve `command -v` / `command -V` so it is classified as a benign check rather than stripped.
		sl0 := strings.last_index_byte(tok, '/')
		base0 := strings.to_lower(sl0 >= 0 ? tok[sl0 + 1:] : tok, context.temp_allocator)
		if base0 == "command" && i + 1 < len(toks) && (toks[i + 1] == "-v" || toks[i + 1] == "-V") {
			break
		}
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
		case "perl":
			if perl_wraps < 4 {
				if skip := tc_perl_alarm_skip(toks[i:]); skip > 0 {
					i += skip
					perl_wraps += 1
				}
			}
		case "do", "then", "else", "while", "until", "if", "elif", "!", "(":
			i += 1
		}
		if i == prev do break
	}
	return i
}

// Extracts the remote command string/slice from `ssh [flags] <host> <remote...>`.
@(private = "file")
tc_ssh_remote_cmd :: proc(args: []string) -> string {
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

// Extracts the inner command from `bash/sh/zsh [-...] -c <script>`.
@(private = "file")
tc_shell_dash_c_cmd :: proc(args: []string) -> string {
	for i := 0; i < len(args); i += 1 {
		a := args[i]
		if a == "--" do break
		if !strings.has_prefix(a, "-") do break
		if a == "-c" || (len(a) >= 2 && a[0] == '-' && a[1] != '-' && strings.index_byte(a[1:], 'c') >= 0) {
			if i + 1 < len(args) do return args[i + 1]
			return ""
		}
		if a == "-o" && i + 1 < len(args) do i += 1
	}
	return ""
}

// Classifies a single unwrapped command token list (handles public runners `devbox run`, `uv run`,
// `npx`, `npm/pnpm/yarn run`, `bash/sh/zsh -c`, `ssh`, plus ONE generic structural rule for local
// wrapper scripts `*.sh` / `./script` wrapping another runner or script, bounded by depth <= 4).
@(private = "file")
tc_classify_tokens :: proc(
	toks: []string,
	depth: int,
) -> (op_body: string, inner_polling: bool, inner_search: bool) {
	if depth > 4 || len(toks) == 0 do return "", false, false
	fi := tc_shell_effective_idx(toks)
	if fi >= len(toks) do return "", false, false

	raw_exe := toks[fi]
	// Strip leading subshell paren `(cmd`
	if len(raw_exe) > 1 && raw_exe[0] == '(' {
		raw_exe = raw_exe[1:]
	}
	sl := strings.last_index_byte(raw_exe, '/')
	base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
	args := toks[fi + 1:]

	// 1. Public shell/runner wrappers: unwrap to the real command inside.
	switch base {
	case "bash", "sh", "zsh":
		if inner := tc_shell_dash_c_cmd(args); inner != "" {
			iop, ipoll, isrch := tc_classify_shell_inner(inner, depth + 1)
			return strings.trim_prefix(iop, "bash:"), ipoll, isrch
		}
		// `bash ./script.sh arg` -> unwrap script
		if len(args) > 0 && !strings.has_prefix(args[0], "-") && strings.has_suffix(strings.to_lower(args[0], context.temp_allocator), ".sh") {
			return tc_classify_tokens(args, depth + 1)
		}
	case "ssh":
		if remote := tc_ssh_remote_cmd(args); remote != "" {
			iop, ipoll, isrch := tc_classify_shell_inner(remote, depth + 1)
			inner_b := strings.trim_prefix(iop, "bash:")
			if inner_b != "" && inner_b != "bash" {
				return fmt.tprintf("ssh > %s", inner_b), ipoll, isrch
			}
			return "ssh", ipoll, isrch
		}
		return "ssh", false, false
	case "devbox":
		if len(args) >= 2 && strings.to_lower(args[0], context.temp_allocator) == "run" {
			ai := 1
			for ai < len(args) {
				a := args[ai]
				if a == "--" { ai += 1; break }
				if !strings.has_prefix(a, "-") do break
				ai += 1
				if (a == "-c" || a == "--config" || a == "-e" || a == "--env") && ai < len(args) do ai += 1
			}
			if ai < len(args) {
				rest := args[ai:]
				if len(rest) == 1 && tc_is_simple_verb(rest[0]) && !tc_is_known_runner(rest[0]) {
					return fmt.tprintf("devbox run %s", strings.to_lower(rest[0], context.temp_allocator)), false, false
				}
				return tc_classify_tokens(rest, depth + 1)
			}
			return "devbox run", false, false
		}
	case "uv":
		if len(args) >= 2 && strings.to_lower(args[0], context.temp_allocator) == "run" {
			ai := 1
			for ai < len(args) {
				a := args[ai]
				if a == "--" { ai += 1; break }
				if !strings.has_prefix(a, "-") do break
				ai += 1
				if (a == "-p" || a == "--python" || a == "--with" || a == "--project" || a == "--directory" || a == "--extra" || a == "--group" || a == "--env-file") && ai < len(args) {
					ai += 1
				}
			}
			if ai < len(args) {
				return tc_classify_tokens(args[ai:], depth + 1)
			}
			return "uv run", false, false
		}
	case "npx":
		ai := 0
		for ai < len(args) {
			a := args[ai]
			if a == "--" { ai += 1; break }
			if !strings.has_prefix(a, "-") do break
			ai += 1
			if (a == "-p" || a == "--package" || a == "-c" || a == "--call") && ai < len(args) do ai += 1
		}
		if ai < len(args) {
			return tc_classify_tokens(args[ai:], depth + 1)
		}
		return "npx", false, false
	case "npm", "pnpm", "yarn":
		if len(args) >= 2 && strings.to_lower(args[0], context.temp_allocator) == "run" && tc_is_simple_verb(args[1]) {
			return fmt.tprintf("%s run %s", base, strings.to_lower(args[1], context.temp_allocator)), false, false
		}
	}

	// 2. ONE generic structural rule for local wrapper scripts (`*.sh` or `./script`) wrapping
	//    another known runner or script: classify as `<script> > <inner>`.
	is_local_script := strings.has_suffix(base, ".sh") || strings.has_prefix(raw_exe, "./") || strings.has_prefix(raw_exe, "../")
	if is_local_script && len(args) > 0 && !strings.has_prefix(args[0], "-") && tc_is_known_runner(args[0]) {
		inner_b, ipoll, isrch := tc_classify_tokens(args, depth + 1)
		clean_script := memory_sanitize_title(base, context.temp_allocator)
		if inner_b != "" {
			return fmt.tprintf("%s > %s", clean_script, inner_b), ipoll, isrch
		}
	}

	// 3. Subcommand extraction — a flag value NEVER becomes the subcommand (only taken when it does
	//    not follow an unknown option; known global flags handled explicitly).
	chosen_sub := ""
	switch base {
	case "git":
		ai := tc_git_subcmd_idx(args)
		if ai < len(args) && tc_is_simple_verb(args[ai]) {
			chosen_sub = strings.to_lower(args[ai], context.temp_allocator)
		}
	case "python", "python3":
		ai := 0
		for ai < len(args) {
			a := args[ai]
			if a == "-m" && ai + 1 < len(args) && tc_is_simple_verb(args[ai + 1]) {
				chosen_sub = fmt.tprintf("-m %s", strings.to_lower(args[ai + 1], context.temp_allocator))
				break
			}
			// Only skip known boolean Python flags; never treat an unknown option's value as a verb.
			if a == "-I" || a == "-u" || a == "-B" || a == "-O" || a == "-OO" || a == "-s" || a == "-S" || a == "-E" || a == "-q" || a == "-v" {
				ai += 1
				continue
			}
			break
		}
	case "sed":
		// 1-line split: in-place editing (`sed -i` / `-I` / `--in-place`) vs viewing (`sed`).
		if tc_sed_is_inplace(args) {
			chosen_sub = "-i"
		}
	case "kubectl", "oc":
		ai := 0
		for ai < len(args) && strings.has_prefix(args[ai], "-") {
			f := args[ai]
			ai += 1
			if (f == "-n" || f == "--namespace" || f == "--context" || f == "--kubeconfig") && ai < len(args) do ai += 1
		}
		if ai < len(args) && tc_is_simple_verb(args[ai]) {
			chosen_sub = strings.to_lower(args[ai], context.temp_allocator)
		}
	case "docker":
		ai := 0
		for ai < len(args) && strings.has_prefix(args[ai], "-") {
			f := args[ai]
			ai += 1
			if (f == "-H" || f == "--host" || f == "--context" || f == "--config") && ai < len(args) do ai += 1
		}
		if ai < len(args) && tc_is_simple_verb(args[ai]) {
			chosen_sub = strings.to_lower(args[ai], context.temp_allocator)
		}
	case "odin", "cargo", "go", "npm", "pnpm", "yarn", "bun", "uv", "gh", "brew", "pi", "make", "just", "mix", "swift", "zig", "devbox":
		// Subcommand ONLY when args[0] is not a flag (never grab a flag value as subcommand).
		if len(args) > 0 && !strings.has_prefix(args[0], "-") && tc_is_simple_verb(args[0]) {
			chosen_sub = strings.to_lower(args[0], context.temp_allocator)
		}
	case:
		if strings.has_suffix(base, ".sh") {
			// Subcommand ONLY when args[0] strictly matches `[a-z]{2,12}` so argument values
			// (flags, hostnames, tokens, case names) never leak into op_class.
			if len(args) > 0 && tc_is_script_subcmd(args[0]) {
				chosen_sub = args[0]
			}
		}
	}

	clean_exe := memory_sanitize_title(base, context.temp_allocator)
	if chosen_sub != "" {
		return fmt.tprintf("%s %s", clean_exe, chosen_sub), false, false
	}
	return clean_exe, false, false
}

// Checks whether a segment is a benign-exit-1 search/check command.
@(private = "file")
tc_seg_is_search_check :: proc(toks: []string) -> bool {
	fi := tc_shell_effective_idx(toks)
	if fi >= len(toks) do return false
	raw_exe := toks[fi]
	sl := strings.last_index_byte(raw_exe, '/')
	base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
	args := toks[fi + 1:]
	switch base {
	case "rg", "grep", "egrep", "fgrep", "pgrep", "diff", "cmp", "which", "test", "[":
		return true
	case "command":
		if len(args) > 0 && (args[0] == "-v" || args[0] == "-V") do return true
	case "git":
		ai := tc_git_subcmd_idx(args)
		if ai < len(args) {
			sub := strings.to_lower(args[ai], context.temp_allocator)
			if sub == "grep" do return true
			if sub == "diff" {
				for a in args[ai + 1:] {
					if a == "--quiet" || a == "-q" || a == "--exit-code" do return true
				}
			}
		}
	}
	return false
}

// Detects polling across already-tokenized top-level segments.
@(private = "file")
tc_detect_polling_toks :: proc(seg_toks: [][dynamic]Tc_Tok) -> bool {
	has_loop := false
	has_sleep := false
	sleep_ge_2 := false
	for toks in seg_toks {
		if len(toks) == 0 do continue
		for t in toks {
			if !t.quoted {
				lt := strings.to_lower(t.text, context.temp_allocator)
				if lt == "while" || lt == "until" do has_loop = true
			}
		}
		texts := tc_tok_texts(toks[:])
		fi := tc_shell_effective_idx(texts)
		if fi >= len(texts) do continue
		raw_exe := texts[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		args := texts[fi + 1:]
		switch base {
		case "sleep":
			has_sleep = true
			if len(args) > 0 {
				if secs, ok := tc_parse_sleep_seconds(args[0]); ok && secs >= 2.0 {
					sleep_ge_2 = true
				}
			}
		case "wait":
			return true
		case "tail":
			if tc_tail_is_follow(args) {
				return true
			}
		case "gh":
			if len(args) >= 2 && strings.to_lower(args[0], context.temp_allocator) == "run" && strings.to_lower(args[1], context.temp_allocator) == "watch" {
				return true
			}
			if len(args) >= 2 && strings.to_lower(args[0], context.temp_allocator) == "pr" && strings.to_lower(args[1], context.temp_allocator) == "checks" {
				for a in args[2:] {
					if a == "--watch" || a == "-w" do return true
				}
			}
		}
	}
	return sleep_ge_2 || (has_loop && has_sleep)
}

@(private = "file")
tc_classify_shell_inner :: proc(cmd: string, depth: int) -> (op_class: string, is_polling: bool, is_search_cmd: bool) {
	if depth > 4 || strings.trim_space(cmd) == "" do return "bash", false, false

	stripped := tc_strip_heredocs(cmd)
	segs := tc_split_top_segments(stripped)
	if len(segs) == 0 do return "bash", false, false

	seg_toks := make([dynamic][dynamic]Tc_Tok, 0, len(segs), context.temp_allocator)
	for seg in segs {
		append(&seg_toks, tc_tokenize_shell(seg))
	}

	is_polling = tc_detect_polling_toks(seg_toks[:])

	chosen_body := ""
	search_prep_body := ""
	prep_body := ""
	sleep_body := ""
	any_search := false
	has_non_search_or_write := false

	for toks in seg_toks {
		if len(toks) == 0 do continue
		texts := tc_tok_texts(toks[:])

		// Skip `for <var> in ...` header segments and closing `done`/`fi`/`esac` keywords.
		if len(texts) > 0 {
			lt0 := strings.to_lower(texts[0], context.temp_allocator)
			if lt0 == "for" || lt0 == "done" || lt0 == "fi" || lt0 == "esac" || lt0 == "{" || lt0 == "}" {
				continue
			}
		}

		fi := tc_shell_effective_idx(texts)
		if fi >= len(texts) do continue
		raw_exe := texts[fi]
		sl := strings.last_index_byte(raw_exe, '/')
		base := strings.to_lower(sl >= 0 ? raw_exe[sl + 1:] : raw_exe, context.temp_allocator)
		args := texts[fi + 1:]

		seg_search := tc_seg_is_search_check(texts)
		// For wrapped commands (`bash -c`, `ssh`, `devbox run`, etc.), propagate inner polling & search.
		body, ipoll, isrch := tc_classify_tokens(texts, depth)
		if ipoll do is_polling = true
		if isrch do seg_search = true

		if tc_seg_is_setup(base) do continue
		if base == "sleep" {
			has_non_search_or_write = true
			if sleep_body == "" do sleep_body = "sleep"
			continue
		}
		if body == "" do continue
		if seg_search {
			any_search = true
		} else if !tc_body_is_readonly_prep(body, base, args) {
			has_non_search_or_write = true
		}
		if tc_body_is_prep(body, base, args) {
			if seg_search && search_prep_body == "" {
				search_prep_body = body
			}
			if prep_body == "" {
				prep_body = body
			}
			continue
		}
		if chosen_body == "" {
			chosen_body = body
		}
	}

	if chosen_body == "" {
		if is_polling && sleep_body != "" {
			chosen_body = sleep_body
		} else if search_prep_body != "" {
			chosen_body = search_prep_body
		} else if prep_body != "" {
			chosen_body = prep_body
		} else if sleep_body != "" {
			chosen_body = sleep_body
		}
	}
	if chosen_body == "" do return "bash", is_polling, false
	raw_op := fmt.tprintf("bash:%s", chosen_body)
	return cut_utf8(raw_op, TOOL_OP_CLASS_MAX_BYTES), is_polling, any_search && !has_non_search_or_write
}

// Extracts normalized shell operation class (`bash:<exe>[ <subcmd>]`), independent polling flag,
// and benign-exit-1 search/check flag. Keeps the real `op_class` even when `is_polling` is true.
@(private = "package")
tool_calls_classify_shell :: proc(cmd: string, alloc := context.temp_allocator) -> (op_class: string, is_polling: bool, is_search_cmd: bool) {
	op, poll, srch := tc_classify_shell_inner(cmd, 0)
	return strings.clone(op, alloc), poll, srch
}

// Derives canonical `op_class` for any tool call (shell or non-shell).
// Credential-file accesses collapse to `<secret_redacted>` (`arg_hash = 0`). `red_shell_cmd`, when
// given, receives a shell call's redacted command, so call_text does not redact it again.
@(private = "package")
tool_calls_classify_op :: proc(
	canon_name: string,
	inp: json.Value,
	home, real_home: string,
	alloc := context.temp_allocator,
	red_shell_cmd: ^string = nil,
) -> (op_class: string, arg_hash: i64, is_polling: bool, is_search_cmd: bool) {
	if tc_is_shell_tool(canon_name) {
		cmd_str := memory_tool_extract_shell_cmd(inp)
		if cmd_str != "" && memory_shell_cmd_has_secret_path(cmd_str, home, real_home) {
			return strings.clone(TOOL_SECRET_REDACTED_OP, alloc), 0, false, false
		}
		op, poll, srch := tool_calls_classify_shell(cmd_str, alloc)
		red := cmd_str != "" ? memory_redact(cmd_str, context.temp_allocator) : ""
		if red_shell_cmd != nil do red_shell_cmd^ = red
		ah := tool_calls_hash_normalized_args(canon_name, red, inp)
		return op, ah, poll, srch
	}

	// Any non-shell tool touching a secret path is suppressed.
	if memory_tool_json_has_secret_path(inp, home, real_home) {
		return strings.clone(TOOL_SECRET_REDACTED_OP, alloc), 0, false, false
	}

	// Non-shell tools with an `action` field (e.g. subagent, manage_task) include the verb.
	op_raw := canon_name
	if obj, ok := inp.(json.Object); ok {
		if act, aok := obj["action"].(json.String); aok && tc_is_simple_verb(string(act)) {
			op_raw = fmt.tprintf("%s:%s", canon_name, strings.to_lower(string(act), context.temp_allocator))
		}
	}
	ah := tool_calls_hash_normalized_args(canon_name, "", inp)
	return strings.clone(cut_utf8(op_raw, TOOL_OP_CLASS_MAX_BYTES), alloc), ah, false, false
}

// Produces a 64-bit hash of normalized arguments for consecutive retry-loop detection (a shell
// call's command already redacted). Never stores raw arguments.
@(private = "file")
tool_calls_hash_normalized_args :: proc(canon_name, red: string, inp: json.Value) -> i64 {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, canon_name)
	strings.write_byte(&b, '|')
	if red != "" {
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

// ---- benign search/check exit-1 detection ----

// Extracts numeric exit code after exit-status phrases (`exit code N`, `exited with code N`,
// `exited with status N`, `exit status N`). Returns `(code, true)` if found.
@(private = "file")
tc_extract_exit_code :: proc(low: string) -> (code: int, found: bool) {
	prefixes := [?]string{
		"exited with code ",
		"exited with status ",
		"exit code ",
		"exit status ",
		"failed with exit code ",
		"failed with status ",
	}
	for pref in prefixes {
		idx := 0
		for idx < len(low) {
			rel := strings.index(low[idx:], pref)
			if rel < 0 do break
			p := idx + rel + len(pref)
			j := p
			for j < len(low) && low[j] >= '0' && low[j] <= '9' do j += 1
			if j > p {
				if v, ok := strconv.parse_int(low[p:j]); ok {
					// Record the last exit code seen (or return non-1 immediately if any non-1 appears).
					if v != 1 do return v, true
					code = v
					found = true
				}
			}
			idx = p
		}
	}
	return code, found
}

// Returns true when a search/check tool (`rg`, `grep`, `egrep`, `fgrep`, `pgrep`, `git grep`,
// `git diff --quiet`/`--exit-code`, `diff`, `cmp`, `which`, `command -v`, `test`, `[`) exited
// with numeric code 1 ("no match" / "differs") rather than a real error or signal (130/137/141).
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
	}) {
		if strings.contains(low, bad) do return false
	}

	// Refuse tool diagnostics on any line (`sed: `, `awk: `, `head: `, `tail: `, `wc: `,
	// `grep: `, `rg: `, `git: `, `fatal: `, `usage: `) without matching search hits (`file:line:`).
	it := low
	for line in strings.split_lines_iterator(&it) {
		lt := strings.trim_space(line)
		for pref in ([]string{
			"sed: ", "awk: ", "head: ", "tail: ", "wc: ",
			"grep: ", "rg: ", "git: ", "fatal: ", "usage: ",
		}) {
			if strings.has_prefix(lt, pref) do return false
		}
	}

	// Parse numeric exit code cleanly so 130/137/141/2/126/127 NEVER match "exit code 1".
	if code, found := tc_extract_exit_code(low); found {
		return code == 1
	}

	if strings.contains(low, "no match") || strings.contains(low, "(no output)") || trimmed == "0" {
		return true
	}
	return false
}

// ---- error signature normalization (privacy-first + line-scoped families + general fallback) ----

@(private = "file")
Err_Sig_Family :: struct {
	name:          string,   // canonical suffix after `<tool>:`
	needles:       []string, // all needles must appear (case-insensitive)
	any_of:        []string, // if non-empty, at least one must appear (case-insensitive)
	override_tool: string,   // optional fixed prefix ("" = use call's tool_name)
	only_tool:     string,   // optional tool_name restriction ("" = match any tool)
	rationale:     string,   // anti-split | anti-merge
}

@(private = "package")
ERR_SIG_FAMILIES := [?]Err_Sig_Family{
	// anti-split: read-only guard wording may vary slightly across versions/extensions
	{name = "read_only_blocked", needles = {"read-only session", "mutating commands"}, rationale = "anti-split"},
	// anti-split: harness refusal of blocking sleep commands embeds the whole subsequent command/host
	{name = "blocked_sleep", needles = {"blocked:", "sleep"}, rationale = "anti-split"},
	// anti-split: different utilities & harnesses phrase ENOENT differently (`No such file` vs `File does not exist.`)
	{name = "enoent", any_of = {"enoent", "no such file or directory", "file does not exist"}, rationale = "anti-split"},
	// anti-split: wrong Python interpreter/venv fails with a different module name each time
	{name = "python_import_error", any_of = {"modulenotfounderror:", "importerror:"}, rationale = "anti-split"},
	// anti-split: timeout messages vary by elapsed duration and phrasing
	{name = "timeout", any_of = {"command timed out", "timed out after"}, rationale = "anti-split"},
	// anti-split: BSD sed -i syntax error includes varying line numbers, script text, and failing character code
	{name = "sed_invalid_command", needles = {"sed:", "invalid command code"}, rationale = "anti-split"},
	// anti-split: cwd deleted after worktree removal (pi: `Working directory no longer exists: /p`; Claude: `Working directory "/p" no longer exists`)
	{name = "cwd_missing", needles = {"working directory", "no longer exists"}, rationale = "anti-split"},
	// anti-split: exact-match edit failure wording varies across harnesses & edit versions
	{name = "text_not_found", any_of = {"could not find the exact text", "old_string not found", "exact match not found", "string to replace not found", "could not find edits["}, override_tool = "edit", rationale = "anti-split"},
	// anti-split: C/C++/ObjC compiler & linker errors vary by symbol/object filename
	{name = "compiler_linker_error", any_of = {"clang: error:", "undefined symbols for architecture", "ld: symbol(s) not found"}, rationale = "anti-split"},
	// anti-split: quota and rate-limit session endings vary in phrasing across harnesses and providers
	{name = "rate_limit", any_of = {"rate_limit", "rate limit", "quota exceeded", "usage limit", "hit your limit", "too many requests", "http 429", "status 429"}, only_tool = "session", rationale = "anti-split"},
}

// Strips ANSI CSI escape sequences while preserving newlines (run BEFORE redaction so ANSI-split
// secrets are caught cleanly by `memory_redact`).
tc_strip_ansi :: proc(s: string) -> string {
	if !strings.contains(s, "\x1b") do return s
	b := strings.builder_make(context.temp_allocator)
	i := 0
	for i < len(s) {
		if s[i] == 0x1b && i + 1 < len(s) && s[i + 1] == '[' {
			i += 2
			for i < len(s) && !(s[i] >= 0x40 && s[i] <= 0x7e) do i += 1
			if i < len(s) do i += 1
			continue
		}
		strings.write_byte(&b, s[i])
		i += 1
	}
	return strings.to_string(b)
}

@(private = "file")
tc_strip_ansi_and_xml :: proc(s: string) -> string {
	no_ansi := tc_strip_ansi(s)
	b := strings.builder_make(context.temp_allocator)
	i := 0
	for i < len(no_ansi) {
		if no_ansi[i] == '<' {
			rest := no_ansi[i:]
			if strings.has_prefix(rest, "<tool_use_error>") {
				i += len("<tool_use_error>")
				continue
			}
			if strings.has_prefix(rest, "</tool_use_error>") {
				i += len("</tool_use_error>")
				continue
			}
		}
		strings.write_byte(&b, no_ansi[i])
		i += 1
	}
	return strings.trim_space(strings.to_string(b))
}

// Replaces all occurrences of `real_home` and `home` with `~` EVERYWHERE (case-insensitive for
// macOS APFS paths, regardless of surrounding delimiters like backticks, brackets, or hyphens).
@(private = "file")
tc_scrub_home :: proc(s, home, real_home: string) -> string {
	if s == "" || (home == "" && real_home == "") do return s
	replace_ci :: proc(in_s, needle, repl: string) -> string {
		if needle == "" || len(needle) < 2 || len(in_s) < len(needle) do return in_s
		low_s := strings.to_lower(in_s, context.temp_allocator)
		low_n := strings.to_lower(needle, context.temp_allocator)
		if !strings.contains(low_s, low_n) do return in_s
		b := strings.builder_make(context.temp_allocator)
		i := 0
		for i < len(in_s) {
			if i + len(low_n) <= len(low_s) && low_s[i:i + len(low_n)] == low_n {
				strings.write_string(&b, repl)
				i += len(low_n)
			} else {
				strings.write_byte(&b, in_s[i])
				i += 1
			}
		}
		return strings.to_string(b)
	}
	h1 := strings.trim_right(real_home, "/")
	h2 := strings.trim_right(home, "/")
	out := s
	// Longest first so a symlinked real_home isn't partially matched by home.
	if len(h1) >= len(h2) {
		if h1 != "" do out = replace_ci(out, h1, "~")
		if h2 != "" && h2 != h1 do out = replace_ci(out, h2, "~")
	} else {
		if h2 != "" do out = replace_ci(out, h2, "~")
		if h1 != "" && h1 != h2 do out = replace_ci(out, h1, "~")
	}
	return out
}

// Returns true when a line only restates a child/wrapper exit status or `(no output)`.
@(private = "file")
tc_is_wrapper_exit_line :: proc(low: string) -> bool {
	t := strings.trim(low, " \t.:;-")
	if t == "" || t == "(no output)" do return true
	if strings.has_prefix(t, "command exited with code ") ||
	   strings.has_prefix(t, "command exited with status ") ||
	   strings.has_prefix(t, "exited with code ") ||
	   strings.has_prefix(t, "exited with status ") ||
	   strings.has_prefix(t, "exit code ") ||
	   strings.has_prefix(t, "exit status ") ||
	   strings.has_prefix(t, "process exited with code ") ||
	   strings.has_prefix(t, "command failed with exit code ") ||
	   strings.has_prefix(t, "command failed with status ") {
		return true
	}
	// Runner/wrapper closing lines: `Error: error running script "..." in Devbox: exit status 1`
	if (strings.contains(t, "error running script") || strings.contains(t, "error running command")) &&
	   (strings.contains(t, "exit status ") || strings.contains(t, "exit code ")) {
		return true
	}
	return false
}

// Returns true when `sig` is an external web-fetch error (`web:*`), which is measurable
// separately and excluded from local harness friction detectors.
@(private = "package")
tool_calls_is_external_web_sig :: proc(sig: string) -> bool {
	return strings.has_prefix(sig, "web:")
}

// Returns true when `sig` represents a Tier-1 Harness / MCP Breakage (NEVER demoted to a
// zero-cost probe and ALWAYS ranked in Tier 1).
@(private = "package")
tool_calls_is_harness_breakage_sig :: proc(sig: string) -> bool {
	if sig == "" || tool_calls_is_external_web_sig(sig) do return false
	low := strings.to_lower(sig, context.temp_allocator)
	if strings.has_prefix(low, "tool_use_error:") ||
	   strings.has_prefix(low, "mcp:") ||
	   strings.has_suffix(low, ":read_only_blocked") ||
	   strings.has_suffix(low, ":blocked_sleep") ||
	   strings.has_suffix(low, ":cwd_missing") {
		return true
	}
	if strings.contains(low, "no_such_tool") || strings.contains(low, "no such tool") ||
	   strings.contains(low, "unknown tool") || strings.contains(low, "tool not found") ||
	   strings.contains(low, "tool schema") || strings.contains(low, "input_schema") ||
	   strings.contains(low, "schema validation") || strings.contains(low, "tool evicted") {
		return true
	}
	if strings.contains(low, "mcp") {
		for kw in ([]string{
			"schema", "evict", "server", "transport", "not connected", "disconnected",
			"connection closed", "unavailable", "selector", "launch", "failed to start",
			"invalid params", "invalid_params", "protocol", "crash",
		}) {
			if strings.contains(low, kw) do return true
		}
	}
	return false
}

// Canonical operation family for outcome-based zero-cost probe vs. retry/rephrase classification.
@(private = "package")
tc_op_family :: proc(tool_name, op_class: string) -> string {
	raw := op_class != "" ? op_class : tool_name
	switch raw {
	case "bash:[":
		return "bash:test"
	case "read_file", "view_file", "open_file":
		return "read"
	case "write_file":
		return "write"
	case "edit_file", "multi_edit", "multiedit", "str_replace", "str_replace_editor":
		return "edit"
	case "list_dir":
		return "ls"
	case "find_files":
		return "glob"
	}
	return raw
}

// Returns true when `raw` references a loopback / local-dev host (localhost, 127.0.0.1,
// [::1], ::1, 0.0.0.0, *.localhost, *.local) so local dev-server errors are NEVER hidden as external `web:*`.
@(private = "file")
tc_text_targets_loopback :: proc(raw: string) -> bool {
	if raw == "" do return false
	low := strings.to_lower(raw, context.temp_allocator)
	if strings.contains(low, "127.0.0.1") ||
	   strings.contains(low, "[::1]") ||
	   strings.contains(low, "0.0.0.0") ||
	   strings.contains(low, "://::1") {
		return true
	}
	is_host_delim_left :: proc(b: u8) -> bool {
		return b == '/' || b == ':' || b == '@' || b == ' ' || b == '\t' || b == '\n' ||
			b == '\'' || b == '"' || b == '(' || b == '[' || b == '=' || b == ','
	}
	is_host_delim_right :: proc(b: u8) -> bool {
		return b == ':' || b == '/' || b == '?' || b == '#' || b == ' ' || b == '\t' || b == '\n' ||
			b == '\'' || b == '"' || b == ')' || b == ']' || b == ',' || b == ';'
	}
	has_bounded_host :: proc(s, needle: string, require_alnum_left: bool) -> bool {
		pos := 0
		for pos < len(s) {
			rel := strings.index(s[pos:], needle)
			if rel < 0 do return false
			idx := pos + rel
			end := idx + len(needle)
			left_ok: bool
			if require_alnum_left {
				left_ok = idx > 0 && ((s[idx - 1] >= 'a' && s[idx - 1] <= 'z') || (s[idx - 1] >= '0' && s[idx - 1] <= '9') || s[idx - 1] == '-')
			} else {
				left_ok = idx == 0 || is_host_delim_left(s[idx - 1])
			}
			right_ok := end == len(s) || is_host_delim_right(s[end])
			if left_ok && right_ok do return true
			pos = idx + 1
		}
		return false
	}
	if has_bounded_host(low, "localhost", false) ||
	   has_bounded_host(low, ".localhost", true) ||
	   has_bounded_host(low, ".local", true) ||
	   has_bounded_host(low, "::1", false) {
		return true
	}
	return false
}

@(private = "file")
tc_input_targets_loopback :: proc(inp: json.Value) -> bool {
	obj, ok := inp.(json.Object)
	if !ok do return false
	for k in ([]string{"url", "uri", "href", "endpoint", "host", "command", "cmd"}) {
		if sv, sok := obj[k].(json.String); sok {
			if tc_text_targets_loopback(string(sv)) do return true
		}
	}
	return false
}

// Classifies external web-fetch tool responses into canonical `web:*` signatures without
// requiring any SQLite schema migration. Strictly requires a web-fetch tool AND excludes
// loopback/local-dev targets so CLI/API/test errors and local dev servers NEVER become `web:*`.
@(private = "file")
tc_match_web_error :: proc(tool_name, op_class, low_text: string, is_local_target := false) -> (sig: string, ok: bool) {
	if low_text == "" || tool_name == "session" || is_local_target do return "", false

	is_web_tool := false
	switch tool_name {
	case "fetch_content", "web_fetch", "webfetch", "web_search", "websearch", "fetch", "http", "http_get", "read_url_content", "browse":
		is_web_tool = true
	}
	if !is_web_tool {
		if op_class == "bash:curl" || op_class == "bash:wget" || op_class == "bash:http" || op_class == "bash:xh" ||
		   strings.has_prefix(op_class, "fetch_content") || strings.has_prefix(op_class, "web_fetch") ||
		   strings.has_prefix(op_class, "web_search") || strings.has_prefix(op_class, "curl") {
			is_web_tool = true
		}
	}
	if !is_web_tool || tc_text_targets_loopback(low_text) do return "", false

	// 1. PDF too large / exceeds PDF size or page limit
	if strings.contains(low_text, "pdf") &&
	   (strings.contains(low_text, "too large") || strings.contains(low_text, "too big") ||
	    strings.contains(low_text, "size limit") || strings.contains(low_text, "page limit") ||
	    strings.contains(low_text, "exceeds") || strings.contains(low_text, "max size")) {
		return "web:pdf_too_large", true
	}

	// 2. JS-rendered / JavaScript-required empty page
	if strings.contains(low_text, "enable javascript") ||
	   strings.contains(low_text, "javascript required") ||
	   strings.contains(low_text, "javascript is required") ||
	   strings.contains(low_text, "requires javascript") ||
	   strings.contains(low_text, "js-rendered") ||
	   strings.contains(low_text, "js rendered") ||
	   (strings.contains(low_text, "javascript") &&
	    (strings.contains(low_text, "empty page") || strings.contains(low_text, "turn on javascript") || strings.contains(low_text, "need to enable"))) {
		return "web:js_rendered", true
	}

	// 3. HTTP 403 Forbidden / Cloudflare / access denied (external web fetch ONLY)
	if strings.contains(low_text, "cloudflare") ||
	   strings.contains(low_text, "403") ||
	   strings.contains(low_text, "access denied") ||
	   strings.contains(low_text, "forbidden") {
		return "web:http_403", true
	}

	// 4. HTTP 404 Not Found / page not found (external web fetch ONLY)
	if strings.contains(low_text, "404") ||
	   strings.contains(low_text, "page not found") ||
	   strings.contains(low_text, "not found") {
		return "web:http_404", true
	}

	return "", false
}

// Returns true when `raw` begins with an uppercase linter/compiler diagnostic code token
// (1-3 ASCII uppercase letters + 3-4 ASCII digits followed by space or colon, e.g. F401, E501, W291, TS2322, E0308).
@(private = "file")
tc_starts_with_diag_code :: proc(raw: string) -> bool {
	letters := 0
	for letters < len(raw) && letters < 4 && raw[letters] >= 'A' && raw[letters] <= 'Z' {
		letters += 1
	}
	if letters < 1 || letters > 3 do return false
	digits := 0
	p := letters
	for p < len(raw) && digits < 5 && raw[p] >= '0' && raw[p] <= '9' {
		digits += 1
		p += 1
	}
	if digits < 3 || digits > 4 do return false
	return p == len(raw) || raw[p] == ' ' || raw[p] == ':' || raw[p] == '\t'
}

// Classifies `<path>:<line>[:<col>]` / comment / em-dash lines:
// - `is_rejected = true` for source-code comment lines (`//`, `/*`, `*/`, `* `), em-dash prose (`—`),
//   and grep match lines whose payload is NOT a genuine compiler/linter/runtime diagnostic.
// - `is_compiler_diag = true` when a `<path>:<line>[:<col>]` line carries a genuine compiler/linter
//   diagnostic (`error:`, `tsc --pretty`, `go build`, `ruff`/`flake8`/`pylint`/`rustc`), so
//   `tool_calls_pick_error_line` immediately treats it as a strong diagnostic line.
@(private = "file")
tc_classify_code_or_grep_line :: proc(trimmed, low: string) -> (is_rejected, is_compiler_diag: bool) {
	if trimmed == "" do return false, false
	if strings.has_prefix(trimmed, "//") || strings.has_prefix(trimmed, "/*") || strings.has_prefix(trimmed, "*/") || strings.has_prefix(trimmed, "* ") {
		return true, false
	}
	if strings.contains(trimmed, "—") {
		return true, false
	}

	// Check `<path>:<line>:` or `<path>:<line>:<col>:` or `<path>:<line>:<col> - ...` shape.
	c1 := strings.index_byte(trimmed, ':')
	if c1 > 0 && c1 + 2 < len(trimmed) {
		head := trimmed[:c1]
		head_looks_path := !strings.contains_any(head, " \t") &&
			(strings.index_byte(head, '.') >= 0 || strings.index_byte(head, '/') >= 0) &&
			head != "http" && head != "https"
		if head_looks_path && trimmed[c1 + 1] >= '0' && trimmed[c1 + 1] <= '9' {
			p := c1 + 1
			for p < len(trimmed) && trimmed[p] >= '0' && trimmed[p] <= '9' do p += 1
			if p < len(trimmed) && trimmed[p] == ':' {
				p += 1
				// Optional :<col>: or :<col> -
				p_col := p
				has_col_colon := false
				for p_col < len(trimmed) && trimmed[p_col] >= '0' && trimmed[p_col] <= '9' do p_col += 1
				if p_col > p && p_col < len(trimmed) {
					if trimmed[p_col] == ':' {
						p = p_col + 1
						has_col_colon = true
					} else if strings.has_prefix(trimmed[p_col:], " - ") {
						p = p_col + 3
					}
				}
				rest_raw := strings.trim_left(trimmed[p:], " \t")
				rest := strings.trim_left(low[p:], " \t")
				diag := strings.has_prefix(rest, "error:") ||
					strings.has_prefix(rest, "error[") ||
					strings.has_prefix(rest, "error ts") ||
					strings.has_prefix(rest, "fatal error:") ||
					strings.has_prefix(rest, "fatal:") ||
					strings.has_prefix(rest, "warning:") ||
					strings.has_prefix(rest, "warning ts") ||
					strings.has_prefix(rest, "note:") ||
					strings.has_prefix(rest, "panic:") ||
					// Go `go build` diagnostics always carry `<path>:<line>:<col>:`; without the column these are grep hits.
					(has_col_colon && strings.has_prefix(rest, "undefined:")) ||
					(has_col_colon && strings.has_prefix(rest, "cannot ")) ||
					strings.has_prefix(rest, "syntax error") ||
					strings.has_prefix(rest, "redeclared") ||
					strings.has_prefix(rest, "not enough arguments") ||
					strings.has_prefix(rest, "too many arguments") ||
					tc_starts_with_diag_code(rest_raw)
				if !diag {
					return true, false
				}
				return false, true
			}
		}
	}
	return false, false
}

// Picks the single most diagnostic line from redacted tool error output.
// Skips wrapper exit trailers, source-code comments, em-dash prose lines, and grep match lines
// whenever any real diagnostic/summary line exists; prefers the LAST strong diagnostic line.
@(private = "package")
tool_calls_pick_error_line :: proc(red_out: string) -> string {
	if red_out == "" do return ""
	in_traceback := false
	traceback_exc := ""
	saw_wrapper_exit := false
	first_non_wrapper := ""
	non_wrapper_count := 0
	best_strong_diag := ""
	best_weak_diag := ""

	it := red_out
	for raw in strings.split_lines_iterator(&it) {
		no_ansi := tc_strip_ansi(raw)
		t := tc_strip_ansi_and_xml(no_ansi)
		if t == "" do continue
		low := strings.to_lower(t, context.temp_allocator)
		if tc_is_wrapper_exit_line(low) {
			saw_wrapper_exit = true
			continue
		}
		if strings.contains(low, "traceback (most recent call last)") {
			in_traceback = true
			continue
		}
		if in_traceback {
			indented := len(no_ansi) > 0 && (no_ansi[0] == ' ' || no_ansi[0] == '\t')
			if !indented && !strings.has_prefix(low, "file ") {
				traceback_exc = t
				in_traceback = false
			}
			continue
		}
		rejected_code, is_compiler_diag := tc_classify_code_or_grep_line(t, low)
		if rejected_code {
			continue
		}
		non_wrapper_count += 1
		if first_non_wrapper == "" do first_non_wrapper = t
		// High-priority diagnostic lines (prefer the LAST one seen so incidental earlier lines lose).
		matched_strong := is_compiler_diag
		if is_compiler_diag {
			best_strong_diag = t
		} else {
			for kw in ([]string{
				"read-only session", "blocked:", "no such tool available",
				"working directory", "could not find the exact text", "could not find edits[",
				"string to replace not found", "old_string not found", "file does not exist",
				"enoent", "no such file or directory", "permission denied",
				"modulenotfounderror:", "importerror:", "syntaxerror:",
				"invalid command code", "timed out", "no running task",
				"fatal:", "error:", "error[", ": error ", "clang: error:", "undefined symbols",
				"panic:", "fail:", "failed:", "failed to ",
			}) {
				if strings.contains(low, kw) {
					best_strong_diag = t
					matched_strong = true
					break
				}
			}
		}
		if !matched_strong {
			for kw in ([]string{
				"exception", "failed", "cannot ", "unable to", "not found", "invalid ",
			}) {
				if strings.contains(low, kw) {
					best_weak_diag = t
					break
				}
			}
		}
	}

	if traceback_exc != "" do return traceback_exc
	if best_strong_diag != "" do return best_strong_diag
	if best_weak_diag != "" do return best_weak_diag
	if saw_wrapper_exit || non_wrapper_count > 1 do return ""
	return first_non_wrapper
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

@(private = "file")
tc_is_user_host_char :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-'
}

// Strong general token-stripping normalizer: replaces home paths, standalone home username,
// `user@host`, UUIDs, paths, long/path quoted payloads, task IDs (`sh1`, `wk2`), hex hashes, and numbers.
@(private = "package")
tool_calls_normalize_err_fallback :: proc(tool_name, op_class, diag_line: string, alloc := context.temp_allocator, home := "", real_home := "", exit_code := 0) -> string {
	clean := tc_scrub_home(tc_strip_ansi_and_xml(diag_line), home, real_home)
	// Extract home account basename (when >= 4 chars) so bare OS username tokens in `ls -la` or
	// `git log` never leak into `err_sig`.
	home_user_low := ""
	h_ref := strings.trim_right(home != "" ? home : real_home, "/")
	if sl := strings.last_index_byte(h_ref, '/'); sl >= 0 && sl + 1 < len(h_ref) {
		cand := h_ref[sl + 1:]
		if len(cand) >= 4 {
			home_user_low = strings.to_lower(cand, context.temp_allocator)
		}
	}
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

		// `[REDACTED EMAIL]` -> `<host>` so emails/ssh targets normalize consistently
		if c == '[' && i + len("[REDACTED EMAIL]") <= len(clean) &&
		   strings.to_lower(clean[i:i + len("[REDACTED EMAIL]")], context.temp_allocator) == "[redacted email]" {
			write_tok(&b, "<host>", &in_ws)
			i += len("[REDACTED EMAIL]")
			continue
		}

		// UUID: 8-4-4-4-12
		if tc_is_uuid_at(clean, i) {
			write_tok(&b, "<uuid>", &in_ws)
			i += 36
			continue
		}

		// Quoted strings: replace if >20 chars, contains '/', contains '@', or is a UUID.
		if c == '"' || c == '\'' {
			q := c
			j := i + 1
			for j < len(clean) && clean[j] != q {
				if clean[j] == '\\' && j + 1 < len(clean) { j += 2; continue }
				j += 1
			}
			if j < len(clean) {
				inner := clean[i + 1:j]
				if len(inner) > 20 || strings.index_byte(inner, '/') >= 0 || strings.index_byte(inner, '\\') >= 0 || strings.index_byte(inner, '@') >= 0 || tc_is_uuid_at(inner, 0) {
					write_tok(&b, "<str>", &in_ws)
					i = j + 1
					continue
				}
			}
		}

		at_boundary := i == 0 || clean[i - 1] == ' ' || clean[i - 1] == '\t' || clean[i - 1] == '\'' ||
			clean[i - 1] == '"' || clean[i - 1] == '`' || clean[i - 1] == '(' || clean[i - 1] == '[' ||
			clean[i - 1] == '=' || clean[i - 1] == ':' || clean[i - 1] == '-' || clean[i - 1] == ',' ||
			clean[i - 1] == ';' || clean[i - 1] == '|'

		// `user@host` (including single-label SSH hostnames like `alice@buildbox`) -> `<host>`
		if at_boundary && tc_is_user_host_char(c) {
			j := i
			for j < len(clean) && tc_is_user_host_char(clean[j]) do j += 1
			if j > i && j + 1 < len(clean) && clean[j] == '@' && tc_is_user_host_char(clean[j + 1]) {
				k := j + 1
				for k < len(clean) && tc_is_user_host_char(clean[k]) do k += 1
				if k > j + 1 {
					write_tok(&b, "<host>", &in_ws)
					i = k
					continue
				}
			}
		}

		// Bare hostnames after `connection to`, `hostname`, or `host` -> `<host>` (privacy).
		if at_boundary && (c == 'c' || c == 'C' || c == 'h' || c == 'H') {
			matched_kw := ""
			is_plain_host := false
			if i + 13 <= len(clean) && strings.to_lower(clean[i:i + 13], context.temp_allocator) == "connection to" {
				matched_kw = "connection to"
			} else if i + 8 <= len(clean) && strings.to_lower(clean[i:i + 8], context.temp_allocator) == "hostname" {
				matched_kw = "hostname"
			} else if i + 4 <= len(clean) && strings.to_lower(clean[i:i + 4], context.temp_allocator) == "host" {
				matched_kw = "host"
				is_plain_host = true
			}
			if matched_kw != "" {
				p := i + len(matched_kw)
				has_colon := false
				if p < len(clean) && clean[p] == ':' {
					has_colon = true
					p += 1
				}
				if p < len(clean) && (clean[p] == ' ' || clean[p] == '\t') {
					for p < len(clean) && (clean[p] == ' ' || clean[p] == '\t') do p += 1
					q: u8 = 0
					if p < len(clean) && (clean[p] == '\'' || clean[p] == '"' || clean[p] == '`') {
						q = clean[p]
						p += 1
					}
					tok_start := p
					for p < len(clean) && (tc_is_user_host_char(clean[p]) || clean[p] == '@') do p += 1
					tok := clean[tok_start:p]
					if q != 0 && p < len(clean) && clean[p] == q do p += 1
					is_stop := false
					if is_plain_host && tok != "" {
						switch strings.to_lower(tok, context.temp_allocator) {
						case "key", "is", "was", "are", "not", "unreachable", "down", "name",
						     "closed", "refused", "failed", "timed", "does", "cannot", "unknown",
						     "error", "denied", "already", "has", "may", "must", "should",
						     "to", "for", "in", "on", "of", "with", "from", "by", "at", "or", "and", "the", "a", "an":
							is_stop = true
						}
					}
					if len(tok) > 0 && !is_stop {
						write_tok(&b, matched_kw, &in_ws)
						if has_colon do strings.write_byte(&b, ':')
						strings.write_byte(&b, ' ')
						write_tok(&b, "<host>", &in_ws)
						i = p
						continue
					}
				}
			}
		}

		// Standalone home username token (e.g. `ls -la` owner or `git log` author) -> `<user>`
		if at_boundary && home_user_low != "" && i + len(home_user_low) <= len(clean) {
			end_u := i + len(home_user_low)
			word_end := end_u == len(clean) || !((clean[end_u] >= 'a' && clean[end_u] <= 'z') || (clean[end_u] >= 'A' && clean[end_u] <= 'Z') || (clean[end_u] >= '0' && clean[end_u] <= '9') || clean[end_u] == '_')
			if word_end && strings.to_lower(clean[i:end_u], context.temp_allocator) == home_user_low {
				write_tok(&b, "<user>", &in_ws)
				i = end_u
				continue
			}
		}

		// Filesystem paths starting with `~/`, `/`, `./`, `../` (`~/` matched anywhere!).
		is_tilde_path := c == '~' && i + 1 < len(clean) && clean[i + 1] == '/'
		is_other_path := at_boundary && (c == '/' ||
			(c == '.' && i + 1 < len(clean) && clean[i + 1] == '/') ||
			(c == '.' && i + 2 < len(clean) && clean[i + 1] == '.' && clean[i + 2] == '/'))
		if is_tilde_path || is_other_path {
			j := i
			for j < len(clean) {
				ch := clean[j]
				if ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n' || ch == '\'' || ch == '"' || ch == '`' || ch == ')' || ch == ']' || ch == ',' || ch == ';' {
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

		// Numbers (including line:col pairs); preserve contiguous digits inside identifiers/codes (e.g. TS2322, F401, sha256)
		if c >= '0' && c <= '9' {
			prev_word := i > 0 && ((clean[i - 1] >= 'a' && clean[i - 1] <= 'z') || (clean[i - 1] >= 'A' && clean[i - 1] <= 'Z') || clean[i - 1] == '_')
			if prev_word {
				for i < len(clean) && clean[i] >= '0' && clean[i] <= '9' {
					strings.write_byte(&b, clean[i])
					i += 1
				}
				in_ws = false
				continue
			}
			j := i
			for j < len(clean) && ((clean[j] >= '0' && clean[j] <= '9') || clean[j] == '.') do j += 1
			write_tok(&b, "<n>", &in_ws)
			i = j
			continue
		}

		// Lowercase ASCII
		if c >= 'A' && c <= 'Z' do c += 32
		strings.write_byte(&b, c)
		in_ws = false
		i += 1
	}

	norm := strings.trim(strings.to_string(b), " \t.:;-")
	has_alnum := false
	for ci in 0 ..< len(norm) {
		ch := norm[ci]
		if (ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') {
			has_alnum = true
			break
		}
	}

	// Bare exit-code / wrapper closing / punctuation-only / `(no output)` messages keep `op_class`
	// so distinct failing targets never merge!
	is_bare_exit := norm == "" || !has_alnum ||
		norm == "(no output)" ||
		norm == "command exited with code <n>" ||
		norm == "command exited with status <n>" ||
		norm == "exited with code <n>" ||
		norm == "exited with status <n>" ||
		norm == "exit code <n>" ||
		norm == "exit status <n>" ||
		norm == "process exited with code <n>" ||
		strings.has_prefix(norm, "command failed with exit code <n>") ||
		strings.has_prefix(norm, "command exited with code <n>") ||
		((strings.contains(norm, "error running script") || strings.contains(norm, "error running command")) &&
		 (strings.contains(norm, "exit status <n>") || strings.contains(norm, "exit code <n>")))
	if is_bare_exit {
		prefix := op_class != "" ? op_class : tool_name
		if prefix == "" || prefix == "bash" {
			prefix = "bash:cmd"
		}
		code := exit_code
		if code <= 0 && clean != "" {
			if ec, found := tc_extract_exit_code(strings.to_lower(clean, context.temp_allocator)); found && ec > 0 {
				code = ec
			}
		}
		if code > 0 {
			return strings.clone(cut_utf8(fmt.tprintf("%s:exit_%d", prefix, code), TOOL_ERR_SIG_MAX_BYTES), alloc)
		}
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

	// Belt-and-suspenders redaction pass on the final signature too.
	final_sig := memory_redact(fmt.tprintf("%s:%s", tool_name, norm), context.temp_allocator)
	return strings.clone(cut_utf8(final_sig, TOOL_ERR_SIG_MAX_BYTES), alloc)
}

@(private = "file")
tc_match_family :: proc(low_text, tool_name: string) -> (sig: string, ok: bool) {
	if low_text == "" do return "", false
	for fam in ERR_SIG_FAMILIES {
		if fam.only_tool != "" && fam.only_tool != tool_name do continue
		matched := true
		for nd in fam.needles {
			if !strings.contains(low_text, nd) {
				matched = false
				break
			}
		}
		if matched && len(fam.any_of) > 0 {
			any_ok := false
			for nd in fam.any_of {
				if strings.contains(low_text, nd) {
					any_ok = true
					break
				}
			}
			matched = any_ok
		}
		if matched {
			prefix := fam.override_tool != "" ? fam.override_tool : tool_name
			return cut_utf8(fmt.tprintf("%s:%s", prefix, fam.name), TOOL_ERR_SIG_MAX_BYTES), true
		}
	}
	return "", false
}

// Normalizes tool error output into a stable `err_sig`.
// Strips ANSI escapes and scrubs home paths BEFORE redaction; matches families on the chosen error
// line first (full text only as fallback when the chosen line is generic/wrapper).
@(private = "package")
tool_calls_normalize_error :: proc(
	tool_name, op_class, raw_out: string,
	alloc := context.temp_allocator,
	home := "",
	real_home := "",
	is_local_target := false,
) -> string {
	return tc_normalize_redacted_error(tool_name, op_class, tc_redact_output(raw_out, home, real_home), alloc, home, real_home, is_local_target)
}

// A tool's output as stored or read: bounded (memory_tool_bound_output), without ANSI escapes, home
// paths as `~`, then redacted. Temp.
@(private = "file")
tc_redact_output :: proc(raw_out, home, real_home: string) -> string {
	bounded := memory_tool_bound_output(raw_out)
	no_ansi := bounded != "" ? tc_strip_ansi(bounded) : ""
	scrubbed := no_ansi != "" ? tc_scrub_home(no_ansi, home, real_home) : ""
	return scrubbed != "" ? memory_redact(scrubbed, context.temp_allocator) : ""
}

// The part of an output a neighbour's result is cut from: twice the kept head and tail, so a secret
// shorter than the kept half that starts inside it ends inside it and is redacted whole (an unclosed
// PEM header redacts to the end). Slices of out_text; tail "" when it is kept whole.
@(private = "file")
tc_result_window :: proc(out_text: string) -> (head, tail: string) {
	W :: 2 * CALL_TEXT_RESULT_HALF_BYTES
	if len(out_text) <= 2 * W do return out_text, ""
	ts := len(out_text) - W
	for ts < len(out_text) && (out_text[ts] & 0xC0) == 0x80 do ts += 1
	return cut_utf8(out_text, W), out_text[ts:]
}

// call_text.result: the first and last CALL_TEXT_RESULT_HALF_BYTES of a redacted output, after
// call_text's own pass (tc_redact_call_text) over all of it, so no secret is cut in half first.
@(private = "file")
tc_result_head_tail :: proc(mem_red_out: string, alloc: runtime.Allocator) -> string {
	red_out := tc_redact_call_text(mem_red_out)
	if len(red_out) <= 2 * CALL_TEXT_RESULT_HALF_BYTES do return strings.clone(red_out, alloc)
	ts := len(red_out) - CALL_TEXT_RESULT_HALF_BYTES
	for ts < len(red_out) && (red_out[ts] & 0xC0) == 0x80 do ts += 1
	return strings.concatenate({cut_utf8(red_out, CALL_TEXT_RESULT_HALF_BYTES), "\n…\n", red_out[ts:]}, alloc)
}

// call_text.args: a shell call's command; an edit or write's paths, never the text it writes; any
// other tool's arguments (memory_tool_format_generic_args). TOOL_SECRET_REDACTED_OP, with no
// result either, for a call that touches a secret path (tc_path_is_secret_wide) and a shell command
// the memory index treats as printing or setting secrets (memory_shell_cmd_is_secret_denied), both
// checked on the whole command. A command that only sets variables (`export A=1`, `env A=1 cmd`,
// `A=1 cmd`) is kept, with each value redacted unless its name is never a secret (tc_ct_assignments).
@(private = "file")
tc_call_args_text :: proc(canon_name, op_class, red_shell_cmd: string, inp: json.Value, home, real_home: string, alloc: runtime.Allocator) -> string {
	if op_class == TOOL_SECRET_REDACTED_OP do return TOOL_SECRET_REDACTED_OP
	red, cmd := "", ""
	if tc_is_shell_tool(canon_name) {
		cmd = memory_tool_extract_shell_cmd(inp)
		if memory_shell_cmd_is_secret_denied(cmd, assign_ok = true) || memory_shell_cmd_has_secret_path(cmd, home, real_home, tc_path_is_secret_wide) ||
		   ((strings.contains(cmd, "export") || strings.contains(cmd, "env")) && tc_ct_assignment_ambiguous(cmd)) {
			return TOOL_SECRET_REDACTED_OP
		}
		red = tc_ct_assignments(red_shell_cmd)
	} else if memory_tool_is_edit_write(canon_name) {
		paths := memory_tool_extract_edit_paths(inp)
		for p in paths do if tc_path_is_secret_wide(p, home, real_home) do return TOOL_SECRET_REDACTED_OP
		red = memory_redact(strings.join(paths[:], ", ", context.temp_allocator), context.temp_allocator)
	} else {
		if memory_tool_json_has_secret_path(inp, home, real_home, tc_path_is_secret_wide) do return TOOL_SECRET_REDACTED_OP
		red = memory_tool_format_generic_args(inp, CALL_TEXT_ARGS_MAX_BYTES, precut = true) // redacted
	}
	red = strings.trim_space(cut_utf8(red, 4 * CALL_TEXT_ARGS_MAX_BYTES)) // the home folder shortens it, by less than that
	if red == "" do return ""
	return strings.clone(cut_utf8(tc_redact_call_text(tc_scrub_home(red, home, real_home)), CALL_TEXT_ARGS_MAX_BYTES), alloc)
}

// An `export` or `env` the assignment pass (tc_ct_assignments, on raw words, not inside $(...) or
// backticks) may read differently from the denylist (on unquoted tokens, inside them too), judged
// on the raw command before anything is redacted or cut: one nested in a substitution, or with a
// NAME=... token not written plainly at the start of a word (`export 'A=x'`, `export "A"=x`,
// `env $'A=x' cmd`). Such a call is kept whole <secret_redacted>.
@(private = "file")
tc_ct_assignment_ambiguous :: proc(cmd: string) -> bool {
	all := make([dynamic]string, 0, 8, context.temp_allocator)
	memory_shell_extract_segments(cmd, &all)
	top := make(map[string]int, 8, context.temp_allocator) // depth 4: no recursion into substitutions
	{
		t := make([dynamic]string, 0, 8, context.temp_allocator)
		memory_shell_extract_segments(cmd, &t, 4)
		for seg in t do top[seg] += 1
	}
	for seg in all {
		toks := memory_shell_tokenize(seg)
		fi := memory_shell_cmd_start_idx(toks[:])
		if fi >= len(toks) do continue
		base := strings.to_lower(toks[fi][strings.last_index_byte(toks[fi], '/') + 1:], context.temp_allocator)
		if base != "export" && base != "env" do continue
		if top[seg] <= 0 do return true // nested in a substitution
		top[seg] -= 1
		for tok in toks[fi + 1:] {
			eq := strings.index_byte(tok, '=')
			if eq <= 0 do continue
			plain := false
			for from := 0; !plain; {
				k := strings.index(seg[from:], tok[:eq + 1])
				if k < 0 do break
				k += from
				plain = k == 0 || seg[k - 1] == ' ' || seg[k - 1] == '\t'
				from = k + 1
			}
			if !plain do return true
		}
	}
	return false
}

// A result is kept only for a call whose output the memory index would show (tc_call_args_text).
@(private = "file")
tc_may_keep_result :: proc(r: Tool_Call_Row) -> bool {
	return r.args != TOOL_SECRET_REDACTED_OP
}

// memory_tool_path_is_secret (which op_class uses, so it stays as it is) and, for call_text, the
// wider memory_basename_is_secret_for_summary on a token that looks like a path, and cloud and tool
// credential stores. Lexical: a symlink to a secret file, or `cd` into a secret folder and then a
// relative path, is not caught.
@(private = "package")
tc_path_is_secret_wide :: proc(raw_tok, home, real_home: string) -> bool {
	if memory_tool_path_is_secret(raw_tok, home, real_home) do return true
	tok := strings.trim(raw_tok, " \t\r\n\"'`()[],;:.")
	if eq := strings.index_byte(tok, '='); eq >= 0 do tok = tok[eq + 1:]
	tok = strings.trim_right(tok, "/") // a folder: its own name (memory_basename_is_secret_for_summary takes "" as secret)
	if tok == "" || tok[0] == '-' || (strings.index_byte(tok, '/') < 0 && strings.index_byte(tok, '.') < 0) do return false
	if b := tok[strings.last_index_byte(tok, '/') + 1:]; b == "" || b == "." || b == ".." do return false
	if memory_basename_is_secret_for_summary(tok, home, real_home) do return true
	low := strings.to_lower(tok, context.temp_allocator)
	if strings.contains(low, ".config/gcloud/") || strings.has_suffix(low, ".config/gcloud") || strings.contains(low, ".terraform.d/credentials") do return true
	if strings.contains(low, "/.azure/") || strings.has_prefix(low, ".azure/") || strings.has_suffix(low, "/.azure") || low == ".azure" do return true
	base := low[strings.last_index_byte(low, '/') + 1:]
	switch base {
	case ".vault-token", ".my.cnf", "rclone.conf", "credentials.toml", ".boto", ".s3cfg":
		return true
	}
	for ext in ([?]string{".tfstate", ".tfstate.backup", ".tfvars", ".tfvars.json"}) do if strings.has_suffix(base, ext) do return true
	return false
}

// ---- call_text's own redaction ----
// memory_redact feeds arg_hash, under TOOL_CALLS_NORMALIZER_VER, so it stays as it is; call_text,
// which keeps whole commands and outputs, adds this lexical pass on top of it. It errs towards
// redacting:
//   - NAME=value, "NAME": value and NAME: value where NAME holds key, token, secret, pass(word),
//     pwd, auth, cred, cookie, session or signature (any case, any affix; not author or passed) or
//     is sig: the value, quoted or not, whatever its length;
//   - Cookie, Set-Cookie, (Proxy-)Authorization and X-...-Key/Token/Secret/Auth headers, to the end
//     of the line or quote;
//   - the value after --...password/token/secret/key/credential(s)/auth and --from-literal, -p
//     (registry logins, sshpass; mysql's -pX), -a (redis-cli), -k/-K/-pass* (openssl), -N/-P
//     (ssh-keygen), -P (zip), curl's -u user:pass and `aws configure set NAME value`;
//   - URL userinfo, and the path of a webhook URL (a hooks.* host, a /hooks/ or /webhook path);
//   - known token prefixes (ghp_, xoxb-, AKIA, ya29., ...) whatever the length;
//   - a run of 24+ base64 characters with upper and lower case and digits whose letters and digits
//     change class at least TC_CT_RUN_MIN_CHANGES of the time (random text does; words, paths and
//     identifiers rarely do), and plain hex over 40 characters (git SHAs, up to 40, stay);
//   - an END ... KEY line whose BEGIN line was cut off, with the base64 lines before it.
@(private = "file")
TC_CT_REDACTED :: "[REDACTED]"
@(private = "file")
TC_CT_RUN_MIN_CHANGES :: 0.45

@(private = "file")
tc_redact_call_text :: proc(s: string) -> string {
	if s == "" || s == TOOL_SECRET_REDACTED_OP do return s
	out := tc_ct_orphan_key_bodies(s)
	out = tc_ct_named_values(out)
	out = tc_ct_flag_values(out)
	out = tc_ct_urls(out)
	return tc_ct_runs(out)
}

@(private = "file")
tc_ct_has_fold :: proc(s, lower_sub: string) -> bool {
	n := len(lower_sub)
	outer: for i := 0; i + n <= len(s); i += 1 {
		for j in 0 ..< n {
			c := s[i + j]
			if c >= 'A' && c <= 'Z' do c += 'a' - 'A'
			if c != lower_sub[j] do continue outer
		}
		return true
	}
	return false
}

@(private = "file")
tc_ct_secret_name :: proc(name: string) -> bool {
	if strings.equal_fold(name, "sig") do return true
	if name == "PWD" || name == "OLDPWD" do return false // the shell's folder, not a password
	for w in ([?]string{"key", "token", "secret", "pwd", "cred", "cookie", "session", "signature"}) {
		if tc_ct_has_fold(name, w) do return true
	}
	if tc_ct_has_fold(name, "auth") && !(tc_ct_has_fold(name, "author") && !tc_ct_has_fold(name, "authoriz")) do return true
	if tc_ct_has_fold(name, "pass") {
		for not in ([?]string{"passed", "passing", "bypass", "compass", "passthr"}) do if tc_ct_has_fold(name, not) do return false
		return true
	}
	return false
}

@(private = "file")
tc_ct_secret_header :: proc(name: string) -> bool {
	for h in ([?]string{"cookie", "set-cookie", "authorization", "proxy-authorization"}) do if strings.equal_fold(name, h) do return true
	return len(name) > 2 && (name[0] == 'x' || name[0] == 'X') && name[1] == '-' && tc_ct_secret_name(name)
}

// A --flag whose next argument is a secret.
@(private = "file")
tc_ct_secret_flag :: proc(name: string) -> bool {
	low := strings.to_lower(name, context.temp_allocator)
	if strings.has_prefix(low, "no-") do return false
	if low == "from-literal" do return true
	for suf in ([?]string{"password", "passwd", "passphrase", "pass", "token", "secret", "key", "apikey", "credential", "credentials", "auth"}) {
		if strings.has_suffix(low, suf) do return true
	}
	return false
}

@(private = "file")
tc_ct_name_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.'
}

@(private = "file")
tc_ct_value_end :: proc(c: u8) -> bool {
	switch c {
	case ' ', '\t', '\n', '\r', '&', ';', ',', ')', '}', ']', '"', '\'', '<', '>', '|', '`':
		return true
	}
	return false
}

// NAME=value, "NAME": value, NAME: value and secret headers.
@(private = "file")
tc_ct_named_values :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	last, i := 0, 0
	for i < len(s) {
		c := s[i]
		if c != '=' && c != ':' {
			i += 1
			continue
		}
		if c == '=' && i + 1 < len(s) && s[i + 1] == '=' {
			i += 2 // ==
			continue
		}
		if c == '=' && i > 0 && strings.index_byte("=!<>", s[i - 1]) >= 0 {
			i += 1
			continue
		}
		ne, quoted := i, false
		if c == ':' && i > 0 && (s[i - 1] == '"' || s[i - 1] == '\'') {
			ne, quoted = i - 1, true
		}
		ns := ne
		for ns > 0 && tc_ct_name_byte(s[ns - 1]) do ns -= 1
		name := s[ns:ne]
		vs := i + 1
		// An unquoted NAME: needs a space after it, as a header or YAML key does (not a URL, a time, host:port).
		if name == "" || (c == ':' && !quoted && (vs >= len(s) || (s[vs] != ' ' && s[vs] != '\t'))) {
			i += 1
			continue
		}
		header := c == ':' && !quoted && tc_ct_secret_header(name)
		if !header && !tc_ct_secret_name(name) && !strings.equal_fold(name, "--from-literal") {
			i += 1
			continue
		}
		for vs < len(s) && (s[vs] == ' ' || s[vs] == '\t') do vs += 1
		ve := vs
		if header {
			for ve < len(s) && s[ve] != '\n' && s[ve] != '\r' && s[ve] != '"' && s[ve] != '\'' do ve += 1
		} else if vs < len(s) && (s[vs] == '"' || s[vs] == '\'') {
			q := s[vs]
			vs += 1
			ve = vs
			for ve < len(s) && s[ve] != q && s[ve] != '\n' do ve += 1
		} else if vs < len(s) && (s[vs] == '{' || s[vs] == '[') {
			i = vs // an object or list: its own keys are looked at
			continue
		} else {
			for ve < len(s) && !tc_ct_value_end(s[ve]) do ve += 1
		}
		if ve > vs {
			strings.write_string(&b, s[last:vs])
			strings.write_string(&b, TC_CT_REDACTED)
			last = ve
		}
		i = max(ve, i + 1)
	}
	if last == 0 do return s
	strings.write_string(&b, s[last:])
	return strings.to_string(b)
}

// Values given as a flag's next argument (or glued to a short flag), by the command they go to.
@(private = "file")
tc_ct_flag_values :: proc(s: string) -> string {
	Span :: struct {
		a, e:      int,
		seg_start: bool,
	}
	spans := make([dynamic]Span, 0, 16, context.temp_allocator)
	new_seg := true
	for i := 0; i < len(s); {
		for i < len(s) && (s[i] == ' ' || s[i] == '\t' || s[i] == '\n' || s[i] == '\r') {
			if s[i] == '\n' do new_seg = true
			i += 1
		}
		if i >= len(s) do break
		a := i
		for i < len(s) && s[i] != ' ' && s[i] != '\t' && s[i] != '\n' && s[i] != '\r' {
			if s[i] == '"' || s[i] == '\'' {
				q := s[i]
				i += 1
				for i < len(s) && s[i] != q do i += 1
			}
			i += 1
		}
		i = min(i, len(s))
		tok := s[a:i]
		if tok == ";" || tok == "|" || tok == "||" || tok == "&&" || tok == "&" {
			new_seg = true
			continue
		}
		append(&spans, Span{a, i, new_seg})
		new_seg = strings.has_suffix(tok, ";") || strings.has_suffix(tok, "|")
	}
	cuts := make([dynamic][2]int, 0, 4, context.temp_allocator)
	cmd := ""
	saw_login := false
	for sp, k in spans {
		tok := s[sp.a:sp.e]
		if sp.seg_start {
			cmd, saw_login = "", false
		}
		if cmd == "" {
			if eq := strings.index_byte(tok, '='); eq > 0 && tok[0] != '-' do continue // VAR=value before the command
			sl := strings.last_index_byte(tok, '/')
			cmd = sl >= 0 ? tok[sl + 1:] : tok
			continue
		}
		has_next := k + 1 < len(spans) && !spans[k + 1].seg_start
		next_is_value := has_next && s[spans[k + 1].a] != '-'
		cut_next, glued := false, 0 // glued: a value glued to the flag starts this far into it
		if tok == "login" do saw_login = true
		if strings.has_prefix(tok, "--") && strings.index_byte(tok, '=') < 0 && tc_ct_secret_flag(tok[2:]) do cut_next = true
		switch cmd {
		case "docker", "podman", "nerdctl", "buildah", "skopeo", "helm", "oras", "crane", "regctl", "finch", "sshpass":
			if saw_login || cmd == "sshpass" {
				if tok == "-p" do cut_next = true
				else if len(tok) > 2 && tok[:2] == "-p" do glued = 2
			}
		case "mysql", "mysqldump", "mysqladmin", "mariadb", "mariadb-dump", "mysqlimport", "mysqlsh":
			if len(tok) > 2 && tok[:2] == "-p" do glued = 2 // -p alone prompts; `-p name` names the database
		case "redis-cli":
			if tok == "-a" do cut_next = true
		case "openssl":
			if tok == "-k" || tok == "-K" || strings.has_prefix(tok, "-pass") do cut_next = true
		case "ssh-keygen":
			if tok == "-N" || tok == "-P" do cut_next = true
		case "zip", "unzip", "7z", "7za":
			if tok == "-P" do cut_next = true
			else if len(tok) > 2 && tok[:2] == "-p" && cmd != "zip" && cmd != "unzip" do glued = 2
		case "curl":
			if (tok == "-u" || tok == "--user") && has_next {
				nt := s[spans[k + 1].a:spans[k + 1].e]
				if c := strings.index_byte(nt, ':'); c >= 0 && spans[k + 1].a + c + 1 < spans[k + 1].e {
					append(&cuts, [2]int{spans[k + 1].a + c + 1, spans[k + 1].e})
				}
			}
		case "aws":
			if tok == "set" && k > 0 && s[spans[k - 1].a:spans[k - 1].e] == "configure" && k + 2 < len(spans) &&
			   !spans[k + 2].seg_start && tc_ct_secret_name(s[spans[k + 1].a:spans[k + 1].e]) {
				append(&cuts, [2]int{spans[k + 2].a, spans[k + 2].e})
			}
		}
		if glued > 0 do append(&cuts, [2]int{sp.a + glued, sp.e})
		if cut_next && next_is_value do append(&cuts, [2]int{spans[k + 1].a, spans[k + 1].e})
	}
	if len(cuts) == 0 do return s
	b := strings.builder_make(context.temp_allocator)
	last := 0
	for c in cuts {
		if c[0] < last do continue
		strings.write_string(&b, s[last:c[0]])
		strings.write_string(&b, TC_CT_REDACTED)
		last = c[1]
	}
	strings.write_string(&b, s[last:])
	return strings.to_string(b)
}

// Variables whose value is never a secret: a shell assignment to any other name has its value
// redacted (tc_ct_assignments), so an innocently named variable holding a secret is still caught.
@(private = "file")
tc_ct_env_allowed :: proc(name: string) -> bool {
	switch name {
	case "PATH", "HOME", "PWD", "TMPDIR", "SHELL", "TERM", "LANG", "EDITOR", "CC", "CXX", "CFLAGS", "LDFLAGS",
	     "NODE_ENV", "RUST_LOG", "RUST_BACKTRACE", "DEBUG", "CI", "PORT",
	     // generic names seen often on a measured day, each a flag, path, zone, editor or separator
	     // (no project-specific names: a release binary holds no Deckhand test or development knob)
	     "TZ", "PYTHONDONTWRITEBYTECODE", "PYTHONPYCACHEPREFIX", "GIT_EDITOR", "IFS":
		return true
	}
	return strings.has_prefix(name, "LC_")
}

// Where a shell word ends: at unquoted blank or ; | & < > ( ), past quotes, \ escapes, `...`,
// $(...) and ${...}.
@(private = "file")
tc_ct_word_end :: proc(s: string, i: int) -> int {
	i := i
	for i < len(s) {
		switch s[i] {
		case ' ', '\t', '\n', '\r', ';', '|', '&', '<', '>', '(', ')':
			return i
		case '\\':
			i += 2
		case '\'', '`':
			q := s[i]
			i += 1
			for i < len(s) && s[i] != q do i += 1
			i += 1
		case '"':
			i += 1
			for i < len(s) && s[i] != '"' {
				if s[i] == '\\' do i += 1
				i += 1
			}
			i += 1
		case '$':
			if i + 1 < len(s) && (s[i + 1] == '(' || s[i + 1] == '{') {
				open, close := s[i + 1], s[i + 1] == '(' ? u8(')') : u8('}')
				nest := 1
				i += 2
				for i < len(s) && nest > 0 {
					if s[i] == open do nest += 1
					else if s[i] == close do nest -= 1
					else if s[i] == '\\' do i += 1
					i += 1
				}
			} else {
				i += 1
			}
		case:
			i += 1
		}
	}
	return min(i, len(s))
}

// The values of a shell command's variable assignments: NAME=value at the start of a segment, after
// `export`, and after `env` and its flags, each redacted unless tc_ct_env_allowed(NAME). Heredoc
// bodies are skipped (code, not commands).
@(private = "file")
tc_ct_assignments :: proc(s: string) -> string {
	State :: enum {Lead, Export, Env, Rest}
	st := State.Lead
	skip_next := false
	heredoc := "" // the delimiter of a heredoc whose body starts at the next line
	b := strings.builder_make(context.temp_allocator)
	last, i := 0, 0
	for i < len(s) {
		c := s[i]
		switch c {
		case ' ', '\t', '\r':
			i += 1
			continue
		case '\n':
			i += 1
			st = .Lead
			if heredoc != "" {
				for i < len(s) {
					le := i
					for le < len(s) && s[le] != '\n' do le += 1
					line := strings.trim_space(s[i:le])
					i = min(le + 1, len(s))
					if line == heredoc do break
				}
				heredoc = ""
			}
			continue
		case ';', '|', '(', ')':
			i += 1
			st = .Lead
			continue
		case '&':
			i += 1
			if i < 2 || (s[i - 2] != '>' && s[i - 2] != '<') do st = .Lead // not 2>&1
			continue
		case '<', '>':
			if c == '<' && strings.has_prefix(s[i:], "<<") && !strings.has_prefix(s[i:], "<<<") {
				j := i + 2
				if j < len(s) && s[j] == '-' do j += 1
				for j < len(s) && (s[j] == ' ' || s[j] == '\t') do j += 1
				e := tc_ct_word_end(s, j)
				heredoc = strings.trim(s[j:e], "'\"\\")
				i = max(e, i + 2)
				continue
			}
			i += 1
			continue
		}
		a := i
		i = max(tc_ct_word_end(s, i), i + 1)
		word := s[a:i]
		if st == .Rest do continue
		if skip_next {
			skip_next = false
			continue
		}
		if eq := strings.index_byte(word, '='); eq > 0 && memory_shell_is_name(word[:eq]) {
			if eq + 1 < len(word) && !tc_ct_env_allowed(word[:eq]) {
				strings.write_string(&b, s[last:a + eq + 1])
				strings.write_string(&b, TC_CT_REDACTED)
				last = i
			}
			continue
		}
		if strings.has_prefix(word, "-") {
			if st == .Env && (word == "-u" || word == "-C" || word == "--unset" || word == "--chdir") do skip_next = true
			if st != .Lead do continue
		}
		if st == .Export do continue // a name being exported
		switch word[strings.last_index_byte(word, '/') + 1:] {
		case "export":
			st = .Export
		case "env":
			st = .Env
		case "sudo", "doas", "{", "!", "if", "then", "elif", "else", "while", "until", "do":
			st = .Lead
		case:
			if !strings.has_prefix(word, "-") do st = .Rest
		}
	}
	if last == 0 do return s
	strings.write_string(&b, s[last:])
	return strings.to_string(b)
}

// URL userinfo and webhook URLs' paths.
@(private = "file")
tc_ct_urls :: proc(s: string) -> string {
	b := strings.builder_make(context.temp_allocator)
	last, from := 0, 0
	for {
		k := strings.index(s[from:], "://")
		if k < 0 do break
		p := from + k + 3
		e := p
		for e < len(s) && !tc_ct_value_end(s[e]) do e += 1
		ae := p
		for ae < e && s[ae] != '/' && s[ae] != '?' && s[ae] != '#' do ae += 1
		hs := p
		if at := strings.last_index_byte(s[p:ae], '@'); at > 0 {
			strings.write_string(&b, s[last:p])
			strings.write_string(&b, TC_CT_REDACTED)
			last = p + at
			hs = p + at + 1
		}
		if ae + 1 < e && (tc_ct_has_fold(s[hs:ae], "hooks.") || tc_ct_has_fold(s[ae:e], "/hooks/") || tc_ct_has_fold(s[ae:e], "/webhook")) {
			strings.write_string(&b, s[last:ae + 1])
			strings.write_string(&b, TC_CT_REDACTED)
			last = e
		}
		from = max(e, p)
	}
	if last == 0 do return s
	strings.write_string(&b, s[last:])
	return strings.to_string(b)
}

@(private = "file")
tc_ct_run_byte :: proc(c: u8) -> bool {
	return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '+' || c == '/' || c == '=' || c == '_' || c == '-'
}

// Known token prefixes, and runs that look random (TC_CT_RUN_MIN_CHANGES) or are long hex.
@(private = "file")
tc_ct_runs :: proc(s: string) -> string {
	PREFIXES :: [?]string{"ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-", "xapp-", "sk_live_", "sk_test_", "rk_live_", "rk_test_", "whsec_", "AIza"}
	b := strings.builder_make(context.temp_allocator)
	last, i := 0, 0
	for i < len(s) {
		if !tc_ct_run_byte(s[i]) {
			i += 1
			continue
		}
		a := i
		for i < len(s) && tc_ct_run_byte(s[i]) do i += 1
		if strings.has_prefix(s[a:], "ya29.") {
			for i < len(s) && (tc_ct_run_byte(s[i]) || s[i] == '.') do i += 1
		}
		run := s[a:i]
		cut := -1 // where the redacted part starts
		for pre in PREFIXES {
			if strings.has_prefix(run, pre) && len(run) > len(pre) {
				cut = a + len(pre)
				break
			}
		}
		if cut < 0 && strings.has_prefix(run, "ya29.") && len(run) > 5 do cut = a + 5
		if cut < 0 && (strings.has_prefix(run, "AKIA") || strings.has_prefix(run, "ASIA")) && len(run) >= 16 do cut = a + 4
		if cut < 0 && tc_ct_random_run(run) do cut = a
		if cut >= 0 {
			strings.write_string(&b, s[last:cut])
			strings.write_string(&b, TC_CT_REDACTED)
			last = i
		}
	}
	if last == 0 do return s
	strings.write_string(&b, s[last:])
	return strings.to_string(b)
}

@(private = "file")
tc_ct_random_run :: proc(run: string) -> bool {
	if len(run) < 24 do return false
	up, lo, di, hex_lo, hex_up := false, false, false, true, true
	changes, pairs := 0, 0
	prev: u8 = 0
	for i in 0 ..< len(run) {
		c := run[i]
		cls: u8 = 0
		switch {
		case c >= 'A' && c <= 'Z': cls, up = 1, true
		case c >= 'a' && c <= 'z': cls, lo = 2, true
		case c >= '0' && c <= '9': cls, di = 3, true
		}
		if !(cls == 3 || (c >= 'a' && c <= 'f')) do hex_lo = false
		if !(cls == 3 || (c >= 'A' && c <= 'F')) do hex_up = false
		if cls != 0 && prev != 0 {
			pairs += 1
			if cls != prev do changes += 1
		}
		prev = cls
	}
	if hex_lo || hex_up do return len(run) > 40 && di && (up || lo)
	return up && lo && di && pairs > 0 && f64(changes) >= TC_CT_RUN_MIN_CHANGES * f64(pairs)
}

// An END ... KEY----- line whose BEGIN line is not in the text (memory_redact took any whole key):
// from it back over the base64 lines before it, a part of the key's body.
@(private = "file")
tc_ct_orphan_key_bodies :: proc(s: string) -> string {
	out := s
	from := 0
	for {
		k := strings.index(out[from:], "-----END ")
		if k < 0 do return out
		k += from
		e := k + 9
		for e < len(out) && out[e] != '\n' do e += 1
		if !strings.contains(out[k:e], "KEY") {
			from = e
			continue
		}
		start := k
		for start > 0 {
			ls := start - 1
			for ls > 0 && out[ls - 1] != '\n' do ls -= 1
			line := strings.trim_right(out[ls:start - 1], "\r")
			body := line != ""
			for i in 0 ..< len(line) {
				if !tc_ct_run_byte(line[i]) || line[i] == '_' || line[i] == '-' {
					body = false
					break
				}
			}
			if !body do break
			start = ls
		}
		out = strings.concatenate({out[:start], "[REDACTED PRIVATE KEY]", out[e:]}, context.temp_allocator)
		from = start + len("[REDACTED PRIVATE KEY]")
	}
}

@(private = "file")
tc_normalize_redacted_error :: proc(tool_name, op_class, red_out: string, alloc: runtime.Allocator, home, real_home: string, is_local_target: bool) -> string {
	diag := tool_calls_pick_error_line(red_out)
	low_diag := strings.to_lower(diag, context.temp_allocator)
	low_full := red_out != "" ? strings.to_lower(cut_utf8(red_out, 2048), context.temp_allocator) : ""

	// Encode external web-fetch errors inside `err_sig` (`web:*`) before local families so
	// website 403/404/JS-render/PDF-too-large responses stay cleanly measurable and excluded
	// from local harness friction (never for non-web tools or loopback targets).
	if web_sig, is_web := tc_match_web_error(tool_name, op_class, low_diag != "" ? low_diag : low_full, is_local_target); is_web {
		return strings.clone(web_sig, alloc)
	}
	if low_diag != "" && low_full != "" {
		if web_sig, is_web := tc_match_web_error(tool_name, op_class, low_full, is_local_target); is_web {
			return strings.clone(web_sig, alloc)
		}
	}

	if fam_sig, matched := tc_match_family(low_diag, tool_name); matched {
		return strings.clone(fam_sig, alloc)
	}
	// Only fall back to scanning full output for families when the chosen line itself is generic/empty.
	if diag == "" || tc_is_wrapper_exit_line(low_diag) {
		if fam_sig, matched := tc_match_family(low_full, tool_name); matched {
			return strings.clone(fam_sig, alloc)
		}
	}

	exit_code := 0
	if low_full != "" {
		if ec, found := tc_extract_exit_code(low_full); found && ec > 0 {
			exit_code = ec
		}
	}

	return tool_calls_normalize_err_fallback(tool_name, op_class, diag, alloc, home, real_home, exit_code)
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
	canon_name, _ := tool_calls_canonical_name(raw_tool_name, tr.alloc)

	red_shell_cmd := ""
	op_class, arg_hash, is_polling, is_search_cmd := tool_calls_classify_op(
		canon_name, inp, tr.home, tr.real_home, tr.alloc, &red_shell_cmd,
	)

	is_bg := canon_name == "bash_bg"
	if !is_bg {
		if obj, ok := inp.(json.Object); ok {
			if bg, bok := obj["run_in_background"].(json.Boolean); bok && bool(bg) {
				is_bg = true
			}
		}
	}

	if len(tr.pending) >= STATS_CALL_MAP_CAP {
		clear(&tr.pending)
	}
	tr.pending[strings.clone(call_id, tr.alloc)] = Pending_Call_Meta{
		call_ts_ms      = call_ts_ms,
		batch_id        = tr.cur_batch_id,
		args            = tc_call_args_text(canon_name, op_class, red_shell_cmd, inp, tr.home, tr.real_home, tr.alloc),
		turn_batch_n    = max(turn_batch_n, 1),
		turn_idx        = turn_idx,
		user_turn_idx   = tr.cur_user_turn_idx,
		model           = model != "" ? strings.clone(model, tr.alloc) : "",
		tool_name       = canon_name,
		op_class        = op_class,
		arg_hash        = arg_hash,
		is_polling      = is_polling,
		is_search_cmd   = is_search_cmd,
		is_bg_launch    = is_bg,
		is_local_target = tc_input_targets_loopback(inp),
		call_id_hash    = tool_calls_hash64(call_id),
		is_bridge_id    = len(call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN,
	}
}

// Records a tool result in `tr` and returns `(is_actionable_error, is_benign_miss)` so the caller's
// `stats_record_tool_result` can exclude benign search misses from `session_stats.max_err_streak`.
// When `explicit_dur_ms >= 0` (e.g. pi `toolResult.durationMs`), uses that direct measurement;
// otherwise computes `result_ts_ms - call_ts_ms` (reliable only for single-tool non-background turns).
@(private = "package")
tool_tracker_record_result :: proc(
	tr: ^Tool_Call_Tracker,
	call_id, fallback_tool_name: string,
	raw_is_err: bool,
	out_text: string,
	result_ts_ms: i64,
	turn_idx: int,
	fallback_model: string,
	explicit_dur_ms: i64 = -1,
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
		canon_name, _ := tool_calls_canonical_name(fallback_tool_name, tr.alloc)
		meta = Pending_Call_Meta{
			turn_idx      = turn_idx,
			user_turn_idx = tr.cur_user_turn_idx,
			model         = fallback_model != "" ? strings.clone(fallback_model, tr.alloc) : "",
			tool_name     = canon_name,
			op_class      = canon_name,
			is_bg_launch  = canon_name == "bash_bg",
			call_id_hash  = tool_calls_hash64(call_id),
			is_bridge_id  = len(call_id) >= TOOL_CALL_BRIDGE_ID_MIN_LEN,
		}
	}

	err_raw := raw_is_err || review_output_looks_error(out_text)
	if err_raw && tool_calls_is_benign_search_miss(meta.is_search_cmd, out_text) {
		is_benign_miss = true
		is_actionable_err = false
	} else {
		is_actionable_err = err_raw
	}

	err_sig, result := "", ""
	this := Tool_Call_Row{tool_name = meta.tool_name, args = meta.args}
	if is_actionable_err {
		red_out := tc_redact_output(out_text, tr.home, tr.real_home)
		err_sig = tc_normalize_redacted_error(meta.tool_name, meta.op_class, red_out, tr.alloc, tr.home, tr.real_home, meta.is_local_target)
		if tc_may_keep_result(this) do result = tc_result_head_tail(red_out, tr.alloc)
	} else if tr.text_after > 0 && tc_may_keep_result(this) {
		head, tail := tc_result_window(out_text)
		result = tc_result_head_tail(tc_redact_output(tail == "" ? head : strings.concatenate({head, "\n", tail}, context.temp_allocator), tr.home, tr.real_home), tr.alloc)
	}

	// Consecutive identical-arg failing run (`retry_pos`). Resets on any non-error call in between.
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

	// Duration: prefer direct tool measurement (`explicit_dur_ms`), else outer-timestamp delta.
	// Background launches (`bash_bg`, `run_in_background`) never get `dur_reliable = true`.
	dur_ms: i64 = -1
	dur_rel := false
	if explicit_dur_ms >= 0 {
		dur_ms = explicit_dur_ms
		if !meta.is_bg_launch && explicit_dur_ms <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
			dur_rel = true
		}
	} else if has_meta && meta.call_ts_ms > 0 && result_ts_ms >= meta.call_ts_ms {
		d := result_ts_ms - meta.call_ts_ms
		dur_ms = d
		if !meta.is_bg_launch && meta.turn_batch_n == 1 && d <= TOOL_CALL_MAX_RELIABLE_DURATION_MS {
			dur_rel = true
		}
	}

	eff_ts := result_ts_ms > 0 ? result_ts_ms : meta.call_ts_ms
	eff_model := meta.model != "" ? meta.model : fallback_model
	if eff_model != "" && meta.model == "" {
		eff_model = strings.clone(eff_model, tr.alloc)
	}

	append(&tr.rows, Tool_Call_Row{
		ts_ms           = eff_ts,
		batch_id        = meta.batch_id,
		args            = meta.args,
		result          = result,
		call_id_hash    = meta.call_id_hash,
		is_bridge_id    = meta.is_bridge_id,
		model           = eff_model,
		tool_name       = meta.tool_name,
		op_class        = meta.op_class,
		arg_hash        = meta.arg_hash,
		is_error        = is_actionable_err,
		is_benign_err   = is_benign_miss,
		err_sig         = err_sig,
		duration_ms     = dur_ms,
		dur_reliable    = dur_rel,
		retry_pos       = retry_pos,
		turn_idx        = has_meta ? meta.turn_idx : turn_idx,
		user_turn_idx   = has_meta ? meta.user_turn_idx : tr.cur_user_turn_idx,
		is_polling      = meta.is_polling,
		in_tail_section = tr.past_gap,
	})

	// Neighbours' results: an error gives the rows still in the ring theirs and the next ones theirs;
	// tool_tracker_finalize drops those an error demoted to a probe no longer justifies.
	if is_actionable_err {
		for e in tr.text_ring[:tr.text_ring_n] {
			if !tc_may_keep_result(tr.rows[e.row]) do continue
			tr.rows[e.row].result = tc_result_head_tail(tc_redact_output(string(e.raw[:]), tr.home, tr.real_home), tr.alloc)
		}
		tr.text_ring_n = 0
		tr.text_after = CALL_TEXT_NEIGHBOURS
	} else if tr.text_after > 0 {
		tr.text_after -= 1
	} else {
		if tr.text_ring_n == CALL_TEXT_NEIGHBOURS {
			oldest := tr.text_ring[0]
			copy(tr.text_ring[:], tr.text_ring[1:])
			tr.text_ring[CALL_TEXT_NEIGHBOURS - 1] = oldest // reuse its buffer
			tr.text_ring_n -= 1
		}
		e := &tr.text_ring[tr.text_ring_n]
		if e.raw == nil do e.raw = make([dynamic]u8, 0, 4 * CALL_TEXT_RESULT_HALF_BYTES + 1, tr.alloc)
		clear(&e.raw)
		head, tail := tc_result_window(out_text)
		append(&e.raw, head)
		if tail != "" {
			append(&e.raw, '\n')
			append(&e.raw, tail)
		}
		e.row = len(tr.rows) - 1
		tr.text_ring_n += 1
	}

	// Bound one parse pass to the most recent `tool_calls_max_per_parse` calls.
	cap_n := tool_calls_max_per_parse
	if cap_n > 0 && len(tr.rows) > cap_n * 2 {
		drop := len(tr.rows) - cap_n
		copy(tr.rows[:], tr.rows[drop:])
		resize(&tr.rows, cap_n)
		tr.rows_trimmed = true
		tr.text_ring_n = 0 // its row numbers moved; at most 3 earlier neighbours lose their result
	}
	return is_actionable_err, is_benign_miss
}

// Records a user interrupt/denial on `turn_idx` so errors in that turn (or the preceding turn)
// are never demoted to zero-cost probes.
@(private = "package")
tool_tracker_record_user_interrupt :: proc(tr: ^Tool_Call_Tracker, turn_idx: int) {
	if turn_idx < 0 do return
	if tr.interrupt_turns == nil {
		a := tr.alloc.procedure != nil ? tr.alloc : context.allocator
		tr.interrupt_turns = make(map[int]struct{}, 4, a)
	}
	tr.interrupt_turns[turn_idx] = {}
}

// Records a user correction or repeated prompt on `turn_idx` so errors in that turn (or the
// preceding turn) are never demoted to zero-cost probes.
@(private = "package")
tool_tracker_record_user_correction :: proc(tr: ^Tool_Call_Tracker, turn_idx: int) {
	if turn_idx < 0 do return
	if tr.correction_turns == nil {
		a := tr.alloc.procedure != nil ? tr.alloc : context.allocator
		tr.correction_turns = make(map[int]struct{}, 4, a)
	}
	tr.correction_turns[turn_idx] = {}
}

// Finalizes outcome-based zero-cost probe classification (Spec §3.2.B.1 & §5.1 #8), recomputes
// `retry_pos` if any earlier row was demoted, applies per-parse cap pruning (keeping most recent
// `tool_calls_max_per_parse` rows), and computes `tail_min_ts_ms` strictly from KEPT tail rows.
@(private = "package")
tool_tracker_finalize :: proc(tr: ^Tool_Call_Tracker) {
	tr.probes_demoted = 0
	if len(tr.rows) > 0 {
		row_eff_turn :: proc(tr: ^Tool_Call_Tracker, r: Tool_Call_Row) -> int {
			return tr.saw_user_turn ? r.user_turn_idx : r.turn_idx
		}
		max_turn_idx := row_eff_turn(tr, tr.rows[0])
		for r in tr.rows {
			if t := row_eff_turn(tr, r); t > max_turn_idx do max_turn_idx = t
		}

		demote := make([]bool, len(tr.rows), context.temp_allocator)
		any_demoted := false

		for r, i in tr.rows {
			if !r.is_error || r.is_benign_err do continue

			// 1. NEVER demote Tier-1 Harness / MCP Breakage signatures.
			if tool_calls_is_harness_breakage_sig(r.err_sig) do continue
			// 2. Keep external web-fetch errors (`web:*`) explicitly labeled (excluded from local friction by prefix).
			if tool_calls_is_external_web_sig(r.err_sig) do continue

			rt := row_eff_turn(tr, r)

			// 6. No user interrupt/correction or turn error end in rt or rt+1, and no session error end on final turn.
			if _, has_int0 := tr.interrupt_turns[rt]; has_int0 do continue
			if _, has_int1 := tr.interrupt_turns[rt + 1]; has_int1 do continue
			if _, has_cor0 := tr.correction_turns[rt]; has_cor0 do continue
			if _, has_cor1 := tr.correction_turns[rt + 1]; has_cor1 do continue
			if _, has_err0 := tr.error_end_turns[rt]; has_err0 do continue
			if _, has_err1 := tr.error_end_turns[rt + 1]; has_err1 do continue
			if tr.ended_in_error && rt == max_turn_idx do continue

			fam := tc_op_family(r.tool_name, r.op_class)

			// 3. Must be followed in the SAME user turn by at least one successful call in a different op family.
			has_diff_success := false
			// 4. Must have NO retry or rephrase in the same op family in the same or immediately following user turn.
			has_same_fam_retry := false
			// 5. Must NOT be repeated >= 2 times on the same normalized target in the same user turn.
			same_target_count := 0

			for other, j in tr.rows {
				ot := row_eff_turn(tr, other)
				if ot == rt {
					if r.arg_hash != 0 &&
					   other.tool_name == r.tool_name &&
					   other.op_class == r.op_class &&
					   other.arg_hash == r.arg_hash {
						same_target_count += 1
					}
					other_fam := tc_op_family(other.tool_name, other.op_class)
					if j > i {
						if other_fam == fam {
							has_same_fam_retry = true
						} else if !other.is_error {
							has_diff_success = true
						}
					} else if j < i && other.is_error && other_fam == fam {
						// `r` itself is a retry/rephrase of an earlier failure in the same op family.
						has_same_fam_retry = true
					}
				} else if j > i && ot == rt + 1 {
					if tc_op_family(other.tool_name, other.op_class) == fam {
						has_same_fam_retry = true
					}
				}
			}

			if !has_diff_success || has_same_fam_retry || same_target_count >= 2 {
				continue
			}

			demote[i] = true
			any_demoted = true
		}

		if any_demoted {
			for d, i in demote {
				if d {
					tr.probes_demoted += 1
					tr.rows[i].is_benign_err = true
					tr.rows[i].is_error = false
					tr.rows[i].err_sig = ""
					tr.rows[i].retry_pos = 0
				}
			}
			// Recompute retry_pos cleanly so demoting an earlier row preserves streak invariants.
			cur_retry := 0
			last_tool := ""
			last_op := ""
			last_arg: i64 = 0
			prev_tail := false
			for &r, i in tr.rows {
				if i > 0 && r.in_tail_section != prev_tail {
					cur_retry = 0
					last_tool = ""
					last_op = ""
					last_arg = 0
				}
				prev_tail = r.in_tail_section
				if r.is_error {
					if r.arg_hash != 0 && cur_retry > 0 &&
					   r.tool_name == last_tool && r.op_class == last_op && r.arg_hash == last_arg {
						cur_retry += 1
					} else {
						cur_retry = 1
						last_tool = r.tool_name
						last_op = r.op_class
						last_arg = r.arg_hash
					}
					r.retry_pos = cur_retry
				} else {
					cur_retry = 0
					last_tool = ""
					last_op = ""
					last_arg = 0
					r.retry_pos = 0
				}
			}
		}
	}

	// Results stay only within CALL_TEXT_NEIGHBOURS rows of an error that is still one.
	near := make([]bool, len(tr.rows), context.temp_allocator)
	for r, i in tr.rows {
		if !r.is_error do continue
		for j in max(i - CALL_TEXT_NEIGHBOURS, 0) ..= min(i + CALL_TEXT_NEIGHBOURS, len(tr.rows) - 1) do near[j] = true
	}
	for &r, i in tr.rows {
		if !near[i] do r.result = ""
	}

	cap_n := tool_calls_max_per_parse
	if cap_n > 0 && len(tr.rows) > cap_n {
		drop := len(tr.rows) - cap_n
		copy(tr.rows[:], tr.rows[drop:])
		resize(&tr.rows, cap_n)
		tr.rows_trimmed = true
	}
	tr.tail_min_ts_ms = 0
	for r in tr.rows {
		if r.in_tail_section && r.ts_ms > 0 {
			if tr.tail_min_ts_ms == 0 || r.ts_ms < tr.tail_min_ts_ms {
				tr.tail_min_ts_ms = r.ts_ms
			}
		}
	}
}

// Advances the user-turn counter (used for outcome-based probe/retry alignment) and records
// between-turn human wait gaps (30s..2h) in top-level sessions.
@(private = "package")
tool_tracker_record_user_turn :: proc(tr: ^Tool_Call_Tracker, ts_ms: i64, is_subagent: bool) {
	tr.cur_user_turn_idx += 1
	tr.saw_user_turn = true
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
tool_tracker_record_asst_turn :: proc(tr: ^Tool_Call_Tracker, ts_ms: i64, has_tool_calls: bool, stop_error: bool, err_msg: string, turn_idx: int = -1) {
	if !has_tool_calls && ts_ms > 0 {
		tr.last_asst_ts_ms = ts_ms
	}
	if stop_error {
		tr.ended_in_error = true
		tr.end_error_sig = tool_calls_normalize_error("session", "session", err_msg != "" ? err_msg : "session ended in error", tr.alloc, tr.home, tr.real_home)
		eff_turn: int
		if tr.saw_user_turn {
			eff_turn = tr.cur_user_turn_idx
		} else {
			eff_turn = turn_idx >= 0 ? turn_idx : (len(tr.rows) > 0 ? tr.rows[len(tr.rows) - 1].turn_idx : -1)
		}
		if eff_turn >= 0 {
			if tr.error_end_turns == nil {
				a := tr.alloc.procedure != nil ? tr.alloc : context.allocator
				tr.error_end_turns = make(map[int]struct{}, 4, a)
			}
			tr.error_end_turns[eff_turn] = {}
		}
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
