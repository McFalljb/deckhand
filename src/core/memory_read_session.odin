package core

// Atlas Bitter-Lesson Memory PR 1:
//   - `memory_sessions`: scoped session directory over `sources LEFT JOIN session_stats`
//     (opaque `sess_<16hex>` IDs only; titles & summaries sanitized and data-fenced).
//   - `memory_read_session` (`long_running = true`): read a contiguous prose-turn window
//     `from_turn..to_turn` (capped at 100 turns / 32 KiB) for a `sess_<16hex>` handle.
//     Serves from SQLite `chunks` when `chunks_complete == 1 && stamp_matches && !include_tools`;
//     otherwise streams from the validated regular FD (`O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`,
//     `fstat(S_ISREG)`, canonical root & credential inode check — zero TOCTOU) on a bounded
//     background worker thread supporting plain `.jsonl` (with a bounded turn->offset checkpoint
//     cache) and Codex `.jsonl.zst` (hard 64 MiB decompressed scan cap).
//
// Security invariants:
// - Both commands are `who = .Query`, `q3 = true` (never broadcast), and in `MOD_DENIED_COMMANDS`.
// - `memory_read_session` emits `Finished_Event{private = true}` so transcript bytes never enter
//   the public event replay ring.
// - `include_tools` is strictly restricted to the local user (`.Internal` or local `.UI`),
//   local Atlas (`memory_caller_is_atlas`), OR a local project tab whose canonical project matches
//   the session (or any project when `memory_cross_project` is enabled) — never `.Mod`, hub, web,
//   or `.Script`.

import "base:runtime"
import "core:crypto/sha2"
import "core:encoding/json"
import "core:fmt"
import "core:hash"
import "core:mem/virtual"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import sq "../sqlite"
import "../zstd"

// ---- commands ----

Memory_Sessions :: struct {
	harness:      string `cmd:"omit"`, // "", "claude", "pi", "codex", "copilot"
	project_id:   u64    `cmd:"omit"`,
	all_projects: bool   `cmd:"omit"`,
	account:      string `cmd:"omit"`,
	all_accounts: bool   `cmd:"omit"`,
	model:        string `cmd:"omit"`,
	since:        string `cmd:"omit"`, // YYYY-MM-DD
	until:        string `cmd:"omit"`, // YYYY-MM-DD
	min_errors:   int    `cmd:"omit,nonneg,max=100"`,
	limit:        int    `cmd:"omit,nonneg,max=100"`, // default 20
	offset:       int    `cmd:"omit,nonneg"`,
}

Memory_Read_Session :: struct {
	session_id:    string,
	from_turn:     int    `cmd:"omit,nonneg"`, // default 1
	to_turn:       int    `cmd:"omit,nonneg"`, // default from_turn + 19; span capped at 100
	include_tools: bool   `cmd:"omit"`,        // strictly local user OR session's own local project tab
	expect_hash:   string `cmd:"omit"`,        // optional 6-hex content hash prefix for stale_ref detection
}

// ---- constants ----

MEMORY_SESSIONS_DEFAULT_LIMIT :: 20
MEMORY_SESSIONS_MAX_LIMIT :: 100
MEMORY_READ_SESSION_DEFAULT_SPAN :: 20
MEMORY_READ_SESSION_MAX_TURNS :: 100
MEMORY_READ_SESSION_MAX_BYTES :: 32 * 1024
MEMORY_READ_TOOL_SNIPPET_MAX :: 4096
MEMORY_READ_SCAN_MAX_BYTES :: 64 * 1024 * 1024
MEMORY_READ_ZST_MAX_OUT_BYTES :: MEMORY_READ_SCAN_MAX_BYTES
MEMORY_READ_MAX_GLOBAL_WORKERS :: 4
MEMORY_TURN_CACHE_MAX_FILES :: 64
MEMORY_TURN_CHECKPOINT_STRIDE :: 25
MEMORY_TURN_CACHE_MAX_POINTS :: 1024

// Overridable in unit tests.
memory_read_scan_max_bytes: i64 = MEMORY_READ_SCAN_MAX_BYTES
memory_read_zst_max_out_bytes: i64 = MEMORY_READ_ZST_MAX_OUT_BYTES

// ---- session ID & turn hash helpers ----

@(private = "package")
memory_session_id_valid :: proc(id: string) -> bool {
	if len(id) != 21 || !strings.has_prefix(id, "sess_") do return false
	for i in 5 ..< 21 {
		c := id[i]
		is_hex := (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f')
		if !is_hex do return false
	}
	return true
}

// First 6 lowercase hex chars of SHA-256 of a redacted prose turn body (e.g. "User: ...").
// Shared between SQLite fast-path, raw disk streaming, and PR 4 content-hashed L2 refs.
@(private = "package")
memory_turn_hash6 :: proc(redacted_body: string, allocator := context.temp_allocator) -> string {
	ctx: sha2.Context_256
	sha2.init_256(&ctx)
	sha2.update(&ctx, transmute([]u8)redacted_body)
	digest: [32]u8
	sha2.final(&ctx, digest[:])
	hex := "0123456789abcdef"
	buf: [6]u8
	for i in 0 ..< 3 {
		buf[i * 2] = hex[digest[i] >> 4]
		buf[i * 2 + 1] = hex[digest[i] & 0x0f]
	}
	return strings.clone(string(buf[:]), allocator)
}

// Appends the canonical project + account/harness WHERE predicates for `sources` alias `s`
// (reused by memory_sessions and atlas_problems so there is one SQL scoping implementation).
// Returns the 1-based parameter index bound for `sc.project_path` (0 if none).
@(private = "package")
memory_append_sources_scope_where :: proc(sb: ^strings.Builder, binds: ^[dynamic]string, sc: Memory_Scope) -> (project_param_idx: int) {
	next_param :: proc(binds: ^[dynamic]string, val: string) -> int {
		append(binds, val)
		return len(binds)
	}
	write_harness_scope :: proc(sb: ^strings.Builder, binds: ^[dynamic]string, sc: Memory_Scope) {
		parts := make([dynamic]string, context.temp_allocator)
		if sc.claude_account != "" {
			ca := next_param(binds, sc.claude_account)
			append(&parts, fmt.tprintf("(s.harness = 'claude' AND s.account_id = ?%d)", ca))
		}
		if sc.codex_account != "" {
			xa := next_param(binds, sc.codex_account)
			append(&parts, fmt.tprintf("(s.harness = 'codex' AND s.account_id = ?%d)", xa))
		}
		if sc.copilot_account != "" {
			pa := next_param(binds, sc.copilot_account)
			append(&parts, fmt.tprintf("(s.harness = 'copilot' AND s.account_id = ?%d)", pa))
		}
		if sc.allow_pi {
			append(&parts, "(s.harness = 'pi' AND s.account_id = '')")
		}
		if len(parts) == 0 {
			strings.write_string(sb, "0")
			return
		}
		for part, i in parts {
			if i > 0 do strings.write_string(sb, " OR ")
			strings.write_string(sb, part)
		}
	}

	if sc.is_project_tab {
		if sc.project_path == "" {
			strings.write_string(sb, " AND 0")
			return 0
		}
		pidx := next_param(binds, sc.project_path)
		fmt.sbprintf(sb, " AND (s.canonical_project = ?%d OR (s.canonical_project = '' AND s.project_path = ?%d)) AND (", pidx, pidx)
		write_harness_scope(sb, binds, sc)
		strings.write_byte(sb, ')')
		return pidx
	}
	if sc.project_path != "" {
		project_param_idx = next_param(binds, sc.project_path)
		fmt.sbprintf(sb, " AND (s.canonical_project = ?%d OR (s.canonical_project = '' AND s.project_path = ?%d))", project_param_idx, project_param_idx)
	}
	if !sc.all_accounts {
		strings.write_string(sb, " AND (")
		write_harness_scope(sb, binds, sc)
		strings.write_byte(sb, ')')
	}
	return project_param_idx
}

// ---- memory_sessions ----

memory_caller_may_sessions :: proc(caller: Caller, c: Memory_Sessions) -> bool {
	return memory_caller_may_scoped_query(caller, c.project_id, c.account, c.all_accounts, c.all_projects)
}

memory_sessions_apply :: proc(c: Memory_Sessions, caller: Caller) -> (r: Result, changed: bool) {
	t0 := time.tick_now()
	if c.harness != "" && c.harness != "claude" && c.harness != "pi" && c.harness != "codex" && c.harness != "copilot" {
		return fail("harness must be claude, pi, codex, or copilot"), false
	}

	sc, serr := memory_resolve_search_scope(caller, Memory_Search{
		harness      = c.harness,
		project_id   = c.project_id,
		all_projects = c.all_projects,
		account      = c.account,
		all_accounts = c.all_accounts,
	})
	if serr != "" do return fail(serr), false

	limit := c.limit > 0 ? min(c.limit, MEMORY_SESSIONS_MAX_LIMIT) : MEMORY_SESSIONS_DEFAULT_LIMIT
	offset := max(c.offset, 0)

	db_path := memory_db_path()
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return fail(oerr), false

	indexing := memory_sync_kick_if_needed(db_path)

	Session_Row :: struct {
		session_id:              string,
		harness:                 string,
		project:                 string,
		account_label:           string,
		model:                   string,
		date:                    string,
		title:                   string,
		turn_count:              int,
		chunks_complete:         bool,
		skipped_oversized_lines: int,
		tool_calls:              int,
		max_err_streak:          int,
		interrupts:              int,
		episode_summary:         string,
	}

	run_sessions_query :: proc(db: ^sq.DB, c: Memory_Sessions, sc: Memory_Scope, limit, offset: int) -> (rows: [dynamic]Session_Row, total: int, err: string) {
		rows = make([dynamic]Session_Row, 0, min(limit, 32), context.temp_allocator)
		if berr := sq.exec(db, "BEGIN DEFERRED"); berr != "" do return rows, 0, berr
		defer sq.rollback(db)

		where_b := strings.builder_make(context.temp_allocator)
		strings.write_string(&where_b, " WHERE s.kind = 'transcript' AND s.is_subagent = 0 AND s.session_id != '' AND (st.source_path IS NOT NULL OR s.title != '')")

		binds := make([dynamic]string, context.temp_allocator)
		next_param :: proc(binds: ^[dynamic]string, val: string) -> int {
			append(binds, val)
			return len(binds)
		}

		if c.harness != "" {
			idx := next_param(&binds, c.harness)
			fmt.sbprintf(&where_b, " AND s.harness = ?%d", idx)
		}
		if model := strings.trim_space(c.model); model != "" {
			idx := next_param(&binds, strings.to_lower(model, context.temp_allocator))
			fmt.sbprintf(&where_b, " AND INSTR(LOWER(COALESCE(st.model, '')), ?%d) > 0", idx)
		}
		if since := strings.trim_space(c.since); since != "" {
			idx := next_param(&binds, since)
			fmt.sbprintf(&where_b, " AND strftime('%%Y-%%m-%%d', COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000), 'unixepoch') >= ?%d", idx)
		}
		if until := strings.trim_space(c.until); until != "" {
			idx := next_param(&binds, until)
			fmt.sbprintf(&where_b, " AND strftime('%%Y-%%m-%%d', COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000), 'unixepoch') <= ?%d", idx)
		}
		if c.min_errors > 0 {
			fmt.sbprintf(&where_b, " AND COALESCE(st.max_err_streak, 0) >= %d", c.min_errors)
		}

		_ = memory_append_sources_scope_where(&where_b, &binds, sc)

		where_sql := strings.to_string(where_b)

		count_sql := fmt.tprintf("SELECT COUNT(*) FROM sources s LEFT JOIN session_stats st ON st.source_path = s.path%s", where_sql)
		cst, cerr := sq.prepare(db, count_sql)
		if cerr != "" || cst == nil do return rows, 0, cerr != "" ? cerr : "failed to count sessions"
		for val, i in binds do sq.bind_text(cst, i + 1, val)
		if sq.step(cst) == sq.ROW do total = int(sq.column_int64(cst, 0))
		sq.finalize(cst)

		page_sql := fmt.tprintf(`
			SELECT s.session_id, s.harness, s.project_path, s.canonical_project, s.account_label,
			       COALESCE(st.model, ''),
			       COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000) AS eff_ts,
			       s.title, s.turn_count, s.chunks_complete, s.skipped_oversized_lines,
			       COALESCE(st.tool_calls, 0), COALESCE(st.max_err_streak, 0),
			       COALESCE(st.interrupts, 0), s.episode_summary
			FROM sources s
			LEFT JOIN session_stats st ON st.source_path = s.path
			%s
			ORDER BY eff_ts DESC, s.session_id ASC
			LIMIT %d OFFSET %d
		`, where_sql, limit, offset)
		pst, perr := sq.prepare(db, page_sql)
		if perr != "" || pst == nil do return rows, 0, perr != "" ? perr : "failed to list sessions"
		defer sq.finalize(pst)
		for val, i in binds do sq.bind_text(pst, i + 1, val)

		for sq.step(pst) == sq.ROW {
			raw_proj := sq.column_text(pst, 2)
			canon_proj := sq.column_text(pst, 3)
			eff_ts := sq.column_int64(pst, 6)
			date_s := eff_ts > 0 ? date_from_ns(eff_ts * 1_000_000_000) : ""
			raw_title := memory_sanitize_title(sq.column_text(pst, 7))
			raw_summary := memory_sanitize_title(sq.column_text(pst, 14))
			append(&rows, Session_Row{
				session_id              = sq.column_text(pst, 0),
				harness                 = sq.column_text(pst, 1),
				project                 = memory_project_label(canon_proj != "" ? canon_proj : raw_proj),
				account_label           = sq.column_text(pst, 4),
				model                   = sq.column_text(pst, 5),
				date                    = date_s,
				title                   = memory_fence(raw_title),
				turn_count              = int(sq.column_int64(pst, 8)),
				chunks_complete         = sq.column_int64(pst, 9) != 0,
				skipped_oversized_lines = int(sq.column_int64(pst, 10)),
				tool_calls              = int(sq.column_int64(pst, 11)),
				max_err_streak          = int(sq.column_int64(pst, 12)),
				interrupts              = int(sq.column_int64(pst, 13)),
				episode_summary         = raw_summary != "" ? memory_fence(raw_summary) : "",
			})
		}
		return rows, total, ""
	}

	rows, total, qerr := run_sessions_query(db, c, sc, limit, offset)
	if qerr != "" && memory_query_db_invalidate_on_err(db) {
		if db2, e2 := memory_query_db_get(db_path); e2 == "" {
			db = db2
			rows, total, qerr = run_sessions_query(db, c, sc, limit, offset)
		}
	}
	if qerr != "" do return fail(qerr), false

	b := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&b, `{{"total":%d,"fenced":true`, total)
	if indexing do strings.write_string(&b, `,"indexing":true`)
	strings.write_string(&b, `,"note":`); json_quote(&b, MEMORY_DATA_NOTE)
	strings.write_string(&b, `,"sessions":[`)
	for row, i in rows {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_byte(&b, '{')
		strings.write_string(&b, `"session_id":`); json_quote(&b, row.session_id)
		strings.write_string(&b, `,"harness":`); json_quote(&b, row.harness)
		strings.write_string(&b, `,"project":`); json_quote(&b, row.project)
		if row.account_label != "" {
			strings.write_string(&b, `,"account":`); json_quote(&b, row.account_label)
		}
		if row.model != "" {
			strings.write_string(&b, `,"model":`); json_quote(&b, row.model)
		}
		strings.write_string(&b, `,"date":`); json_quote(&b, row.date)
		strings.write_string(&b, `,"title":`); json_quote(&b, row.title)
		fmt.sbprintf(
			&b,
			`,"turn_count":%d,"chunks_complete":%s,"skipped_oversized_lines":%d,"tool_calls":%d,"max_err_streak":%d,"interrupts":%d`,
			row.turn_count,
			row.chunks_complete ? "true" : "false",
			row.skipped_oversized_lines,
			row.tool_calls,
			row.max_err_streak,
			row.interrupts,
		)
		if row.episode_summary != "" {
			strings.write_string(&b, `,"episode_summary":`); json_quote(&b, row.episode_summary)
		}
		strings.write_byte(&b, '}')
	}
	strings.write_string(&b, "]}")

	lat_ms := i64(time.duration_milliseconds(time.tick_since(t0)))
	memory_metrics_append(fmt.tprintf(
		`{{"ts":%q,"op":"sessions","caller":%q,"total":%d,"returned":%d,"latency_ms":%d}}`,
		log_stamp(time.now()), caller_kind_label(caller.kind), total, len(rows), lat_ms,
	))

	return {ok = true, data = strings.to_string(b)}, false
}

// ---- bounded turn->byte-offset checkpoint cache (plain .jsonl only) ----

@(private = "file")
Memory_Turn_Cache_Key :: struct {
	dev:   u64,
	inode: u64,
	mtime: i64,
	size:  i64,
}

@(private = "file")
Memory_Turn_Checkpoint :: struct {
	turn:   int, // prose turn index completed BEFORE byte_offset (next line begins turn + 1)
	offset: i64,
	prov:   Claude_Session_Provenance, // provenance state immediately before byte_offset
}

@(private = "file")
Memory_Turn_Cache_Entry :: struct {
	key:       Memory_Turn_Cache_Key,
	last_used: u64,
	points:    [dynamic]Memory_Turn_Checkpoint, // heap
}

@(private = "file")
Memory_Turn_Cache :: struct {
	mu:      sync.Mutex,
	clock:   u64,
	entries: [dynamic]Memory_Turn_Cache_Entry, // heap
}

@(private = "file")
memory_turn_cache: Memory_Turn_Cache

@(private = "package")
memory_turn_cache_reset :: proc() {
	sync.lock(&memory_turn_cache.mu)
	defer sync.unlock(&memory_turn_cache.mu)
	for &e in memory_turn_cache.entries {
		delete(e.points)
	}
	delete(memory_turn_cache.entries)
	memory_turn_cache.entries = {}
	memory_turn_cache.clock = 0
}

@(private = "file")
memory_turn_cache_lookup :: proc(key: Memory_Turn_Cache_Key, target_turn: int) -> (cp: Memory_Turn_Checkpoint, ok: bool) {
	if target_turn <= 1 do return {}, false
	sync.lock(&memory_turn_cache.mu)
	defer sync.unlock(&memory_turn_cache.mu)
	for &e in memory_turn_cache.entries {
		if e.key != key do continue
		memory_turn_cache.clock += 1
		e.last_used = memory_turn_cache.clock
		best := Memory_Turn_Checkpoint{}
		for pt in e.points {
			if pt.turn < target_turn && pt.turn > best.turn && pt.offset > 0 {
				best = pt
			}
		}
		return best, best.turn > 0
	}
	return {}, false
}

@(private = "file")
memory_turn_cache_store :: proc(key: Memory_Turn_Cache_Key, new_points: []Memory_Turn_Checkpoint) {
	if len(new_points) == 0 do return
	heap := runtime.heap_allocator()
	sync.lock(&memory_turn_cache.mu)
	defer sync.unlock(&memory_turn_cache.mu)
	if memory_turn_cache.entries.allocator.procedure == nil {
		memory_turn_cache.entries = make([dynamic]Memory_Turn_Cache_Entry, 0, 16, heap)
	}
	memory_turn_cache.clock += 1
	now_clk := memory_turn_cache.clock

	idx := -1
	for &e, i in memory_turn_cache.entries {
		if e.key == key {
			idx = i
			e.last_used = now_clk
			break
		}
	}
	if idx < 0 {
		if len(memory_turn_cache.entries) >= MEMORY_TURN_CACHE_MAX_FILES {
			evict := 0
			for e, i in memory_turn_cache.entries {
				if e.last_used < memory_turn_cache.entries[evict].last_used {
					evict = i
				}
			}
			delete(memory_turn_cache.entries[evict].points)
			ordered_remove(&memory_turn_cache.entries, evict)
		}
		append(&memory_turn_cache.entries, Memory_Turn_Cache_Entry{
			key       = key,
			last_used = now_clk,
			points    = make([dynamic]Memory_Turn_Checkpoint, 0, len(new_points), heap),
		})
		idx = len(memory_turn_cache.entries) - 1
	}

	dst := &memory_turn_cache.entries[idx].points
	for np in new_points {
		if len(dst^) >= MEMORY_TURN_CACHE_MAX_POINTS do break
		exists := false
		for ex in dst^ {
			if ex.turn == np.turn {
				exists = true
				break
			}
		}
		if !exists do append(dst, np)
	}
}

// ---- streaming turn-window reader (consumes already-validated posix.FD directly) ----

@(private = "package")
Memory_Window_Turn :: struct {
	turn_idx:   int,
	role:       string, // "user" | "assistant"
	prose_body: string, // redacted "User: ..." or "Assistant: ..."
	tool_notes: [dynamic]string,
}

@(private = "package")
Memory_Turn_Window_Result :: struct {
	turns:                   [dynamic]Memory_Window_Turn,
	skipped_oversized_lines: int,
	saw_more_after_to:       bool,
	scan_capped:             bool,
	ok:                      bool,
	err:                     string,
}

@(private = "file")
memory_compact_tool_args :: proc(v: json.Value, alloc: runtime.Allocator) -> string {
	if v == nil do return ""
	// Redact parsed, JSON-unescaped string values BEFORE marshaling so escaped quotes/newlines
	// (e.g. \"Bearer ...\" or PEM \n blocks inside Codex JSON-encoded arguments) never evade regexes.
	red_v := memory_redact_json_value(v, context.temp_allocator)
	raw := ""
	#partial switch x in red_v {
	case json.String:
		raw = string(x)
	case:
		if data, merr := json.marshal(red_v, allocator = context.temp_allocator); merr == nil {
			raw = string(data)
		}
	}
	raw = strings.trim_space(raw)
	if raw == "" do return ""
	red := memory_redact(raw, context.temp_allocator)
	if len(red) > MEMORY_READ_TOOL_SNIPPET_MAX {
		red = fmt.tprintf("%s…", cut_utf8(red, MEMORY_READ_TOOL_SNIPPET_MAX - 3))
	}
	return strings.clone(red, alloc)
}

@(private = "file")
memory_compact_tool_output :: proc(raw_out: string, alloc: runtime.Allocator) -> string {
	t := strings.trim_space(raw_out)
	if t == "" do return ""
	red := memory_redact(t, context.temp_allocator)
	if len(red) > MEMORY_READ_TOOL_SNIPPET_MAX {
		red = fmt.tprintf("%s…", cut_utf8(red, MEMORY_READ_TOOL_SNIPPET_MAX - 3))
	}
	return strings.clone(red, alloc)
}

// Optional private Investigator selector. The index's turn is the count
// BEFORE assistant prose on the call line. Citation turns are the reader's
// anchors AFTER prose. Only return the exact, unique pair, never its neighbours.
@(private = "package")
Memory_Hit :: struct {
	call_hash, ts_ms: i64,
	indexed_turn:     int,
	tool, key:        string,
	home, real_home:  string,
}

// Streams prose turns [from_turn..to_turn] (and optional redacted tool calls/results anchored to
// those turns) directly from an already-validated posix.FD (zero TOCTOU). Supports both plain
// .jsonl (with bounded turn->byte-offset checkpoint cache) and Codex .jsonl.zst (hard 64 MiB
// decompressed scan cap).
@(private = "package")
memory_read_transcript_turn_window :: proc(
	fd: posix.FD,
	stamp: Disk_Stamp,
	harness: string,
	path: string,
	from_turn: int,
	to_turn: int,
	include_tools: bool,
	cancel_flag: ^bool,
	alloc: runtime.Allocator,
	hit: ^Memory_Hit = nil,
) -> Memory_Turn_Window_Result {
	res := Memory_Turn_Window_Result{
		turns = make([dynamic]Memory_Window_Turn, 0, min(to_turn - from_turn + 1, 32), alloc),
	}

	is_zst := strings.has_suffix(strings.to_lower(path, context.temp_allocator), ".jsonl.zst")
	cache_key := Memory_Turn_Cache_Key{
		dev   = stamp.dev,
		inode = stamp.inode,
		mtime = stamp.mtime,
		size  = stamp.size,
	}

	start_turn := 0
	start_offset: i64 = 0
	start_prov: Claude_Session_Provenance
	if hit == nil && !is_zst && from_turn > 1 {
		if cp, found := memory_turn_cache_lookup(cache_key, from_turn); found && cp.offset > 0 && cp.offset < stamp.size {
			if posix.lseek(fd, posix.off_t(cp.offset), .SET) >= 0 {
				start_turn = cp.turn
				start_offset = cp.offset
				start_prov = cp.prov
			}
		}
	}

	Scan_Ctx :: struct {
		hit:                     ^Memory_Hit,
		tracker:                 Tool_Call_Tracker,
		call_id, failure:        string,
		call_turn, result_turn:  int,
		ambiguous:               bool,
		alloc:                   runtime.Allocator,
		harness:                 string,
		from_turn:               int,
		to_turn:                 int,
		include_tools:           bool,
		turn_idx:                int,
		skipped_oversized_lines: int,
		saw_more_after_to:       bool,
		prov:                    Claude_Session_Provenance,
		prov_before_line:        Claude_Session_Provenance,
		codex_subagent:          bool,
		codex_last_role:         string,
		codex_last_hash:         u64,
		codex_last_len:          int,
		codex_last_from_event:   bool,
		codex_last_paired:       bool,
		turns:                   ^[dynamic]Memory_Window_Turn,
		pending_pre_tools:       [dynamic]string,
		new_checkpoints:         [dynamic]Memory_Turn_Checkpoint,
		record_checkpoints:      bool,
		last_cp_turn:            int,
	}

	sctx := Scan_Ctx{
		alloc              = alloc,
		harness            = harness,
		from_turn          = from_turn,
		to_turn            = to_turn,
		include_tools      = include_tools && hit == nil,
		hit                = hit,
		turn_idx           = start_turn,
		prov               = start_prov,
		prov_before_line   = start_prov,
		turns              = &res.turns,
		pending_pre_tools  = make([dynamic]string, 0, 4, alloc),
		new_checkpoints    = make([dynamic]Memory_Turn_Checkpoint, 0, 8, alloc),
		record_checkpoints = !is_zst && hit == nil,
		last_cp_turn       = start_turn,
	}

	if hit != nil {
		if hit.call_hash == 0 || !include_tools || (harness != "claude" && harness != "pi") do return res
		tool_tracker_init(&sctx.tracker, hit.home, hit.real_home, alloc)
	}
	match_call :: proc(c: ^Scan_Ctx, part: json.Object, inp: json.Value, ts: i64) {
		id := string(part["id"].(json.String) or_else "")
		if tool_calls_hash64(id) != c.hit.call_hash do return
		name := string(part["name"].(json.String) or_else "")
		if c.call_id != "" || id == "" || name == "" || c.turn_idx != c.hit.indexed_turn {
			c.ambiguous = true
			return
		}
		c.call_id = strings.clone(id, c.alloc)
		tool_tracker_record_call(&c.tracker, id, name, inp, ts, 1, c.turn_idx, "")
		c.call_turn = -1
	}
	match_result :: proc(c: ^Scan_Ctx, id, text: string, is_err: bool, ts: i64) {
		if tool_calls_hash64(id) != c.hit.call_hash do return
		if c.call_id != id || c.call_turn <= 0 || c.result_turn != 0 {
			c.ambiguous = true
			return
		}
		_, _ = tool_tracker_record_result(&c.tracker, id, "", is_err, text, ts, c.turn_idx, "")
		c.failure = memory_compact_tool_output(text, c.alloc)
		c.result_turn = -1
	}

	attach_tool :: proc(c: ^Scan_Ctx, note: string) {
		if !c.include_tools || note == "" do return
		if len(c.turns^) > 0 {
			last := &c.turns^[len(c.turns^) - 1]
			if last.turn_idx == c.turn_idx && last.turn_idx >= c.from_turn && last.turn_idx <= c.to_turn {
				append(&last.tool_notes, note)
				return
			}
		}
		// Tool event appearing before the first prose turn when reading from turn 1.
		if c.turn_idx == 0 && c.from_turn == 1 && len(c.pending_pre_tools) < 32 {
			append(&c.pending_pre_tools, note)
		}
	}

	record_prose_turn :: proc(c: ^Scan_Ctx, role, txt: string, line_start_offset: i64) -> bool {
		// Record checkpoint right BEFORE starting turn K*25 + 1 so seeking to line_start_offset
		// with turn_idx = K*25 and prov = prov_before_line lands cleanly on the first line of turn K*25 + 1.
		if c.record_checkpoints && c.turn_idx > 0 && c.turn_idx > c.last_cp_turn &&
		   c.turn_idx % MEMORY_TURN_CHECKPOINT_STRIDE == 0 && line_start_offset > 0 {
			append(&c.new_checkpoints, Memory_Turn_Checkpoint{
				turn   = c.turn_idx,
				offset = line_start_offset,
				prov   = c.prov_before_line,
			})
			c.last_cp_turn = c.turn_idx
		}

		c.turn_idx += 1
		if c.hit != nil do return true // scan through EOF for duplicate identities
		if c.turn_idx > c.to_turn {
			c.saw_more_after_to = true
			return false // stop scanning immediately
		}
		if c.turn_idx >= c.from_turn {
			norm_role := role == "user" ? "user" : "assistant"
			prefix := norm_role == "user" ? "User: " : "Assistant: "
			body := memory_redact(strings.concatenate({prefix, txt}, context.temp_allocator), c.alloc)
			t := Memory_Window_Turn{
				turn_idx   = c.turn_idx,
				role       = norm_role,
				prose_body = body,
				tool_notes = make([dynamic]string, 0, 2, c.alloc),
			}
			if len(c.pending_pre_tools) > 0 {
				for tn in c.pending_pre_tools do append(&t.tool_notes, tn)
				clear(&c.pending_pre_tools)
			}
			append(c.turns, t)
		}
		return true
	}

	process_line :: proc(c: ^Scan_Ctx, line: string, line_start_offset: i64, line_alloc: runtime.Allocator) -> bool {
		o, o_ok := memory_parse_jsonl_object(line, line_alloc)
		if !o_ok do return true
		ts: i64
		if c.hit != nil do ts = tool_calls_parse_iso_ms(string(o["timestamp"].(json.String) or_else ""))
		defer if c.hit != nil {
			if c.call_turn == -1 do c.call_turn = c.turn_idx
			if c.result_turn == -1 do c.result_turn = c.turn_idx
		}

		switch c.harness {
		case "claude":
			c.prov_before_line = c.prov
			stop_sess, skip_ln := claude_session_check_provenance(&c.prov, o)
			if stop_sess do return false
			if skip_ln do return true
			typ, _ := o["type"].(json.String)
			if typ != "user" && typ != "assistant" do return true
			if m, _ := o["isMeta"].(json.Boolean); m do return true
			if m, _ := o["isCompactSummary"].(json.Boolean); m do return true
			msg, msg_ok := o["message"].(json.Object)
			if !msg_ok do return true
			role, _ := msg["role"].(json.String)
			if role != "user" && role != "assistant" do return true

			tb := strings.builder_make(line_alloc)
			line_tools := make([dynamic]string, 0, 2, line_alloc)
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
						if c.hit != nil && role == "assistant" do match_call(c, po, po["input"], ts)
						if c.include_tools {
							tname, _ := po["name"].(json.String)
							args := memory_compact_tool_args(po["input"], c.alloc)
							note := args != "" ? fmt.aprintf("[tool_call: %s] %s", string(tname), args, allocator = c.alloc) : fmt.aprintf("[tool_call: %s]", string(tname), allocator = c.alloc)
							append(&line_tools, note)
						}
					case "tool_result":
						if c.include_tools || c.hit != nil {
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
											if strings.builder_len(rb) > 0 do strings.write_byte(&rb, '\n')
											strings.write_string(&rb, string(rpt))
										}
									}
								}
								out_txt = strings.to_string(rb)
							}
							if c.hit != nil {
								if role == "user" do match_result(c, string(po["tool_use_id"].(json.String) or_else ""), out_txt, bool(is_err), ts)
								continue
							}
							status := is_err ? "error" : "ok"
							comp := memory_compact_tool_output(out_txt, c.alloc)
							note := comp != "" ? fmt.aprintf("[tool_result: %s] %s", status, comp, allocator = c.alloc) : fmt.aprintf("[tool_result: %s]", status, allocator = c.alloc)
							append(&line_tools, note)
						}
					}
				}
			}

			txt := strings.trim_space(strings.to_string(tb))
			keep := true
			if txt != "" {
				skip_prose := false
				if role == "user" {
					if stats_is_interrupt_text(txt) || transcript_is_automated_notice(txt) {
						skip_prose = true
					}
				}
				if !skip_prose {
					keep = record_prose_turn(c, string(role), txt, line_start_offset)
				}
			}
			if keep && len(line_tools) > 0 {
				for tn in line_tools do attach_tool(c, tn)
			}
			return keep

		case "pi":
			typ, _ := o["type"].(json.String)
			if typ != "message" do return true
			msg, msg_ok := o["message"].(json.Object)
			if !msg_ok do return true
			role, _ := msg["role"].(json.String)
			if c.hit != nil && ts <= 0 {
				#partial switch x in msg["timestamp"] {
				case json.Integer: ts = tool_calls_norm_ts_ms(i64(x))
				case json.Float: ts = tool_calls_norm_ts_ms(i64(x))
				}
			}
			switch role {
			case "user", "assistant":
				tb := strings.builder_make(line_alloc)
				line_tools := make([dynamic]string, 0, 2, line_alloc)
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
							if (c.include_tools || c.hit != nil) && role == "assistant" {
								tname, _ := po["name"].(json.String)
								inp := po["arguments"]
								if inp == nil do inp = po["input"]
								if c.hit != nil { match_call(c, po, inp, ts); continue }
								args := memory_compact_tool_args(inp, c.alloc)
								note := args != "" ? fmt.aprintf("[tool_call: %s] %s", string(tname), args, allocator = c.alloc) : fmt.aprintf("[tool_call: %s]", string(tname), allocator = c.alloc)
								append(&line_tools, note)
							}
						}
					}
				}
				txt := strings.trim_space(strings.to_string(tb))
				keep := true
				if txt != "" {
					skip_prose := false
					if role == "user" && (stats_is_interrupt_text(txt) || transcript_is_automated_notice(txt)) {
						skip_prose = true
					}
					if !skip_prose {
						keep = record_prose_turn(c, string(role), txt, line_start_offset)
					}
				}
				if keep && len(line_tools) > 0 {
					for tn in line_tools do attach_tool(c, tn)
				}
				return keep

			case "toolResult":
				if c.include_tools || c.hit != nil {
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
									if strings.builder_len(rb) > 0 do strings.write_byte(&rb, '\n')
									strings.write_string(&rb, string(rpt))
								}
							}
						}
						out_txt = strings.to_string(rb)
					}
					if c.hit != nil {
						match_result(c, string(msg["toolCallId"].(json.String) or_else ""), out_txt, bool(is_err), ts)
						return true
					}
					status := is_err ? "error" : "ok"
					comp := memory_compact_tool_output(out_txt, c.alloc)
					label := string(tname) != "" ? fmt.tprintf("%s %s", string(tname), status) : status
					note := comp != "" ? fmt.aprintf("[tool_result: %s] %s", label, comp, allocator = c.alloc) : fmt.aprintf("[tool_result: %s]", label, allocator = c.alloc)
					attach_tool(c, note)
				}
			}
			return true

		case "codex":
			typ, _ := o["type"].(json.String)
			pl, pl_ok := o["payload"].(json.Object)
			if !pl_ok do return true

			add_codex_turn :: proc(c: ^Scan_Ctx, role, txt: string, from_event: bool, line_start_offset: i64) -> bool {
				h := hash.fnv64a(transmute([]u8)txt)
				if c.codex_last_role != "" && c.codex_last_role == role && c.codex_last_len == len(txt) &&
				   c.codex_last_hash == h && !c.codex_last_paired && c.codex_last_from_event != from_event {
					c.codex_last_paired = true
					return true
				}
				c.codex_last_role = role == "user" ? "user" : "assistant"
				c.codex_last_hash = h
				c.codex_last_len = len(txt)
				c.codex_last_from_event = from_event
				c.codex_last_paired = false
				return record_prose_turn(c, c.codex_last_role, txt, line_start_offset)
			}

			switch typ {
			case "session_meta":
				if src_val, has_src := pl["source"]; has_src {
					if _, is_str := src_val.(json.String); !is_str {
						c.codex_subagent = true
						return false
					}
				}
			case "response_item":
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
					if role == "user" && (stats_is_interrupt_text(txt) || transcript_is_automated_notice(txt)) do return true
					return add_codex_turn(c, string(role), txt, from_event = false, line_start_offset = line_start_offset)

				case "function_call", "custom_tool_call":
					if c.include_tools {
						fname, _ := pl["name"].(json.String)
						inp := pl["arguments"]
						if inp == nil do inp = pl["input"]
						args := memory_compact_tool_args(inp, c.alloc)
						note := args != "" ? fmt.aprintf("[tool_call: %s] %s", string(fname), args, allocator = c.alloc) : fmt.aprintf("[tool_call: %s]", string(fname), allocator = c.alloc)
						attach_tool(c, note)
					}

				case "function_call_output", "custom_tool_call_output":
					if c.include_tools {
						out_s, _ := pl["output"].(json.String)
						is_err := stats_codex_output_looks_error(string(out_s))
						status := is_err ? "error" : "ok"
						comp := memory_compact_tool_output(string(out_s), c.alloc)
						note := comp != "" ? fmt.aprintf("[tool_result: %s] %s", status, comp, allocator = c.alloc) : fmt.aprintf("[tool_result: %s]", status, allocator = c.alloc)
						attach_tool(c, note)
					}
				}
			case "event_msg":
				pt, _ := pl["type"].(json.String)
				role := ""
				if pt == "user_message" do role = "user"
				else if pt == "agent_message" do role = "assistant"
				else do return true
				msg_str, mok := pl["message"].(json.String)
				if !mok do return true
				txt := strings.trim_space(string(msg_str))
				if txt == "" do return true
				if role == "user" && (stats_is_interrupt_text(txt) || transcript_is_automated_notice(txt)) do return true
				return add_codex_turn(c, role, txt, from_event = true, line_start_offset = line_start_offset)
			}
			return true

		case "copilot":
			// Same turn numbering as memory_chunk_copilot_transcript: user.message and top-level
			// assistant.message (a subagent's reply, with a parentToolCallId, is skipped).
			typ, _ := o["type"].(json.String)
			data, data_ok := o["data"].(json.Object)
			if typ == "" || !data_ok do return true
			switch typ {
			case "user.message", "assistant.message":
				if typ == "assistant.message" {
					if p, ok := data["parentToolCallId"].(json.String); ok && p != "" do return true
				}
				s, ok := data["content"].(json.String)
				if !ok do return true
				txt := strings.trim_space(string(s))
				if txt == "" do return true
				role := typ == "user.message" ? "user" : "assistant"
				if role == "user" && (stats_is_interrupt_text(txt) || transcript_is_automated_notice(txt)) do return true
				return record_prose_turn(c, role, txt, line_start_offset)

			case "tool.execution_start":
				if c.include_tools {
					tname, _ := data["toolName"].(json.String)
					if tname == "" do tname, _ = data["name"].(json.String)
					args := memory_compact_tool_args(data["arguments"], c.alloc)
					note := args != "" ? fmt.aprintf("[tool_call: %s] %s", string(tname), args, allocator = c.alloc) : fmt.aprintf("[tool_call: %s]", string(tname), allocator = c.alloc)
					attach_tool(c, note)
				}

			case "tool.execution_complete":
				if c.include_tools {
					is_err := false
					if ok_v, has := data["success"].(json.Boolean); has do is_err = !bool(ok_v)
					out_txt := ""
					if res, ok := data["result"].(json.Object); ok {
						if s, sok := res["content"].(json.String); sok do out_txt = string(s)
					} else if s, sok := data["result"].(json.String); sok {
						out_txt = string(s)
					}
					if eo, ok := data["error"].(json.Object); ok {
						is_err = true
						if m, mok := eo["message"].(json.String); mok && m != "" do out_txt = string(m)
					} else if es, ok := data["error"].(json.String); ok && es != "" {
						is_err = true
						out_txt = string(es)
					}
					status := is_err ? "error" : "ok"
					comp := memory_compact_tool_output(out_txt, c.alloc)
					note := comp != "" ? fmt.aprintf("[tool_result: %s] %s", status, comp, allocator = c.alloc) : fmt.aprintf("[tool_result: %s]", status, allocator = c.alloc)
					attach_tool(c, note)
				}
			}
			return true
		}
		return true
	}

	line_arena: virtual.Arena
	_ = virtual.arena_init_growing(&line_arena)
	defer virtual.arena_destroy(&line_arena)
	line_alloc := virtual.arena_allocator(&line_arena)

	line_buf := make([dynamic]u8, 0, 4096, runtime.heap_allocator())
	defer delete(line_buf)
	line_overflow := false
	line_start_off := start_offset

	dispatch :: proc(
		sctx: ^Scan_Ctx,
		line_buf: ^[dynamic]u8,
		line_overflow: ^bool,
		line_start_off: i64,
		line_arena: ^virtual.Arena,
		line_alloc: runtime.Allocator,
	) -> bool {
		defer {
			clear(line_buf)
			line_overflow^ = false
			virtual.arena_free_all(line_arena)
		}
		if line_overflow^ {
			sctx.skipped_oversized_lines += 1
			return true
		}
		if len(line_buf^) == 0 do return true
		s := strings.trim_right(string(line_buf^[:]), "\r")
		if len(s) == 0 do return true
		prev_temp := context.temp_allocator
		context.temp_allocator = line_alloc
		defer context.temp_allocator = prev_temp
		return process_line(sctx, s, line_start_off, line_alloc)
	}

	is_cancelled :: proc(flag: ^bool) -> bool {
		if flag == nil do return false
		return sync.atomic_load(flag)
	}

	keep_going := true
	if is_zst {
		d := zstd.dctx_create()
		if d == nil {
			res.err = "failed to initialize zstd decompressor"
			return res
		}
		defer zstd.dctx_free(d)
		if zstd.is_error(zstd.dctx_set_parameter(d, zstd.D_WINDOW_LOG_MAX, CODEX_ZST_WINDOW_LOG_MAX)) != 0 {
			res.err = "failed to configure zstd window limit"
			return res
		}
		in_buf: [CODEX_ZST_READ]u8
		out_chunk: [32 * 1024]u8
		max_out := memory_read_zst_max_out_bytes
		total_out: i64 = 0
		last_r: uint = 0
		saw_any := false
		cap_reached := false

		for keep_going {
			if is_cancelled(cancel_flag) {
				res.err = "cancelled"
				return res
			}
			n := posix.read(fd, raw_data(in_buf[:]), len(in_buf))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				res.err = "failed reading compressed transcript"
				return res
			}
			if n == 0 do break
			saw_any = true

			input := zstd.In_Buffer{raw_data(in_buf[:]), uint(n), 0}
			for input.pos < input.size && keep_going {
				if is_cancelled(cancel_flag) {
					res.err = "cancelled"
					return res
				}
				output := zstd.Out_Buffer{raw_data(out_chunk[:]), len(out_chunk), 0}
				before_in, before_out := input.pos, output.pos
				r := zstd.decompress_stream(d, &output, &input)
				if zstd.is_error(r) != 0 {
					res.err = "corrupt compressed transcript"
					return res
				}
				last_r = r
				if output.pos > 0 {
					rem := max_out - total_out
					if rem <= 0 {
						cap_reached = true
						keep_going = false
						break
					}
					take := int(min(i64(output.pos), rem))
					hit_cap_now := i64(output.pos) > rem
					total_out += i64(take)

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
						keep_going = dispatch(&sctx, &line_buf, &line_overflow, 0, &line_arena, line_alloc)
						off = nl + 1
					}
					if hit_cap_now && keep_going {
						cap_reached = true
						keep_going = false
						clear(&line_buf)
						break
					}
				}
				if input.pos == before_in && output.pos == before_out {
					res.err = "stalled decompressing transcript"
					return res
				}
			}
		}
		if keep_going && !cap_reached && saw_any && last_r != 0 {
			res.err = "truncated compressed transcript"
			return res
		}
		if keep_going && !cap_reached && (len(line_buf) > 0 || line_overflow) {
			_ = dispatch(&sctx, &line_buf, &line_overflow, 0, &line_arena, line_alloc)
		}
		if cap_reached {
			res.scan_capped = true
		}
	} else {
		chunk: [32 * 1024]u8
		cur_off := start_offset
		max_scan := memory_read_scan_max_bytes
		total_read: i64 = 0
		cap_reached := false
		for keep_going {
			if is_cancelled(cancel_flag) {
				res.err = "cancelled"
				return res
			}
			n := posix.read(fd, raw_data(chunk[:]), len(chunk))
			if n < 0 {
				if posix.errno() == .EINTR do continue
				res.err = "failed reading transcript"
				return res
			}
			if n == 0 do break
			rem := max_scan - total_read
			if rem <= 0 {
				cap_reached = true
				keep_going = false
				clear(&line_buf)
				break
			}
			take := int(min(i64(n), rem))
			hit_cap_now := i64(n) > rem
			total_read += i64(take)
			chunk_base := cur_off
			cur_off += i64(take)

			data := chunk[:take]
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
				keep_going = dispatch(&sctx, &line_buf, &line_overflow, line_start_off, &line_arena, line_alloc)
				off = nl + 1
				line_start_off = chunk_base + i64(off)
			}
			if hit_cap_now && keep_going {
				cap_reached = true
				keep_going = false
				clear(&line_buf)
				break
			}
		}
		if keep_going && !cap_reached && (len(line_buf) > 0 || line_overflow) {
			_ = dispatch(&sctx, &line_buf, &line_overflow, line_start_off, &line_arena, line_alloc)
		}
		if cap_reached {
			res.scan_capped = true
		}
		if len(sctx.new_checkpoints) > 0 {
			memory_turn_cache_store(cache_key, sctx.new_checkpoints[:])
		}
	}

	if sctx.codex_subagent || claude_session_is_non_human(sctx.prov) {
		res.err = "not found or out of scope"
		return res
	}

	if hit != nil {
		if sctx.ambiguous || res.scan_capped || sctx.skipped_oversized_lines != 0 || len(sctx.tracker.rows) != 1 ||
		   sctx.result_turn != sctx.call_turn || sctx.call_turn < 1 { return res }
		row := sctx.tracker.rows[0]
		if !row.is_error || row.is_benign_err || row.tool_name != hit.tool || row.err_sig != hit.key || row.ts_ms != hit.ts_ms { return res }
		notes := make([dynamic]string, 0, 2, alloc)
		append(&notes, fmt.aprintf("[tool_call: %s]", hit.tool, allocator = alloc))
		append(&notes, fmt.aprintf("[tool_result: error] %s", sctx.failure, allocator = alloc))
		append(&res.turns, Memory_Window_Turn{turn_idx = sctx.call_turn, tool_notes = notes})
	}
	res.skipped_oversized_lines = sctx.skipped_oversized_lines
	res.saw_more_after_to = sctx.saw_more_after_to
	res.ok = true
	return res
}

// ---- response formatter (shared by SQLite fast-path and async worker fallback) ----

@(private = "file")
Memory_Read_Session_Meta :: struct {
	session_id:              string,
	harness:                 string,
	date:                    string,
	project:                 string,
	account_label:           string,
	title:                   string,
	turn_count:              int,
	from_turn:               int,
	to_turn:                 int,
	include_tools:           bool,
	expect_hash:             string,
	skipped_oversized_lines: int,
}

@(private = "file")
memory_read_session_format_json :: proc(
	meta: Memory_Read_Session_Meta,
	turns: []Memory_Window_Turn,
	saw_more_after_to: bool,
	scan_capped := false,
	allocator := context.temp_allocator,
) -> string {
	// Check expect_hash against the redacted prose body of from_turn (if supplied).
	stale_ref := false
	if meta.expect_hash != "" {
		want := strings.to_lower(strings.trim_space(meta.expect_hash), context.temp_allocator)
		matched := false
		for tr in turns {
			if tr.turn_idx == meta.from_turn {
				got := memory_turn_hash6(tr.prose_body, context.temp_allocator)
				if got == want {
					matched = true
				}
				break
			}
		}
		if !matched do stale_ref = true
	}

	// Render turns into a 32 KiB bounded payload, breaking cleanly at turn boundaries.
	cb := strings.builder_make(context.temp_allocator)
	returned_from := 0
	returned_to := 0
	truncated := false
	next_turn := 0

	for tr, idx in turns {
		tb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&tb, "[Turn %d]\n%s", tr.turn_idx, tr.prose_body)
		for tn in tr.tool_notes {
			strings.write_byte(&tb, '\n')
			strings.write_string(&tb, tn)
		}
		turn_str := strings.to_string(tb)
		sep_len := strings.builder_len(cb) > 0 ? 2 : 0
		if strings.builder_len(cb) + sep_len + len(turn_str) > MEMORY_READ_SESSION_MAX_BYTES {
			if idx == 0 {
				// Single turn exceeds 32 KiB: include truncated prefix so caller makes progress.
				avail := MEMORY_READ_SESSION_MAX_BYTES - 3
				piece := cut_utf8(turn_str, max(0, avail))
				strings.write_string(&cb, piece)
				strings.write_string(&cb, "…")
				returned_from = tr.turn_idx
				returned_to = tr.turn_idx
				truncated = true
				next_turn = tr.turn_idx + 1
			} else {
				truncated = true
				next_turn = tr.turn_idx
			}
			break
		}
		if sep_len > 0 do strings.write_string(&cb, "\n\n")
		strings.write_string(&cb, turn_str)
		if returned_from == 0 do returned_from = tr.turn_idx
		returned_to = tr.turn_idx
	}

	if !truncated && saw_more_after_to && returned_to > 0 {
		next_turn = returned_to + 1
	}

	content := memory_fence(strings.to_string(cb))

	b := strings.builder_make(allocator)
	strings.write_byte(&b, '{')
	strings.write_string(&b, `"session_id":`); json_quote(&b, meta.session_id)
	strings.write_string(&b, `,"harness":`); json_quote(&b, meta.harness)
	strings.write_string(&b, `,"date":`); json_quote(&b, meta.date)
	if meta.project != "" {
		strings.write_string(&b, `,"project":`); json_quote(&b, meta.project)
	}
	if meta.account_label != "" {
		strings.write_string(&b, `,"account":`); json_quote(&b, meta.account_label)
	}
	if meta.title != "" {
		strings.write_string(&b, `,"title":`); json_quote(&b, memory_sanitize_title(meta.title))
	}
	fmt.sbprintf(
		&b,
		`,"from_turn":%d,"to_turn":%d,"returned_from":%d,"returned_to":%d,"turn_count":%d,"include_tools":%s,"truncated":%s`,
		meta.from_turn,
		meta.to_turn,
		returned_from,
		returned_to,
		meta.turn_count,
		meta.include_tools ? "true" : "false",
		truncated ? "true" : "false",
	)
	if next_turn > 0 {
		fmt.sbprintf(&b, `,"next_turn":%d`, next_turn)
	}
	if scan_capped {
		strings.write_string(&b, `,"scan_capped":true`)
	}
	if stale_ref {
		strings.write_string(&b, `,"stale_ref":true`)
	}
	fmt.sbprintf(&b, `,"skipped_oversized_lines":%d,"fenced":true,"note":`, meta.skipped_oversized_lines)
	json_quote(&b, MEMORY_DATA_NOTE)
	strings.write_string(&b, `,"content":`); json_quote(&b, content)
	strings.write_byte(&b, '}')
	return strings.to_string(b)
}

// ---- async background worker state for memory_read_session ----

@(private = "package")
Memory_Read_Caller_Key :: struct {
	kind:       Caller_Kind,
	tab_id:     u64,
	claude:     bool,
	hub:        bool,
	web:        bool,
	web_device: u64,
}

@(private = "package")
memory_read_caller_key :: proc(c: Caller) -> Memory_Read_Caller_Key {
	return Memory_Read_Caller_Key{
		kind       = c.kind,
		tab_id     = c.tab_id,
		claude     = c.claude,
		hub        = caller_from_hub(c),
		web        = caller_from_web(c),
		web_device = c.web_device,
	}
}

@(private = "package")
Memory_Read_Job :: struct {
	request_id:       u64,
	caller_key:       Memory_Read_Caller_Key,
	caller_kind:      Caller_Kind,
	started_at:       time.Tick,
	cancelled:        bool,
	// Already-validated FD when opened on core thread during stamp check (-1 = open in worker).
	fd:               posix.FD,
	stamp:            Disk_Stamp,
	path:             string, // heap
	expect_root_real: string, // heap
	cred_ids:         [dynamic]Cred_Id, // heap
	meta:             Memory_Read_Session_Meta, // heap strings
}

@(private = "file")
Memory_Read_Done :: struct {
	request_id:  u64,
	caller_kind: Caller_Kind,
	started_at:  time.Tick,
	ok:          bool,
	data:        string, // heap
	err:         string, // heap
	cancelled:   bool,
}

@(private = "file")
Memory_Read_State :: struct {
	mu:        sync.Mutex,
	cond:      sync.Cond,
	shutdown:  bool,
	active:    [dynamic]^Memory_Read_Job, // heap
	completed: [dynamic]Memory_Read_Done, // heap
}

@(private = "package")
memory_read_state: Memory_Read_State

@(private = "package")
memory_read_job_free :: proc(job: ^Memory_Read_Job) {
	if job == nil do return
	heap := runtime.heap_allocator()
	if job.fd >= 0 {
		posix.close(job.fd)
		job.fd = -1
	}
	delete(job.path, heap)
	delete(job.expect_root_real, heap)
	delete(job.cred_ids)
	delete(job.meta.session_id, heap)
	delete(job.meta.harness, heap)
	delete(job.meta.date, heap)
	delete(job.meta.project, heap)
	delete(job.meta.account_label, heap)
	delete(job.meta.title, heap)
	delete(job.meta.expect_hash, heap)
	free(job, heap)
}

@(private = "file")
memory_read_session_run_job :: proc(job: ^Memory_Read_Job, allocator := context.temp_allocator) -> (data: string, err: string) {
	fd := job.fd
	st := job.stamp
	job.fd = -1 // ownership moved locally; always closed before return
	if fd < 0 {
		open_ok: bool
		fd, st, open_ok = memory_open_regular_fd(
			job.path,
			check_cred = true,
			has_cred_snapshot = true,
			cred_ids = job.cred_ids[:],
			expect_root_real = job.expect_root_real,
		)
		if !open_ok do return "", strings.clone("not found or out of scope", allocator)
	}
	defer posix.close(fd)

	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	scratch_alloc := virtual.arena_allocator(&scratch)

	prev_temp := context.temp_allocator
	context.temp_allocator = scratch_alloc
	defer context.temp_allocator = prev_temp

	wres := memory_read_transcript_turn_window(
		fd,
		st,
		job.meta.harness,
		job.path,
		job.meta.from_turn,
		job.meta.to_turn,
		job.meta.include_tools,
		&job.cancelled,
		scratch_alloc,
	)
	if !wres.ok {
		return "", strings.clone(wres.err != "" ? wres.err : "not found or out of scope", allocator)
	}

	meta := job.meta
	meta.skipped_oversized_lines = wres.skipped_oversized_lines
	if meta.date == "" && st.mtime > 0 {
		meta.date = date_from_ns(st.mtime)
	}
	out := memory_read_session_format_json(meta, wres.turns[:], wres.saw_more_after_to, wres.scan_capped, allocator)
	return out, ""
}

@(private = "file")
memory_read_session_worker :: proc(raw_job: rawptr) {
	job := (^Memory_Read_Job)(raw_job)
	heap := runtime.heap_allocator()

	data, err := memory_read_session_run_job(job, heap)
	free_all(context.temp_allocator)

	sync.lock(&memory_read_state.mu)
	// Remove job from active list.
	for j, i in memory_read_state.active {
		if j == job {
			ordered_remove(&memory_read_state.active, i)
			break
		}
	}
	was_cancelled := sync.atomic_load(&job.cancelled)
	if !memory_read_state.shutdown && !was_cancelled && job.request_id != 0 {
		if memory_read_state.completed.allocator.procedure == nil {
			memory_read_state.completed = make([dynamic]Memory_Read_Done, heap)
		}
		append(&memory_read_state.completed, Memory_Read_Done{
			request_id  = job.request_id,
			caller_kind = job.caller_kind,
			started_at  = job.started_at,
			ok          = err == "",
			data        = data,
			err         = err,
		})
	} else {
		delete(data, heap)
		delete(err, heap)
	}
	sync.cond_broadcast(&memory_read_state.cond)
	sync.unlock(&memory_read_state.mu)

	memory_read_job_free(job)
	if platform.wake != nil do platform.wake()
}

// Drains completed async memory_read_session jobs on the core thread (called from memory_sync_tick).
@(private = "package")
memory_read_session_tick :: proc() {
	heap := runtime.heap_allocator()
	done_list: [dynamic]Memory_Read_Done

	sync.lock(&memory_read_state.mu)
	if len(memory_read_state.completed) > 0 {
		done_list = memory_read_state.completed
		memory_read_state.completed = {}
	}
	sync.unlock(&memory_read_state.mu)

	if len(done_list) == 0 do return
	defer delete(done_list)

	for d in done_list {
		defer {
			delete(d.data, heap)
			delete(d.err, heap)
		}
		lat_ms := i64(time.duration_milliseconds(time.tick_since(d.started_at)))
		memory_metrics_append(fmt.tprintf(
			`{{"ts":%q,"op":"read_session","caller":%q,"found":%v,"async":true,"latency_ms":%d}}`,
			log_stamp(time.now()), caller_kind_label(d.caller_kind), d.ok, lat_ms,
		))
		if d.ok {
			emit_event(Finished_Event{
				request_id = d.request_id,
				result     = {ok = true, data = strings.clone(d.data, context.temp_allocator)},
				private    = true,
			})
		} else {
			emit_event(Finished_Event{
				request_id = d.request_id,
				result     = fail(strings.clone(d.err != "" ? d.err : "not found or out of scope", context.temp_allocator)),
				private    = true,
			})
		}
	}
}

// Cancels an in-flight memory_read_session request when the requester cancels or disconnects.
@(private = "package")
memory_read_session_cancel :: proc(request_id: u64, why: string) -> bool {
	if request_id == 0 do return false
	heap := runtime.heap_allocator()
	found := false

	sync.lock(&memory_read_state.mu)
	for j in memory_read_state.active {
		if j.request_id == request_id {
			sync.atomic_store(&j.cancelled, true)
			found = true
			break
		}
	}
	if !found {
		for d, i in memory_read_state.completed {
			if d.request_id == request_id {
				delete(d.data, heap)
				delete(d.err, heap)
				ordered_remove(&memory_read_state.completed, i)
				found = true
				break
			}
		}
	}
	sync.unlock(&memory_read_state.mu)

	if !found do return false
	emit_event(Finished_Event{
		request_id = request_id,
		result     = {error = why, data = `{"code":"cancelled"}`},
		private    = true,
	})
	return true
}

// Cancels and waits for all active memory_read_session workers, draining queues cleanly.
@(private = "package")
memory_read_session_shutdown :: proc() {
	heap := runtime.heap_allocator()
	sync.lock(&memory_read_state.mu)
	memory_read_state.shutdown = true
	for j in memory_read_state.active {
		sync.atomic_store(&j.cancelled, true)
	}
	for len(memory_read_state.active) > 0 {
		sync.cond_wait(&memory_read_state.cond, &memory_read_state.mu)
	}
	completed := memory_read_state.completed
	memory_read_state.completed = {}
	delete(memory_read_state.active)
	memory_read_state.active = {}
	memory_read_state.shutdown = false
	sync.unlock(&memory_read_state.mu)

	for d in completed {
		if d.request_id != 0 {
			emit_event(Finished_Event{
				request_id = d.request_id,
				result     = fail("memory index is shutting down"),
				private    = true,
			})
		}
		delete(d.data, heap)
		delete(d.err, heap)
	}
	delete(completed)
	memory_turn_cache_reset()
}

// Waits until all active memory_read_session workers finish (used in unit tests).
@(private = "package")
memory_read_session_wait :: proc() {
	sync.lock(&memory_read_state.mu)
	for len(memory_read_state.active) > 0 {
		sync.cond_wait(&memory_read_state.cond, &memory_read_state.mu)
	}
	sync.unlock(&memory_read_state.mu)
}

// ---- memory_read_session command handler ----

// Fast check for whether a caller can EVER access tool-call content (used to fail fast on
// role="tool" and skip querying tool_fts on role="").
@(private = "package")
memory_caller_may_ever_include_tools :: proc(caller: Caller) -> bool {
	if caller.kind == .Mod || caller.kind == .Script || caller_from_hub(caller) || caller_from_web(caller) do return false
	if memory_is_local_user(caller) || memory_caller_is_atlas(caller) do return true
	s, is_proj := memory_caller_project_session(caller)
	return is_proj && s != nil
}

// Strict privilege gate for include_tools:
// Refused for .Mod, remote hub, paired web, Script, and cross-project tabs (unless opted in);
// permitted for .User_Here (.Internal or local .UI), local Atlas (memory_caller_is_atlas),
// or a local project tab whose canonical project matches the session (or any project when
// state.settings.memory_cross_project is enabled; account boundary is still enforced by
// memory_scope_allows_row).
@(private = "package")
memory_caller_may_include_tools :: proc(caller: Caller, row_canon_proj: string) -> bool {
	if caller.kind == .Mod || caller.kind == .Script || caller_from_hub(caller) || caller_from_web(caller) do return false
	if memory_is_local_user(caller) || memory_caller_is_atlas(caller) do return true
	s, is_proj := memory_caller_project_session(caller)
	if !is_proj || s == nil do return false
	if memory_project_cross_allowed(caller) do return true
	own := scope_canonical_project(s.cwd)
	if own == "" {
		real := fs_real(s.cwd)
		own = real != "" ? real : s.cwd
	}
	return own != "" && row_canon_proj != "" && own == row_canon_proj
}

memory_read_session_apply :: proc(c: Memory_Read_Session, caller: Caller, request_id: u64 = 0) -> (r: Result, changed: bool) {
	t0 := time.tick_now()
	sid := strings.trim_space(c.session_id)
	if sid == "" do return fail("session_id is required"), false

	read_fail :: proc(caller: Caller, t0: time.Tick) -> (Result, bool) {
		lat_ms := i64(time.duration_milliseconds(time.tick_since(t0)))
		memory_metrics_append(fmt.tprintf(
			`{{"ts":%q,"op":"read_session","caller":%q,"found":false,"latency_ms":%d}}`,
			log_stamp(time.now()), caller_kind_label(caller.kind), lat_ms,
		))
		return fail("not found or out of scope"), false
	}

	if !memory_session_id_valid(sid) do return read_fail(caller, t0)

	from_turn := c.from_turn > 0 ? c.from_turn : 1
	to_turn := c.to_turn > 0 ? c.to_turn : (from_turn + MEMORY_READ_SESSION_DEFAULT_SPAN - 1)
	if to_turn < from_turn do return fail("to_turn must be >= from_turn"), false
	if to_turn - from_turn + 1 > MEMORY_READ_SESSION_MAX_TURNS {
		to_turn = from_turn + MEMORY_READ_SESSION_MAX_TURNS - 1
	}

	db_path := memory_db_path()
	db, oerr := memory_query_db_get(db_path)
	if oerr != "" do return fail(oerr), false

	if berr := sq.exec(db, "BEGIN DEFERRED"); berr != "" do return fail(berr), false
	in_read_tx := true
	defer if in_read_tx do sq.rollback(db)

	Source_Row :: struct {
		path:                    string,
		harness:                 string,
		account_id:              string,
		account_label:           string,
		project_path:            string,
		canonical_project:       string,
		title:                   string,
		turn_count:              int,
		chunks_complete:         bool,
		skipped_oversized_lines: int,
		mtime_ns:                i64,
		size:                    i64,
		inode:                   u64,
		date_ts:                 i64,
	}

	query_source :: proc(db: ^sq.DB, sid: string) -> (row: Source_Row, count: int, err: string) {
		st, perr := sq.prepare(db, `
			SELECT s.path, s.harness, s.account_id, s.account_label, s.project_path,
			       s.canonical_project, s.title, s.turn_count, s.chunks_complete,
			       s.skipped_oversized_lines, s.mtime_ns, s.size, s.inode,
			       COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000)
			FROM sources s
			LEFT JOIN session_stats st ON st.source_path = s.path
			WHERE s.kind = 'transcript' AND s.session_id = ?1
			LIMIT 2
		`)
		if perr != "" || st == nil do return {}, 0, perr != "" ? perr : "failed to query session"
		defer sq.finalize(st)
		sq.bind_text(st, 1, sid)
		for sq.step(st) == sq.ROW {
			count += 1
			if count == 1 {
				row = Source_Row{
					path                    = sq.column_text(st, 0),
					harness                 = sq.column_text(st, 1),
					account_id              = sq.column_text(st, 2),
					account_label           = sq.column_text(st, 3),
					project_path            = sq.column_text(st, 4),
					canonical_project       = sq.column_text(st, 5),
					title                   = sq.column_text(st, 6),
					turn_count              = int(sq.column_int64(st, 7)),
					chunks_complete         = sq.column_int64(st, 8) != 0,
					skipped_oversized_lines = int(sq.column_int64(st, 9)),
					mtime_ns                = sq.column_int64(st, 10),
					size                    = sq.column_int64(st, 11),
					inode                   = u64(sq.column_int64(st, 12)),
					date_ts                 = sq.column_int64(st, 13),
				}
			}
		}
		return row, count, ""
	}

	row, count, qerr := query_source(db, sid)
	if qerr != "" do return fail(qerr), false
	// Fail closed on missing session OR hash collision (>1 matching path).
	if count != 1 do return read_fail(caller, t0)

	// Enforce caller scope (uniform error on failure).
	if !memory_scope_allows_row(caller, "transcript", row.harness, row.account_id, row.project_path, row.canonical_project) {
		return read_fail(caller, t0)
	}

	eff_canon_proj := row.canonical_project != "" ? row.canonical_project : scope_canonical_project(row.project_path)
	if c.include_tools && !memory_caller_may_include_tools(caller, eff_canon_proj) {
		return fail("include_tools is restricted to the local user, Atlas, or the session's own project tab"), false
	}

	expect_root_real := memory_transcript_root_real(row.harness, row.account_id)
	if expect_root_real == "" do return read_fail(caller, t0)

	cids := credential_ids()
	meta := Memory_Read_Session_Meta{
		session_id              = sid,
		harness                 = row.harness,
		date                    = row.date_ts > 0 ? date_from_ns(row.date_ts * 1_000_000_000) : "",
		project                 = memory_project_label(eff_canon_proj != "" ? eff_canon_proj : row.project_path),
		account_label           = row.account_label,
		title                   = row.title,
		turn_count              = row.turn_count,
		from_turn               = from_turn,
		to_turn                 = to_turn,
		include_tools           = c.include_tools,
		expect_hash             = strings.trim_space(c.expect_hash),
		skipped_oversized_lines = row.skipped_oversized_lines,
	}

	// Fast path: when chunks_complete == 1 && !include_tools, verify the live FD once; if stamp
	// matches, serve directly from SQLite chunks inside the SAME BEGIN DEFERRED read snapshot.
	preopened_fd: posix.FD = -1
	preopened_stamp: Disk_Stamp
	if row.chunks_complete && !c.include_tools {
		fd, cur_stamp, open_ok := memory_open_regular_fd(
			row.path,
			check_cred = true,
			has_cred_snapshot = true,
			cred_ids = cids,
			expect_root_real = expect_root_real,
		)
		if !open_ok do return read_fail(caller, t0)

		stamp_matches := cur_stamp.mtime == row.mtime_ns && cur_stamp.size == row.size && cur_stamp.inode == row.inode
		if stamp_matches {
			posix.close(fd)
			turns := make([dynamic]Memory_Window_Turn, 0, min(to_turn - from_turn + 1, 32), context.temp_allocator)
			saw_more := false

			st, perr := sq.prepare(db, `
				SELECT start_pos, role, body
				FROM chunks
				WHERE source_path = ?1 AND session_id = ?2
				  AND role IN ('user', 'assistant')
				  AND start_pos >= ?3 AND start_pos <= ?4
				ORDER BY start_pos ASC, rowid ASC
			`)
			if perr != "" || st == nil do return fail(perr != "" ? perr : "failed to read chunks"), false
			sq.bind_text(st, 1, row.path)
			sq.bind_text(st, 2, sid)
			sq.bind_int64(st, 3, i64(from_turn))
			sq.bind_int64(st, 4, i64(to_turn + 1))

			for sq.step(st) == sq.ROW {
				pos := int(sq.column_int64(st, 0))
				if pos > to_turn {
					saw_more = true
					break
				}
				role := sq.column_text(st, 1)
				body := sq.column_text(st, 2)
				if len(turns) > 0 && turns[len(turns) - 1].turn_idx == pos {
					// Reassemble multi-chunk turn in rowid (sub_idx) order.
					turns[len(turns) - 1].prose_body = strings.concatenate({turns[len(turns) - 1].prose_body, body}, context.temp_allocator)
				} else {
					append(&turns, Memory_Window_Turn{
						turn_idx   = pos,
						role       = role,
						prose_body = body,
					})
				}
			}
			sq.finalize(st)

			sq.commit(db)
			in_read_tx = false

			data := memory_read_session_format_json(meta, turns[:], saw_more, false, context.temp_allocator)
			lat_ms := i64(time.duration_milliseconds(time.tick_since(t0)))
			memory_metrics_append(fmt.tprintf(
				`{{"ts":%q,"op":"read_session","caller":%q,"found":true,"async":false,"latency_ms":%d}}`,
				log_stamp(time.now()), caller_kind_label(caller.kind), lat_ms,
			))
			return {ok = true, data = data}, false
		}
		// Stamp changed: hand the already-validated FD straight to the worker (zero TOCTOU).
		preopened_fd = fd
		preopened_stamp = cur_stamp
		memory_sync_mark_dirty()
	}

	// End the read snapshot before launching/running the disk streaming fallback.
	sq.commit(db)
	in_read_tx = false

	heap := runtime.heap_allocator()
	job := new(Memory_Read_Job, heap)
	job.request_id = request_id
	job.caller_key = memory_read_caller_key(caller)
	job.caller_kind = caller.kind
	job.started_at = t0
	job.fd = preopened_fd
	job.stamp = preopened_stamp
	job.path = strings.clone(row.path, heap)
	job.expect_root_real = strings.clone(expect_root_real, heap)
	job.cred_ids = make([dynamic]Cred_Id, 0, len(cids), heap)
	for cid in cids do append(&job.cred_ids, cid)
	job.meta = Memory_Read_Session_Meta{
		session_id              = strings.clone(meta.session_id, heap),
		harness                 = strings.clone(meta.harness, heap),
		date                    = strings.clone(meta.date, heap),
		project                 = strings.clone(meta.project, heap),
		account_label           = strings.clone(meta.account_label, heap),
		title                   = strings.clone(meta.title, heap),
		turn_count              = meta.turn_count,
		from_turn               = meta.from_turn,
		to_turn                 = meta.to_turn,
		include_tools           = meta.include_tools,
		expect_hash             = strings.clone(meta.expect_hash, heap),
		skipped_oversized_lines = meta.skipped_oversized_lines,
	}

	// Direct unit-test / synchronous call (request_id == 0): run using the exact same job runner.
	if request_id == 0 {
		defer memory_read_job_free(job)
		data, err := memory_read_session_run_job(job, context.temp_allocator)
		if err != "" {
			if err == "not found or out of scope" do return read_fail(caller, t0)
			return fail(err), false
		}
		lat_ms := i64(time.duration_milliseconds(time.tick_since(t0)))
		memory_metrics_append(fmt.tprintf(
			`{{"ts":%q,"op":"read_session","caller":%q,"found":true,"async":false,"latency_ms":%d}}`,
			log_stamp(time.now()), caller_kind_label(caller.kind), lat_ms,
		))
		return {ok = true, data = data}, false
	}

	// Async path (request_id != 0): enforce per-caller cap of 1 in-flight read + global cap.
	sync.lock(&memory_read_state.mu)
	if memory_read_state.shutdown {
		sync.unlock(&memory_read_state.mu)
		memory_read_job_free(job)
		return fail("memory index is shutting down"), false
	}
	for active_job in memory_read_state.active {
		if active_job.caller_key == job.caller_key && !sync.atomic_load(&active_job.cancelled) {
			sync.unlock(&memory_read_state.mu)
			memory_read_job_free(job)
			return fail("a memory_read_session request is already in flight for this caller"), false
		}
	}
	if len(memory_read_state.active) >= MEMORY_READ_MAX_GLOBAL_WORKERS {
		sync.unlock(&memory_read_state.mu)
		memory_read_job_free(job)
		return fail("too many concurrent memory_read_session requests"), false
	}
	if memory_read_state.active.allocator.procedure == nil {
		memory_read_state.active = make([dynamic]^Memory_Read_Job, 0, MEMORY_READ_MAX_GLOBAL_WORKERS, heap)
	}
	append(&memory_read_state.active, job)
	sync.unlock(&memory_read_state.mu)

	context.allocator = heap
	// Pass nil init_context so Odin frees the worker thread's temp arena on exit.
	if t := thread.create_and_start_with_data(rawptr(job), memory_read_session_worker, nil, self_cleanup = true); t == nil {
		sync.lock(&memory_read_state.mu)
		for j, i in memory_read_state.active {
			if j == job {
				ordered_remove(&memory_read_state.active, i)
				break
			}
		}
		sync.cond_broadcast(&memory_read_state.cond)
		sync.unlock(&memory_read_state.mu)
		memory_read_job_free(job)
		return fail("failed to start memory_read_session worker"), false
	}

	return {ok = true, pending = true}, false
}
