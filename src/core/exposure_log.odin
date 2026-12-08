package core

// Atlas Phase 1.2: Privacy-safe recall & policy exposure log with in-memory cache and
// persistent compaction-safe summary.
//
// Storage:
//   - <data_dir>/metrics/memory-exposures.jsonl (0600, O_NOFOLLOW, append-only with bounded
//     auto-compaction when > 2 MiB keeping recent 90 days).
//   - <data_dir>/metrics/exposure-summary.jsonl (0600, O_NOFOLLOW, atomic JSONL lines parsed
//     via memory_parse_jsonl_object; preserves `first_log_ts` and per-ID `last_seen` timestamps
//     across compactions and restarts).
//
// Privacy & security invariants:
//   - Records ONLY structured metadata: {ts, id, kind, session_hash, holdout, harness, project_root, trigger}.
//   - NEVER stores prompt text, memory/skill body text, raw session IDs/paths, or secret content.
//   - All string fields are control-char stripped, redacted via memory_redact, and length-capped.
//   - Symlinks and non-regular files are refused via O_NOFOLLOW + fstat(S_ISREG).
//   - Line parsing reuses memory_parse_jsonl_object (already guarded by length + depth caps).

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:slice"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:time"

EXPOSURE_LOG_FILENAME :: "memory-exposures.jsonl"
EXPOSURE_SUMMARY_FILENAME :: "exposure-summary.jsonl"
EXPOSURE_LOG_MAX_BYTES :: 2 * 1024 * 1024
EXPOSURE_LOG_RETENTION_DAYS :: 90
EXPOSURE_LOG_RETENTION_SECS :: i64(EXPOSURE_LOG_RETENTION_DAYS) * 86400
EXPOSURE_LOG_READ_CAP :: 4 * 1024 * 1024
EXPOSURE_RECENT_CACHE_CAP :: 32768

EXPOSURE_ID_MAX_BYTES :: 128
EXPOSURE_SESSION_MAX_BYTES :: 128
EXPOSURE_SESSION_HASH_BYTES :: 16
EXPOSURE_HARNESS_MAX_BYTES :: 32
EXPOSURE_PROJECT_MAX_BYTES :: 512
EXPOSURE_TRIGGER_MAX_BYTES :: 64
EXPOSURE_DEFAULT_HOLDOUT_PCT :: 15
EXPOSURE_ATTRIBUTION_MAX_ENTRIES :: 2048
EXPOSURE_ATTRIBUTION_MAX_SESSIONS_PER_ENTRY :: 512

// Overridable in tests to exercise rotation & attribution cap deterministically.
exposure_log_max_bytes: i64 = EXPOSURE_LOG_MAX_BYTES
exposure_attribution_max_entries: int = EXPOSURE_ATTRIBUTION_MAX_ENTRIES

Exposure_Stat :: struct {
	hits:    int,
	last_ts: i64,
	kind:    string, // "memory" | "skill" | "policy"
}

Exposure_Promo_Stat :: struct {
	hits:          int,
	open_hits:     int,
	distinct_days: int,
	last_ts:       i64,
	kind:          string,
}

Exposure_Event :: struct {
	ts:           i64,
	id:           string, // heap when cached
	kind:         string, // "memory" | "skill" | "policy"
	session_hash: string, // 16-hex SHA-256 prefix of session_key (never raw session ID/path)
	holdout:      bool,
	is_open:      bool,   // true when trigger == "memory_open"
}

Exposure_Attribution :: struct {
	exposed_sessions: [dynamic]string, // distinct 16-hex session_hash values (exposed arm)
	holdout_sessions: [dynamic]string, // distinct 16-hex session_hash values (holdout control arm)
}

@(private = "file")
Exposure_Seen_Entry :: struct {
	last_ts:         i64,    // latest matched ts (exposed OR holdout) — protects against false 60d decay
	last_exposed_ts: i64,    // latest non-holdout ts — used by recall_hits_7d / exposure_log_stats
	kind:            string, // heap
}

@(private = "file")
Exposure_Cache :: struct {
	loaded:        bool,
	dir:           string,                         // heap: metrics dir this cache represents
	gen:           u64,                            // monotonically bumped on record/reset/rehydrate
	first_log_ts:  i64,                            // earliest recorded exposure ts (preserved across compaction)
	last_seen:     map[string]Exposure_Seen_Entry, // heap key + kind; preserved across compaction
	recent_events: [dynamic]Exposure_Event,        // in-memory events for O(1)/zero-disk 7d counts & 60d attribution
	disk_reads:    int,                            // test-observable counter of full hydration reads
}

@(private = "file")
exposure_log_mu: sync.Mutex

@(private = "file")
exposure_log_dir_override: string // heap-owned (tests)

@(private = "file")
exposure_cache: Exposure_Cache

@(private = "file")
exposure_cache_clear_locked :: proc() {
	heap := runtime.heap_allocator()
	delete(exposure_cache.dir, heap)
	exposure_cache.dir = ""
	for k, v in exposure_cache.last_seen {
		delete(k, heap)
		delete(v.kind, heap)
	}
	delete(exposure_cache.last_seen)
	exposure_cache.last_seen = {}
	for ev in exposure_cache.recent_events {
		delete(ev.id, heap)
		delete(ev.kind, heap)
		delete(ev.session_hash, heap)
	}
	delete(exposure_cache.recent_events)
	exposure_cache.recent_events = {}
	exposure_cache.loaded = false
	exposure_cache.first_log_ts = 0
}

// Deterministic privacy-safe holdout bucket function using SHA-256(session_key + "|" + entry_id).
// Returns false when session_key or entry_id is empty or pct <= 0, and stays constant across
// repeated calls so a session never flips between exposed and holdout mid-session for an entry.
exposure_is_holdout :: proc(session_key, entry_id: string, pct: int = EXPOSURE_DEFAULT_HOLDOUT_PCT) -> bool {
	if session_key == "" || entry_id == "" || pct <= 0 do return false
	if pct >= 100 do return true
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)session_key)
	sep := [1]u8{'|'}
	sha2.update(&ctx, sep[:])
	sha2.update(&ctx, transmute([]u8)entry_id)
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	v := (u32(digest[0]) << 24) | (u32(digest[1]) << 16) | (u32(digest[2]) << 8) | u32(digest[3])
	return int(v % 100) < pct
}

// Privacy-safe 16-hex SHA-256 prefix of a session key (returns "" for empty input).
// Raw session IDs / transcript paths are hashed before writing to exposure telemetry.
exposure_session_hash :: proc(session_key: string, allocator := context.temp_allocator) -> string {
	k := strings.trim_space(session_key)
	if k == "" do return ""
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)k)
	digest: [sha2.DIGEST_SIZE_256]u8
	sha2.final(&ctx, digest[:])
	return string(hex.encode(digest[:8], allocator))
}

// Resets test override dir, rotation cap, and in-memory cache so unit tests never touch real user data.
exposure_log_reset :: proc(dir_override := "") {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	heap := runtime.heap_allocator()
	delete(exposure_log_dir_override, heap)
	exposure_log_dir_override = dir_override != "" ? strings.clone(strings.trim_right(dir_override, "/"), heap) : ""
	exposure_log_max_bytes = EXPOSURE_LOG_MAX_BYTES
	exposure_attribution_max_entries = EXPOSURE_ATTRIBUTION_MAX_ENTRIES
	exposure_cache_clear_locked()
	exposure_cache.disk_reads = 0
	exposure_cache.gen += 1
}

// Invalidates in-memory exposure cache (keeping dir override) to test cold hydration from disk.
@(private = "package")
exposure_log_invalidate_cache_for_test :: proc() {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	exposure_cache_clear_locked()
	exposure_cache.gen += 1
}

@(private = "package")
exposure_log_disk_reads_for_test :: proc() -> int {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	return exposure_cache.disk_reads
}

// Monotonic generation counter bumped on every recorded exposure or reset (zero disk I/O).
@(private = "package")
exposure_log_gen :: proc() -> u64 {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	return exposure_cache.gen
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

@(private = "package")
exposure_summary_path :: proc(allocator := context.temp_allocator) -> string {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	d := exposure_log_dir_locked(context.temp_allocator)
	if d == "" do return ""
	return fmt.aprintf("%s/%s", d, EXPOSURE_SUMMARY_FILENAME, allocator = allocator)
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
exposure_parse_i64 :: proc(o: json.Object, key: string) -> (val: i64, ok: bool) {
	if v, iok := o[key].(json.Integer); iok && v >= 0 {
		return i64(v), true
	}
	if v, fok := o[key].(json.Float); fok && v >= 0 {
		return i64(v), true
	}
	return 0, false
}

@(private = "file")
exposure_parse_ts :: proc(o: json.Object) -> (ts: i64, ok: bool) {
	return exposure_parse_i64(o, "ts")
}

@(private = "file")
exposure_parse_holdout :: proc(o: json.Object) -> bool {
	if hb, ok := o["holdout"].(json.Boolean); ok {
		return bool(hb)
	}
	return false
}

@(private = "file")
exposure_parse_session_hash :: proc(o: json.Object, allocator := context.temp_allocator) -> string {
	if sh, ok := o["session_hash"].(json.String); ok && string(sh) != "" {
		s := strings.trim_space(string(sh))
		if len(s) > 32 do s = cut_utf8(s, 32)
		return allocator == context.temp_allocator ? s : strings.clone(s, allocator)
	}
	if sid, ok := o["session_id"].(json.String); ok && string(sid) != "" {
		return exposure_session_hash(string(sid), allocator)
	}
	return ""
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

@(private = "file")
exposure_format_event_line :: proc(
	ts: i64,
	id, kind, sess_hash: string,
	holdout: bool,
	harness, project_root, trigger: string,
	allocator := context.temp_allocator,
) -> string {
	b := strings.builder_make(allocator)
	fmt.sbprintf(&b, `{{"ts":%d,"id":`, ts)
	json_quote(&b, id)
	strings.write_string(&b, `,"kind":`); json_quote(&b, kind)
	strings.write_string(&b, `,"session_hash":`); json_quote(&b, sess_hash)
	fmt.sbprintf(&b, `,"holdout":%v`, holdout)
	strings.write_string(&b, `,"harness":`); json_quote(&b, harness)
	strings.write_string(&b, `,"project_root":`); json_quote(&b, project_root)
	strings.write_string(&b, `,"trigger":`); json_quote(&b, trigger)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

@(private = "file")
exposure_cache_note_seen_locked :: proc(id, kind: string, ts: i64, holdout := false) {
	if id == "" || ts <= 0 do return
	heap := runtime.heap_allocator()
	if exposure_cache.first_log_ts == 0 || ts < exposure_cache.first_log_ts {
		exposure_cache.first_log_ts = ts
	}
	if exposure_cache.last_seen.allocator.procedure == nil {
		exposure_cache.last_seen = make(map[string]Exposure_Seen_Entry, 32, heap)
	}
	exp_ts := holdout ? i64(0) : ts
	if cur, has := exposure_cache.last_seen[id]; has {
		if ts > cur.last_ts do cur.last_ts = ts
		if exp_ts > cur.last_exposed_ts do cur.last_exposed_ts = exp_ts
		if cur.kind == "" && kind != "" {
			cur.kind = strings.clone(kind, heap)
		}
		exposure_cache.last_seen[id] = cur
	} else {
		exposure_cache.last_seen[strings.clone(id, heap)] = Exposure_Seen_Entry{
			last_ts         = ts,
			last_exposed_ts = exp_ts,
			kind            = kind != "" ? strings.clone(kind, heap) : "",
		}
	}
}

@(private = "file")
exposure_cache_append_recent_locked :: proc(id, kind: string, ts: i64, session_hash := "", holdout := false, is_open := false) {
	heap := runtime.heap_allocator()
	if exposure_cache.recent_events.allocator.procedure == nil {
		exposure_cache.recent_events = make([dynamic]Exposure_Event, 0, 64, heap)
	}
	if len(exposure_cache.recent_events) >= EXPOSURE_RECENT_CACHE_CAP {
		// Drop oldest half when cap is reached so memory stays strictly bounded.
		drop_n := len(exposure_cache.recent_events) / 2
		for i in 0 ..< drop_n {
			delete(exposure_cache.recent_events[i].id, heap)
			delete(exposure_cache.recent_events[i].kind, heap)
			delete(exposure_cache.recent_events[i].session_hash, heap)
		}
		copy(exposure_cache.recent_events[:], exposure_cache.recent_events[drop_n:])
		resize(&exposure_cache.recent_events, len(exposure_cache.recent_events) - drop_n)
	}
	append(&exposure_cache.recent_events, Exposure_Event{
		ts           = ts,
		id           = strings.clone(id, heap),
		kind         = kind != "" ? strings.clone(kind, heap) : "",
		session_hash = session_hash != "" ? strings.clone(session_hash, heap) : "",
		holdout      = holdout,
		is_open      = is_open,
	})
}

// Lazily hydrates the in-memory exposure cache from exposure-summary.jsonl + memory-exposures.jsonl.
// Subsequent calls for the same metrics dir perform ZERO disk I/O.
@(private = "file")
exposure_cache_ensure_loaded_locked :: proc(mdir: string) {
	if exposure_cache.loaded && exposure_cache.dir == mdir {
		return
	}
	exposure_cache_clear_locked()
	heap := runtime.heap_allocator()
	exposure_cache.dir = strings.clone(mdir, heap)
	exposure_cache.loaded = true
	exposure_cache.disk_reads += 1

	if mdir == "" || memory_is_symlink_path(mdir) || !os.is_dir(mdir) {
		return
	}

	// 1. Hydrate compaction-safe summary (first_log_ts + per-ID last_seen).
	sum_path := fmt.tprintf("%s/%s", mdir, EXPOSURE_SUMMARY_FILENAME)
	if !memory_is_symlink_path(sum_path) {
		if raw, rok := curator_read_tail_nofollow(sum_path, EXPOSURE_LOG_READ_CAP, context.temp_allocator); rok && raw != "" {
			for ln in strings.split_lines(raw, context.temp_allocator) {
				t := strings.trim_space(ln)
				if t == "" || t[0] != '{' do continue
				o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
				if !ok do continue
				typ, tok := o["type"].(json.String)
				if !tok do continue
				switch string(typ) {
				case "meta":
					if flt, fok := exposure_parse_i64(o, "first_log_ts"); fok && flt > 0 {
						if exposure_cache.first_log_ts == 0 || flt < exposure_cache.first_log_ts {
							exposure_cache.first_log_ts = flt
						}
					}
				case "seen":
					id_v, id_ok := o["id"].(json.String)
					ts, ts_ok := exposure_parse_ts(o)
					if !id_ok || string(id_v) == "" || !ts_ok || ts <= 0 do continue
					kind_s := ""
					if kv, kok := o["kind"].(json.String); kok && exposure_kind_ok(string(kv)) {
						kind_s = string(kv)
					}
					if _, has_ets := o["exposed_ts"]; has_ets {
						exposure_cache_note_seen_locked(string(id_v), kind_s, ts, holdout = true)
						if ets, eok := exposure_parse_i64(o, "exposed_ts"); eok && ets > 0 {
							exposure_cache_note_seen_locked(string(id_v), kind_s, ets, holdout = false)
						}
					} else {
						// Legacy summary line without exposed_ts: treat ts as exposed_ts too.
						exposure_cache_note_seen_locked(string(id_v), kind_s, ts, holdout = false)
					}
				}
			}
		}
	}

	// 2. Hydrate recent events and any newer seen entries from memory-exposures.jsonl.
	log_path := fmt.tprintf("%s/%s", mdir, EXPOSURE_LOG_FILENAME)
	if !memory_is_symlink_path(log_path) {
		if raw, rok := curator_read_tail_nofollow(log_path, EXPOSURE_LOG_READ_CAP, context.temp_allocator); rok && raw != "" {
			for ln in strings.split_lines(raw, context.temp_allocator) {
				t := strings.trim_space(ln)
				if t == "" || t[0] != '{' do continue
				o, ok := memory_parse_jsonl_object(t, context.temp_allocator)
				if !ok do continue
				ts, ts_ok := exposure_parse_ts(o)
				if !ts_ok || ts <= 0 do continue
				id_v, id_ok := o["id"].(json.String)
				if !id_ok || string(id_v) == "" do continue
				kind_s := ""
				if kv, kok := o["kind"].(json.String); kok && exposure_kind_ok(string(kv)) {
					kind_s = string(kv)
				}
				holdout := exposure_parse_holdout(o)
				sess_hash := exposure_parse_session_hash(o, context.temp_allocator)
				is_open := false
				if tv, tok := o["trigger"].(json.String); tok && strings.equal_fold(strings.trim_space(string(tv)), "memory_open") {
					is_open = true
				}
				// memory_open events feed promotion stats only; never refresh decay last_seen.
				if !is_open {
					exposure_cache_note_seen_locked(string(id_v), kind_s, ts, holdout)
				}
				exposure_cache_append_recent_locked(string(id_v), kind_s, ts, sess_hash, holdout, is_open)
			}
		}
	}
}

// Atomically persists recent (<= 90d) per-ID last_seen plus first_log_ts as JSONL lines parsed
// by memory_parse_jsonl_object (0600, O_NOFOLLOW) so compaction never loses history.
// Emits {"type":"meta","first_log_ts":...} LAST so even a 4 MiB tail-read can never chop off
// first_log_ts, and prunes stale last_seen entries older than 90 days to stay strictly bounded.
@(private = "file")
exposure_summary_save_locked :: proc(real_mdir: string, now_ts: i64) -> bool {
	if real_mdir == "" do return false
	sum_path := fmt.tprintf("%s/%s", real_mdir, EXPOSURE_SUMMARY_FILENAME)
	if memory_is_symlink_path(sum_path) do return false

	cutoff := now_ts > 0 ? now_ts - EXPOSURE_LOG_RETENTION_SECS : 0
	b := strings.builder_make(context.temp_allocator)

	ids := make([dynamic]string, 0, len(exposure_cache.last_seen), context.temp_allocator)
	for id, se in exposure_cache.last_seen {
		if cutoff > 0 && se.last_ts < cutoff do continue
		append(&ids, id)
	}
	slice.sort(ids[:])
	for id in ids {
		se := exposure_cache.last_seen[id]
		strings.write_string(&b, `{"type":"seen","id":`); json_quote(&b, id)
		strings.write_string(&b, `,"kind":`); json_quote(&b, se.kind)
		fmt.sbprintf(&b, `,"ts":%d,"exposed_ts":%d}}`+"\n", se.last_ts, se.last_exposed_ts)
	}

	// Write meta line LAST so tail-reads always capture first_log_ts.
	fmt.sbprintf(&b, `{{"type":"meta","first_log_ts":%d}}`+"\n", exposure_cache.first_log_ts)

	wok, _ := memory_write_atomic(real_mdir, sum_path, strings.to_string(b))
	if wok && cutoff > 0 {
		heap := runtime.heap_allocator()
		stale := make([dynamic]string, 0, context.temp_allocator)
		for id, se in exposure_cache.last_seen {
			if se.last_ts < cutoff {
				append(&stale, id)
			}
		}
		for id in stale {
			k, v := delete_key(&exposure_cache.last_seen, id)
			delete(k, heap)
			delete(v.kind, heap)
		}
	}
	return wok
}

// Rewrites the exposure log atomically, retaining only entries within the last 90 days
// and trimming oldest entries if recent volume still exceeds the target byte cap.
// Persists exposure-summary.jsonl FIRST so first_log_ts and recent per-ID last_seen timestamps
// are never lost across compactions.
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
		if !ts_ok do continue
		id_v, id_ok := o["id"].(json.String)
		kind_v, kind_ok := o["kind"].(json.String)
		if !id_ok || string(id_v) == "" || !kind_ok || !exposure_kind_ok(string(kind_v)) do continue
		// Preserve every non-open entry's first_log_ts & last_seen (including holdout matches for 60d decay)
		// before trimming old lines, and scrub any legacy raw session_id lines on rewrite.
		holdout := exposure_parse_holdout(o)
		is_open := false
		if tv, tok := o["trigger"].(json.String); tok && strings.equal_fold(strings.trim_space(string(tv)), "memory_open") {
			is_open = true
		}
		if !is_open {
			exposure_cache_note_seen_locked(string(id_v), string(kind_v), ts, holdout)
		}
		if ts < cutoff do continue
		kept_line := t
		if _, has_legacy_sid := o["session_id"]; has_legacy_sid {
			sh := exposure_parse_session_hash(o, context.temp_allocator)
			harness_s := ""
			if hv, hok := o["harness"].(json.String); hok {
				harness_s = exposure_sanitize_field(strings.to_lower(strings.trim_space(string(hv)), context.temp_allocator), EXPOSURE_HARNESS_MAX_BYTES)
			}
			proj_s := ""
			if pv, pok := o["project_root"].(json.String); pok {
				proj_s = exposure_sanitize_field(string(pv), EXPOSURE_PROJECT_MAX_BYTES)
			}
			trig_s := ""
			if tv, tok := o["trigger"].(json.String); tok {
				trig_s = exposure_sanitize_field(strings.to_lower(strings.trim_space(string(tv)), context.temp_allocator), EXPOSURE_TRIGGER_MAX_BYTES)
			}
			if trig_s == "" do trig_s = "prompt"
			kept_line = exposure_format_event_line(ts, string(id_v), string(kind_v), sh, holdout, harness_s, proj_s, trig_s)
		}
		append(&kept, kept_line)
		kept_bytes += i64(len(kept_line)) + 1
	}

	// Persist compaction-safe summary BEFORE replacing memory-exposures.jsonl.
	if !exposure_summary_save_locked(real_mdir, now_ts) {
		return false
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
	if !wok do return false

	// Keep in-memory recent_events aligned with the compacted log while preserving
	// first_log_ts and full last_seen history in exposure_cache.
	heap := runtime.heap_allocator()
	for ev in exposure_cache.recent_events {
		delete(ev.id, heap)
		delete(ev.kind, heap)
		delete(ev.session_hash, heap)
	}
	clear(&exposure_cache.recent_events)
	for i in start_ix ..< len(kept) {
		if o, ok := memory_parse_jsonl_object(kept[i], context.temp_allocator); ok {
			if ts, tok := exposure_parse_ts(o); tok {
				if id_v, iok := o["id"].(json.String); iok && string(id_v) != "" {
					kind_s := ""
					if kv, kok := o["kind"].(json.String); kok && exposure_kind_ok(string(kv)) {
						kind_s = string(kv)
					}
					sh := exposure_parse_session_hash(o, context.temp_allocator)
					ho := exposure_parse_holdout(o)
					io := false
					if tv, tok := o["trigger"].(json.String); tok && strings.equal_fold(strings.trim_space(string(tv)), "memory_open") {
						io = true
					}
					exposure_cache_append_recent_locked(string(id_v), kind_s, ts, sh, ho, io)
				}
			}
		}
	}
	return true
}

// Appends one privacy-safe exposure record to <data_dir>/metrics/memory-exposures.jsonl.
// Records ONLY structured metadata {ts, id, kind, session_hash, holdout, harness, project_root, trigger}
// — zero prompt text and zero raw session_id / session_key (always hashed to 16-hex SHA-256).
exposure_log_record :: proc(
	id, kind, session_id, harness, project_root, trigger: string,
	now_ts: i64 = 0,
	session_key: string = "",
	holdout: bool = false,
) -> bool {
	k := strings.to_lower(strings.trim_space(kind), context.temp_allocator)
	if !exposure_kind_ok(k) do return false

	clean_id := exposure_sanitize_field(id, EXPOSURE_ID_MAX_BYTES)
	if clean_id == "" do return false
	// Privacy invariant: NEVER write raw session_key or session_id to JSONL; always hash to
	// 16-hex SHA-256 session_hash before persisting (old JSONL lines with session_id remain
	// readable on load via exposure_parse_session_hash for backward compatibility).
	trimmed_key := strings.trim_space(session_key)
	raw_sess := trimmed_key != "" ? trimmed_key : strings.trim_space(session_id)
	sess_hash := exposure_session_hash(raw_sess, context.temp_allocator)
	clean_harness := exposure_sanitize_field(strings.to_lower(strings.trim_space(harness), context.temp_allocator), EXPOSURE_HARNESS_MAX_BYTES)
	clean_proj := exposure_sanitize_field(project_root, EXPOSURE_PROJECT_MAX_BYTES)
	clean_trig := exposure_sanitize_field(strings.to_lower(strings.trim_space(trigger), context.temp_allocator), EXPOSURE_TRIGGER_MAX_BYTES)
	if clean_trig == "" do clean_trig = "prompt"

	ts := now_ts > 0 ? now_ts : time.time_to_unix(time.now())

	line := fmt.tprintf("%s\n", exposure_format_event_line(ts, clean_id, k, sess_hash, holdout, clean_harness, clean_proj, clean_trig))

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" do return false
	real_mdir, derr := memory_ensure_dir_nofollow(mdir_raw)
	if derr != "" do return false

	path := fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)
	if memory_is_symlink_path(path) do return false

	// Hydrate cache before mutating disk so first_log_ts & last_seen reflect existing history.
	exposure_cache_ensure_loaded_locked(real_mdir)

	compaction_failed := false
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	st: posix.stat_t
	cur_size: i64 = 0
	if posix.lstat(cpath, &st) == .OK {
		if !posix.S_ISREG(st.st_mode) do return false
		cur_size = i64(st.st_size)
		if exposure_log_max_bytes > 0 && cur_size > 0 && cur_size + i64(len(line)) > exposure_log_max_bytes {
			if !exposure_log_compact_locked(real_mdir, path, ts, i64(len(line))) {
				// Never truncate memory-exposures.jsonl without a saved summary, and never
				// permanently brick live telemetry: allow soft-capped disk appends and keep
				// updating the in-memory exposure cache.
				compaction_failed = true
			}
		}
	}

	soft_cap := exposure_log_max_bytes > 0 ? exposure_log_max_bytes * 2 : 0
	if !compaction_failed || soft_cap == 0 || cur_size + i64(len(line)) <= soft_cap {
		fd := posix.open(cpath, {.WRONLY, .CREAT, .APPEND, .NOFOLLOW, .NONBLOCK, .CLOEXEC}, {.IRUSR, .IWUSR})
		if fd < 0 {
			if !compaction_failed || posix.errno() == .ELOOP do return false
		} else {
			defer posix.close(fd)
			fst: posix.stat_t
			if posix.fstat(fd, &fst) != .OK || !posix.S_ISREG(fst.st_mode) do return false
			_ = posix.fchmod(fd, {.IRUSR, .IWUSR})
			if !exposure_write_all_fd(fd, transmute([]u8)line) {
				if !compaction_failed do return false
			}
		}
	}

	// Update in-memory cache incrementally (holdout still counts as matched for 60d decay,
	// while last_exposed_ts stays untouched so holdout never inflates recall_hits_7d;
	// memory_open events feed promotion stats only and never refresh decay last_seen).
	is_open := clean_trig == "memory_open"
	if !is_open {
		exposure_cache_note_seen_locked(clean_id, k, ts, holdout)
	}
	exposure_cache_append_recent_locked(clean_id, k, ts, sess_hash, holdout, is_open)
	exposure_cache.gen += 1
	return true
}

// Single source of truth for windowed exposure counting (used by both atlas_overview via
// exposure_log_hits_cached and curator via exposure_log_stats so their 7d totals never disagree
// after size-based compaction). Excludes holdout control records (not actually injected).
@(private = "file")
exposure_aggregate_locked :: proc(
	window_days: int,
	now_ts: i64,
	stats: ^map[string]Exposure_Stat,
	allocator := context.temp_allocator,
) -> (total: int) {
	now := now_ts > 0 ? now_ts : time.time_to_unix(time.now())
	cutoff := window_days > 0 ? now - i64(window_days) * 86400 : 0

	seen_in_recent: map[string]bool
	if stats == nil && window_days > 0 {
		seen_in_recent = make(map[string]bool, 32, context.temp_allocator)
	}

	for ev in exposure_cache.recent_events {
		if ev.holdout do continue
		if window_days > 0 && ev.ts < cutoff do continue
		if stats != nil {
			if cur, has := stats^[ev.id]; has {
				cur.hits += 1
				if ev.ts > cur.last_ts do cur.last_ts = ev.ts
				if cur.kind == "" && ev.kind != "" {
					cur.kind = strings.clone(ev.kind, allocator)
				}
				stats^[ev.id] = cur
			} else {
				stats^[strings.clone(ev.id, allocator)] = Exposure_Stat{
					hits    = 1,
					last_ts = ev.ts,
					kind    = ev.kind != "" ? strings.clone(ev.kind, allocator) : "",
				}
			}
		} else if window_days > 0 {
			seen_in_recent[ev.id] = true
		}
		total += 1
	}

	// Merge compaction-preserved last_exposed_ts timestamps: if a burst compaction trimmed an ID's
	// raw non-holdout log lines that still fell inside `window_days`, never report 0 hits for it.
	// Holdout-only entries (last_exposed_ts == 0) remain excluded from recall_hits_7d / stats.
	if window_days > 0 {
		for id, se in exposure_cache.last_seen {
			if se.last_exposed_ts < cutoff do continue
			if stats != nil {
				if cur, has := stats^[id]; has {
					if se.last_exposed_ts > cur.last_ts {
						cur.last_ts = se.last_exposed_ts
						stats^[id] = cur
					}
				} else {
					stats^[strings.clone(id, allocator)] = Exposure_Stat{
						hits    = 1,
						last_ts = se.last_exposed_ts,
						kind    = se.kind != "" ? strings.clone(se.kind, allocator) : "",
					}
					total += 1
				}
			} else if !(id in seen_in_recent) {
				total += 1
			}
		}
	}
	return total
}

// Fast O(1)-warm read of total exposures in the last `window_days` from the in-memory cache
// (hydrates lazily once per metrics dir; ZERO JSONL disk reads on subsequent calls).
// Uses exposure_aggregate_locked so atlas_overview and curator_report always report the exact
// same recall_hits_7d even after burst size-based compaction.
@(private = "package")
exposure_log_hits_cached :: proc(window_days: int, now_ts: i64 = 0) -> int {
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return 0
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	if memory_is_symlink_path(fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)) do return 0

	exposure_cache_ensure_loaded_locked(real_mdir)
	return exposure_aggregate_locked(window_days, now_ts, nil)
}

// Fast warm snapshot of `first_log_ts` and per-ID `last_seen` timestamps from the in-memory
// cache (zero JSONL disk reads when warm; preserves history across compactions).
@(private = "package")
exposure_log_decay_snapshot :: proc(allocator := context.temp_allocator) -> (first_log_ts: i64, last_seen: map[string]i64) {
	last_seen = make(map[string]i64, 16, allocator)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return 0, last_seen
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	if memory_is_symlink_path(fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)) do return 0, last_seen

	exposure_cache_ensure_loaded_locked(real_mdir)
	first_log_ts = exposure_cache.first_log_ts
	for id, se in exposure_cache.last_seen {
		last_seen[strings.clone(id, allocator)] = se.last_ts
	}
	return first_log_ts, last_seen
}

// Aggregates exposure counts and last-exposed timestamps per ID over the last `window_days`
// (or all entries if window_days <= 0). Strictly read-only: never creates files or dirs.
// Uses the hydrated in-memory cache (zero JSONL reads when warm) and preserves compaction-safe
// per-ID `last_seen` timestamps.
exposure_log_stats :: proc(
	window_days: int,
	allocator := context.temp_allocator,
	now_ts: i64 = 0,
) -> (stats: map[string]Exposure_Stat, total: int) {
	stats = make(map[string]Exposure_Stat, 16, allocator)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return stats, 0
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	log_path := fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)
	if memory_is_symlink_path(log_path) do return stats, 0

	exposure_cache_ensure_loaded_locked(real_mdir)
	total = exposure_aggregate_locked(window_days, now_ts, &stats, allocator)
	return stats, total
}

// Bounded attribution snapshot mapping each entry ID to its distinct exposed and holdout
// session_hash sets over the last `window_days` (default 60d).
// Strictly reads from the hydrated in-memory exposure_cache (zero extra disk reads when warm).
// Admits entries in reverse chronological order (newest first) when hitting the entry cap so
// active memories are prioritized, keeps exposed/holdout sets strictly disjoint per entry, and
// reports `window_truncated = true` when compaction/cap trimmed part of the requested window.
exposure_log_attribution_snapshot :: proc(
	window_days: int = 60,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> (out: map[string]Exposure_Attribution, window_truncated: bool) {
	out = make(map[string]Exposure_Attribution, 16, allocator)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return out, false
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	if memory_is_symlink_path(fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)) do return out, false

	exposure_cache_ensure_loaded_locked(real_mdir)

	now := now_ts > 0 ? now_ts : time.time_to_unix(time.now())
	cutoff := window_days > 0 ? now - i64(window_days) * 86400 : 0
	max_entries := exposure_attribution_max_entries > 0 ? exposure_attribution_max_entries : EXPOSURE_ATTRIBUTION_MAX_ENTRIES

	Arm_Sets :: struct {
		exposed: map[string]bool,
		holdout: map[string]bool,
	}
	acc := make(map[string]Arm_Sets, 16, context.temp_allocator)

	oldest_retained_ts: i64 = 0
	for idx := len(exposure_cache.recent_events) - 1; idx >= 0; idx -= 1 {
		ev := exposure_cache.recent_events[idx]
		if ev.ts > 0 && (oldest_retained_ts == 0 || ev.ts < oldest_retained_ts) {
			oldest_retained_ts = ev.ts
		}
		if window_days > 0 && ev.ts < cutoff do continue
		if ev.is_open do continue // memory_open never contaminates holdout/exposed quarantine attribution
		if ev.id == "" || ev.session_hash == "" do continue

		sets, has := acc[ev.id]
		if !has {
			if len(acc) >= max_entries do continue
			sets = Arm_Sets{
				exposed = make(map[string]bool, 8, context.temp_allocator),
				holdout = make(map[string]bool, 4, context.temp_allocator),
			}
		}
		if ev.holdout {
			if !(ev.session_hash in sets.exposed) && len(sets.holdout) < EXPOSURE_ATTRIBUTION_MAX_SESSIONS_PER_ENTRY {
				sets.holdout[ev.session_hash] = true
			}
		} else {
			if len(sets.exposed) < EXPOSURE_ATTRIBUTION_MAX_SESSIONS_PER_ENTRY {
				sets.exposed[ev.session_hash] = true
			}
			delete_key(&sets.holdout, ev.session_hash)
		}
		acc[ev.id] = sets
	}

	if window_days > 0 && exposure_cache.first_log_ts > 0 {
		if oldest_retained_ts > 0 && oldest_retained_ts > cutoff && exposure_cache.first_log_ts < oldest_retained_ts {
			window_truncated = true
		} else if oldest_retained_ts == 0 && len(exposure_cache.last_seen) > 0 && exposure_cache.first_log_ts < now {
			window_truncated = true
		}
	}

	for id, sets in acc {
		exp_list := make([dynamic]string, 0, len(sets.exposed), allocator)
		for sh in sets.exposed {
			append(&exp_list, strings.clone(sh, allocator))
		}
		slice.sort(exp_list[:])

		hold_list := make([dynamic]string, 0, len(sets.holdout), allocator)
		for sh in sets.holdout {
			append(&hold_list, strings.clone(sh, allocator))
		}
		slice.sort(hold_list[:])

		out[strings.clone(id, allocator)] = Exposure_Attribution{
			exposed_sessions = exp_list,
			holdout_sessions = hold_list,
		}
	}
	return out, window_truncated
}

// Distinct session hashes in which entry `id` of `kind` was delivered (non-holdout, non-open) within
// [from_ts, to_ts), from the hydrated exposure cache. ok = false when the log is unavailable.
// Used by the weekly curator as the per-session "used the skill" measure for papercut Cases.
@(private = "package")
exposure_log_sessions_in_window :: proc(id, kind: string, from_ts, to_ts: i64, allocator := context.temp_allocator) -> (sessions: map[string]struct{}, ok: bool) {
	sessions = make(map[string]struct{}, 8, allocator)
	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)
	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return sessions, false
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	if memory_is_symlink_path(fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)) do return sessions, false
	exposure_cache_ensure_loaded_locked(real_mdir)
	for ev in exposure_cache.recent_events {
		if ev.ts < from_ts || ev.ts >= to_ts || ev.holdout || ev.is_open do continue
		if ev.id != id || ev.kind != kind || ev.session_hash == "" do continue
		sessions[strings.clone(ev.session_hash, allocator)] = {}
	}
	return sessions, true
}

// Aggregates non-holdout exposure/open counts and distinct UTC days per ID over the last
// `window_days` (default 60d) strictly from the hydrated in-memory exposure cache (zero extra
// disk reads when warm; never creates files or dirs). Used by Curator for L0 promotion candidates.
@(private = "package")
exposure_log_promotion_stats :: proc(
	window_days: int = 60,
	now_ts: i64 = 0,
	allocator := context.temp_allocator,
) -> map[string]Exposure_Promo_Stat {
	out := make(map[string]Exposure_Promo_Stat, 16, allocator)

	sync.lock(&exposure_log_mu)
	defer sync.unlock(&exposure_log_mu)

	mdir_raw := exposure_log_dir_locked(context.temp_allocator)
	if mdir_raw == "" || memory_is_symlink_path(mdir_raw) || !os.is_dir(mdir_raw) do return out
	real_mdir := fs_real(mdir_raw)
	if real_mdir == "" do real_mdir = mdir_raw
	if memory_is_symlink_path(fmt.tprintf("%s/%s", real_mdir, EXPOSURE_LOG_FILENAME)) do return out

	exposure_cache_ensure_loaded_locked(real_mdir)

	now := now_ts > 0 ? now_ts : time.time_to_unix(time.now())
	cutoff := window_days > 0 ? now - i64(window_days) * 86400 : 0

	Promo_Acc :: struct {
		hits:           int,
		open_hits:      int,
		last_ts:        i64,
		kind:           string,
		days:           map[i64]bool,
		open_sess_days: map[string]bool,
	}
	acc := make(map[string]Promo_Acc, 16, context.temp_allocator)

	for ev in exposure_cache.recent_events {
		if ev.holdout || ev.id == "" || ev.ts <= 0 do continue
		if window_days > 0 && ev.ts < cutoff do continue

		pa, has := acc[ev.id]
		if !has {
			pa.days = make(map[i64]bool, 4, context.temp_allocator)
			pa.open_sess_days = make(map[string]bool, 4, context.temp_allocator)
			pa.kind = ev.kind
		}
		day := ev.ts / 86400
		if ev.is_open {
			// Deduplicate repeated memory_open calls for the same (entry_id, session_key) per UTC day
			// (including anonymous UI/panel callers with empty session_hash).
			sess_tag := ev.session_hash != "" ? ev.session_hash : "_anon"
			sd_key := fmt.tprintf("%s|%d", sess_tag, day)
			if sd_key in pa.open_sess_days {
				if ev.ts > pa.last_ts do pa.last_ts = ev.ts
				acc[ev.id] = pa
				continue
			}
			pa.open_sess_days[sd_key] = true
		}
		pa.hits += 1
		if ev.is_open do pa.open_hits += 1
		if ev.ts > pa.last_ts do pa.last_ts = ev.ts
		if pa.kind == "" && ev.kind != "" do pa.kind = ev.kind
		pa.days[day] = true
		acc[ev.id] = pa
	}

	for id, pa in acc {
		out[strings.clone(id, allocator)] = Exposure_Promo_Stat{
			hits          = pa.hits,
			open_hits     = pa.open_hits,
			distinct_days = len(pa.days),
			last_ts       = pa.last_ts,
			kind          = pa.kind != "" ? strings.clone(pa.kind, allocator) : "",
		}
	}
	return out
}
