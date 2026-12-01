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

	// Verify privacy invariants: ONLY the 7 allowed keys, ZERO prompt field, secrets/emails redacted.
	raw_bytes, rerr := os.read_entire_file(p, context.temp_allocator)
	testing.expectf(t, rerr == nil, "read exposure log: %v", rerr)
	raw := string(raw_bytes)
	testing.expect(t, !strings.contains(raw, `"prompt":`), "exposure log must NEVER contain a prompt field")
	testing.expect(t, !strings.contains(raw, "alice@example.com"), "email in metadata must be redacted")
	testing.expect(t, !strings.contains(raw, "sk-ant-api03-"), "API key in metadata must be redacted")

	lines := strings.split_lines(strings.trim_space(raw), context.temp_allocator)
	testing.expect_value(t, len(lines), 5)
	for ln in lines {
		o, ok := memory_parse_jsonl_object(ln, context.temp_allocator)
		if !testing.expectf(t, ok, "valid json line: %s", ln) do continue
		testing.expect_value(t, len(o), 7)
		for k in ([7]string{"ts", "id", "kind", "session_id", "harness", "project_root", "trigger"}) {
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

	// Seed 20 old records (> 90 days ago) that fill past the 2 KiB cap, plus 3 recent records (5d ago).
	for i in 0 ..< 14 {
		ok := exposure_log_record(fmt.tprintf("mem_old%04d", i), "memory", "sess-old", "pi", "/repo/old-project-path", "prompt", now - 120 * 86400 + i64(i))
		testing.expect(t, ok, "seed old record")
	}
	for i in 0 ..< 3 {
		ok := exposure_log_record(fmt.tprintf("mem_rec%04d", i), "memory", "sess-recent", "claude", "/repo/recent", "prompt", now - 5 * 86400 + i64(i))
		testing.expect(t, ok, "seed recent record")
	}
	// Trigger compaction with one more fresh record.
	for i in 0 ..< 6 {
		ok := exposure_log_record(fmt.tprintf("mem_new%04d", i), "skill", "sess-new", "codex", "/repo/new-project", "post_tool_error", now - 10 + i64(i))
		testing.expect(t, ok, "trigger compaction record")
	}

	p := exposure_log_path(context.temp_allocator)
	fi, serr := os.stat(p, context.temp_allocator)
	testing.expectf(t, serr == nil, "stat rotated log: %v", serr)
	testing.expectf(t, fi.size <= exposure_log_max_bytes, "compacted file must stay <= %d bytes, got %d", exposure_log_max_bytes, fi.size)

	// All >90d old entries were pruned from raw log; recent 90d entries are preserved!
	stats_all, _ := exposure_log_stats(0, context.temp_allocator, now)
	testing.expect(t, !("mem_old0000" in stats_all), "120d-old entry must be trimmed on compaction")
	testing.expect(t, "mem_rec0000" in stats_all, "5d-old recent entry must be retained after compaction")
	testing.expect(t, "mem_new0005" in stats_all, "latest entry must be retained after compaction")

	// Compaction persisted exposure-summary.jsonl: cold reload from disk MUST preserve
	// first_log_ts (120d ago) and every entry's last_seen timestamp, and warm reads do 0 disk reads!
	testing.expect(t, os.is_file(exposure_summary_path(context.temp_allocator)), "exposure-summary.jsonl persisted on compaction")
	exposure_log_invalidate_cache_for_test()
	reads_before := exposure_log_disk_reads_for_test()
	flt, seen := exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, flt, now - 120 * 86400)
	testing.expect_value(t, seen["mem_old0000"], now - 120 * 86400)
	testing.expect_value(t, seen["mem_rec0000"], now - 5 * 86400)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_before + 1)

	// Subsequent warm calls perform ZERO disk reads.
	_ = exposure_log_hits_cached(7, now)
	_, _ = exposure_log_decay_snapshot(context.temp_allocator)
	testing.expect_value(t, exposure_log_disk_reads_for_test(), reads_before + 1)
}
