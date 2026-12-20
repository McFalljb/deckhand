package core

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "../transcript"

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
		transcript.transcript_stream_test_fail_after_reads = 1
		role_err, dur_err := pi_parse_file(p, 1762941600, true, &turns)
		transcript.transcript_stream_test_fail_after_reads = 0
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

// Bridge check: transcript_stream_path injects live credential_fd when check_cred = true and
// has_cred_snapshot = false, and routes its open syscall through fsio.note_io_c into frame_io.
@(test)
transcript_core_bridge_live_cred_and_frame_io :: proc(t: ^testing.T) {
	dir := tk_dir(t, "tstream-bridge")
	tk_env(t, "HOME", dir)
	tk_env_unset(t, "PI_CODING_AGENT_DIR")

	ok_path := fmt.tprintf("%s/session.jsonl", dir)
	cred_path := fmt.tprintf("%s/.pi/agent/auth.json", dir)
	testing.expect(t, tk_write(ok_path, "{\"ok\":1}\n"))
	testing.expect(t, tk_write(cred_path, "{\"token\":\"secret\"}\n"))

	Count_State :: struct {
		lines: int,
	}
	cs: Count_State
	on_line :: proc(ud: rawptr, line: string, line_start_offset: i64, in_head: bool, total_out: i64, line_alloc: runtime.Allocator) -> bool {
		if len(line) > 0 do (^Count_State)(ud).lines += 1
		return true
	}

	when TEST_HOOKS {
		frame_io_take()
		{
			frame_io_scope("tstream-bridge")
			_, res := transcript_stream_path(ok_path, {check_cred = true, has_cred_snapshot = false}, {on_line = on_line, ud = &cs})
			testing.expect_value(t, res.err, Transcript_Stream_Err.None)
			testing.expect_value(t, cs.lines, 1)
		}
		testing.expect(t, frame_io_take().calls > 0, "transcript_stream_path open is accounted by frame_io")
	} else {
		_, res := transcript_stream_path(ok_path, {check_cred = true, has_cred_snapshot = false}, {on_line = on_line, ud = &cs})
		testing.expect_value(t, res.err, Transcript_Stream_Err.None)
		testing.expect_value(t, cs.lines, 1)
	}

	cs.lines = 0
	_, cred_res := transcript_stream_path(cred_path, {check_cred = true, has_cred_snapshot = false}, {on_line = on_line, ud = &cs})
	testing.expect_value(t, cred_res.err, Transcript_Stream_Err.Open_Failed)
	testing.expect_value(t, cs.lines, 0)
}
