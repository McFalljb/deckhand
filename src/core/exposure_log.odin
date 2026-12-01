package core

// Atlas Phase 1.2: Privacy-safe recall & policy exposure log.
//
// Storage:
//   - <data_dir>/metrics/memory-exposures.jsonl (0600, O_NOFOLLOW, append-only with bounded
//     auto-compaction when > 2 MiB keeping recent 90 days).
//
// Privacy & security invariants:
//   - Records ONLY structured metadata: {ts, id, kind, session_id, harness, project_root, trigger}.
//   - NEVER stores prompt text, memory/skill body text, or secret content.
//   - All string fields are control-char stripped, redacted via memory_redact, and length-capped.
//   - Symlinks and non-regular files are refused via O_NOFOLLOW + fstat(S_ISREG).
//   - Line parsing reuses memory_parse_jsonl_object (already guarded by length + depth caps).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

EXPOSURE_LOG_FILENAME :: "memory-exposures.jsonl"
EXPOSURE_LOG_MAX_BYTES :: 2 * 1024 * 1024
EXPOSURE_LOG_RETENTION_DAYS :: 90
EXPOSURE_LOG_RETENTION_SECS :: i64(EXPOSURE_LOG_RETENTION_DAYS) * 86400
EXPOSURE_LOG_READ_CAP :: 4 * 1024 * 1024

EXPOSURE_ID_MAX_BYTES :: 128
EXPOSURE_SESSION_MAX_BYTES :: 128
EXPOSURE_HARNESS_MAX_BYTES :: 32
EXPOSURE_PROJECT_MAX_BYTES :: 512
EXPOSURE_TRIGGER_MAX_BYTES :: 64

// Overridable in tests to exercise rotation deterministically without writing 2 MiB.
exposure_log_max_bytes: i64 = EXPOSURE_LOG_MAX_BYTES

Exposure_Stat :: struct {
	hits:    int,
	last_ts: i64,
	kind:    string, // "memory" | "skill" | "policy"
}

@(private = "file")
exposure_log_mu: sync.Mutex

@(private = "file")
exposure_log_dir_override: string // heap-owned (tests)

// Resets test override dir and rotation cap so unit tests never touch real user data.
exposure_log_reset :: proc(dir_override := "") {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	heap := runtime.heap_allocator()
	delete(exposure_log_dir_override, heap)
	exposure_log_dir_override = dir_override != "" ? strings.clone(strings.trim_right(dir_override, "/"), heap) : ""
	exposure_log_max_bytes = EXPOSURE_LOG_MAX_BYTES
}

@(private = "file")
exposure_log_dir_locked :: proc(allocator := context.temp_allocator) -> string {
	if exposure_log_dir_override != "" {
		return allocator == context.temp_allocator ? exposure_log_dir_override : strings.clone(exposure_log_dir_override, allocator)
	}
	return skills_metrics_dir(allocator)
}

exposure_log_path :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	d := exposure_log_dir_locked(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, EXPOSURE_LOG_FILENAME, allocator = allocator)
}

@(private = "file")
exposure_kind_ok :: proc(kind: string) -> bool {
	switch kind {
	case "memory", "skill", "policy":
		return true
	}
	return false
}

@(private = "file")
exposure_sanitize_field :: proc(s: string, max_bytes: int, allocator := context.temp_allocator) -> string {
	t := strings.trim_space(s)
	if t == "" do return ""
	red := memory_redact(t, context.temp_allocator)
	b := strings.builder_make(context.temp_allocator)
	for r in red {
		if r < 0x20 || (r >= 0x7f && r <= 0x9f) || r == 0x2028 || r == 0x2029 {
			strings.write_byte(&b, ' ')
		} else {
			strings.write_rune(&b, r)
		}
	}
	clean := strings.trim_space(strings.to_string(b))
	if len(clean) > max_bytes {
		clean = cut_utf8(clean, max_bytes)
	}
	return allocator == context.temp_allocator ? clean : strings.clone(clean, allocator)
}

@(private = "file")
exposure_parse_ts :: proc(o: json.Object) -> (ts: i64, ok: bool) {
	if v, iok := o["ts"].(json.Integer); iok && v >= 0 {
		return i64(v), true
	}
	if v, fok := o["ts"].(json.Float); fok && v >= 0 {
		return i64(v), true
	}
	return 0, false
}

@(private = "file")
exposure_write_all_fd :: proc(fd: posix.FD, data: []u8) -> bool {
	rest := data
	for len(rest) > 0 {
		n := posix.write(fd, raw_data(rest), uint(len(rest)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false
		}
		if n == 0 do return false
		rest = rest[n:]
	}
	return true
}

// Rewrites the exposure log atomically, retaining only entries within the last 90 days
// and trimming oldest entries if recent volume still exceeds the target byte cap.
@(private = "file")
exposure_log_compact_locked :: proc(real_mdir, path: string, now_ts: i64, next_line_bytes: i64) -> bool {
	read_cap := int(max(exposure_log_max_bytes * 2, i64(EXPOSURE_LOG_READ_CAP)))
	raw, rok := curator_read_tail_nofollow(path, read_cap, context.temp_allocator)
	if !rok do return false

	cutoff := now_ts - EXPOSURE_LOG_RETENTION_SECS
	kept := make([dynamic]string, 0, 128, context.temp_allocator)
	kept_bytes: i64 = 0

	for ln in strings.split_lines(raw, context.temp_allocator) {
		t := strings.trim_space(ln)
		if t == "" || t[0] != '{' do continue
		o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
		if !ok do continue
		ts, ts_ok := exposure_parse_ts(o)
		if !ts_ok || ts < cutoff do continue
		id_v, id_ok := o["id"].(json.String)
		kind_v, kind_ok := o["kind"].(json.String)
		if !id_ok || string(id_v) == "" || !kind_ok || !exposure_kind_ok(string(kind_v)) do continue
		append(&kept, t)
		kept_bytes += i64(len(t)) + 1
	}

	// Ensure compacted file + incoming line stay safely under exposure_log_max_bytes.
	budget := max(exposure_log_max_bytes - next_line_bytes, i64(0))
	if budget > exposure_log_max_bytes * 3 / 4 {
		budget = exposure_log_max_bytes * 3 / 4
	}
	start_ix := 0
	for start_ix < len(kept) && kept_bytes > budget {
		kept_bytes -= i64(len(kept[start_ix])) + 1
		start_ix += 1
	}

	b := strings.builder_make(context.temp_allocator)
	for i in start_ix ..< len(kept) {
		strings.write_string(&b, kept[i])
		strings.write_byte(&b, '\n')
	}
	wok, _ := memory_write_atomic(real_mdir, path, strings.to_string(b))
	return wok
}

// Appends one privacy-safe exposure record to <data_dir>/metrics/memory-exposures.jsonl.
// Records ONLY {ts, id, kind, session_id, harness, project_root, trigger} — zero prompt text.
exposure_log_record :: proc(
	id, kind, session_id, harness, project_root, trigger: string,
	now_ts: i64 = 0,
) -> bool {
	k := strings.to_lower(strings.trim_space(kind), context.temp_allocator)
	if !exposure_kind_ok(k) do return false

	clean_id := exposure_sanitize_field(id, EXPOSURE_ID_MAX_BYTES)
	if clean_id == "" do return false
	clean_sess := exposure_sanitize_field(session_id, EXPOSURE_SESSION_MAX_BYTES)
	clean_harness := exposure_sanitize_field(strings.to_lower(strings.trim_space(harness), context.temp_allocator), EXPOSURE_HARNESS_MAX_BYTES)
	clean_proj := exposure_sanitize_field(project_root, EXPOSURE_PROJECT_MAX_BYTES)
	clean_trig := exposure_sanitize_field(strings.to_lower(strings.trim_space(trigger), context.temp_allocator), EXPOSURE_TRIGGER_MAX_BYTES)
	if clean_trig == "" do clean_trig = "prompt"

	ts := now_ts > 0 ? now_ts : time.time_to_unix(time.now())

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"ts":%d,"id":`, ts)
	json_quote(&b, clean_id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, k)
	strings.write_string(&b, `,"session_id":`); json_quote(&b, clean_sess)
	strings.write_string(&b, `,"harness":`); json_quote(&b, clean_harness)
	strings.write_string(&b, `,"project_root":`); json_quote(&b, clean_proj)
	strings.write_string(&b, `,"trigger":`); json_quote(&b, clean_trig)
	strings.write_string(&b, "}\n")
	line := strings.to_string(b)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" do return false
	real_mdir, derr := memory_ensure_dir_nofollow(mdir_raw)
	if derr != "" do return false

	path := fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)
	if memory_is_symlink_path(path) do return false

	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cpath, &st) == .OK {
		if !posix.S_ISREG(st.st_mode) do return false
		if exposure_log_max_bytes > 0 && i64(st.st_size) > 0 && i64(st.st_size) + i64(len(line)) > exposure_log_max_bytes {
			if !exposure_log_compact_locked(real_mdir, path, ts, i64(len(line))) {
				return false
			}
		}
	}

	fd := posix.open(cpath, {.WRONLY, .CREAT, .APPEND, .NOFOLLOW, .NONBLOCK, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return false
	defer posix.close(fd)

	fst: posix.stat_t
	if posix.fstat(fd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) do return false
	_ = posix.fchmod(fd, {.IRUSR, .IWUSR})

	return exposure_write_all_fd(fd, transmute([]u8)line)
}

// Aggregates exposure counts and last-exposed timestamps per ID over the last `window_days`
// (or all entries if window_days <= 0). Strictly read-only: never creates files or dirs.
exposure_log_stats :: proc(
	window_days: int,
	allocator := context.temp_allocator,
	now_ts: i64 = 0,
) -> (stats: map[string]Exposure_Stat, total: int) {
	stats = make(map[string]Exposure_Stat, 16, allocator)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) do return stats, 0
	if !os.is_dir(mdir_raw) do return stats, 0
	path := fmt.tprintf("%s/%s", mdir_raw, EXPOSURE_LOG_FILENAME)
	if memory_is_symlink_path(path) do return stats, 0

	raw, rok := curator_read_tail_nofollow(path, EXPOSURE_LOG_READ_CAP, context.temp_allocator)
	if !rok || raw == "" do return stats, 0

	now := now_ts > 0 ? now_ts : time.time_to_unix(time.now())
	cutoff := window_days > 0 ? now - i64(window_days) * 86400 : 0

	for ln in strings.split_lines(raw, context.temp_allocator) {
		t := strings.trim_space(ln)
		if t == "" || t[0] != '{' do continue
		o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
		if !ok do continue
		ts, ts_ok := exposure_parse_ts(o)
		if !ts_ok do continue
		if window_days > 0 && ts < cutoff do continue
		id_v, id_ok := o["id"].(json.String)
		if !id_ok || string(id_v) == "" do continue
		kind_s := ""
		if kv, kok := o["kind"].(json.String); kok && exposure_kind_ok(string(kv)) {
			kind_s = string(kv)
		}

		id_str := string(id_v)
		if cur, has := stats[id_str]; has {
			cur.hits += 1
			if ts > cur.last_ts do cur.last_ts = ts
			if cur.kind == "" && kind_s != "" {
				cur.kind = strings.clone(kind_s, allocator)
			}
			stats[id_str] = cur
		} else {
			key := strings.clone(id_str, allocator)
			stats[key] = Exposure_Stat{
				hits    = 1,
				last_ts = ts,
				kind    = kind_s != "" ? strings.clone(kind_s, allocator) : "",
			}
		}
		total += 1
	}
	return stats, total
}
