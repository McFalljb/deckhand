package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"

@(test)
exposure_log_record_stats_privacy_and_permissions :: proc(t: ^testing.T) {
	root, err := os.make_directory_temp("", "deckhand-exp-basic-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	mdir := fmt.tprintf("%s/metrics", root)
	exposure_log_reset(mdir)
	defer exposure_log_reset("")

	now := time.time_to_unix(time.now())

	// Invalid kind or empty id are refused.
	testing.expect(t, !exposure_log_record("mem_a1b2c3d4", "invalid_kind", "s1", "pi", "/repo", "prompt", now), "invalid kind refused")
	testing.expect(t, !exposure_log_record("", "memory", "s1", "pi", "/repo", "prompt", now), "empty id refused")

	// Record valid memory, skill, and policy exposures at various timestamps.
	testing.expect(t, exposure_log_record("mem_a1b2c3d4", "memory", "sess-1", "pi", "/repo/app", "prompt", now - 2 * 86400), "record mem 1")
	testing.expect(t, exposure_log_record("mem_a1b2c3d4", "memory", "sess-2", "claude", "/repo/app", "post_tool_error", now - 1 * 86400), "record mem 2")
	testing.expect(t, exposure_log_record("deploy-check", "skill", "sess-2", "codex", "/repo/app", "pre_tool_use", now - 3 * 86400), "record skill")
	testing.expect(t, exposure_log_record("pol_err3", "policy", "sess-3", "pi", "/repo/alice@example.com/secret-sk-ant-api03-abcdefghijklmnopqrstuvwxyz123456", "", now - 20 * 86400), "record policy 20d")
	testing.expect(t, exposure_log_record("mem_old99999", "memory", "sess-0", "pi", "/repo/app", "prompt", now - 75 * 86400), "record old 75d")

	// Verify file exists with strict 0600 permissions.
	p := exposure_log_path(context.temp_allocator)
	st: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(p, context.temp_allocator), &st) == .OK, "lstat exposure log")
	perms := st.st_mode & (posix.S_IRWXU | posix.S_IRWXG | posix.S_IRWXO)
	testing.expect_value(t, perms, posix.mode_t{.IRUSR, .IWUSR})

	// Verify privacy invariants: ONLY the 8 allowed keys, ZERO prompt field, ZERO raw session_id, secrets/emails redacted.
	raw_bytes, rerr := os.read_entire_file(p, context.temp_allocator)
	testing.expectf(t, rerr == nil, "read exposure log: %v", rerr)
	raw := string(raw_bytes)
	testing.expect(t, !strings.contains(raw, `"prompt":`), "exposure log must NEVER contain a prompt field")
	testing.expect(t, !strings.contains(raw, `"session_id":`), "exposure log must NEVER write raw session_id field")
	testing.expect(t, !strings.contains(raw, "sess-1"), "raw session id must NEVER appear in JSONL")
	testing.expect(t, !strings.contains(raw, "alice@example.com"), "email in metadata must be redacted")
	testing.expect(t, !strings.contains(raw, "sk-ant-api03-"), "API key in metadata must be redacted")

	lines := strings.split_lines(strings.trim_space(raw), context.temp_allocator)
	testing.expect_value(t, len(lines), 5)
	for ln in lines {
		o, ok := memory_parse_jsonl_object(ln, context.temp_allocator)
		if !testing.expectf(t, ok, "valid json line: %s", ln) do continue
		testing.expect_value(t, len(o), 8)
		for k in ([8]string{"ts", "id", "kind", "session_hash", "holdout", "harness", "project_root", "trigger"}) {
			testing.expectf(t, k in o, "missing key %s in %s", k, ln)
		}
	}
	// Empty trigger defaults to "prompt".
	o4, ok4 := memory_parse_jsonl_object(lines[3], context.temp_allocator)
	if testing.expect(t, ok4, "parse line 4") {
		testing.expect_value(t, string(o4["trigger"].(json.String)), "prompt")
	}

	// 7-day window stats: mem_a1b2c3d4 (2) + deploy-check (1) = 3 total.
	stats_7, total_7 := exposure_log_stats(7, context.temp_allocator, now)
	testing.expect_value(t, total_7, 3)
	testing.expect_value(t, stats_7["mem_a1b2c3d4"].hits, 2)
	testing.expect_value(t, stats_7["mem_a1b2c3d4"].last_ts, now - 1 * 86400)
	testing.expect_value(t, stats_7["mem_a1b2c3d4"].kind, "memory")
	testing.expect_value(t, stats_7["deploy-check"].hits, 1)
	testing.expect_value(t, stats_7["deploy-check"].kind, "skill")
	testing.expect(t, !("pol_err3" in stats_7), "20d entry excluded from 7d stats")
	testing.expect(t, !("mem_old99999" in stats_7), "75d entry excluded from 7d stats")

	// 60-day window stats: includes pol_err3 (20d), excludes mem_old99999 (75d).
	stats_60, total_60 := exposure_log_stats(60, context.temp_allocator, now)
	testing.expect_value(t, total_60, 4)
	testing.expect_value(t, stats_60["pol_err3"].hits, 1)
	testing.expect(t, !("mem_old99999" in stats_60), "75d entry excluded from 60d stats")

	// Symlink safety: replace log with symlink -> record refused, stats return empty.
	victim := fmt.tprintf("%s/victim.txt", root)
	_ = os.write_entire_file(victim, transmute([]u8)string("do not touch"))
	_ = os.remove(p)
	testing.expect(t, posix.symlink(strings.clone_to_cstring(victim, context.temp_allocator), strings.clone_to_cstring(p, context.temp_allocator)) == .OK, "plant symlink")
	testing.expect(t, !exposure_log_record("mem_symlink1", "memory", "s", "pi", "/r", "prompt", now), "symlink log must be refused")
	vbytes, _ := os.read_entire_file(victim, context.temp_allocator)
	testing.expect_value(t, string(vbytes), "do not touch")
	s_sym, tot_sym := exposure_log_stats(7, context.temp_allocator, now)
	testing.expect_value(t, tot_sym, 0)
	testing.expect_value(t, len(s_sym), 0)
}

@(test)
exposure_log_bounded_rotation_keeps_recent_90d :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-exp-rot-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	mdir := fmt.tprintf("%s/metrics", root)
	exposure_log_reset(mdir)
	defer exposure_log_reset("")

	// Small deterministic cap (2 KiB) to test auto-compaction without writing 2 MiB.
	exposure_log_max_bytes = 2048
	now := time.time_to_unix(time.now())

	// Seed old records (> 90 days ago), a 40d record (within 90d), and 5d records (within 7d),
	// then trigger compaction with fresh records so >90d records are pruned and early 5d records
	// are burst-trimmed from the raw log.
	for i in 0 ..< 14 {
		ok := exposure_log_record(fmt.tprintf("mem_old%04d", i), "memory", "sess-old", "pi", "/repo/old-project-path", "prompt", now - 120 * 86400 + i64(i))
		testing.expect(t, ok, "seed old record")
	}
	testing.expect(t, exposure_log_record("mem_mid0040", "memory", "sess-mid", "pi", "/repo/mid-project-path", "prompt", now - 40 * 86400), "seed 40d record")
	for i in 0 ..< 3 {
		ok := exposure_log_record(fmt.tprintf("mem_rec%04d", i), "memory", "sess-recent", "claude", "/repo/recent", "prompt", now - 5 * 86400 + i64(i))
		testing.expect(t, ok, "seed recent record")
	}
	// Trigger compaction with fresh records (enough to also size-trim mem_mid0040 and mem_rec0000 from raw log).
	for i in 0 ..< 18 {
		ok := exposure_log_record(fmt.tprintf("mem_new%04d", i), "skill", "sess-new", "codex", "/repo/new-project-path-for-burst-trim", "post_tool_error", now - 20 + i64(i))
		testing.expect(t, ok, "trigger compaction record")
	}

	p := exposure_log_path(context.temp_allocator)
	fi, serr := os.stat(p, context.temp_allocator)
	testing.expectf(t, serr == nil, "stat rotated log: %v", serr)
	testing.expectf(t, fi.size <= exposure_log_max_bytes, "compacted file must stay <= %d bytes, got %d", exposure_log_max_bytes, fi.size)

	// Verify exposure-summary.jsonl:
	// 1. Exists on disk.
	// 2. {"type":"meta","first_log_ts":...} is emitted LAST so tail-reads never chop off first_log_ts.
	// 3. >90d stale last_seen entries (mem_old0000) are pruned from exposure-summary.jsonl on save.
	// 4. <=90d entries (mem_mid0040, mem_rec0000) ARE preserved even when trimmed from raw log.
	sum_p := exposure_summary_path(context.temp_allocator)
	testing.expect(t, os.is_file(sum_p), "exposure-summary.jsonl persisted on compaction")
	sum_bytes, sum_err := os.read_entire_file(sum_p, context.temp_allocator)
	testing.expectf(t, sum_err == nil, "read exposure-summary.jsonl: %v", sum_err)
	sum_lines := strings.split_lines(strings.trim_space(string(sum_bytes)), context.temp_allocator)
	testing.expect(t, len(sum_lines) >= 2, "summary should contain seen lines plus meta line")
	if len(sum_lines) > 0 {
		last_o, last_ok := memory_parse_jsonl_object(sum_lines[len(sum_lines) - 1], context.temp_allocator)
		testing.expect(t, last_ok, "last summary line parses as JSON")
		if last_ok {
			testing.expect_value(t, string(last_o["type"].(json.String)), "meta")
		}
	}
	testing.expect(t, !strings.contains(string(sum_bytes), "mem_old0000"), ">90d stale last_seen entry must be pruned on save")
	testing.expect(t, strings.contains(string(sum_bytes), "mem_mid0040"), "40d entry must be preserved in summary")
	testing.expect(t, strings.contains(string(sum_bytes), "mem_rec0000"), "5d entry must be preserved in summary")

	// All >90d old entries were pruned from raw log; recent entries are preserved!
	stats_all, _ := exposure_log_stats(0, context.temp_allocator, now)
	testing.expect(t, !("mem_old0000" in stats_all), "120d-old entry must be trimmed on compaction")
	testing.expect(t, "mem_new0017" in stats_all, "latest entry must be retained after compaction")

	// Cold reload from disk MUST preserve first_log_ts (120d ago) and <=90d last_seen (even burst-trimmed ones),
	// while keeping >90d stale entries pruned, and warm reads do 0 disk reads!
	exposure_log_invalidate_cache_for_test()
	reads_before := exposure_log_disk_reads_for_test()
	flt, seen := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, flt, now - 120 * 86400)
	testing.expect(t, !("mem_old0000" in seen), ">90d stale entry stays pruned after cold reload")
	testing.expect_value(t, seen["mem_mid0040"], now - 40 * 86400)
	testing.expect_value(t, seen["mem_rec0000"], now - 5 * 86400)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_before + 1)

	// Unified 7d counting: exposure_log_hits_cached(7, now) MUST equal exposure_log_stats(7, ..., now)
	// even after burst compaction trimmed mem_rec0000 from raw log!
	hits_cached_7 := exposure_log_hits_cached(7, now)
	stats_7, total_7 := exposure_log_stats(7, context.temp_allocator, now)
	testing.expect_value(t, hits_cached_7, total_7)
	testing.expect(t, "mem_rec0000" in stats_7, "burst-trimmed 5d entry still counted via summary fallback")

	// Subsequent warm calls perform ZERO disk reads.
	_ = exposure_log_hits_cached(7, now)
	_, _ = exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_before + 1)
}

@(test)
exposure_log_summary_save_failure_does_not_brick_logging :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-exp-sumfail-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	mdir := fmt.tprintf("%s/metrics", root)
	os.make_directory_all(mdir)
	// Make exposure-summary.jsonl a directory so memory_write_atomic fails deterministically.
	os.make_directory_all(fmt.tprintf("%s/%s", mdir, EXPOSURE_SUMMARY_FILENAME))

	exposure_log_reset(mdir)
	defer exposure_log_reset("")
	exposure_log_max_bytes = 512

	now := time.time_to_unix(time.now())
	// Record initial old entry + enough fresh entries to exceed both max_bytes (512) and soft_cap (1024).
	testing.expect(t, exposure_log_record("mem_keep0001", "memory", "s0", "pi", "/repo/a", "prompt", now - 100 * 86400), "seed old entry")
	gen_before := exposure_log_gen()
	for i in 0 ..< 16 {
		ok := exposure_log_record(fmt.tprintf("mem_live%04d", i), "memory", "s-live", "claude", "/repo/project-long-name", "prompt", now - 30 + i64(i))
		testing.expectf(t, ok, "exposure_log_record must NOT brick when summary save fails (i=%d)", i)
	}
	testing.expect(t, exposure_log_gen() > gen_before, "exposure_log_gen keeps advancing")

	// Raw log on disk was NOT truncated (mem_keep0001 preserved) and stayed within soft cap (<= 2x max_bytes).
	p := exposure_log_path(context.temp_allocator)
	raw_bytes, rerr := os.read_entire_file(p, context.temp_allocator)
	testing.expectf(t, rerr == nil, "read raw log: %v", rerr)
	testing.expect(t, strings.contains(string(raw_bytes), "mem_keep0001"), "raw log must NOT be truncated when summary save fails")
	testing.expectf(t, i64(len(raw_bytes)) <= exposure_log_max_bytes * 2, "raw log respects 2x soft cap, got %d", len(raw_bytes))

	// Live in-memory telemetry tracks ALL 16 new exposures even past soft cap!
	testing.expect_value(t, exposure_log_hits_cached(7, now), 16)
	flt, seen := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, flt, now - 100 * 86400)
	testing.expect_value(t, seen["mem_live0015"], now - 30 + 15)
}

@(test)
exposure_holdout_bucket_determinism_and_distribution :: proc(t: ^testing.T) {
	// Edge cases: empty session_key, empty entry_id, or pct <= 0 never hold out.
	testing.expect(t, !exposure_is_holdout("", "mem_a1b2c3d4"), "empty session_key must return false")
	testing.expect(t, !exposure_is_holdout("sess-1", ""), "empty entry_id must return false")
	testing.expect(t, !exposure_is_holdout("sess-1", "mem_a1b2c3d4", 0), "pct=0 must return false")
	testing.expect(t, !exposure_is_holdout("sess-1", "mem_a1b2c3d4", -5), "pct<0 must return false")
	testing.expect(t, exposure_is_holdout("sess-1", "mem_a1b2c3d4", 100), "pct=100 must return true")

	// Determinism & ~15% distribution across 1000 sessions.
	holdouts := 0
	for i in 0 ..< 1000 {
		sk := fmt.tprintf("session-uuid-%04d", i)
		first := exposure_is_holdout(sk, "mem_holdout01")
		// Repeated calls for the same (session_key, entry_id) never flip mid-session.
		for _ in 0 ..< 5 {
			testing.expect_value(t, exposure_is_holdout(sk, "mem_holdout01"), first)
		}
		if first do holdouts += 1
	}
	// Expected ~150 out of 1000 (3-sigma is +/-34; check conservative 100..200 band).
	testing.expectf(t, holdouts >= 100 && holdouts <= 200, "expected ~15%% holdout (100..200/1000), got %d", holdouts)
}

@(test)
exposure_session_hash_privacy_and_attribution_snapshot :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-exp-attr-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	mdir := fmt.tprintf("%s/metrics", root)
	exposure_log_reset(mdir)
	defer exposure_log_reset("")

	now := time.time_to_unix(time.now())

	// Record exposed & holdout sessions with sensitive raw session_key values.
	raw_exp_1 := "/Users/alice/private-transcript-exp-001.jsonl"
	raw_exp_2 := "/Users/alice/private-transcript-exp-002.jsonl"
	raw_hold_1 := "/Users/alice/private-transcript-hold-001.jsonl"
	raw_old := "/Users/alice/private-transcript-old-090.jsonl"

	// Duplicate exposures within the same session must deduplicate to 1 distinct session hash.
	testing.expect(t, exposure_log_record("mem_attr1111", "memory", "SHOULD_NOT_APPEAR", "pi", "/repo/a", "prompt", now - 2 * 86400, session_key = raw_exp_1, holdout = false))
	testing.expect(t, exposure_log_record("mem_attr1111", "memory", "SHOULD_NOT_APPEAR", "pi", "/repo/a", "prompt", now - 1 * 86400, session_key = raw_exp_1, holdout = false))
	testing.expect(t, exposure_log_record("mem_attr1111", "memory", "", "claude", "/repo/a", "post_tool_error", now - 3 * 86400, session_key = raw_exp_2, holdout = false))
	testing.expect(t, exposure_log_record("mem_attr1111", "memory", "", "codex", "/repo/a", "prompt", now - 4 * 86400, session_key = raw_hold_1, holdout = true))
	testing.expect(t, exposure_log_record("mem_attr1111", "memory", "", "pi", "/repo/a", "prompt", now - 75 * 86400, session_key = raw_old, holdout = false))

	// Privacy invariant: raw session keys and suppressed session_id NEVER appear in JSONL!
	p := exposure_log_path(context.temp_allocator)
	raw_bytes, rerr := os.read_entire_file(p, context.temp_allocator)
	testing.expectf(t, rerr == nil, "read exposure log: %v", rerr)
	raw_text := string(raw_bytes)
	testing.expect(t, !strings.contains(raw_text, "private-transcript-exp-001"), "raw exposed session_key must NEVER appear in JSONL")
	testing.expect(t, !strings.contains(raw_text, "private-transcript-hold-001"), "raw holdout session_key must NEVER appear in JSONL")
	testing.expect(t, !strings.contains(raw_text, "SHOULD_NOT_APPEAR"), "session_id must be suppressed when session_key is provided")

	h_exp_1 := exposure_session_hash(raw_exp_1, context.temp_allocator)
	h_exp_2 := exposure_session_hash(raw_exp_2, context.temp_allocator)
	h_hold_1 := exposure_session_hash(raw_hold_1, context.temp_allocator)
	testing.expect_value(t, len(h_exp_1), 16)
	testing.expect_value(t, len(h_hold_1), 16)
	testing.expect(t, strings.contains(raw_text, h_exp_1), "16-hex session_hash written for exposed session")
	testing.expect(t, strings.contains(raw_text, h_hold_1), "16-hex session_hash written for holdout session")
	testing.expect(t, strings.contains(raw_text, `"holdout":true`), "holdout:true written for control session")

	// Holdout control events must NOT inflate recall_hits_7d ("Helped N times this week").
	testing.expect_value(t, exposure_log_hits_cached(7, now), 3)

	// Warm attribution snapshot: 0 extra disk reads, exact distinct exposed/holdout sets over 60d, not truncated.
	reads_before := exposure_log_disk_reads_for_test()
	snap, trunc := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	testing.expect_value(t, trunc, false)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_before)
	attr, has := snap["mem_attr1111"]
	if testing.expect(t, has, "mem_attr1111 present in attribution snapshot") {
		testing.expect_value(t, len(attr.exposed_sessions), 2)
		testing.expect_value(t, len(attr.holdout_sessions), 1)
		if len(attr.holdout_sessions) == 1 {
			testing.expect_value(t, attr.holdout_sessions[0], h_hold_1)
		}
		found_1, found_2 := false, false
		for sh in attr.exposed_sessions {
			if sh == h_exp_1 do found_1 = true
			if sh == h_exp_2 do found_2 = true
		}
		testing.expect(t, found_1 && found_2, "both exposed session hashes present (75d old excluded)")
	}

	// Cold reload from disk preserves exact attribution snapshot and subsequent warm reads do 0 disk reads.
	exposure_log_invalidate_cache_for_test()
	reads_cold := exposure_log_disk_reads_for_test()
	snap_cold, trunc_cold := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	testing.expect_value(t, trunc_cold, false)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_cold + 1)
	attr_cold, has_cold := snap_cold["mem_attr1111"]
	if testing.expect(t, has_cold, "cold reload preserves attribution") {
		testing.expect_value(t, len(attr_cold.exposed_sessions), 2)
		testing.expect_value(t, len(attr_cold.holdout_sessions), 1)
	}
	_, _ = exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_cold + 1)

	// Legacy JSONL line backward compatibility: old `"session_id"` without `"session_hash"` still hashes on load,
	// AND compaction scrubs the raw `"session_id"` key into `"session_hash"`.
	legacy_line := fmt.tprintf(`{{"ts":%d,"id":"mem_legacy01","kind":"memory","session_id":"legacy-sess-9","harness":"pi","project_root":"/repo","trigger":"prompt"}}`+"\n", now - 3600)
	cur_raw, _ := os.read_entire_file(p, context.temp_allocator)
	combined := strings.concatenate({string(cur_raw), legacy_line}, context.temp_allocator)
	_ = os.write_entire_file(p, transmute([]u8)combined)
	exposure_log_invalidate_cache_for_test()
	snap_leg, _ := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	attr_leg, has_leg := snap_leg["mem_legacy01"]
	if testing.expect(t, has_leg, "legacy session_id line must hydrate cleanly") && len(attr_leg.exposed_sessions) == 1 {
		testing.expect_value(t, attr_leg.exposed_sessions[0], exposure_session_hash("legacy-sess-9", context.temp_allocator))
	}

	// Holdout-only entry MUST update last_seen (protecting it from false 60d decay) while staying
	// excluded from recall_hits_7d and exposure_log_stats, both warm and after compaction + cold reload!
	hold_only_ts := now - 2 * 86400
	testing.expect(t, exposure_log_record("mem_holdonly", "memory", "", "claude", "/repo/a", "prompt", hold_only_ts, session_key = "hold-only-sess", holdout = true))
	_, seen_warm := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, seen_warm["mem_holdonly"], hold_only_ts)
	stats_before_c, total_before_c := exposure_log_stats(7, context.temp_allocator, now)
	testing.expect(t, !("mem_holdonly" in stats_before_c), "holdout-only entry must not appear in exposure_log_stats")
	testing.expect_value(t, exposure_log_hits_cached(7, now), total_before_c)

	// Trigger compaction to verify (a) legacy raw "session_id" is scrubbed to "session_hash" on disk
	// and (b) cold reload preserves holdout-only last_seen without inflating recall_hits_7d.
	cur_after_raw, _ := os.read_entire_file(p, context.temp_allocator)
	exposure_log_max_bytes = i64(len(cur_after_raw)) + 10
	testing.expect(t, exposure_log_record("mem_triggerc", "memory", "", "pi", "/repo/a", "prompt", now - 60, session_key = "trig-sess", holdout = false))
	compacted_bytes, cerr := os.read_entire_file(p, context.temp_allocator)
	testing.expectf(t, cerr == nil, "read compacted log: %v", cerr)
	compacted_str := string(compacted_bytes)
	testing.expect(t, !strings.contains(compacted_str, `"session_id"`), "compaction must scrub legacy session_id key")
	testing.expect(t, !strings.contains(compacted_str, "legacy-sess-9"), "compaction must scrub raw legacy session_id value")
	if strings.contains(compacted_str, "mem_legacy01") {
		testing.expect(t, strings.contains(compacted_str, exposure_session_hash("legacy-sess-9", context.temp_allocator)), "compacted legacy line must retain hashed session_hash")
	}

	exposure_log_invalidate_cache_for_test()
	_, seen_cold := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, seen_cold["mem_holdonly"], hold_only_ts)
	stats_cold_7, total_cold_7 := exposure_log_stats(7, context.temp_allocator, now)
	testing.expect(t, !("mem_holdonly" in stats_cold_7), "cold reload must keep holdout-only entry excluded from stats")
	testing.expect_value(t, exposure_log_hits_cached(7, now), total_cold_7)
}

@(test)
exposure_attribution_newest_first_cap_and_window_truncation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root, err := os.make_directory_temp("", "deckhand-exp-trunc-*", context.temp_allocator)
	testing.expectf(t, err == nil, "make_directory_temp: %v", err)
	defer os.remove_all(root)

	mdir := fmt.tprintf("%s/metrics", root)
	exposure_log_reset(mdir)
	defer exposure_log_reset("")

	now := time.time_to_unix(time.now())

	// 1. Reverse-chronological cap: with max_entries=2, newest 2 active IDs must be kept, oldest dropped.
	testing.expect(t, exposure_log_record("mem_oldest01", "memory", "", "pi", "/repo/a", "prompt", now - 5 * 86400, session_key = "s1"))
	testing.expect(t, exposure_log_record("mem_middle02", "memory", "", "pi", "/repo/a", "prompt", now - 3 * 86400, session_key = "s2"))
	testing.expect(t, exposure_log_record("mem_newest03", "memory", "", "pi", "/repo/a", "prompt", now - 1 * 86400, session_key = "s3"))

	exposure_attribution_max_entries = 2
	snap_cap, trunc_cap := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	testing.expect_value(t, trunc_cap, false)
	testing.expect_value(t, len(snap_cap), 2)
	testing.expect(t, "mem_newest03" in snap_cap, "newest entry prioritized under cap")
	testing.expect(t, "mem_middle02" in snap_cap, "second newest entry prioritized under cap")
	testing.expect(t, !("mem_oldest01" in snap_cap), "oldest entry dropped first under cap")

	// 2. Window truncation: trigger burst compaction that trims older 60d records from recent_events
	//    while preserving older first_log_ts (40d ago) -> window_truncated MUST be true!
	exposure_log_reset(mdir)
	exposure_log_max_bytes = 1024
	testing.expect(t, exposure_log_record("mem_early40d", "memory", "", "pi", "/repo/long-project-path-a", "prompt", now - 40 * 86400, session_key = "s-early"))
	for i in 0 ..< 16 {
		testing.expect(t, exposure_log_record(fmt.tprintf("mem_burst%03d", i), "memory", "", "claude", "/repo/long-project-path-burst-compaction", "prompt", now - 100 + i64(i), session_key = fmt.tprintf("s-burst-%d", i)))
	}
	_, trunc_after := exposure_log_attribution_snapshot(60, now, context.temp_allocator)
	testing.expect(t, trunc_after, "compaction trimming within 60d window must report window_truncated=true")
}
