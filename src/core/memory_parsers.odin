package core

// Transcript JSONL parsers for Atlas FTS5 search & session_stats (src/core/memory_index.odin):
//   - Claude Code:  <claude_dir>/projects/<slug>/*.jsonl
//   - pi:           <pi_agent_dir>/sessions/<encoded-cwd>/<timestamp>_<id>.jsonl
//   - Codex:        <codex_home>/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl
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
}

@(private = "file")
Memory_Turn :: struct {
	idx:  int,
	date: string,
	role: string, // "user" or "assistant"
	text: string,
}

@(private = "file")
STATS_CALL_MAP_CAP :: 1024
@(private = "file")
STATS_FAILED_MAP_CAP :: 512
@(private = "file")
STATS_SIG_MAX_BYTES :: 256

@(private = "file")
Session_Stats_Acc :: struct {
	model:                       string,
	date_ts:                     i64,
	tool_calls:                  int,
	cur_err_streak:              int,
	max_err_streak:              int,
	cur_ident_streak:            int,
	max_identical_call_streak:   int,
	interrupts:                  int,
	interrupt_counted_this_turn: bool,
	failed_then_succeeded:       int,
	repeated_prompts:            int,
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
stats_record_ts_iso :: proc(acc: ^Session_Stats_Acc, iso: string) {
	if iso == "" do return
	t, consumed := time.rfc3339_to_time_utc(iso)
	if consumed <= 0 do return
	sec := time.time_to_unix(t)
	if sec > acc.date_ts {
		acc.date_ts = sec
	}
}

@(private = "file")
stats_record_ts_ms :: proc(acc: ^Session_Stats_Acc, ms: i64) {
	if ms <= 0 do return
	sec := ms > 1_000_000_000_000 ? ms / 1000 : ms
	if sec > acc.date_ts {
		acc.date_ts = sec
	}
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
stats_record_user_prompt :: proc(acc: ^Session_Stats_Acc, raw_txt: string, alloc: runtime.Allocator) {
	// A new real user prompt starts a fresh turn for interrupt deduplication.
	acc.interrupt_counted_this_turn = false
	norm := stats_normalize_prompt(raw_txt, alloc)
	if norm == "" do return
	if acc.last_user_prompt != "" && norm == acc.last_user_prompt {
		acc.repeated_prompts += 1
	} else {
		acc.last_user_prompt = norm
	}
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
stats_record_tool_result :: proc(acc: ^Session_Stats_Acc, call_id, fallback_tool_name: string, is_err: bool, out_text: string, alloc: runtime.Allocator, codex_mode := false) {
	err_now := is_err || (codex_mode ? stats_codex_output_looks_error(out_text) : review_output_looks_error(out_text))
	key := ""
	if call_id != "" {
		key = acc.call_sig_by_id[call_id]
	}
	if key == "" && fallback_tool_name != "" {
		key = stats_canonical_tool_sig(fallback_tool_name, nil, alloc)
	}
	if err_now {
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
}

@(private = "file")
stats_finalize :: proc(acc: ^Session_Stats_Acc, harness, proj_path, title: string, file_mtime_ns: i64, alloc: runtime.Allocator) -> Session_Stats_Row {
	ts := acc.date_ts
	if ts <= 0 && file_mtime_ns > 0 {
		ts = file_mtime_ns / 1_000_000_000
	}
	proj_root := proj_path != "" ? scope_canonical_repo_root(proj_path, alloc) : ""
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
//   32 KiB chunks, discarding any single line > CLAUDE_DISK_CHUNK (calling on_overflow(ud, false)
//   to reset active error streaks so skipped giant outputs never merge separate errors) and
//   rebinding context.temp_allocator to a per-line arena reclaimed after every line.
// - If st.size > memory_max_stats_stream_bytes (64 MB), collect_turns is false and streams the
//   bounded 64 KiB leading header (complete lines only) plus the recent 16 MiB tail aligned on a
//   JSONL line boundary, calling on_overflow(ud, true) across the skipped middle to reset both
//   active error and identical-call streaks.
@(private = "file")
memory_stream_transcript_lines :: proc(
	src: Memory_Source,
	has_cred_snapshot: bool,
	cred_ids: []Cred_Id,
	user_data: rawptr,
	on_line: proc(user_data: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool,
	on_overflow: proc(user_data: rawptr, is_gap: bool) = nil,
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
	collect_turns = st.size <= max_fts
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
		on_overflow: proc(user_data: rawptr, is_gap: bool),
	) -> bool {
		defer {
			clear(line_buf)
			line_overflow^ = false
			virtual.arena_free_all(line_arena)
		}
		if line_overflow^ {
			if on_overflow != nil do on_overflow(user_data, false)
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
						keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, on_overflow)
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
			_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, on_overflow)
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
				keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, on_overflow)
				off = nl + 1
			}
		}

		if keep_going && (len(line_buf) > 0 || line_overflow) {
			_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, collect_turns, user_data, on_line, on_overflow)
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
			keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, on_overflow)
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
		if on_overflow != nil do on_overflow(user_data, true)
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
			keep_going = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, on_overflow)
			off = nl + 1
		}
	}

	if keep_going && !skip_first_line && (len(line_buf) > 0 || line_overflow) {
		_ = dispatch_line(&line_buf, &line_overflow, &line_arena, line_alloc, false, user_data, on_line, on_overflow)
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

// ---- Claude Code JSONL parser ----

@(private = "package")
memory_chunk_claude_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		alloc:                   runtime.Allocator,
		file_date:               string,
		first_prompt:            string,
		custom_title:            string,
		ai_title:                string,
		summary_title:           string,
		cwd:                     string,
		prov:                    Claude_Session_Provenance,
		turns:                   [dynamic]Memory_Turn,
		turn_idx:                int,
		skipped_oversized_lines: int,
		acc:                     Session_Stats_Acc,
	}

	ctx := Ctx{
		alloc     = alloc,
		file_date = strings.clone(date_from_ns(src.mtime_ns), alloc),
		turns     = make([dynamic]Memory_Turn, alloc),
	}
	stats_acc_init(&ctx.acc, alloc)

	on_overflow :: proc(ud: rawptr, is_gap: bool) {
		c := (^Ctx)(ud)
		c.acc.cur_err_streak = 0
		if is_gap {
			c.acc.cur_ident_streak = 0
			c.acc.last_call_sig = ""
		} else {
			c.skipped_oversized_lines += 1
		}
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

		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts))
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
					stats_record_tool_call(&c.acc, string(tid), string(tname), po["input"], c.alloc)
				case "tool_result":
					tid, _ := po["tool_use_id"].(json.String)
					is_err, _ := po["is_error"].(json.Boolean)
					out_txt := ""
					#partial switch rc in po["content"] {
					case json.String:
						out_txt = string(rc)
					case json.Array:
						rb := strings.builder_make(line_alloc)
						for rp in rc {
							if rpo, rpok := rp.(json.Object); rpok {
								if rpt, rptok := rpo["text"].(json.String); rptok {
									if strings.builder_len(rb) > 0 do strings.write_byte(&rb, ' ')
									strings.write_string(&rb, string(rpt))
								}
							}
						}
						out_txt = strings.to_string(rb)
					}
					stats_record_tool_result(&c.acc, string(tid), "", bool(is_err), out_txt, c.alloc)
				}
			}
		}
		txt := strings.trim_space(strings.to_string(tb))
		if txt == "" do return true

		if role == "user" {
			if stats_is_interrupt_text(txt) {
				stats_record_interrupt(&c.acc)
				return true
			}
			if transcript_is_automated_notice(txt) do return true
			stats_record_user_prompt(&c.acc, txt, c.alloc)
			if c.first_prompt == "" do c.first_prompt = strings.clone(memory_first_line(txt), c.alloc)
		}

		c.turn_idx += 1
		if collect_turns {
			ts_date := c.file_date
			if ts, tok := o["timestamp"].(json.String); tok {
				if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, c.alloc)
			}
			append(&c.turns, Memory_Turn{
				idx  = c.turn_idx,
				date = ts_date,
				role = role == "user" ? "user" : "assistant",
				text = strings.clone(txt, c.alloc),
			})
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, on_overflow)
	if !ok do return nil, "", "", {}, {}, false
	read_stamp = st

	if claude_session_is_non_human(ctx.prov) do return nil, "", "", read_stamp, {}, true

	raw_title := ctx.custom_title
	if raw_title == "" do raw_title = ctx.first_prompt
	if raw_title == "" do raw_title = ctx.ai_title
	if raw_title == "" do raw_title = ctx.summary_title
	title = cut_utf8(memory_sanitize_title(raw_title, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Claude session"

	project_path = memory_canonical_cwd(ctx.cwd, alloc)
	chunks_truncated := false
	if collect_turns {
		actual_file_date := strings.clone(date_from_ns(read_stamp.mtime), alloc)
		for &tr in ctx.turns {
			if tr.date == "" do tr.date = actual_file_date
		}
		chunks, chunks_truncated = memory_emit_turn_chunks(src, title, ctx.turns[:], alloc)
	}
	stats_row = stats_finalize(&ctx.acc, "claude", project_path, title, read_stamp.mtime, alloc)
	stats_row.turn_count = partial_scan ? -1 : ctx.turn_idx
	stats_row.skipped_oversized_lines = ctx.skipped_oversized_lines
	stats_row.chunks_complete = collect_turns && !chunks_truncated && ctx.skipped_oversized_lines == 0
	return chunks, title, project_path, read_stamp, stats_row, true
}

// ---- pi JSONL parser ----

@(private = "package")
memory_chunk_pi_transcript :: proc(
	src: Memory_Source,
	alloc: runtime.Allocator,
	has_cred_snapshot := false,
	cred_ids: []Cred_Id = nil,
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		alloc:                   runtime.Allocator,
		file_date:               string,
		header_date:             string,
		session_name:            string,
		first_prompt:            string,
		goal_title:              string,
		cwd:                     string,
		turns:                   [dynamic]Memory_Turn,
		turn_idx:                int,
		skipped_oversized_lines: int,
		acc:                     Session_Stats_Acc,
	}

	ctx := Ctx{
		alloc     = alloc,
		file_date = strings.clone(date_from_ns(src.mtime_ns), alloc),
		turns     = make([dynamic]Memory_Turn, alloc),
	}
	stats_acc_init(&ctx.acc, alloc)

	on_overflow :: proc(ud: rawptr, is_gap: bool) {
		c := (^Ctx)(ud)
		c.acc.cur_err_streak = 0
		if is_gap {
			c.acc.cur_ident_streak = 0
			c.acc.last_call_sig = ""
		} else {
			c.skipped_oversized_lines += 1
		}
	}

	on_line :: proc(ud: rawptr, line: string, collect_turns: bool, line_alloc: runtime.Allocator) -> bool {
		c := (^Ctx)(ud)
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok do return true

		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts))
		}

		typ, _ := o["type"].(json.String)
		switch typ {
		case "session":
			if cwd_v, cok := o["cwd"].(json.String); cok && c.cwd == "" {
				c.cwd = strings.clone(string(cwd_v), c.alloc)
			}
			if ts, tok := o["timestamp"].(json.String); tok && c.header_date == "" {
				if d := date_from_str(string(ts)); d != "" do c.header_date = strings.clone(d, c.alloc)
			}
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
			}

			ms: i64 = 0
			#partial switch x in msg["timestamp"] {
			case json.Integer: ms = i64(x)
			case json.Float:   ms = i64(x)
			}
			if ms > 0 {
				stats_record_ts_ms(&c.acc, ms)
			}

			role, _ := msg["role"].(json.String)
			switch role {
			case "user", "assistant":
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
								stats_record_tool_call(&c.acc, string(tid), string(tname), inp, c.alloc)
							}
						}
					}
				}
				txt := strings.trim_space(strings.to_string(tb))
				if txt == "" do return true

				if role == "user" {
					if stats_is_interrupt_text(txt) {
						stats_record_interrupt(&c.acc)
						return true
					}
					if transcript_is_automated_notice(txt) do return true
					stats_record_user_prompt(&c.acc, txt, c.alloc)
					if c.first_prompt == "" {
						c.first_prompt = strings.clone(memory_first_line(txt), c.alloc)
					}
				}

				c.turn_idx += 1
				if collect_turns {
					ts_date := ""
					if ts, tok := o["timestamp"].(json.String); tok {
						if d := date_from_str(string(ts)); d != "" do ts_date = strings.clone(d, c.alloc)
					}
					if ts_date == "" && ms > 0 {
						ns := ms > 1_000_000_000_000 ? ms * 1_000_000 : ms * 1_000_000_000
						if d := date_from_ns(ns); d != "" do ts_date = strings.clone(d, c.alloc)
					}
					if ts_date == "" do ts_date = c.header_date != "" ? c.header_date : c.file_date

					append(&c.turns, Memory_Turn{
						idx  = c.turn_idx,
						date = ts_date,
						role = role == "user" ? "user" : "assistant",
						text = strings.clone(txt, c.alloc),
					})
				}

			case "toolResult":
				tid, _ := msg["toolCallId"].(json.String)
				tname, _ := msg["toolName"].(json.String)
				is_err, _ := msg["isError"].(json.Boolean)
				out_txt := ""
				#partial switch rc in msg["content"] {
				case json.String:
					out_txt = string(rc)
				case json.Array:
					rb := strings.builder_make(line_alloc)
					for rp in rc {
						if rpo, rpok := rp.(json.Object); rpok {
							if rpt, rptok := rpo["text"].(json.String); rptok {
								if strings.builder_len(rb) > 0 do strings.write_byte(&rb, ' ')
								strings.write_string(&rb, string(rpt))
							}
						}
					}
					out_txt = strings.to_string(rb)
				}
				stats_record_tool_result(&c.acc, string(tid), string(tname), bool(is_err), out_txt, c.alloc)
			}
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, on_overflow)
	if !ok do return nil, "", "", {}, {}, false
	read_stamp = st

	raw_title := ctx.session_name
	if raw_title == "" do raw_title = ctx.first_prompt
	if raw_title == "" do raw_title = ctx.goal_title
	title = cut_utf8(memory_sanitize_title(raw_title, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Pi session"

	project_path = memory_canonical_cwd(ctx.cwd, alloc)
	chunks_truncated := false
	if collect_turns {
		chunks, chunks_truncated = memory_emit_turn_chunks(src, title, ctx.turns[:], alloc)
	}
	stats_row = stats_finalize(&ctx.acc, "pi", project_path, title, read_stamp.mtime, alloc)
	stats_row.turn_count = partial_scan ? -1 : ctx.turn_idx
	stats_row.skipped_oversized_lines = ctx.skipped_oversized_lines
	stats_row.chunks_complete = collect_turns && !chunks_truncated && ctx.skipped_oversized_lines == 0
	return chunks, title, project_path, read_stamp, stats_row, true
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
@(private = "file")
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
) -> (chunks: [dynamic]Memory_Chunk, title, project_path: string, read_stamp: Disk_Stamp, stats_row: Session_Stats_Row, read_ok: bool) {
	Ctx :: struct {
		alloc:                   runtime.Allocator,
		file_date:               string,
		header_date:             string,
		session_id:              string,
		cwd:                     string,
		first_prompt:            string,
		saw_session_meta:        bool,
		is_subagent:             bool,
		abort_parse:             bool,
		turns:                   [dynamic]Memory_Turn,
		turn_idx:                int,
		skipped_oversized_lines: int,
		last_role:               string,
		last_text_hash:          u64,
		last_text_len:           int,
		last_from_event:         bool,
		last_paired:             bool,
		acc:                     Session_Stats_Acc,
		track_skills:            bool,
		managed_roots:           []string,
		pending_skill_reads:     map[string][dynamic]string,
		used_skills:             [dynamic]string,
	}

	track_skills := atlas_learning_active()
	ctx := Ctx{
		alloc        = alloc,
		file_date    = strings.clone(date_from_ns(src.mtime_ns), alloc),
		turns        = make([dynamic]Memory_Turn, alloc),
		track_skills = track_skills,
	}
	stats_acc_init(&ctx.acc, alloc)
	if track_skills {
		ctx.managed_roots = skills_codex_managed_roots(alloc)
		ctx.pending_skill_reads = make(map[string][dynamic]string, 8, alloc)
		ctx.used_skills = make([dynamic]string, 0, 4, alloc)
	}

	on_overflow :: proc(ud: rawptr, is_gap: bool) {
		c := (^Ctx)(ud)
		c.acc.cur_err_streak = 0
		if is_gap {
			c.acc.cur_ident_streak = 0
			c.acc.last_call_sig = ""
		} else {
			c.skipped_oversized_lines += 1
		}
	}

	add_turn :: proc(c: ^Ctx, role, txt, ts_date: string, from_event: bool, collect_turns: bool) {
		h := hash.fnv64a(transmute([]u8)txt)
		if c.last_role != "" && c.last_role == role && c.last_text_len == len(txt) && c.last_text_hash == h && !c.last_paired && c.last_from_event != from_event {
			c.last_paired = true
			return
		}
		if role == "user" {
			stats_record_user_prompt(&c.acc, txt, c.alloc)
			if c.track_skills {
				codex_extract_dollar_skill_invocations(txt, &c.used_skills, c.alloc)
			}
			if c.first_prompt == "" {
				c.first_prompt = strings.clone(memory_first_line(txt), c.alloc)
			}
		}
		c.last_role = role == "user" ? "user" : "assistant"
		c.last_text_hash = h
		c.last_text_len = len(txt)
		c.last_from_event = from_event
		c.last_paired = false
		c.turn_idx += 1
		if collect_turns {
			append(&c.turns, Memory_Turn{
				idx  = c.turn_idx,
				date = ts_date,
				role = c.last_role,
				text = strings.clone(txt, c.alloc),
			})
		}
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

		if ts, tok := o["timestamp"].(json.String); tok {
			stats_record_ts_iso(&c.acc, string(ts))
		}

		typ, _ := o["type"].(json.String)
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
					stats_record_ts_iso(&c.acc, string(ts))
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
				if txt == "" do return true
				if role == "user" {
					if stats_is_interrupt_text(txt) {
						stats_record_interrupt(&c.acc)
						return true
					}
					if transcript_is_automated_notice(txt) do return true
				}

				ts_date := entry_date != "" ? entry_date : (c.header_date != "" ? c.header_date : c.file_date)
				add_turn(c, role, txt, ts_date, from_event = false, collect_turns = collect_turns)

			case "function_call", "custom_tool_call":
				cid, _ := pl["call_id"].(json.String)
				fname, _ := pl["name"].(json.String)
				inp := pl["arguments"]
				if inp == nil do inp = pl["input"]
				stats_record_tool_call(&c.acc, string(cid), string(fname), inp, c.alloc)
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
				stats_record_tool_result(&c.acc, string(cid), "", false, string(out_s), c.alloc, codex_mode = true)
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
			if txt == "" do return true
			if role == "user" {
				if stats_is_interrupt_text(txt) {
					stats_record_interrupt(&c.acc)
					return true
				}
				if transcript_is_automated_notice(txt) do return true
			}

			ts_date := entry_date != "" ? entry_date : (c.header_date != "" ? c.header_date : c.file_date)
			add_turn(c, role, txt, ts_date, from_event = true, collect_turns = collect_turns)
		}
		return true
	}

	st, collect_turns, partial_scan, ok := memory_stream_transcript_lines(src, has_cred_snapshot, cred_ids, &ctx, on_line, on_overflow)
	if !ok do return nil, "", "", {}, {}, false
	read_stamp = st

	if ctx.is_subagent || !ctx.saw_session_meta || ctx.abort_parse {
		return nil, "", "", read_stamp, {}, true
	}

	if ctx.track_skills && len(ctx.used_skills) > 0 {
		sid := ctx.session_id
		if sid == "" {
			sid = memory_session_id(src.path, alloc)
		}
		_ = skills_record_codex_session_uses(sid, ctx.used_skills[:])
	}

	title = cut_utf8(memory_sanitize_title(ctx.first_prompt, alloc), CLAUDE_TITLE_MAX)
	if title == "" do title = "Codex session"

	project_path = memory_canonical_cwd(ctx.cwd, alloc)
	chunks_truncated := false
	if collect_turns {
		chunks, chunks_truncated = memory_emit_turn_chunks(src, title, ctx.turns[:], alloc)
	}
	stats_row = stats_finalize(&ctx.acc, "codex", project_path, title, read_stamp.mtime, alloc)
	stats_row.turn_count = partial_scan ? -1 : ctx.turn_idx
	stats_row.skipped_oversized_lines = ctx.skipped_oversized_lines
	stats_row.chunks_complete = collect_turns && !chunks_truncated && ctx.skipped_oversized_lines == 0
	return chunks, title, project_path, read_stamp, stats_row, true
}
