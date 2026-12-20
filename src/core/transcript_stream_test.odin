package core

// Unit tests for shared bounded JSONL/zstd transcript streaming (transcript_stream.odin)
// and per-harness line decoders (transcript_pi/codex/claude/copilot.odin).
// Run with ODIN_TEST_TRACK_MEMORY=true to verify zero memory leaks.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import jg "../jsonguard"

@(test)
transcript_stream_check_invariants :: proc(t: ^testing.T) {
	// Valid plain result passes.
	ok_opts := Transcript_Stream_Opts{start_offset = 10, max_read_bytes = 100}
	ok_res := Transcript_Stream_Result{bytes_read = 50, bytes_decoded = 50, next_offset = 60}
	testing.expect_value(t, transcript_stream_check(ok_opts, ok_res), "")

	// Deliberate faults caught by O(1) checker.
	bad_neg := ok_res; bad_neg.bytes_read = -1
	testing.expect(t, transcript_stream_check(ok_opts, bad_neg) != "", "negative bytes_read caught")

	bad_mismatch := ok_res; bad_mismatch.bytes_decoded = 49
	testing.expect(t, transcript_stream_check(ok_opts, bad_mismatch) != "", "plain read/decoded mismatch caught")

	bad_zerr := ok_res; bad_zerr.err = .Zstd_Corrupt
	testing.expect(t, transcript_stream_check(ok_opts, bad_zerr) != "", "plain zstd err caught")

	bad_over := ok_res; bad_over.bytes_read = 101; bad_over.bytes_decoded = 101
	testing.expect(t, transcript_stream_check(ok_opts, bad_over) != "", "max_read_bytes violation caught")

	bad_zout := Transcript_Stream_Result{bytes_read = 10, bytes_decoded = 200}
	testing.expect(t, transcript_stream_check({is_zst = true, max_out_bytes = 100}, bad_zout) != "", "max_out_bytes violation caught")

	bad_cancel := ok_res; bad_cancel.err = .Cancelled
	testing.expect(t, transcript_stream_check(ok_opts, bad_cancel) != "", "cancelled without flag caught")

	bad_off := ok_res; bad_off.next_offset = 5
	testing.expect(t, transcript_stream_check(ok_opts, bad_off) != "", "next_offset regression caught")

	bad_line := ok_res; bad_line.max_line_emitted = 21
	testing.expect(t, transcript_stream_check({max_line_bytes = 20}, bad_line) != "", "emitted line over max_line_bytes caught")

	// Codex_Turn_Dedup invariant checker.
	testing.expect_value(t, codex_turn_dedup_check({}), "")
	testing.expect(t, codex_turn_dedup_check({last_paired = true}) != "", "paired without role caught")
	testing.expect(t, codex_turn_dedup_check({last_role = "system"}) != "", "invalid role caught")
	testing.expect(t, codex_turn_dedup_check({last_role = "user", last_len = -1}) != "", "negative len caught")
}

@(test)
transcript_stream_plain_bounds_offsets_and_prefilter :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-plain")
	p := fmt.tprintf("%s/sample.jsonl", dir)
	line1 := `{"type":"session","id":"s1","cwd":"/tmp/p"}`
	line2 := fmt.tprintf(`{{"type":"skip","body":"%s"}}`, strings.repeat("x", 120, context.temp_allocator))
	line3 := `{"type":"keep","v":"exact_cap"}`
	line4 := fmt.tprintf(`{{"type":"oversize","body":"%s"}}`, strings.repeat("y", 200, context.temp_allocator))
	line5 := `{"type":"keep","v":"after_overflow"}`
	content := strings.concatenate({line1, "\r\n", "\r\n", line2, "\n", line3, "\n", line4, "\n", line5}, context.temp_allocator)
	testing.expect(t, tk_write(p, content))

	Collect :: struct {
		lines:     [dynamic]string,
		offsets:   [dynamic]i64,
		overflows: int,
		gaps:      int,
		want_hits: int,
	}
	col := Collect{
		lines   = make([dynamic]string),
		offsets = make([dynamic]i64),
	}
	defer {
		for s in col.lines do delete(s)
		delete(col.lines)
		delete(col.offsets)
	}

	want_cb :: proc(head: string, ud: rawptr) -> bool {
		(^Collect)(ud).want_hits += 1
		return !strings.contains(head, `"type":"skip"`)
	}
	line_cb :: proc(ud: rawptr, line: string, off: i64, _: bool, _: i64, _: runtime.Allocator) -> bool {
		c := (^Collect)(ud)
		append(&c.lines, strings.clone(line))
		append(&c.offsets, off)
		return true
	}
	ov_cb :: proc(ud: rawptr, is_gap: bool) {
		c := (^Collect)(ud)
		if is_gap do c.gaps += 1
		else do c.overflows += 1
	}

	bytes_ctr: i64 = 0
	_, res := transcript_stream_path(p, {nofollow = true}, {
		max_line_bytes       = 80,
		trim_cr              = true,
		skip_empty           = true,
		per_line_arena       = true,
		want_line_head_bytes = 32,
		want_line            = want_cb,
		bytes_read_counter   = &bytes_ctr,
		on_line              = line_cb,
		on_overflow          = ov_cb,
		ud                   = &col,
	})
	testing.expect_value(t, res.err, Transcript_Stream_Err.None)
	testing.expect_value(t, bytes_ctr, i64(len(content)))
	testing.expect_value(t, col.overflows, 1) // line4 overflowed 80-byte cap; line2 was skipped early by want_line_head_bytes!
	testing.expect_value(t, col.gaps, 0)
	testing.expect(t, col.want_hits >= 4, "want_line predicate exercised")
	testing.expect_value(t, len(col.lines), 3)
	if len(col.lines) == 3 {
		testing.expect_value(t, col.lines[0], line1)
		testing.expect_value(t, col.lines[1], line3)
		testing.expect_value(t, col.lines[2], line5)
		testing.expect_value(t, col.offsets[0], i64(0))
		expected_l3_off := i64(len(line1) + 2 + 2 + len(line2) + 1)
		testing.expect_value(t, col.offsets[1], expected_l3_off)
	}

	// Resume from start_offset == col.offsets[1] with require_newline = true drops trailing incomplete line5.
	for s in col.lines do delete(s)
	clear(&col.lines)
	clear(&col.offsets)
	col.overflows = 0
	bytes_ctr = 0
	start_off := i64(len(line1) + 2 + 2 + len(line2) + 1)
	_, res2 := transcript_stream_path(p, {nofollow = true}, {
		start_offset       = start_off,
		max_line_bytes     = 80,
		require_newline    = true,
		trim_cr            = true,
		skip_empty         = true,
		bytes_read_counter = &bytes_ctr,
		on_line            = line_cb,
		on_overflow        = ov_cb,
		ud                 = &col,
	})
	testing.expect_value(t, res2.err, Transcript_Stream_Err.None)
	testing.expect_value(t, bytes_ctr, i64(len(content)) - start_off)
	testing.expect_value(t, len(col.lines), 1)
	testing.expect_value(t, col.overflows, 1)
	if len(col.lines) == 1 {
		testing.expect_value(t, col.lines[0], line3)
	}
	expected_next := start_off + i64(len(line3) + 1 + len(line4) + 1)
	testing.expect_value(t, res2.next_offset, expected_next)

	// max_read_bytes stops cleanly with cap_reached = true and never reads past cap.
	for s in col.lines do delete(s)
	clear(&col.lines)
	bytes_ctr = 0
	_, res3 := transcript_stream_path(p, {nofollow = true}, {
		max_read_bytes     = i64(len(line1) + 10),
		max_line_bytes     = 256,
		trim_cr            = true,
		skip_empty         = true,
		bytes_read_counter = &bytes_ctr,
		on_line            = line_cb,
		ud                 = &col,
	})
	testing.expect_value(t, res3.err, Transcript_Stream_Err.None)
	testing.expect(t, res3.cap_reached, "plain max_read_bytes sets cap_reached")
	testing.expect_value(t, bytes_ctr, i64(len(line1) + 10))
	testing.expect_value(t, len(col.lines), 1)
}

@(test)
transcript_stream_head_tail_and_cancel :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-ht")
	p := fmt.tprintf("%s/big.jsonl", dir)
	sb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 200 {
		fmt.sbprintf(&sb, `{{"idx":%03d,"pad":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}` + "\n", i)
	}
	raw := strings.to_string(sb)
	testing.expect(t, tk_write(p, raw))

	HT :: struct {
		head_n, tail_n, gaps: int,
		first_line, last_line: string,
	}
	ht: HT
	defer {
		delete(ht.first_line)
		delete(ht.last_line)
	}
	ht_line :: proc(ud: rawptr, line: string, _: i64, in_head: bool, _: i64, _: runtime.Allocator) -> bool {
		c := (^HT)(ud)
		if in_head {
			c.head_n += 1
			if c.first_line == "" do c.first_line = strings.clone(line)
		} else {
			c.tail_n += 1
			delete(c.last_line)
			c.last_line = strings.clone(line)
		}
		return true
	}
	ht_ov :: proc(ud: rawptr, is_gap: bool) {
		if is_gap do (^HT)(ud).gaps += 1
	}

	_, res := transcript_stream_path(p, {nofollow = true}, {
		head_tail   = true,
		head_bytes  = 256,
		tail_bytes  = 256,
		on_line     = ht_line,
		on_overflow = ht_ov,
		ud          = &ht,
	})
	testing.expect_value(t, res.err, Transcript_Stream_Err.None)
	testing.expect(t, res.partial_scan, "head_tail marks partial_scan")
	testing.expect_value(t, ht.gaps, 1)
	testing.expect(t, ht.head_n > 0 && ht.tail_n > 0, "both head and tail lines streamed")
	testing.expect(t, res.bytes_read <= 512, "read bounded by head_bytes + tail_bytes")
	testing.expect(t, strings.contains(ht.first_line, `"idx":000`), ht.first_line)
	testing.expect(t, strings.contains(ht.last_line, `"idx":199`), ht.last_line)

	// Cancellation flag aborts immediately with .Cancelled.
	cancelled := true
	_, cres := transcript_stream_path(p, {nofollow = true}, {
		cancel_flag = &cancelled,
		on_line     = ht_line,
		ud          = &ht,
	})
	testing.expect_value(t, cres.err, Transcript_Stream_Err.Cancelled)
	testing.expect_value(t, cres.bytes_read, i64(0))
}

@(test)
transcript_stream_zstd_valid_caps_bombs_and_cancel :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-zst")

	// Valid fixtures (good + 8 MiB window) decode cleanly.
	for fx in ([][]u8{#load("../../tests/codex-zst/good.jsonl.zst"), #load("../../tests/codex-zst/window-8m.jsonl.zst")}) {
		zp := fmt.tprintf("%s/good.jsonl.zst", dir)
		testing.expect(t, os.write_entire_file(zp, fx) == nil)
		count := 0
		cb :: proc(ud: rawptr, _: string, _: i64, _: bool, _: i64, _: runtime.Allocator) -> bool {
			(^int)(ud)^ += 1
			return true
		}
		_, res := transcript_stream_path(zp, {nofollow = true}, {
			is_zst         = true,
			max_read_bytes = 2 * 1024 * 1024,
			max_out_bytes  = 2 * 1024 * 1024,
			on_line        = cb,
			ud             = &count,
		})
		testing.expect_value(t, res.err, Transcript_Stream_Err.None)
		testing.expect(t, count >= 1 && res.bytes_decoded > 0, "decoded valid zstd fixture")
		_ = os.remove(zp)
	}

	// Bomb / corrupt / truncated fixtures refused cleanly with explicit error codes.
	Bad_Case :: struct {
		name: string,
		data: []u8,
		err:  Transcript_Stream_Err,
	}
	bad_cases := []Bad_Case{
		{"huge-window", #load("../../tests/codex-zst/huge-window.jsonl.zst"), .Zstd_Corrupt},
		{"garbage", #load("../../tests/codex-zst/garbage.jsonl.zst"), .Zstd_Corrupt},
		{"garbage-magic", #load("../../tests/codex-zst/garbage-magic.jsonl.zst"), .Zstd_Corrupt},
		{"truncated", #load("../../tests/codex-zst/truncated.jsonl.zst"), .Zstd_Truncated},
	}
	for bc in bad_cases {
		bp := fmt.tprintf("%s/%s.jsonl.zst", dir, bc.name)
		testing.expect(t, os.write_entire_file(bp, bc.data) == nil)
		_, res := transcript_stream_path(bp, {nofollow = true}, {
			is_zst         = true,
			max_read_bytes = 1024 * 1024,
			max_out_bytes  = 1024 * 1024,
		})
		testing.expectf(t, res.err == bc.err, "%s: expected %v, got %v", bc.name, bc.err, res.err)
		_ = os.remove(bp)
	}

	// Output cap on valid multi-line zstd stream stops cleanly with cap_reached = true.
	sb := strings.builder_make(context.temp_allocator)
	for i in 0 ..< 40 {
		fmt.sbprintf(&sb, `{{"line":%d,"pad":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}` + "\n", i)
	}
	cap_p := fmt.tprintf("%s/cap.jsonl.zst", dir)
	testing.expect(t, os.write_entire_file(cap_p, test_zstd_wrap_raw(transmute([]u8)strings.to_string(sb), context.temp_allocator)) == nil)
	lines_seen := 0
	count_cb :: proc(ud: rawptr, _: string, _: i64, _: bool, _: i64, _: runtime.Allocator) -> bool {
		(^int)(ud)^ += 1
		return true
	}
	_, cap_res := transcript_stream_path(cap_p, {nofollow = true}, {
		is_zst         = true,
		max_read_bytes = 1024 * 1024,
		max_out_bytes  = 256,
		on_line        = count_cb,
		ud             = &lines_seen,
	})
	testing.expect_value(t, cap_res.err, Transcript_Stream_Err.None)
	testing.expect(t, cap_res.cap_reached, "zstd output cap triggers cap_reached")
	testing.expect(t, cap_res.bytes_decoded <= 256, "bytes_decoded respects max_out_bytes")
	testing.expect(t, lines_seen > 0 && lines_seen < 40, "partial prefix lines emitted")

	// Cancellation on zstd stream stops immediately.
	z_cancel := true
	_, zc_res := transcript_stream_path(cap_p, {nofollow = true}, {
		is_zst      = true,
		cancel_flag = &z_cancel,
	})
	testing.expect_value(t, zc_res.err, Transcript_Stream_Err.Cancelled)
}

@(test)
transcript_stream_security_guards :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-sec")
	real_file := fmt.tprintf("%s/real.jsonl", dir)
	sym_file := fmt.tprintf("%s/sym.jsonl", dir)
	sub_dir := fmt.tprintf("%s/sub", dir)
	testing.expect(t, tk_write(real_file, `{"ok":true}` + "\n"))
	_ = os.make_directory_all(sub_dir)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(real_file, context.temp_allocator), strings.clone_to_cstring(sym_file, context.temp_allocator)) == .OK)

	// Symlink refused under O_NOFOLLOW.
	_, sres := transcript_stream_path(sym_file, {nofollow = true}, {})
	testing.expect_value(t, sres.err, Transcript_Stream_Err.Open_Failed)

	// Directory refused by S_ISREG.
	_, dres := transcript_stream_path(sub_dir, {nofollow = true}, {})
	testing.expect_value(t, dres.err, Transcript_Stream_Err.Not_Regular)

	// Root containment refusal.
	_, rres := transcript_stream_path(real_file, {nofollow = true, expect_root_real = sub_dir}, {})
	testing.expect_value(t, rres.err, Transcript_Stream_Err.Open_Failed)

	// Oversized file refusal before reading.
	_, lres := transcript_stream_path(real_file, {nofollow = true, reject_over_size = 4}, {})
	testing.expect_value(t, lres.err, Transcript_Stream_Err.Too_Large)
	testing.expect_value(t, lres.bytes_read, i64(0))

	// Credential inode snapshot refusal before reading.
	st, ok_res := transcript_stream_path(real_file, {nofollow = true}, {})
	testing.expect_value(t, ok_res.err, Transcript_Stream_Err.None)
	cred_ids := [1]Cred_Id{{dev = st.dev, inode = st.inode}}
	_, cres := transcript_stream_path(real_file, {nofollow = true, check_cred = true, has_cred_snapshot = true, cred_ids = cred_ids[:]}, {})
	testing.expect_value(t, cres.err, Transcript_Stream_Err.Open_Failed)
	testing.expect_value(t, cres.bytes_read, i64(0))
}

@(test)
transcript_decoders_and_codex_dedup :: proc(t: ^testing.T) {
	// 1. Codex_Turn_Dedup: response_item <-> event_msg pairing, 3rd repeat kept, same-source repeat kept.
	dedup: Codex_Turn_Dedup
	testing.expect(t, !codex_turn_dedup_is_dup(&dedup, "user", "hello", false), "first response_item")
	testing.expect(t, codex_turn_dedup_is_dup(&dedup, "user", "hello", true), "paired event_msg deduped")
	testing.expect(t, !codex_turn_dedup_is_dup(&dedup, "user", "hello", false), "third identical starts new turn")
	testing.expect(t, !codex_turn_dedup_is_dup(&dedup, "user", "hello", false), "same-source repeat not deduped")
	testing.expect(t, !codex_turn_dedup_is_dup(&dedup, "assistant", "hello", true), "different role not deduped")
	testing.expect(t, codex_turn_dedup_is_dup(&dedup, "assistant", "hello", false), "reverse event_msg -> response_item deduped")
	testing.expect_value(t, codex_turn_dedup_check(dedup), "")

	parse_obj :: proc(t: ^testing.T, raw: string) -> json.Object {
		v, err := jg.parse(transmute([]u8)raw, .JSON, false, context.temp_allocator)
		testing.expectf(t, err == nil, "parse %s: %v", raw, err)
		o, ok := v.(json.Object)
		testing.expect(t, ok, raw)
		return o
	}

	// 2. Pi header + line decoder (including agyActual preference).
	hdr, _, hok := pi_transcript_decode_header_line(`{"type":"session","id":"p1","cwd":"/tmp/proj","provider":"anthropic","modelId":"claude-sonnet-4-5"}`)
	testing.expect(t, hok && hdr.valid && hdr.id == "p1" && hdr.cwd == "/tmp/proj" && hdr.model == "anthropic/claude-sonnet-4-5")

	pi_ev := pi_transcript_decode_line(parse_obj(t, `{"type":"message","message":{"role":"assistant","provider":"antigravity","model":"gemini-3","content":[{"type":"text","text":"Hi"},{"type":"toolCall","id":"c1","name":"bash","arguments":{"cmd":"ls"}}],"usage":{"input":10,"output":5,"cacheRead":2,"agyActual":{"input":100,"output":50},"cost":{"total":0.25}}}}`))
	testing.expect_value(t, pi_ev.kind, Pi_Line_Kind.Message)
	testing.expect_value(t, pi_ev.text, "Hi")
	testing.expect_value(t, len(pi_ev.tool_calls), 1)
	testing.expect(t, pi_ev.usage.present && pi_ev.usage.input == 100 && pi_ev.usage.output == 50 && pi_ev.usage.cache_read == 2 && pi_ev.usage.cost_total == 0.25)

	// 3. Codex line decoder (subagent object source + token_count).
	cx_sub := codex_transcript_decode_line(parse_obj(t, `{"type":"session_meta","payload":{"id":"id1","cwd":"/tmp/p","source":{"subagent":"worker"}}}`))
	testing.expect(t, cx_sub.kind == .Session_Meta && cx_sub.is_subagent && !cx_sub.source_is_string)
	cx_tok := codex_transcript_decode_line(parse_obj(t, `{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":12,"output_tokens":34,"cached_input_tokens":56}}}}`))
	testing.expect(t, cx_tok.kind == .Token_Count && cx_tok.has_tokens && cx_tok.input_tokens == 12 && cx_tok.output_tokens == 34 && cx_tok.cached_input_tokens == 56)

	// 4. Claude line decoder (thinking + usage + tool_use + provenance).
	cl_ev := claude_transcript_decode_line(parse_obj(t, `{"type":"assistant","cwd":"/tmp/c","isSidechain":false,"costUSD":0.1,"message":{"id":"m1","role":"assistant","content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"Done"},{"type":"tool_use","id":"t1","name":"Read","input":{"path":"a"}}],"usage":{"input_tokens":5,"output_tokens":7,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}}`))
	testing.expect(t, cl_ev.kind == .Message && cl_ev.has_thinking && cl_ev.text == "Done" && len(cl_ev.tool_uses) == 1)
	testing.expect(t, cl_ev.usage.present && cl_ev.usage.input_tokens == 5 && cl_ev.usage.output_tokens == 7 && cl_ev.usage.cache_read == 3 && cl_ev.usage.cache_creation == 2 && cl_ev.usage.cost_usd == 0.1)

	// 5. Copilot line decoder (subagent parentToolCallId skipped, top-level assistant kept).
	cp_sub, ok_sub := copilot_transcript_decode_line(parse_obj(t, `{"type":"assistant.message","data":{"parentToolCallId":"call-9","content":"subagent noise"}}`))
	testing.expect(t, ok_sub && cp_sub.kind == .Unknown, "subagent reply skipped")
	cp_top, ok_top := copilot_transcript_decode_line(parse_obj(t, `{"type":"assistant.message","data":{"model":"gpt-5","content":"  Top answer  "}}`))
	testing.expect(t, ok_top && cp_top.kind == .Assistant_Message && cp_top.model == "gpt-5" && cp_top.text == "Top answer")
}

// P2 #3 regression: want_line_head_bytes > max_line_bytes must never bypass overflow detection.
@(test)
transcript_stream_prefilter_head_exceeding_max_line_overflows :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-head-cap")
	p := fmt.tprintf("%s/lines.jsonl", dir)
	short_want := `{"keep":1}`                                                       // 10 bytes <= 20
	long_want := `{"keep":2,"pad":"123456789012345678901234567890"}`                  // 49 bytes > 20
	long_skip := `{"drop":3,"pad":"123456789012345678901234567890"}`                  // 49 bytes > 20, rejected by head
	raw := strings.concatenate({short_want, "\n", long_want, "\n", long_skip, "\n"}, context.temp_allocator)
	testing.expect(t, tk_write(p, raw))

	State :: struct {
		emitted:   [dynamic]string,
		overflows: int,
	}
	st := State{emitted = make([dynamic]string)}
	defer {
		for s in st.emitted do delete(s)
		delete(st.emitted)
	}
	want_cb :: proc(head: string, _: rawptr) -> bool {
		return strings.contains(head, `"keep"`)
	}
	line_cb :: proc(ud: rawptr, line: string, _: i64, _: bool, _: i64, _: runtime.Allocator) -> bool {
		append(&(^State)(ud).emitted, strings.clone(line))
		return true
	}
	ov_cb :: proc(ud: rawptr, is_gap: bool) {
		if !is_gap do (^State)(ud).overflows += 1
	}

	_, res := transcript_stream_path(p, {nofollow = true}, {
		max_line_bytes       = 20,
		want_line_head_bytes = 64, // deliberately larger than max_line_bytes
		want_line            = want_cb,
		on_line              = line_cb,
		on_overflow          = ov_cb,
		ud                   = &st,
	})
	testing.expect_value(t, res.err, Transcript_Stream_Err.None)
	testing.expect_value(t, len(st.emitted), 1)
	if len(st.emitted) == 1 {
		testing.expect_value(t, st.emitted[0], short_want)
	}
	testing.expect_value(t, st.overflows, 1) // long_want overflowed; long_skip was dropped in head
	testing.expect_value(t, res.lines_overflowed, i64(1))
	testing.expect_value(t, res.max_line_emitted, len(short_want))
}

// P1 #1 regression: compressed Codex .jsonl.zst with valid opening turns followed by a giant
// overflowing final line crossing max_fts must suppress FTS chunks cleanly.
@(test)
transcript_stream_codex_zst_oversized_tail_suppresses_fts :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-zst-fts")
	old_fts, old_st := memory_max_transcript_bytes, memory_max_stats_stream_bytes
	memory_max_transcript_bytes, memory_max_stats_stream_bytes = 2048, 256 * 1024
	defer {
		memory_max_transcript_bytes, memory_max_stats_stream_bytes = old_fts, old_st
	}

	iso := "2026-11-12T10:00:00Z"
	sid := "01a1d0d6-5353-7ff3-9308-ff91070ad59a"
	giant_pad := strings.repeat("Z", CLAUDE_DISK_CHUNK + 256, context.temp_allocator)
	sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&sb, `{{"type":"session_meta","timestamp":%q,"payload":{{"id":%q,"cwd":%q,"source":"cli","model":"gpt-5.4"}}}}` + "\n", iso, sid, dir)
	fmt.sbprintf(&sb, `{{"type":"response_item","timestamp":%q,"payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Opening turn before giant overflowing tail"}}]}}}` + "\n", iso)
	fmt.sbprintf(&sb, `{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call_output","call_id":"c1","output":"%s"}}}}` + "\n", iso, giant_pad)

	zp := fmt.tprintf("%s/rollout-2026-11-12T10-00-00-%s.jsonl.zst", dir, sid)
	testing.expect(t, os.write_entire_file(zp, test_zstd_wrap_raw(transmute([]u8)strings.to_string(sb), context.temp_allocator)) == nil)

	chunks, _, _, _, stats, ok := memory_chunk_codex_transcript(
		{path = fs_real(zp), root_real = fs_real(dir), kind = "transcript", harness = "codex", mtime_ns = 1_700_000_000_000_000_000},
		context.temp_allocator,
		has_cred_snapshot = true,
	)
	testing.expect(t, ok, "zstd stream completes as stats-only scan")
	testing.expect(t, stats.valid && stats.model == "gpt-5.4", "metadata and stats preserved")
	testing.expect_value(t, stats.skipped_oversized_lines, 1)
	testing.expect_value(t, len(chunks), 0)
	testing.expect(t, !stats.chunks_complete, "chunks_complete must be false when FTS suppressed")
}

// P1 #2 regression: mid-stream read error in pi_parse_file rolls back partially appended turns
// and frees their heap strings (all-or-nothing semantics, zero leaks).
@(test)
transcript_stream_usage_pi_rolls_back_partial_turns_on_error :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-pi-rb")
	p := fmt.tprintf("%s/2026-11-12T10-00-00Z_s1.jsonl", dir)
	sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&sb, `{{"type":"session","id":"s1","cwd":%q,"timestamp":"2026-11-12T10:00:00Z"}}` + "\n", dir)
	fmt.sbprintf(&sb, `{{"type":"message","timestamp":"2026-11-12T10:00:05Z","message":{{"role":"assistant","provider":"anthropic","model":"claude-sonnet-4-5","timestamp":1762941605000,"usage":{{"input":100,"output":50,"cacheRead":10,"cacheWrite":5,"cost":{{"total":0.05}}}}}}}}` + "\n")
	// Pad past TRANSCRIPT_STREAM_CHUNK (32 KiB) so reading takes at least 2 pread calls.
	pad := strings.repeat("p", 1024, context.temp_allocator)
	for i in 0 ..< 40 {
		fmt.sbprintf(&sb, `{{"type":"custom","customType":"pad","data":{{"i":%d,"s":"%s"}}}}` + "\n", i, pad)
	}
	testing.expect(t, tk_write(p, strings.to_string(sb)))

	heap := runtime.heap_allocator()
	turns := make([dynamic]Pi_Usage_Turn, heap)
	defer {
		for tr in turns {
			delete(tr.provider, heap)
			delete(tr.model, heap)
			delete(tr.agent_role, heap)
		}
		delete(turns)
	}
	// Pre-populate a sentinel entry to verify rollback preserves existing entries.
	append(&turns, Pi_Usage_Turn{provider = strings.clone("sentinel", heap), model = strings.clone("m0", heap), input = 7})

	// 1. Inject mid-stream I/O error after chunk 1 (which already parsed and appended the usage turn).
	when TEST_HOOKS {
		transcript_stream_test_fail_after_reads = 1
		role_err, dur_err := pi_parse_file(p, 1762941600, true, &turns)
		transcript_stream_test_fail_after_reads = 0
		testing.expect_value(t, role_err, "")
		testing.expect_value(t, dur_err, i64(0))
		testing.expect_value(t, len(turns), 1)
		testing.expect_value(t, turns[0].provider, "sentinel")
	}

	// 2. Without fault injection, the exact same file parses the turn cleanly.
	role_ok, _ := pi_parse_file(p, 1762941600, true, &turns)
	defer delete(role_ok, heap)
	testing.expect_value(t, len(turns), 2)
	testing.expect_value(t, turns[0].provider, "sentinel")
	testing.expect_value(t, turns[1].provider, "anthropic")
	testing.expect_value(t, turns[1].input, i64(100))
	testing.expect_value(t, turns[1].agent_role, role_ok)
}
