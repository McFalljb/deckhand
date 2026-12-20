package transcript

// Shared bounded plain-JSONL and zstd transcript line streamer (Step 6 PR 6.4).
//
// Single audited zstd decompression + chunked line-streaming boundary for all
// transcript readers (`codex_disk`, `claude_disk`, `titles`, `usage_pi`,
// `memory_parsers`, `memory_read_session`).
//
// Security & resource invariants enforced here:
//   - Path opens use O_NONBLOCK | O_CLOEXEC (+ O_NOFOLLOW by default), verify
//     S_ISREG via fstat on the open descriptor, and enforce optional root
//     containment and credential guards before reading any byte.
//   - zstd frames enforce D_WINDOW_LOG_MAX = CODEX_ZST_WINDOW_LOG_MAX (8 MiB),
//     reject corrupt/stalled/truncated streams, and bound both compressed input
//     (`max_read_bytes`) and decompressed output (`max_out_bytes`).
//   - Per-line buffering caps each line at `max_line_bytes` (default 64 KiB),
//     supports fast head-only pre-filtering (`want_line_head_bytes` + `want_line`),
//     head+tail mode for oversized plain transcripts, atomic byte-read counters,
//     optional per-line arena reset, and atomic cancellation.

import "base:runtime"
import "core:bytes"
import "core:encoding/json"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "../fsio"
import "../zstd"

TEST_HOOKS :: #config(DECKHAND_TEST_HOOKS, true)

CLAUDE_DISK_CHUNK :: 64 * 1024 // the head and the tail of a transcript read for its title (Claude Code's own)
CODEX_ZST_READ :: 32 * 1024 // compressed bytes read at a time
CODEX_ZST_WINDOW_LOG_MAX :: 23 // 8 MiB: zstd -19 and every lower level; a larger window is refused

TRANSCRIPT_STREAM_CHUNK :: 32 * 1024

Transcript_Stream_Err :: enum u8 {
	None,
	Cancelled,
	Open_Failed,
	Not_Regular,
	Too_Large,
	Io_Error,
	Zstd_Init,
	Zstd_Window_Limit,
	Zstd_Corrupt,
	Zstd_Stalled,
	Zstd_Truncated,
}

Transcript_Open_Opts :: struct {
	nofollow:          bool,      // default false in zero-struct; set true for O_NOFOLLOW
	check_cred:        bool,
	has_cred_snapshot: bool,
	cred_ids:          []fsio.Cred_Id,
	live_cred_fd:      proc(fd: posix.FD, dev, ino: u64) -> bool, // required for check_cred without a snapshot
	expect_root_real:  string,
	reject_over_size:  i64,       // > 0: fail with .Too_Large before reading when st.size > reject_over_size
}

Transcript_Stream_Opts :: struct {
	is_zst:               bool,
	start_offset:         i64, // plain only: starting byte offset (pread)
	file_size:            i64, // known file size (from fstat); 0 = unknown
	max_read_bytes:       i64, // max raw/compressed bytes to read (0 = unlimited)
	max_out_bytes:        i64, // zstd only: max decompressed bytes to produce (0 = unlimited)
	max_line_bytes:       int, // max bytes per line before overflow (<= 0 -> CLAUDE_DISK_CHUNK)
	head_tail:            bool, // plain only: stream [0..head_bytes) then [max(head_end, size-tail_bytes)..size)
	head_bytes:           i64,
	tail_bytes:           i64,
	require_newline:      bool, // drop incomplete trailing line without '\n'
	trim_cr:              bool, // strip trailing '\r' before dispatch
	skip_empty:           bool, // skip empty lines (after optional trim_cr)
	per_line_arena:       bool, // rebind context.temp_allocator to a per-line arena reset after each line
	want_line_head_bytes: int,  // > 0: evaluate want_line once line reaches this length (or '\n') and drop unwanted lines early
	want_line:            proc(line_head: string, ud: rawptr) -> bool,
	bytes_read_counter:   ^i64, // optional atomic counter incremented by pread bytes
	cancel_flag:          ^bool,
	on_line:              proc(ud: rawptr, line: string, line_start_offset: i64, in_head: bool, total_out: i64, line_alloc: runtime.Allocator) -> bool,
	on_overflow:          proc(ud: rawptr, is_gap: bool),
	ud:                   rawptr,
}

Transcript_Stream_Result :: struct {
	err:              Transcript_Stream_Err,
	bytes_read:       i64,
	bytes_decoded:    i64,
	lines_emitted:    i64,
	lines_overflowed: i64,
	max_line_emitted: int, // longest line dispatched to on_line (0 if none)
	next_offset:      i64, // byte offset immediately after the last complete '\n'-terminated line
	cap_reached:      bool,
	partial_scan:     bool,
	stopped_early:    bool,
}

when TEST_HOOKS {
	// Test-only fault injection: when > 0, fail the (N+1)-th plain pread with .Io_Error.
	transcript_stream_test_fail_after_reads: int
}

// O(1) post-condition invariant checker for any transcript stream run ("" = sound).
transcript_stream_check :: proc(opts: Transcript_Stream_Opts, res: Transcript_Stream_Result) -> string {
	if res.bytes_read < 0 || res.bytes_decoded < 0 {
		return "transcript_stream: negative byte counters"
	}
	if res.lines_emitted < 0 || res.lines_overflowed < 0 || res.max_line_emitted < 0 {
		return "transcript_stream: negative line counters"
	}
	max_line := opts.max_line_bytes > 0 ? opts.max_line_bytes : CLAUDE_DISK_CHUNK
	if res.max_line_emitted > max_line {
		return "transcript_stream: emitted line exceeded max_line_bytes"
	}
	if !opts.is_zst {
		if res.bytes_decoded != res.bytes_read {
			return "transcript_stream: plain stream bytes_decoded != bytes_read"
		}
		if res.err == .Zstd_Init || res.err == .Zstd_Window_Limit || res.err == .Zstd_Corrupt || res.err == .Zstd_Stalled || res.err == .Zstd_Truncated {
			return "transcript_stream: plain stream returned zstd error"
		}
	}
	if opts.max_read_bytes > 0 && !opts.head_tail && res.bytes_read > opts.max_read_bytes {
		return "transcript_stream: bytes_read exceeded max_read_bytes"
	}
	if opts.head_tail && !opts.is_zst {
		cap_ht := max(opts.head_bytes, i64(0)) + max(opts.tail_bytes, i64(0))
		if cap_ht > 0 && res.bytes_read > cap_ht {
			return "transcript_stream: head_tail bytes_read exceeded head_bytes + tail_bytes"
		}
	}
	if opts.is_zst && opts.max_out_bytes > 0 && res.bytes_decoded > opts.max_out_bytes {
		return "transcript_stream: zstd bytes_decoded exceeded max_out_bytes"
	}
	if res.err == .Cancelled && opts.cancel_flag == nil {
		return "transcript_stream: cancelled without cancel_flag"
	}
	if res.err == .None && !opts.is_zst && !opts.head_tail && res.next_offset < opts.start_offset {
		return "transcript_stream: next_offset regressed before start_offset"
	}
	return ""
}

// ---- shared JSON value helpers for per-harness transcript decoders ----

@(private = "package")
transcript_json_i64 :: proc(o: json.Object, k: string) -> i64 {
	#partial switch x in o[k] {
	case json.Integer:
		return max(i64(x), 0)
	case json.Float:
		return x >= 0 && x < 1e15 ? i64(x) : 0
	}
	return 0
}

@(private = "package")
transcript_json_f64 :: proc(o: json.Object, k: string) -> f64 {
	#partial switch x in o[k] {
	case json.Integer:
		return max(f64(x), 0.0)
	case json.Float:
		return x >= 0 ? x : 0.0
	}
	return 0.0
}

// Extracts concatenated text from a Claude/pi tool_result content field (string or [{text:...}]).
@(private = "package")
transcript_json_text_content :: proc(v: json.Value, alloc: runtime.Allocator) -> string {
	#partial switch rc in v {
	case json.String:
		return string(rc)
	case json.Array:
		rb := strings.builder_make(alloc)
		for rp in rc {
			if rpo, rpok := rp.(json.Object); rpok {
				if rpt, rptok := rpo["text"].(json.String); rptok {
					if strings.builder_len(rb) > 0 do strings.write_byte(&rb, '\n')
					strings.write_string(&rb, string(rpt))
				}
			}
		}
		return strings.to_string(rb)
	}
	return ""
}

// ---- streaming internals ----

@(private = "file")
Ts_Line_Mode :: enum u8 {
	Head, // collecting up to want_line_head_bytes before deciding Keep/Skip
	Keep,
	Skip,
}

@(private = "file")
Ts_State :: struct {
	line_buf:         [dynamic]u8,
	line_overflow:    bool,
	line_mode:        Ts_Line_Mode,
	line_start_off:   i64,
	next_offset:      i64,
	in_head:          bool,
	max_line:         int,
	want_head:        int,
	line_arena:       virtual.Arena,
	has_arena:        bool,
	line_alloc:       runtime.Allocator,
	keep_going:       bool,
	lines_emitted:    i64,
	lines_overflowed: i64,
	max_line_emitted: int,
	total_out:        i64,
}

@(private = "file")
ts_cancelled :: proc(flag: ^bool) -> bool {
	if flag == nil do return false
	return sync.atomic_load(flag)
}

@(private = "file")
ts_reset_line :: proc(st: ^Ts_State, opts: ^Transcript_Stream_Opts) {
	clear(&st.line_buf)
	st.line_overflow = false
	st.line_mode = (st.want_head > 0 && opts.want_line != nil) ? .Head : .Keep
}

@(private = "file")
ts_append_seg :: proc(st: ^Ts_State, opts: ^Transcript_Stream_Opts, seg: []u8, line_end: bool) {
	if st.line_mode == .Skip || st.line_overflow do return
	rem := seg
	if st.line_mode == .Head {
		head_lim := min(st.want_head, st.max_line)
		need := head_lim - len(st.line_buf)
		if need > 0 && len(rem) > 0 {
			take := min(need, len(rem))
			append(&st.line_buf, ..rem[:take])
			rem = rem[take:]
		}
		if len(st.line_buf) >= head_lim || line_end {
			head := string(st.line_buf[:min(len(st.line_buf), head_lim)])
			if opts.want_line(head, opts.ud) {
				st.line_mode = .Keep
			} else {
				st.line_mode = .Skip
				clear(&st.line_buf)
				return
			}
		}
	}
	if len(rem) == 0 do return
	if len(st.line_buf) + len(rem) > st.max_line {
		st.line_overflow = true
		clear(&st.line_buf)
		return
	}
	append(&st.line_buf, ..rem)
}

@(private = "file")
ts_dispatch_line :: proc(st: ^Ts_State, opts: ^Transcript_Stream_Opts) {
	defer {
		ts_reset_line(st, opts)
		if st.has_arena do virtual.arena_free_all(&st.line_arena)
	}
	if st.line_overflow || len(st.line_buf) > st.max_line {
		st.lines_overflowed += 1
		if opts.on_overflow != nil do opts.on_overflow(opts.ud, false)
		return
	}
	if st.line_mode == .Skip do return
	s := string(st.line_buf[:])
	if opts.trim_cr do s = strings.trim_right(s, "\r")
	if opts.skip_empty && len(s) == 0 do return
	if st.want_head == 0 && opts.want_line != nil && !opts.want_line(s, opts.ud) do return
	if len(s) > st.max_line_emitted do st.max_line_emitted = len(s)
	if opts.on_line == nil {
		st.lines_emitted += 1
		return
	}
	prev_temp := context.temp_allocator
	alloc := prev_temp
	if st.has_arena {
		context.temp_allocator = st.line_alloc
		alloc = st.line_alloc
	}
	defer if st.has_arena do context.temp_allocator = prev_temp
	st.lines_emitted += 1
	st.keep_going = opts.on_line(opts.ud, s, st.line_start_off, st.in_head, st.total_out, alloc)
}

@(private = "file")
ts_feed_chunk :: proc(st: ^Ts_State, opts: ^Transcript_Stream_Opts, data: []u8, chunk_base: i64, track_offsets: bool) {
	off := 0
	for off < len(data) && st.keep_going {
		nl := bytes.index_byte(data[off:], '\n')
		if nl < 0 {
			ts_append_seg(st, opts, data[off:], false)
			break
		}
		ts_append_seg(st, opts, data[off:off + nl], true)
		ts_dispatch_line(st, opts)
		off += nl + 1
		if track_offsets {
			st.line_start_off = chunk_base + i64(off)
			st.next_offset = st.line_start_off
		}
	}
}

@(private = "file")
ts_stream_plain_range :: proc(
	fd: posix.FD,
	st: ^Ts_State,
	opts: ^Transcript_Stream_Opts,
	res: ^Transcript_Stream_Result,
	start_off: i64,
	max_bytes: i64,
	file_size: i64,
	skip_first_line_in: bool,
	flush_tail: bool,
) -> (skip_first_line: bool) {
	chunk: [TRANSCRIPT_STREAM_CHUNK]u8
	pos := start_off
	read_here: i64 = 0
	reads_done := 0
	skip_first_line = skip_first_line_in
	st.line_start_off = start_off
	st.next_offset = start_off

	for st.keep_going {
		if ts_cancelled(opts.cancel_flag) {
			res.err = .Cancelled
			return
		}
		when TEST_HOOKS {
			if transcript_stream_test_fail_after_reads > 0 && reads_done >= transcript_stream_test_fail_after_reads {
				res.err = .Io_Error
				return
			}
		}
		want := len(chunk)
		if max_bytes > 0 {
			rem := max_bytes - read_here
			if rem <= 0 {
				if file_size > 0 && pos < file_size {
					res.cap_reached = true
					clear(&st.line_buf)
					st.line_overflow = false
				}
				break
			}
			want = int(min(i64(len(chunk)), rem))
		}
		n := posix.pread(fd, raw_data(chunk[:]), uint(want), posix.off_t(pos))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			res.err = .Io_Error
			return
		}
		if n == 0 do break
		reads_done += 1
		if opts.bytes_read_counter != nil do sync.atomic_add(opts.bytes_read_counter, i64(n))
		chunk_base := pos
		pos += i64(n)
		read_here += i64(n)
		res.bytes_read += i64(n)
		res.bytes_decoded += i64(n)
		st.total_out = res.bytes_decoded

		data := chunk[:n]
		if skip_first_line {
			nl := bytes.index_byte(data, '\n')
			if nl < 0 do continue
			data = data[nl + 1:]
			chunk_base += i64(nl + 1)
			st.line_start_off = chunk_base
			st.next_offset = chunk_base
			skip_first_line = false
		}
		if len(data) > 0 {
			ts_feed_chunk(st, opts, data, chunk_base, true)
		}
	}

	if flush_tail && res.err == .None && st.keep_going && !res.cap_reached && !skip_first_line && (len(st.line_buf) > 0 || st.line_overflow) {
		if st.line_mode == .Head && opts.want_line != nil {
			head := string(st.line_buf[:min(len(st.line_buf), st.want_head)])
			st.line_mode = opts.want_line(head, opts.ud) ? .Keep : .Skip
		}
		ts_dispatch_line(st, opts)
	}
	return
}

// Streams lines from an already-validated regular file descriptor (plain JSONL or zstd).
transcript_stream_fd :: proc(fd: posix.FD, opts: Transcript_Stream_Opts) -> (res: Transcript_Stream_Result) {
	when TEST_HOOKS do defer if why := transcript_stream_check(opts, res); why != "" do panic(why)

	o := opts
	max_line := o.max_line_bytes > 0 ? o.max_line_bytes : CLAUDE_DISK_CHUNK
	file_size := o.file_size
	if file_size <= 0 && (o.head_tail || o.max_read_bytes > 0) {
		sb: posix.stat_t
		if posix.fstat(fd, &sb) == .OK && sb.st_size > 0 {
			file_size = i64(sb.st_size)
		}
	}

	st := Ts_State{
		line_buf       = make([dynamic]u8, 0, min(max_line, 4096)),
		line_start_off = o.start_offset,
		next_offset    = o.start_offset,
		in_head        = true,
		max_line       = max_line,
		want_head      = min(max(o.want_line_head_bytes, 0), max_line),
		keep_going     = true,
	}
	defer delete(st.line_buf)
	ts_reset_line(&st, &o)

	if o.per_line_arena {
		_ = virtual.arena_init_growing(&st.line_arena)
		st.has_arena = true
		st.line_alloc = virtual.arena_allocator(&st.line_arena)
	}
	defer if st.has_arena do virtual.arena_destroy(&st.line_arena)

	if o.is_zst {
		ts_stream_zst(fd, &st, &o, &res, file_size)
	} else if o.head_tail {
		res.partial_scan = true
		head_cap := o.head_bytes > 0 ? min(o.head_bytes, file_size) : 0
		if head_cap > 0 {
			st.in_head = true
			_ = ts_stream_plain_range(fd, &st, &o, &res, 0, head_cap, 0, false, false)
		}
		header_end := st.next_offset
		ts_reset_line(&st, &o)
		if st.keep_going && res.err == .None && o.tail_bytes > 0 {
			tail_offset := max(header_end, file_size - o.tail_bytes)
			skip_first := false
			if tail_offset > header_end {
				if o.on_overflow != nil do o.on_overflow(o.ud, true)
				skip_first = true
			}
			st.in_head = false
			_ = ts_stream_plain_range(fd, &st, &o, &res, tail_offset, o.tail_bytes, 0, skip_first, !o.require_newline)
		}
	} else {
		_ = ts_stream_plain_range(fd, &st, &o, &res, o.start_offset, o.max_read_bytes, file_size, false, !o.require_newline)
	}

	res.lines_emitted = st.lines_emitted
	res.lines_overflowed = st.lines_overflowed
	res.max_line_emitted = st.max_line_emitted
	res.next_offset = st.next_offset
	if !st.keep_going && !res.cap_reached && res.err == .None {
		res.stopped_early = true
	}
	if res.cap_reached {
		res.partial_scan = true
	}
	return res
}

@(private = "file")
ts_stream_zst :: proc(fd: posix.FD, st: ^Ts_State, o: ^Transcript_Stream_Opts, res: ^Transcript_Stream_Result, file_size: i64) {
	d := zstd.dctx_create()
	if d == nil {
		res.err = .Zstd_Init
		return
	}
	defer zstd.dctx_free(d)
	if zstd.is_error(zstd.dctx_set_parameter(d, zstd.D_WINDOW_LOG_MAX, CODEX_ZST_WINDOW_LOG_MAX)) != 0 {
		res.err = .Zstd_Window_Limit
		return
	}
	in_buf: [CODEX_ZST_READ]u8
	out_chunk: [TRANSCRIPT_STREAM_CHUNK]u8
	pos: i64 = 0
	last_r: uint = 0
	saw_any := false

	for st.keep_going {
		if ts_cancelled(o.cancel_flag) {
			res.err = .Cancelled
			return
		}
		want_in := len(in_buf)
		if o.max_read_bytes > 0 {
			in_rem := o.max_read_bytes - res.bytes_read
			if in_rem <= 0 {
				if last_r == 0 && file_size > 0 && res.bytes_read >= file_size {
					break
				}
				res.cap_reached = true
				clear(&st.line_buf)
				st.line_overflow = false
				break
			}
			want_in = int(min(i64(len(in_buf)), in_rem))
		}
		n := posix.pread(fd, raw_data(in_buf[:]), uint(want_in), posix.off_t(pos))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			res.err = .Io_Error
			return
		}
		if n == 0 do break
		saw_any = true
		pos += i64(n)
		res.bytes_read += i64(n)
		if o.bytes_read_counter != nil do sync.atomic_add(o.bytes_read_counter, i64(n))

		input := zstd.In_Buffer{raw_data(in_buf[:]), uint(n), 0}
		for input.pos < input.size && st.keep_going {
			if ts_cancelled(o.cancel_flag) {
				res.err = .Cancelled
				return
			}
			output := zstd.Out_Buffer{raw_data(out_chunk[:]), len(out_chunk), 0}
			before_in, before_out := input.pos, output.pos
			r := zstd.decompress_stream(d, &output, &input)
			if zstd.is_error(r) != 0 {
				res.err = .Zstd_Corrupt
				return
			}
			last_r = r
			if output.pos > 0 {
				take := int(output.pos)
				hit_cap_now := false
				if o.max_out_bytes > 0 {
					rem := o.max_out_bytes - res.bytes_decoded
					if rem <= 0 {
						res.cap_reached = true
						st.keep_going = false
						clear(&st.line_buf)
						st.line_overflow = false
						break
					}
					if i64(output.pos) > rem {
						take = int(rem)
						hit_cap_now = true
					}
				}
				res.bytes_decoded += i64(take)
				st.total_out = res.bytes_decoded
				ts_feed_chunk(st, o, out_chunk[:take], 0, false)
				if hit_cap_now && st.keep_going {
					res.cap_reached = true
					st.keep_going = false
					clear(&st.line_buf)
					st.line_overflow = false
					break
				}
			}
			if input.pos == before_in && output.pos == before_out {
				res.err = .Zstd_Stalled
				return
			}
		}
	}

	if st.keep_going && !res.cap_reached && saw_any && last_r != 0 {
		res.err = .Zstd_Truncated
		return
	}
	if !o.require_newline && st.keep_going && !res.cap_reached && (len(st.line_buf) > 0 || st.line_overflow) {
		if st.line_mode == .Head && o.want_line != nil {
			head := string(st.line_buf[:min(len(st.line_buf), st.want_head)])
			st.line_mode = o.want_line(head, o.ud) ? .Keep : .Skip
		}
		ts_dispatch_line(st, o)
	}
}

// Opens path with O_NONBLOCK | O_CLOEXEC (+ optional O_NOFOLLOW), verifies S_ISREG,
// optional root containment, optional credential guard, and optional max-size refusal,
// then streams lines via transcript_stream_fd.
transcript_stream_path :: proc(
	path: string,
	open_opts: Transcript_Open_Opts,
	stream_opts: Transcript_Stream_Opts,
) -> (stamp: fsio.Disk_Stamp, res: Transcript_Stream_Result) {
	if path == "" {
		res.err = .Open_Failed
		return
	}
	flags := posix.O_Flags{.NONBLOCK, .CLOEXEC}
	if open_opts.nofollow do flags += {.NOFOLLOW}
	fd := posix.open(fsio.note_io_c(strings.clone_to_cstring(path, context.temp_allocator)), flags)
	if fd < 0 {
		res.err = .Open_Failed
		return
	}
	defer posix.close(fd)

	sb: posix.stat_t
	if posix.fstat(fd, &sb) != .OK || !posix.S_ISREG(sb.st_mode) || sb.st_size < 0 {
		res.err = .Not_Regular
		return
	}
	if root := open_opts.expect_root_real; root != "" {
		real := fsio.fd_real_path(fd)
		within := real == root || (strings.has_prefix(real, root) && len(real) > len(root) && real[len(root)] == '/')
		if real == "" || real != path || !within {
			res.err = .Open_Failed
			return
		}
	}
	if open_opts.check_cred {
		if open_opts.has_cred_snapshot {
			if fsio.cred_inode_match(u64(sb.st_dev), u64(sb.st_ino), open_opts.cred_ids) {
				res.err = .Open_Failed
				return
			}
		} else if open_opts.live_cred_fd == nil || open_opts.live_cred_fd(fd, u64(sb.st_dev), u64(sb.st_ino)) {
			res.err = .Open_Failed
			return
		}
	}
	stamp = fsio.stamp_of_stat(&sb)
	if open_opts.reject_over_size > 0 && stamp.size > open_opts.reject_over_size {
		res.err = .Too_Large
		return
	}
	if stamp.size == 0 {
		res.next_offset = stream_opts.start_offset
		return
	}
	so := stream_opts
	if so.file_size <= 0 do so.file_size = stamp.size
	res = transcript_stream_fd(fd, so)
	return
}
