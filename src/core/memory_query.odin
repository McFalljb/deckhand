package core

// Atlas Bitter-Lesson Memory PR 3:
//   - `memory_query` (`who = .Query`, `long_running = true`, `q3 = true`, denied to `.Mod`):
//     Executes caller-supplied read-only SQLite SQL against a **physically isolated** per-scope
//     `:memory:` SQLite snapshot populated on a bounded background worker thread.
//     Zero cross-tenant rows, zero raw paths (`source_path`), zero `account_id`s, and zero
//     unauthorized tool chunks EVER enter the `:memory:` database — closing both non-recursive
//     CTE `zArg4` spoofing and predicate-pushdown error oracles by construction.
//   - `memory_describe` (`who = .Query`, synchronous, `q3 = true`, denied to `.Mod`):
//     Returns exact column schemas for `sessions`, `events`, and `memories`, scoped row counts,
//     snapshot & execution caps, `tools_included`, and canonical example queries.
//
// Security invariants:
// - Both commands are `who = .Query`, `q3 = true` (never broadcast in `Command_Event`), and in
//   `MOD_DENIED_COMMANDS`.
// - Async `memory_query` emits `Finished_Event{private = true}` so query results never enter the
//   public event replay ring.
// - `memory-index.db` read-only handle is CLOSED completely before installing the authorizer and
//   preparing caller SQL.
// - Context-free `sqlite3_set_authorizer` ignores `zArg4` completely, allows only `SQLITE_SELECT`,
//   `SQLITE_READ` on `main.{sessions,events,memories}`, and a strict pure function allowlist;
//   denies `SQLITE_RECURSIVE`, `SQLITE_PRAGMA`, `SQLITE_ATTACH`, DDL/DML, and everything else.
// - Rejects multi-statement SQL (`pzTail`), `!sqlite3_stmt_readonly`, and `sqlite3_stmt_isexplain`.
// - `sqlite3_limit` bounds SQL length (4096), string/blob length (8192), columns (32), expr depth
//   (24), compound select (4), bind vars (0), and attached DBs (0).
// - `sqlite3_progress_handler` aborts at 500,000 VM ops, 200 ms wall clock, or cancellation.
// - Borrow-and-return LRU cache (max 2 `:memory:` DBs, invalidated on `memory_sync_completed_gen()`
//   change or 60 s idle) ensures no `^sq.DB` is ever shared concurrently between threads.

import "base:runtime"
import "core:c"
import "core:fmt"
import "core:math"
import "core:mem/virtual"
import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"
import sq "../sqlite"

// ---- commands ----

Memory_Query :: struct {
	sql:          string `cmd:"red=len"`,
	session_id:   string `cmd:"omit"`,        // optional: materialize only this session's events (fast, complete)
	project_id:   u64    `cmd:"omit"`,
	all_projects: bool   `cmd:"omit"`,
	account:      string `cmd:"omit"`,
	all_accounts: bool   `cmd:"omit"`,        // .User_Here or Atlas
	limit:        int    `cmd:"omit,nonneg,max=100"`, // default 50
}

Memory_Describe :: struct {
	project_id:   u64    `cmd:"omit"`,
	account:      string `cmd:"omit"`,
	all_accounts: bool   `cmd:"omit"`,
}

// ---- constants & test-overridable budgets ----

MEMORY_QUERY_DEFAULT_LIMIT :: 50
MEMORY_QUERY_MAX_LIMIT :: 100
MEMORY_QUERY_MAX_SQL_BYTES :: 4096
MEMORY_QUERY_MAX_SESSIONS :: 10_000
MEMORY_QUERY_MAX_EVENTS :: 10_000
MEMORY_QUERY_MAX_MEMORIES :: 10_000
MEMORY_QUERY_MAX_SNAPSHOT_BYTES :: 16 * 1024 * 1024 // 16 MiB
MEMORY_QUERY_MAX_OUTPUT_BYTES :: 32 * 1024 // 32 KiB
MEMORY_QUERY_MAX_OPS :: 500_000
MEMORY_QUERY_PROGRESS_STEP :: 100
MEMORY_QUERY_TIMEOUT_MS :: 200
MEMORY_QUERY_LIMIT_LENGTH :: 8192
MEMORY_QUERY_LIMIT_COLUMN :: 32
MEMORY_QUERY_LIMIT_EXPR_DEPTH :: 24
MEMORY_QUERY_LIMIT_COMPOUND_SELECT :: 4
MEMORY_QUERY_LIMIT_VARIABLE_NUMBER :: 0
MEMORY_QUERY_CACHE_MAX :: 2
MEMORY_QUERY_CACHE_IDLE_TTL :: 60 * time.Second
MEMORY_QUERY_MAX_GLOBAL_WORKERS :: 2

// Overridable in unit tests.
@(private = "package")
memory_query_max_ops: i64 = MEMORY_QUERY_MAX_OPS
@(private = "package")
memory_query_timeout_ms: i64 = MEMORY_QUERY_TIMEOUT_MS
@(private = "package")
memory_query_max_output_bytes: int = MEMORY_QUERY_MAX_OUTPUT_BYTES
@(private = "package")
memory_query_max_snapshot_bytes: int = MEMORY_QUERY_MAX_SNAPSHOT_BYTES
@(private = "package")
memory_query_max_sessions: int = MEMORY_QUERY_MAX_SESSIONS
@(private = "package")
memory_query_max_events: int = MEMORY_QUERY_MAX_EVENTS
@(private = "package")
memory_query_max_memories: int = MEMORY_QUERY_MAX_MEMORIES
@(private = "package")
memory_query_cache_idle_ttl: time.Duration = MEMORY_QUERY_CACHE_IDLE_TTL
@(private = "package")
memory_query_test_hold_mu: ^sync.Mutex

// ---- caller_may gates ----

memory_caller_may_query :: proc(caller: Caller, c: Memory_Query) -> bool {
	return memory_caller_may_scoped_query(caller, c.project_id, c.account, c.all_accounts, c.all_projects)
}

memory_caller_may_describe :: proc(caller: Caller, c: Memory_Describe) -> bool {
	return memory_caller_may_scoped_query(caller, c.project_id, c.account, c.all_accounts)
}

// ---- pure-C authorizer & progress handler (zero Odin context / allocation) ----

@(private = "file")
mq_ascii_lower :: proc "c" (ch: u8) -> u8 {
	if ch >= 'A' && ch <= 'Z' do return ch + ('a' - 'A')
	return ch
}

@(private = "file")
mq_cstr_eq_fold :: proc "c" (cs: cstring, lit: string) -> bool {
	if cs == nil do return false
	p := transmute([^]u8)cs
	n := len(lit)
	for i in 0 ..< n {
		b := p[i]
		if b == 0 do return false
		if mq_ascii_lower(b) != lit[i] do return false
	}
	return p[n] == 0
}

@(private = "file")
mq_func_allowed :: proc "c" (name: cstring) -> bool {
	if name == nil do return false
	// Strict pure function allowlist (lowercase literals compared case-insensitively).
	// Explicitly denies like and glob (SQLite's patternCompare can backtrack super-polynomially
	// inside a single VM opcode without firing sqlite3_progress_handler; callers use linear-time
	// instr(lower(...), '...') > 0 or substr(...)), plus zeroblob, randomblob, printf, format,
	// replace, char, hex, unhex, unicode, load_extension, sqlite_*, fts5*, bm25, changes,
	// total_changes, last_insert_rowid, etc.
	if mq_cstr_eq_fold(name, "count") do return true
	if mq_cstr_eq_fold(name, "sum") do return true
	if mq_cstr_eq_fold(name, "avg") do return true
	if mq_cstr_eq_fold(name, "min") do return true
	if mq_cstr_eq_fold(name, "max") do return true
	if mq_cstr_eq_fold(name, "coalesce") do return true
	if mq_cstr_eq_fold(name, "ifnull") do return true
	if mq_cstr_eq_fold(name, "nullif") do return true
	if mq_cstr_eq_fold(name, "length") do return true
	if mq_cstr_eq_fold(name, "substr") do return true
	if mq_cstr_eq_fold(name, "substring") do return true
	if mq_cstr_eq_fold(name, "instr") do return true
	if mq_cstr_eq_fold(name, "lower") do return true
	if mq_cstr_eq_fold(name, "upper") do return true
	if mq_cstr_eq_fold(name, "trim") do return true
	if mq_cstr_eq_fold(name, "ltrim") do return true
	if mq_cstr_eq_fold(name, "rtrim") do return true
	if mq_cstr_eq_fold(name, "abs") do return true
	if mq_cstr_eq_fold(name, "round") do return true
	if mq_cstr_eq_fold(name, "typeof") do return true
	if mq_cstr_eq_fold(name, "date") do return true
	if mq_cstr_eq_fold(name, "time") do return true
	if mq_cstr_eq_fold(name, "datetime") do return true
	if mq_cstr_eq_fold(name, "strftime") do return true
	if mq_cstr_eq_fold(name, "julianday") do return true
	if mq_cstr_eq_fold(name, "unixepoch") do return true
	if mq_cstr_eq_fold(name, "json_extract") do return true
	if mq_cstr_eq_fold(name, "json_type") do return true
	if mq_cstr_eq_fold(name, "json_array_length") do return true
	if mq_cstr_eq_fold(name, "group_concat") do return true
	return false
}

// Context-free SQLite authorizer: zArg4 (trigger/view name) is completely ignored.
@(private = "file")
memory_query_authorizer :: proc "c" (
	_userdata: rawptr,
	action: c.int,
	arg1: cstring,
	arg2: cstring,
	arg3: cstring,
	_arg4: cstring,
) -> c.int {
	switch action {
	case sq.SELECT:
		return sq.OK
	case sq.READ:
		// SQLite passes zDb = "main" for column reads, and zDb = NULL with col = "" for
		// unqualified `SELECT count(*) FROM table` (colUsed == 0). With LIMIT_ATTACHED = 0
		// and PRAGMA query_only = ON, only main.{sessions,events,memories} exist.
		db_ok := mq_cstr_eq_fold(arg3, "main") || (arg3 == nil && arg2 != nil && (transmute([^]u8)arg2)[0] == 0)
		if !db_ok do return sq.DENY
		if mq_cstr_eq_fold(arg1, "sessions") ||
		   mq_cstr_eq_fold(arg1, "events") ||
		   mq_cstr_eq_fold(arg1, "memories") {
			return sq.OK
		}
		return sq.DENY
	case sq.FUNCTION:
		if mq_func_allowed(arg2) do return sq.OK
		return sq.DENY
	}
	return sq.DENY
}

@(private = "file")
Memory_Query_Progress :: struct {
	ops:           i64,
	step_ops:      i64,
	max_ops:       i64,
	deadline_nsec: i64,
	cancel_flag:   ^bool,
	reason:        int, // 0 = none, 1 = op_limit, 2 = timeout, 3 = cancelled
}

@(private = "file")
mq_monotonic_ns :: proc "c" () -> i64 {
	ts: posix.timespec
	if posix.clock_gettime(.MONOTONIC, &ts) != .OK do return 0
	return i64(ts.tv_sec) * 1_000_000_000 + i64(ts.tv_nsec)
}

@(private = "file")
memory_query_progress_cb :: proc "c" (userdata: rawptr) -> c.int {
	if userdata == nil do return 0
	p := (^Memory_Query_Progress)(userdata)
	p.ops += p.step_ops
	if p.cancel_flag != nil && sync.atomic_load(p.cancel_flag) {
		p.reason = 3
		return 1
	}
	if p.max_ops > 0 && p.ops >= p.max_ops {
		p.reason = 1
		return 1
	}
	if p.deadline_nsec > 0 {
		now_ns := mq_monotonic_ns()
		if now_ns > 0 && now_ns >= p.deadline_nsec {
			p.reason = 2
			return 1
		}
	}
	return 0
}

// ---- worker-safe project label snapshot ----

@(private = "package")
Memory_Query_Project_Label :: struct {
	cwd:      string, // heap
	real_cwd: string, // heap
	label:    string, // heap (already sanitized)
}

@(private = "package")
mq_snapshot_project_labels :: proc(alloc: runtime.Allocator) -> (labels: [dynamic]Memory_Query_Project_Label, sig: u64) {
	labels = make([dynamic]Memory_Query_Project_Label, 0, len(state.projects), alloc)
	h: u64 = 14695981039346656037
	fnv_bytes :: proc(h: u64, data: []u8) -> u64 {
		x := h
		for b in data {
			x ~= u64(b)
			x *= 1099511628211
		}
		return x
	}
	sep := [1]u8{0}
	for p in state.projects {
		raw := p.name != "" ? p.name : p.label
		if raw == "" || p.cwd == "" do continue
		san := memory_sanitize_title(raw, context.temp_allocator)
		rp := fs_real(p.cwd)
		if rp == p.cwd do rp = ""
		h = fnv_bytes(h, transmute([]u8)p.cwd)
		h = fnv_bytes(h, sep[:])
		h = fnv_bytes(h, transmute([]u8)san)
		h = fnv_bytes(h, sep[:])
		append(&labels, Memory_Query_Project_Label{
			cwd      = strings.clone(p.cwd, alloc),
			real_cwd = rp != "" ? strings.clone(rp, alloc) : "",
			label    = strings.clone(san, alloc),
		})
	}
	return labels, h
}

@(private = "package")
mq_free_project_labels :: proc(labels: ^[dynamic]Memory_Query_Project_Label, alloc: runtime.Allocator) {
	for p in labels^ {
		delete(p.cwd, alloc)
		delete(p.real_cwd, alloc)
		delete(p.label, alloc)
	}
	delete(labels^)
	labels^ = {}
}

@(private = "package")
mq_project_label_from_snap :: proc(project_path: string, labels: []Memory_Query_Project_Label) -> string {
	if project_path == "" do return ""
	for p in labels {
		if p.cwd == project_path || (p.real_cwd != "" && p.real_cwd == project_path) {
			return p.label
		}
	}
	return memory_sanitize_title(filepath.base(project_path))
}

// ---- thread-safe borrow-and-return LRU cache for :memory: snapshots ----

@(private = "file")
Memory_Query_Cache_Key :: struct {
	db_path:            string, // heap
	scope_key:          string, // heap
	session_id:         string, // heap
	may_include_tools:  bool,
	tools_all_projects: bool,
	own_canon_proj:     string, // heap
	completed_gen:      u64,
	projects_sig:       u64,
}

@(private = "file")
mq_cache_key_clone :: proc(k: Memory_Query_Cache_Key, alloc: runtime.Allocator) -> Memory_Query_Cache_Key {
	return Memory_Query_Cache_Key{
		db_path            = strings.clone(k.db_path, alloc),
		scope_key          = strings.clone(k.scope_key, alloc),
		session_id         = strings.clone(k.session_id, alloc),
		may_include_tools  = k.may_include_tools,
		tools_all_projects = k.tools_all_projects,
		own_canon_proj     = strings.clone(k.own_canon_proj, alloc),
		completed_gen      = k.completed_gen,
		projects_sig       = k.projects_sig,
	}
}

@(private = "file")
mq_cache_key_free :: proc(k: ^Memory_Query_Cache_Key, alloc: runtime.Allocator) {
	delete(k.db_path, alloc)
	delete(k.scope_key, alloc)
	delete(k.session_id, alloc)
	delete(k.own_canon_proj, alloc)
	k^ = {}
}

@(private = "file")
mq_cache_key_equal :: proc(a, b: Memory_Query_Cache_Key) -> bool {
	return a.may_include_tools == b.may_include_tools &&
		a.tools_all_projects == b.tools_all_projects &&
		a.completed_gen == b.completed_gen &&
		a.projects_sig == b.projects_sig &&
		a.db_path == b.db_path &&
		a.scope_key == b.scope_key &&
		a.session_id == b.session_id &&
		a.own_canon_proj == b.own_canon_proj
}

@(private = "file")
Memory_Query_Cache_Entry :: struct {
	key:             Memory_Query_Cache_Key,
	db:              ^sq.DB,
	scope_truncated: bool,
	last_used_tick:  time.Tick,
	last_used_seq:   u64,
}

@(private = "file")
Memory_Query_Cache :: struct {
	mu:              sync.Mutex,
	seq:             u64,
	hits:            int,
	misses:          int,
	last_sweep_tick: time.Tick,
	entries:         [dynamic]Memory_Query_Cache_Entry, // heap
}

@(private = "file")
memory_query_cache: Memory_Query_Cache

@(private = "package")
memory_query_cache_stats :: proc() -> (hits, misses, cached_count: int) {
	sync.lock(&memory_query_cache.mu)
	defer sync.unlock(&memory_query_cache.mu)
	return memory_query_cache.hits, memory_query_cache.misses, len(memory_query_cache.entries)
}

@(private = "package")
memory_query_cache_clear :: proc() {
	heap := runtime.heap_allocator()
	to_close: [dynamic]^sq.DB
	sync.lock(&memory_query_cache.mu)
	if len(memory_query_cache.entries) > 0 {
		to_close = make([dynamic]^sq.DB, 0, len(memory_query_cache.entries), heap)
		for &e in memory_query_cache.entries {
			if e.db != nil do append(&to_close, e.db)
			mq_cache_key_free(&e.key, heap)
		}
		delete(memory_query_cache.entries)
		memory_query_cache.entries = {}
	}
	memory_query_cache.seq = 0
	memory_query_cache.hits = 0
	memory_query_cache.misses = 0
	memory_query_cache.last_sweep_tick = {}
	sync.unlock(&memory_query_cache.mu)

	for db in to_close do sq.close(db)
	delete(to_close)
}

// Periodically evicts 60s-idle or stale-generation cached :memory: snapshots from memory_query_tick()
// so idle memory is released even when no subsequent query arrives.
@(private = "file")
mq_cache_sweep_idle :: proc() {
	heap := runtime.heap_allocator()
	ttl := memory_query_cache_idle_ttl
	to_close: [MEMORY_QUERY_CACHE_MAX]^sq.DB
	n_close := 0
	extra_close: [dynamic]^sq.DB

	sync.lock(&memory_query_cache.mu)
	if len(memory_query_cache.entries) == 0 {
		sync.unlock(&memory_query_cache.mu)
		return
	}
	now := time.tick_now()
	sweep_interval := min(time.Second, ttl)
	if sweep_interval > 0 && memory_query_cache.last_sweep_tick._nsec != 0 &&
	   time.tick_diff(memory_query_cache.last_sweep_tick, now) < sweep_interval {
		sync.unlock(&memory_query_cache.mu)
		return
	}
	memory_query_cache.last_sweep_tick = now
	cur_gen := memory_sync_completed_gen()

	i := 0
	for i < len(memory_query_cache.entries) {
		e := &memory_query_cache.entries[i]
		expired := ttl <= 0 || time.tick_diff(e.last_used_tick, now) >= ttl
		stale := e.key.completed_gen != cur_gen
		if expired || stale {
			if e.db != nil {
				if n_close < len(to_close) {
					to_close[n_close] = e.db
					n_close += 1
				} else {
					if extra_close.allocator.procedure == nil {
						extra_close = make([dynamic]^sq.DB, 0, 4, context.temp_allocator)
					}
					append(&extra_close, e.db)
				}
			}
			mq_cache_key_free(&e.key, heap)
			ordered_remove(&memory_query_cache.entries, i)
			continue
		}
		i += 1
	}
	sync.unlock(&memory_query_cache.mu)

	for idx in 0 ..< n_close do sq.close(to_close[idx])
	for db in extra_close do sq.close(db)
}

// Borrows (removes) a matching cached :memory: DB so no two threads ever touch the same ^sq.DB.
@(private = "file")
mq_cache_checkout :: proc(want: Memory_Query_Cache_Key) -> (db: ^sq.DB, scope_truncated: bool, hit: bool) {
	heap := runtime.heap_allocator()
	now := time.tick_now()
	ttl := memory_query_cache_idle_ttl
	cur_gen := memory_sync_completed_gen()
	to_close := make([dynamic]^sq.DB, 0, MEMORY_QUERY_CACHE_MAX, context.temp_allocator)

	sync.lock(&memory_query_cache.mu)
	// Evict stale-generation or idle-expired entries first.
	i := 0
	for i < len(memory_query_cache.entries) {
		e := &memory_query_cache.entries[i]
		expired := ttl <= 0 || time.tick_diff(e.last_used_tick, now) >= ttl
		stale := e.key.completed_gen != cur_gen
		if expired || stale {
			if e.db != nil do append(&to_close, e.db)
			mq_cache_key_free(&e.key, heap)
			ordered_remove(&memory_query_cache.entries, i)
			continue
		}
		i += 1
	}

	for &e, idx in memory_query_cache.entries {
		if mq_cache_key_equal(e.key, want) {
			db = e.db
			scope_truncated = e.scope_truncated
			hit = true
			mq_cache_key_free(&e.key, heap)
			ordered_remove(&memory_query_cache.entries, idx)
			memory_query_cache.hits += 1
			break
		}
	}
	if !hit {
		memory_query_cache.misses += 1
	}
	sync.unlock(&memory_query_cache.mu)

	for old_db in to_close do sq.close(old_db)
	return db, scope_truncated, hit
}

// Returns a borrowed/fresh :memory: DB to the LRU cache (or closes it if unhealthy/stale/shutdown).
@(private = "file")
mq_cache_return :: proc(key: Memory_Query_Cache_Key, db: ^sq.DB, scope_truncated: bool, healthy: bool) {
	if db == nil do return
	if !healthy || key.completed_gen != memory_sync_completed_gen() || memory_query_cache_idle_ttl <= 0 {
		sq.close(db)
		return
	}

	heap := runtime.heap_allocator()
	to_close := make([dynamic]^sq.DB, 0, MEMORY_QUERY_CACHE_MAX, context.temp_allocator)
	keep := true

	sync.lock(&memory_query_pool.mu)
	if memory_query_pool.shutdown do keep = false
	sync.unlock(&memory_query_pool.mu)

	if !keep {
		sq.close(db)
		return
	}

	sync.lock(&memory_query_cache.mu)
	// Re-check generation inside lock so a concurrent sync completion invalidates cleanly.
	if key.completed_gen != memory_sync_completed_gen() {
		sync.unlock(&memory_query_cache.mu)
		sq.close(db)
		return
	}
	if memory_query_cache.entries.allocator.procedure == nil {
		memory_query_cache.entries = make([dynamic]Memory_Query_Cache_Entry, 0, MEMORY_QUERY_CACHE_MAX, heap)
	}
	// If another worker simultaneously materialized the same key and returned first, replace its older handle.
	for &e, idx in memory_query_cache.entries {
		if mq_cache_key_equal(e.key, key) {
			if e.db != nil do append(&to_close, e.db)
			mq_cache_key_free(&e.key, heap)
			ordered_remove(&memory_query_cache.entries, idx)
			break
		}
	}
	for len(memory_query_cache.entries) >= MEMORY_QUERY_CACHE_MAX {
		evict := 0
		for e, idx in memory_query_cache.entries {
			if e.last_used_seq < memory_query_cache.entries[evict].last_used_seq {
				evict = idx
			}
		}
		if memory_query_cache.entries[evict].db != nil {
			append(&to_close, memory_query_cache.entries[evict].db)
		}
		mq_cache_key_free(&memory_query_cache.entries[evict].key, heap)
		ordered_remove(&memory_query_cache.entries, evict)
	}
	memory_query_cache.seq += 1
	append(&memory_query_cache.entries, Memory_Query_Cache_Entry{
		key             = mq_cache_key_clone(key, heap),
		db              = db,
		scope_truncated = scope_truncated,
		last_used_tick  = time.tick_now(),
		last_used_seq   = memory_query_cache.seq,
	})
	sync.unlock(&memory_query_cache.mu)

	for old_db in to_close do sq.close(old_db)
}

// ---- SQL scope WHERE helper (shared by memory_query materialization and memory_describe) ----

@(private = "file")
mq_next_param :: proc(binds: ^[dynamic]string, val: string) -> int {
	append(binds, val)
	return len(binds)
}

@(private = "file")
mq_write_harness_scope :: proc(sb: ^strings.Builder, binds: ^[dynamic]string, alias: string, sc: Memory_Scope) {
	parts := make([dynamic]string, context.temp_allocator)
	if sc.claude_account != "" {
		ca := mq_next_param(binds, sc.claude_account)
		append(&parts, fmt.tprintf("(%s.harness = 'claude' AND %s.account_id = ?%d)", alias, alias, ca))
	}
	if sc.codex_account != "" {
		xa := mq_next_param(binds, sc.codex_account)
		append(&parts, fmt.tprintf("(%s.harness = 'codex' AND %s.account_id = ?%d)", alias, alias, xa))
	}
	if sc.copilot_account != "" {
		pa := mq_next_param(binds, sc.copilot_account)
		append(&parts, fmt.tprintf("(%s.harness = 'copilot' AND %s.account_id = ?%d)", alias, alias, pa))
	}
	if sc.allow_pi {
		append(&parts, fmt.tprintf("(%s.harness = 'pi' AND %s.account_id = '')", alias, alias))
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

@(private = "file")
mq_write_transcript_scope_where :: proc(sb: ^strings.Builder, binds: ^[dynamic]string, alias: string, sc: Memory_Scope) {
	if sc.is_project_tab {
		if sc.project_path == "" {
			strings.write_string(sb, " AND 0")
			return
		}
		pidx := mq_next_param(binds, sc.project_path)
		fmt.sbprintf(sb, " AND (%s.canonical_project = ?%d OR (%s.canonical_project = '' AND %s.project_path = ?%d)) AND (", alias, pidx, alias, alias, pidx)
		mq_write_harness_scope(sb, binds, alias, sc)
		strings.write_byte(sb, ')')
		return
	}
	if sc.project_path != "" {
		pidx := mq_next_param(binds, sc.project_path)
		fmt.sbprintf(sb, " AND (%s.canonical_project = ?%d OR (%s.canonical_project = '' AND %s.project_path = ?%d))", alias, pidx, alias, alias, pidx)
	}
	if !sc.all_accounts {
		strings.write_string(sb, " AND (")
		mq_write_harness_scope(sb, binds, alias, sc)
		strings.write_byte(sb, ')')
	}
}

@(private = "file")
mq_scope_allows_transcript_row :: proc(sc: Memory_Scope, harness, account_id, project_path, canonical_project: string) -> bool {
	if sc.is_project_tab || sc.project_path != "" {
		if sc.project_path == "" do return false
		eff := canonical_project != "" ? canonical_project : scope_canonical_project(project_path)
		if eff == "" do eff = project_path
		if eff != sc.project_path do return false
	}
	if sc.all_accounts do return true
	switch harness {
	case "claude":
		return sc.claude_account != "" && account_id == sc.claude_account
	case "codex":
		return sc.codex_account != "" && account_id == sc.codex_account
	case "copilot":
		return sc.copilot_account != "" && account_id == sc.copilot_account
	case "pi":
		return sc.allow_pi && account_id == ""
	}
	return false
}

// ---- worker-side :memory: snapshot materialization ----

@(private = "file")
MEMORY_QUERY_SCHEMA_SQL :: `
CREATE TABLE sessions (
	session_id TEXT,
	harness TEXT,
	project TEXT,
	account TEXT,
	model TEXT,
	title TEXT,
	date TEXT,
	turn_count INTEGER,
	chunks_complete INTEGER,
	tool_calls INTEGER,
	max_err_streak INTEGER,
	max_identical_call_streak INTEGER,
	interrupts INTEGER,
	failed_then_succeeded INTEGER,
	repeated_prompts INTEGER,
	episode_summary TEXT,
	agent_role TEXT,
	input_tokens INTEGER,
	output_tokens INTEGER,
	cache_read_tokens INTEGER,
	cost_usd REAL,
	duration_ms INTEGER,
	outcome TEXT
);
CREATE TABLE events (
	chunk_id TEXT,
	session_id TEXT,
	harness TEXT,
	project TEXT,
	date TEXT,
	title TEXT,
	role TEXT,
	seq INTEGER,
	seq_end INTEGER,
	body TEXT
);
CREATE TABLE memories (
	chunk_id TEXT,
	kind TEXT,
	title TEXT,
	date TEXT,
	line_start INTEGER,
	line_end INTEGER,
	body TEXT
);
`

@(private = "file")
MEMORY_QUERY_INDEXES_SQL :: `
CREATE INDEX idx_sessions_id ON sessions(session_id);
CREATE INDEX idx_sessions_date ON sessions(date);
CREATE INDEX idx_events_session_seq ON events(session_id, seq);
CREATE INDEX idx_events_date ON events(date);
CREATE INDEX idx_memories_kind_date ON memories(kind, date);
`

@(private = "file")
mq_is_cancelled :: proc(flag: ^bool) -> bool {
	if flag == nil do return false
	return sync.atomic_load(flag)
}

@(private = "file")
mq_lstat_regular :: proc(path: string) -> (exists: bool, regular_nofollow: bool) {
	if path == "" do return false, false
	sb: posix.stat_t
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	if posix.lstat(cpath, &sb) != .OK do return false, false
	if posix.S_ISLNK(sb.st_mode) || !posix.S_ISREG(sb.st_mode) do return true, false
	return true, true
}

// Materializes a brand-new physically isolated `:memory:` SQLite DB containing ONLY the caller's
// in-scope rows and safe columns, closes `memory-index.db` completely, and enables query_only=ON.
@(private = "file")
mq_materialize_snapshot :: proc(job: ^Memory_Query_Job, cancelled: ^bool) -> (mem_db: ^sq.DB, scope_truncated: bool, err: string) {
	oerr: string
	mem_db, oerr = sq.open_memory()
	if oerr != "" || mem_db == nil {
		return nil, false, oerr != "" ? oerr : "failed to open sandbox database"
	}
	ok_ret := false
	defer if !ok_ret && mem_db != nil {
		sq.close(mem_db)
		mem_db = nil
	}

	if serr := sq.exec(mem_db, MEMORY_QUERY_SCHEMA_SQL); serr != "" {
		return nil, false, serr
	}

	exists, regular := mq_lstat_regular(job.db_path)
	if exists && !regular {
		return nil, false, "refused to open memory index database (symlink or inaccessible)"
	}

	if !exists {
		if job.session_id != "" {
			return nil, false, "not found or out of scope"
		}
		if ierr := sq.exec(mem_db, MEMORY_QUERY_INDEXES_SQL); ierr != "" do return nil, false, ierr
		if qerr := sq.exec(mem_db, "PRAGMA query_only = ON;"); qerr != "" do return nil, false, qerr
		ok_ret = true
		return mem_db, false, ""
	}

	ro_db, rerr := sq.open_readonly_wal(job.db_path, busy_ms = 250)
	if rerr != "" || ro_db == nil {
		return nil, false, rerr != "" ? rerr : "failed to open memory index database"
	}
	ro_open := true
	defer if ro_open && ro_db != nil {
		sq.close(ro_db)
		ro_db = nil
	}

	// Verify schema version before querying v8 tables.
	ver_n := 0
	if vst, verr := sq.prepare(ro_db, "SELECT value FROM meta WHERE key = 'schema_version'"); verr == "" && vst != nil {
		if sq.step(vst) == sq.ROW {
			ver_n, _ = strconv.parse_int(sq.column_text(vst, 0))
		}
		sq.finalize(vst)
	}
	if ver_n != MEMORY_SCHEMA_VERSION_NUM {
		if job.session_id != "" {
			return nil, false, "not found or out of scope"
		}
		sq.close(ro_db)
		ro_open = false
		if ierr := sq.exec(mem_db, MEMORY_QUERY_INDEXES_SQL); ierr != "" do return nil, false, ierr
		if qerr := sq.exec(mem_db, "PRAGMA query_only = ON;"); qerr != "" do return nil, false, qerr
		ok_ret = true
		return mem_db, false, ""
	}

	if berr := sq.exec(ro_db, "BEGIN DEFERRED"); berr != "" {
		return nil, false, berr
	}
	in_ro_tx := true
	defer if in_ro_tx && ro_open && ro_db != nil {
		sq.rollback(ro_db)
	}

	if berr := sq.exec(mem_db, "BEGIN"); berr != "" {
		return nil, false, berr
	}
	in_mem_tx := true
	defer if in_mem_tx {
		sq.rollback(mem_db)
	}

	ins_sess, is_err := sq.prepare_any(mem_db, `
		INSERT INTO sessions(
			session_id, harness, project, account, model, title, date,
			turn_count, chunks_complete, tool_calls, max_err_streak,
			max_identical_call_streak, interrupts, failed_then_succeeded,
			repeated_prompts, episode_summary,
			agent_role, input_tokens, output_tokens, cache_read_tokens,
			cost_usd, duration_ms, outcome
		) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
	`)
	if is_err != "" || ins_sess == nil do return nil, false, is_err != "" ? is_err : "failed to prepare sessions insert"
	defer sq.finalize(ins_sess)

	ins_ev, ie_err := sq.prepare_any(mem_db, `
		INSERT INTO events(
			chunk_id, session_id, harness, project, date, title, role, seq, seq_end, body
		) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
	`)
	if ie_err != "" || ins_ev == nil do return nil, false, ie_err != "" ? ie_err : "failed to prepare events insert"
	defer sq.finalize(ins_ev)

	ins_mem, im_err := sq.prepare_any(mem_db, `
		INSERT INTO memories(
			chunk_id, kind, title, date, line_start, line_end, body
		) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
	`)
	if im_err != "" || ins_mem == nil do return nil, false, im_err != "" ? im_err : "failed to prepare memories insert"
	defer sq.finalize(ins_mem)

	max_bytes := memory_query_max_snapshot_bytes
	max_sessions := memory_query_max_sessions
	max_events := memory_query_max_events
	max_memories := memory_query_max_memories
	est_bytes := 0

	// 1. Sessions (+ single-session verification when job.session_id != "")
	target_source_path := ""
	if job.session_id != "" {
		st, perr := sq.prepare(ro_db, `
			SELECT s.path, s.session_id, s.harness, s.account_id, s.account_label,
			       s.project_path, s.canonical_project, COALESCE(st.model, ''),
			       s.title, COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000),
			       s.turn_count, s.chunks_complete,
			       COALESCE(st.tool_calls, 0), COALESCE(st.max_err_streak, 0),
			       COALESCE(st.max_identical_call_streak, 0), COALESCE(st.interrupts, 0),
			       COALESCE(st.failed_then_succeeded, 0), COALESCE(st.repeated_prompts, 0),
			       s.episode_summary,
			       COALESCE(st.agent_role, ''), COALESCE(st.input_tokens, 0),
			       COALESCE(st.output_tokens, 0), COALESCE(st.cache_read_tokens, 0),
			       COALESCE(st.cost_usd, 0.0), COALESCE(st.duration_ms, 0),
			       COALESCE(st.outcome, '')
			FROM sources s
			LEFT JOIN session_stats st ON st.source_path = s.path
			WHERE s.kind = 'transcript' AND s.session_id = ?1
			LIMIT 2
		`)
		if perr != "" || st == nil do return nil, false, perr != "" ? perr : "failed to query session"
		sq.bind_text(st, 1, job.session_id)

		count := 0
		row_harness := ""
		row_account_id := ""
		row_account_label := ""
		row_proj := ""
		row_canon := ""
		row_model := ""
		row_title := ""
		row_ts: i64 = 0
		row_turns: i64 = 0
		row_complete: i64 = 0
		row_tools: i64 = 0
		row_err_streak: i64 = 0
		row_ident_streak: i64 = 0
		row_interrupts: i64 = 0
		row_fts: i64 = 0
		row_rep: i64 = 0
		row_ep := ""
		row_agent_role := ""
		row_in_tok: i64 = 0
		row_out_tok: i64 = 0
		row_cr_tok: i64 = 0
		row_cost: f64 = 0.0
		row_dur_ms: i64 = 0
		row_outcome := ""
		for sq.step(st) == sq.ROW {
			count += 1
			if count == 1 {
				target_source_path = sq.column_text(st, 0)
				row_harness = sq.column_text(st, 2)
				row_account_id = sq.column_text(st, 3)
				row_account_label = sq.column_text(st, 4)
				row_proj = sq.column_text(st, 5)
				row_canon = sq.column_text(st, 6)
				row_model = sq.column_text(st, 7)
				row_title = sq.column_text(st, 8)
				row_ts = sq.column_int64(st, 9)
				row_turns = sq.column_int64(st, 10)
				row_complete = sq.column_int64(st, 11)
				row_tools = sq.column_int64(st, 12)
				row_err_streak = sq.column_int64(st, 13)
				row_ident_streak = sq.column_int64(st, 14)
				row_interrupts = sq.column_int64(st, 15)
				row_fts = sq.column_int64(st, 16)
				row_rep = sq.column_int64(st, 17)
				row_ep = sq.column_text(st, 18)
				row_agent_role = sq.column_text(st, 19)
				row_in_tok = sq.column_int64(st, 20)
				row_out_tok = sq.column_int64(st, 21)
				row_cr_tok = sq.column_int64(st, 22)
				row_cost = sq.column_double(st, 23)
				row_dur_ms = sq.column_int64(st, 24)
				row_outcome = sq.column_text(st, 25)
			}
		}
		sq.finalize(st)

		// Fail closed on missing session, hash collision (>1 row), or out-of-scope session.
		if count != 1 || !mq_scope_allows_transcript_row(job.scope, row_harness, row_account_id, row_proj, row_canon) {
			return nil, false, "not found or out of scope"
		}

		eff_proj := row_canon != "" ? row_canon : row_proj
		proj_lbl := mq_project_label_from_snap(eff_proj, job.project_labels[:])
		date_s := row_ts > 0 ? date_from_ns(row_ts * 1_000_000_000) : ""
		title_s := memory_sanitize_title(row_title)
		ep_s := memory_sanitize_title(row_ep)

		sq.reset(ins_sess)
		sq.clear_bindings(ins_sess)
		sq.bind_text(ins_sess, 1, job.session_id)
		sq.bind_text(ins_sess, 2, row_harness)
		sq.bind_text(ins_sess, 3, proj_lbl)
		sq.bind_text(ins_sess, 4, row_account_label)
		sq.bind_text(ins_sess, 5, row_model)
		sq.bind_text(ins_sess, 6, title_s)
		sq.bind_text(ins_sess, 7, date_s)
		sq.bind_int64(ins_sess, 8, row_turns)
		sq.bind_int64(ins_sess, 9, row_complete)
		sq.bind_int64(ins_sess, 10, row_tools)
		sq.bind_int64(ins_sess, 11, row_err_streak)
		sq.bind_int64(ins_sess, 12, row_ident_streak)
		sq.bind_int64(ins_sess, 13, row_interrupts)
		sq.bind_int64(ins_sess, 14, row_fts)
		sq.bind_int64(ins_sess, 15, row_rep)
		sq.bind_text(ins_sess, 16, ep_s)
		sq.bind_text(ins_sess, 17, row_agent_role)
		sq.bind_int64(ins_sess, 18, row_in_tok)
		sq.bind_int64(ins_sess, 19, row_out_tok)
		sq.bind_int64(ins_sess, 20, row_cr_tok)
		sq.bind_double(ins_sess, 21, row_cost)
		sq.bind_int64(ins_sess, 22, row_dur_ms)
		sq.bind_text(ins_sess, 23, row_outcome)
		if sq.step(ins_sess) != sq.DONE {
			return nil, false, "failed inserting session into sandbox"
		}
		est_bytes += len(title_s) + len(ep_s) + 128
	} else {
		wb := strings.builder_make(context.temp_allocator)
		strings.write_string(&wb, " WHERE s.kind = 'transcript' AND s.is_subagent = 0 AND s.session_id != '' AND (st.source_path IS NOT NULL OR s.title != '')")
		binds := make([dynamic]string, context.temp_allocator)
		mq_write_transcript_scope_where(&wb, &binds, "s", job.scope)

		sess_sql := fmt.tprintf(`
			SELECT s.session_id, s.harness, s.project_path, s.canonical_project, s.account_label,
			       COALESCE(st.model, ''),
			       COALESCE(NULLIF(st.date_ts, 0), s.mtime_ns / 1000000000) AS eff_ts,
			       s.title, s.turn_count, s.chunks_complete,
			       COALESCE(st.tool_calls, 0), COALESCE(st.max_err_streak, 0),
			       COALESCE(st.max_identical_call_streak, 0), COALESCE(st.interrupts, 0),
			       COALESCE(st.failed_then_succeeded, 0), COALESCE(st.repeated_prompts, 0),
			       s.episode_summary,
			       COALESCE(st.agent_role, ''), COALESCE(st.input_tokens, 0),
			       COALESCE(st.output_tokens, 0), COALESCE(st.cache_read_tokens, 0),
			       COALESCE(st.cost_usd, 0.0), COALESCE(st.duration_ms, 0),
			       COALESCE(st.outcome, '')
			FROM sources s
			LEFT JOIN session_stats st ON st.source_path = s.path
			%s
			ORDER BY eff_ts DESC, s.session_id ASC
			LIMIT %d
		`, strings.to_string(wb), max_sessions + 1)

		st, perr := sq.prepare(ro_db, sess_sql)
		if perr != "" || st == nil do return nil, false, perr != "" ? perr : "failed to stream sessions"
		defer sq.finalize(st)
		for val, i in binds do sq.bind_text(st, i + 1, val)

		sess_count := 0
		for sq.step(st) == sq.ROW {
			if (sess_count & 0x3f) == 0 && mq_is_cancelled(cancelled) {
				return nil, false, "cancelled"
			}
			if sess_count >= max_sessions {
				scope_truncated = true
				break
			}
			raw_proj := sq.column_text(st, 2)
			canon_proj := sq.column_text(st, 3)
			eff_proj := canon_proj != "" ? canon_proj : raw_proj
			proj_lbl := mq_project_label_from_snap(eff_proj, job.project_labels[:])
			eff_ts := sq.column_int64(st, 6)
			date_s := eff_ts > 0 ? date_from_ns(eff_ts * 1_000_000_000) : ""
			title_s := cut_utf8(memory_sanitize_title(sq.column_text(st, 7)), MEMORY_QUERY_LIMIT_LENGTH)
			ep_s := cut_utf8(memory_sanitize_title(sq.column_text(st, 16)), MEMORY_QUERY_LIMIT_LENGTH)
			row_bytes := len(title_s) + len(ep_s) + 128
			if est_bytes + row_bytes > max_bytes {
				scope_truncated = true
				break
			}

			sq.reset(ins_sess)
			sq.clear_bindings(ins_sess)
			sq.bind_text(ins_sess, 1, sq.column_text(st, 0))
			sq.bind_text(ins_sess, 2, sq.column_text(st, 1))
			sq.bind_text(ins_sess, 3, proj_lbl)
			sq.bind_text(ins_sess, 4, sq.column_text(st, 4))
			sq.bind_text(ins_sess, 5, sq.column_text(st, 5))
			sq.bind_text(ins_sess, 6, title_s)
			sq.bind_text(ins_sess, 7, date_s)
			sq.bind_int64(ins_sess, 8, sq.column_int64(st, 8))
			sq.bind_int64(ins_sess, 9, sq.column_int64(st, 9))
			sq.bind_int64(ins_sess, 10, sq.column_int64(st, 10))
			sq.bind_int64(ins_sess, 11, sq.column_int64(st, 11))
			sq.bind_int64(ins_sess, 12, sq.column_int64(st, 12))
			sq.bind_int64(ins_sess, 13, sq.column_int64(st, 13))
			sq.bind_int64(ins_sess, 14, sq.column_int64(st, 14))
			sq.bind_int64(ins_sess, 15, sq.column_int64(st, 15))
			sq.bind_text(ins_sess, 16, ep_s)
			sq.bind_text(ins_sess, 17, sq.column_text(st, 17))
			sq.bind_int64(ins_sess, 18, sq.column_int64(st, 18))
			sq.bind_int64(ins_sess, 19, sq.column_int64(st, 19))
			sq.bind_int64(ins_sess, 20, sq.column_int64(st, 20))
			sq.bind_double(ins_sess, 21, sq.column_double(st, 21))
			sq.bind_int64(ins_sess, 22, sq.column_int64(st, 22))
			sq.bind_text(ins_sess, 23, sq.column_text(st, 23))
			if sq.step(ins_sess) != sq.DONE {
				return nil, false, "failed inserting session into sandbox"
			}
			est_bytes += row_bytes
			sess_count += 1
		}
	}

	// 2. Events (transcript chunks, enforcing tool-chunk privilege gate per row)
	{
		wb := strings.builder_make(context.temp_allocator)
		binds := make([dynamic]string, context.temp_allocator)
		if job.session_id != "" {
			sp_idx := mq_next_param(&binds, target_source_path)
			sid_idx := mq_next_param(&binds, job.session_id)
			fmt.sbprintf(&wb, " WHERE c.kind = 'transcript' AND c.source_path = ?%d AND c.session_id = ?%d", sp_idx, sid_idx)
		} else {
			strings.write_string(&wb, " WHERE c.kind = 'transcript'")
			mq_write_transcript_scope_where(&wb, &binds, "c", job.scope)
		}
		if !job.may_include_tools_ever {
			strings.write_string(&wb, " AND c.role IN ('user', 'assistant')")
		} else {
			strings.write_string(&wb, " AND c.role IN ('user', 'assistant', 'tool')")
		}

		ev_sql := ""
		if job.session_id != "" {
			ev_sql = fmt.tprintf(`
				SELECT c.chunk_id, c.session_id, c.harness, c.project_path, c.canonical_project,
				       c.date, c.title, c.role, c.start_pos, c.end_pos, c.body
				FROM chunks c
				%s
				ORDER BY c.start_pos ASC, c.rowid ASC
			`, strings.to_string(wb))
		} else {
			ev_sql = fmt.tprintf(`
				SELECT c.chunk_id, c.session_id, c.harness, c.project_path, c.canonical_project,
				       c.date, c.title, c.role, c.start_pos, c.end_pos, c.body
				FROM chunks c
				%s
				ORDER BY c.date DESC, c.session_id ASC, c.start_pos ASC, c.rowid ASC
				LIMIT %d
			`, strings.to_string(wb), max_events + 1)
		}

		st, perr := sq.prepare(ro_db, ev_sql)
		if perr != "" || st == nil do return nil, false, perr != "" ? perr : "failed to stream events"
		defer sq.finalize(st)
		for val, i in binds do sq.bind_text(st, i + 1, val)

		ev_count := 0
		for sq.step(st) == sq.ROW {
			if (ev_count & 0x3f) == 0 && mq_is_cancelled(cancelled) {
				return nil, false, "cancelled"
			}
			role := sq.column_text(st, 7)
			raw_proj := sq.column_text(st, 3)
			canon_proj := sq.column_text(st, 4)
			eff_canon := canon_proj != "" ? canon_proj : scope_canonical_project(raw_proj)
			if role == "tool" {
				// Per-row privilege gate: local user, Atlas, or owning local project tab (all projects when opted in).
				if !job.may_include_tools_ever do continue
				if !job.tools_all_projects {
					if job.own_canon_proj == "" || eff_canon == "" || eff_canon != job.own_canon_proj {
						continue
					}
				}
			}
			if job.session_id == "" && ev_count >= max_events {
				scope_truncated = true
				break
			}
			title_s := cut_utf8(memory_sanitize_title(sq.column_text(st, 6)), MEMORY_QUERY_LIMIT_LENGTH)
			body_s := cut_utf8(sq.column_text(st, 10), MEMORY_QUERY_LIMIT_LENGTH)
			row_bytes := len(title_s) + len(body_s) + 96
			if est_bytes + row_bytes > max_bytes {
				scope_truncated = true
				break
			}
			proj_lbl := mq_project_label_from_snap(eff_canon != "" ? eff_canon : raw_proj, job.project_labels[:])

			sq.reset(ins_ev)
			sq.clear_bindings(ins_ev)
			sq.bind_text(ins_ev, 1, sq.column_text(st, 0))
			sq.bind_text(ins_ev, 2, sq.column_text(st, 1))
			sq.bind_text(ins_ev, 3, sq.column_text(st, 2))
			sq.bind_text(ins_ev, 4, proj_lbl)
			sq.bind_text(ins_ev, 5, sq.column_text(st, 5))
			sq.bind_text(ins_ev, 6, title_s)
			sq.bind_text(ins_ev, 7, role)
			sq.bind_int64(ins_ev, 8, sq.column_int64(st, 8))
			sq.bind_int64(ins_ev, 9, sq.column_int64(st, 9))
			sq.bind_text(ins_ev, 10, body_s)
			if sq.step(ins_ev) != sq.DONE {
				return nil, false, "failed inserting event into sandbox"
			}
			est_bytes += row_bytes
			ev_count += 1
		}
	}

	// 3. Memories & skills (global across projects/accounts, bounded by remaining snapshot budget)
	{
		mem_sql := fmt.tprintf(`
			SELECT chunk_id, kind, title, date, start_pos, end_pos, body
			FROM chunks
			WHERE kind IN ('memory', 'skill')
			ORDER BY date DESC, chunk_id ASC
			LIMIT %d
		`, max_memories + 1)

		st, perr := sq.prepare(ro_db, mem_sql)
		if perr != "" || st == nil do return nil, false, perr != "" ? perr : "failed to stream memories"
		defer sq.finalize(st)

		mem_count := 0
		for sq.step(st) == sq.ROW {
			if (mem_count & 0x3f) == 0 && mq_is_cancelled(cancelled) {
				return nil, false, "cancelled"
			}
			if mem_count >= max_memories {
				scope_truncated = true
				break
			}
			title_s := cut_utf8(memory_sanitize_title(sq.column_text(st, 2)), MEMORY_QUERY_LIMIT_LENGTH)
			body_s := cut_utf8(sq.column_text(st, 6), MEMORY_QUERY_LIMIT_LENGTH)
			row_bytes := len(title_s) + len(body_s) + 64
			if est_bytes + row_bytes > max_bytes {
				scope_truncated = true
				break
			}

			sq.reset(ins_mem)
			sq.clear_bindings(ins_mem)
			sq.bind_text(ins_mem, 1, sq.column_text(st, 0))
			sq.bind_text(ins_mem, 2, sq.column_text(st, 1))
			sq.bind_text(ins_mem, 3, title_s)
			sq.bind_text(ins_mem, 4, sq.column_text(st, 3))
			sq.bind_int64(ins_mem, 5, sq.column_int64(st, 4))
			sq.bind_int64(ins_mem, 6, sq.column_int64(st, 5))
			sq.bind_text(ins_mem, 7, body_s)
			if sq.step(ins_mem) != sq.DONE {
				return nil, false, "failed inserting memory into sandbox"
			}
			est_bytes += row_bytes
			mem_count += 1
		}
	}

	if ierr := sq.exec(mem_db, MEMORY_QUERY_INDEXES_SQL); ierr != "" {
		return nil, false, ierr
	}
	if cerr := sq.exec(mem_db, "COMMIT"); cerr != "" {
		return nil, false, cerr
	}
	in_mem_tx = false

	// Close the memory-index.db RO handle COMPLETELY before leaving materialization so only
	// `:memory:` exists during caller SQL compilation and execution.
	sq.rollback(ro_db)
	in_ro_tx = false
	sq.close(ro_db)
	ro_open = false
	ro_db = nil

	if qerr := sq.exec(mem_db, "PRAGMA query_only = ON;"); qerr != "" {
		return nil, false, qerr
	}

	ok_ret = true
	return mem_db, scope_truncated, ""
}

// ---- locked-down SQL execution on `:memory:` ----

@(private = "file")
mq_tail_is_empty :: proc(tail: string) -> bool {
	t := strings.trim_space(tail)
	if t == "" do return true
	if t[0] == ';' && strings.trim_space(t[1:]) == "" do return true
	return false
}

@(private = "file")
mq_sanitize_text_cell :: proc(raw: string) -> string {
	red := memory_redact(raw, context.temp_allocator)
	clean, _ := strings.replace_all(red, MEMORY_FENCE_START, "[fence]", context.temp_allocator)
	clean, _ = strings.replace_all(clean, MEMORY_FENCE_END, "[fence]", context.temp_allocator)
	return clean
}

@(private = "file")
mq_write_float :: proc(b: ^strings.Builder, v: f64) {
	if math.is_nan(v) || math.is_inf(v, 0) {
		strings.write_string(b, "null")
		return
	}
	buf: [64]u8
	s := strconv.write_float(buf[:], v, 'g', 15, 64)
	strings.write_string(b, strings.trim_prefix(s, "+"))
}

@(private = "file")
mq_execute_locked :: proc(
	mem_db: ^sq.DB,
	sql: string,
	row_limit: int,
	scope_truncated: bool,
	cancel_flag: ^bool,
	allocator := context.temp_allocator,
) -> (data: string, err: string, healthy: bool) {
	healthy = true
	t0 := time.tick_now()

	// Save & tighten SQLite limits strictly for caller SQL execution; restore cleanly before caching.
	prev_sql_len := sq.limit(mem_db, sq.LIMIT_SQL_LENGTH, MEMORY_QUERY_MAX_SQL_BYTES)
	prev_len := sq.limit(mem_db, sq.LIMIT_LENGTH, MEMORY_QUERY_LIMIT_LENGTH)
	prev_col := sq.limit(mem_db, sq.LIMIT_COLUMN, MEMORY_QUERY_LIMIT_COLUMN)
	prev_expr := sq.limit(mem_db, sq.LIMIT_EXPR_DEPTH, MEMORY_QUERY_LIMIT_EXPR_DEPTH)
	prev_comp := sq.limit(mem_db, sq.LIMIT_COMPOUND_SELECT, MEMORY_QUERY_LIMIT_COMPOUND_SELECT)
	prev_var := sq.limit(mem_db, sq.LIMIT_VARIABLE_NUMBER, MEMORY_QUERY_LIMIT_VARIABLE_NUMBER)
	prev_like := sq.limit(mem_db, sq.LIMIT_LIKE_PATTERN_LENGTH, 0)
	sq.limit(mem_db, sq.LIMIT_ATTACHED, 0)
	defer {
		sq.limit(mem_db, sq.LIMIT_SQL_LENGTH, prev_sql_len)
		sq.limit(mem_db, sq.LIMIT_LENGTH, prev_len)
		sq.limit(mem_db, sq.LIMIT_COLUMN, prev_col)
		sq.limit(mem_db, sq.LIMIT_EXPR_DEPTH, prev_expr)
		sq.limit(mem_db, sq.LIMIT_COMPOUND_SELECT, prev_comp)
		sq.limit(mem_db, sq.LIMIT_VARIABLE_NUMBER, prev_var)
		sq.limit(mem_db, sq.LIMIT_LIKE_PATTERN_LENGTH, prev_like)
		sq.limit(mem_db, sq.LIMIT_ATTACHED, 0)
	}

	if arc := sq.set_authorizer(mem_db, memory_query_authorizer, nil); arc != sq.OK {
		return "", strings.clone("failed to install SQL authorizer", allocator), false
	}
	defer sq.set_authorizer(mem_db, nil, nil)

	stmt, tail, perr := sq.prepare_with_tail(mem_db, sql)
	if perr != "" || stmt == nil {
		base_rc := int(sq.errcode(mem_db)) & 0xff
		if base_rc == sq.CORRUPT || base_rc == sq.IOERR || base_rc == sq.NOMEM {
			healthy = false
		}
		return "", strings.clone(perr != "" ? perr : "failed to prepare SQL", allocator), healthy
	}
	defer sq.finalize(stmt)

	if !mq_tail_is_empty(tail) {
		return "", strings.clone("one statement only", allocator), true
	}
	if sq.stmt_readonly(stmt) == 0 {
		return "", strings.clone("only read-only SELECT statements are allowed", allocator), true
	}
	if sq.stmt_isexplain(stmt) != 0 {
		return "", strings.clone("EXPLAIN statements are not allowed", allocator), true
	}

	max_ops := memory_query_max_ops
	timeout_ms := memory_query_timeout_ms
	now_ns := mq_monotonic_ns()
	deadline_ns := (now_ns > 0 && timeout_ms > 0) ? (now_ns + timeout_ms * 1_000_000) : 0
	progress := Memory_Query_Progress{
		step_ops      = MEMORY_QUERY_PROGRESS_STEP,
		max_ops       = max_ops,
		deadline_nsec = deadline_ns,
		cancel_flag   = cancel_flag,
	}
	sq.progress_handler(mem_db, MEMORY_QUERY_PROGRESS_STEP, memory_query_progress_cb, &progress)
	defer sq.progress_handler(mem_db, 0, nil, nil)

	ncols := int(sq.column_count(stmt))
	if ncols > MEMORY_QUERY_LIMIT_COLUMN {
		return "", strings.clone("too many result columns", allocator), true
	}

	max_out := memory_query_max_output_bytes
	if max_out < 1024 do max_out = 1024
	// Reserve room for closing metadata fields so final JSON never exceeds max_out.
	tail_reserve := 280

	out := strings.builder_make(context.temp_allocator)
	strings.write_string(&out, `{"columns":[`)
	for i in 0 ..< ncols {
		if i > 0 do strings.write_byte(&out, ',')
		cname := memory_sanitize_title(sq.column_name(stmt, i))
		if cname == "" do cname = fmt.tprintf("col_%d", i)
		json_quote(&out, cname)
	}
	strings.write_string(&out, `],"rows":[`)

	// Step SQLite first without running regex redaction inside the stepping loop so the 200 ms
	// progress_handler deadline bounds pure SQLite execution rather than post-step redaction.
	Raw_Cell_Kind :: enum {
		Null,
		Int,
		Float,
		Text,
		Blob,
	}
	Raw_Cell :: struct {
		kind: Raw_Cell_Kind,
		i:    i64,
		f:    f64,
		s:    string,
	}
	raw_rows := make([dynamic][]Raw_Cell, 0, min(row_limit, 64), context.temp_allocator)
	raw_est_bytes := strings.builder_len(out) + tail_reserve
	truncated := false

	step_error :: proc(mem_db: ^sq.DB, rc: c.int, progress: ^Memory_Query_Progress, allocator: runtime.Allocator) -> (msg: string, healthy: bool) {
		base_rc := int(rc) & 0xff
		if base_rc == sq.INTERRUPT {
			switch progress.reason {
			case 3:
				return strings.clone("cancelled", allocator), true
			case 1:
				return fmt.aprintf("query exceeded %d VM op limit", progress.max_ops, allocator = allocator), true
			case 2:
				return fmt.aprintf("query exceeded %d ms time limit", memory_query_timeout_ms, allocator = allocator), true
			case:
				return strings.clone("query interrupted", allocator), true
			}
		}
		if base_rc == sq.CORRUPT || base_rc == sq.IOERR || base_rc == sq.NOMEM {
			return strings.clone(string(sq.errmsg(mem_db)), allocator), false
		}
		return strings.clone(string(sq.errmsg(mem_db)), allocator), true
	}

	for {
		if mq_is_cancelled(cancel_flag) {
			return "", strings.clone("cancelled", allocator), true
		}
		rc := sq.step(stmt)
		if rc == sq.DONE do break
		if rc != sq.ROW {
			emsg, h := step_error(mem_db, rc, &progress, allocator)
			return "", emsg, h
		}
		if len(raw_rows) >= row_limit || raw_est_bytes > max_out * 2 {
			truncated = true
			break
		}

		cells := make([]Raw_Cell, ncols, context.temp_allocator)
		row_est := 4
		for i in 0 ..< ncols {
			switch sq.column_type(stmt, c.int(i)) {
			case sq.NULL:
				cells[i] = {kind = .Null}
				row_est += 5
			case sq.INTEGER:
				cells[i] = {kind = .Int, i = sq.column_int64(stmt, c.int(i))}
				row_est += 12
			case sq.FLOAT:
				cells[i] = {kind = .Float, f = sq.column_double(stmt, c.int(i))}
				row_est += 16
			case sq.TEXT:
				s := sq.column_text(stmt, i)
				cells[i] = {kind = .Text, s = s}
				row_est += len(s) + 3
			case sq.BLOB:
				cells[i] = {kind = .Blob}
				row_est += 9
			case:
				cells[i] = {kind = .Null}
				row_est += 5
			}
		}
		append(&raw_rows, cells)
		raw_est_bytes += row_est
	}

	// SQLite execution finished; now redact, fence-neutralize, and serialize up to max_out bytes.
	row_count := 0
	row_buf := strings.builder_make(context.temp_allocator)
	for cells in raw_rows {
		if mq_is_cancelled(cancel_flag) {
			return "", strings.clone("cancelled", allocator), true
		}
		strings.builder_reset(&row_buf)
		if row_count > 0 do strings.write_byte(&row_buf, ',')
		strings.write_byte(&row_buf, '[')
		for cell, i in cells {
			if i > 0 do strings.write_byte(&row_buf, ',')
			switch cell.kind {
			case .Null:
				strings.write_string(&row_buf, "null")
			case .Int:
				strings.write_i64(&row_buf, cell.i)
			case .Float:
				mq_write_float(&row_buf, cell.f)
			case .Text:
				clean := mq_sanitize_text_cell(cell.s)
				json_quote(&row_buf, clean)
			case .Blob:
				strings.write_string(&row_buf, `"[blob]"`)
			}
		}
		strings.write_byte(&row_buf, ']')

		row_str := strings.to_string(row_buf)
		if strings.builder_len(out) + len(row_str) + tail_reserve > max_out {
			truncated = true
			break
		}
		strings.write_string(&out, row_str)
		row_count += 1
	}

	elapsed_ms := i64(time.duration_milliseconds(time.tick_since(t0)))
	fmt.sbprintf(
		&out,
		`],"row_count":%d,"truncated":%s,"scope_truncated":%s,"elapsed_ms":%d,"fenced":true,"note":`,
		row_count,
		truncated ? "true" : "false",
		scope_truncated ? "true" : "false",
		elapsed_ms,
	)
	json_quote(&out, MEMORY_DATA_NOTE)
	strings.write_byte(&out, '}')
	return strings.clone(strings.to_string(out), allocator), "", true
}

// ---- shared bounded async job pool (used by memory_query and atlas_problems) ----

@(private = "package")
Async_Job_Runner :: #type proc(ctx: rawptr, cancelled: ^bool, allocator: runtime.Allocator) -> (data: string, err: string)
@(private = "package")
Async_Job_Freer :: #type proc(ctx: rawptr)
@(private = "package")
Async_Job_Metric :: #type proc(caller_kind: Caller_Kind, ok: bool, async: bool, started_at: time.Tick)

@(private = "file")
Async_Job_Entry :: struct {
	pool:        ^Async_Job_Pool,
	request_id:  u64,
	caller_key:  Memory_Read_Caller_Key,
	caller_kind: Caller_Kind,
	started_at:  time.Tick,
	cancelled:   bool,
	ctx:         rawptr,
	run:         Async_Job_Runner,
	free_ctx:    Async_Job_Freer,
}

@(private = "file")
Async_Job_Done :: struct {
	request_id:  u64,
	tab_id:      u64,
	caller_kind: Caller_Kind,
	started_at:  time.Tick,
	ok:          bool,
	data:        string, // heap
	err:         string, // heap
}

@(private = "package")
Async_Job_Pool :: struct {
	label:            string,
	max_workers:      int,
	mu:               sync.Mutex,
	cond:             sync.Cond,
	shutdown:         bool,
	active:           [dynamic]^Async_Job_Entry, // heap
	completed:        [dynamic]Async_Job_Done,   // heap
	finished_threads: [dynamic]^thread.Thread,   // heap (joined in tick/wait/shutdown)
	on_metric:        Async_Job_Metric,
	test_hold_mu:     ^^sync.Mutex,
}

@(private = "file")
async_job_worker :: proc(t: ^thread.Thread) {
	entry := (^Async_Job_Entry)(t.data)
	pool := entry.pool
	heap := runtime.heap_allocator()

	data, err := entry.run(entry.ctx, &entry.cancelled, heap)
	free_all(context.temp_allocator)
	if pool.test_hold_mu != nil {
		if hold_mu := sync.atomic_load(pool.test_hold_mu); hold_mu != nil {
			sync.lock(hold_mu)
			sync.unlock(hold_mu)
		}
	}
	if entry.free_ctx != nil do entry.free_ctx(entry.ctx)

	sync.lock(&pool.mu)
	for j, i in pool.active {
		if j == entry {
			ordered_remove(&pool.active, i)
			break
		}
	}
	if pool.finished_threads.allocator.procedure == nil {
		pool.finished_threads = make([dynamic]^thread.Thread, heap)
	}
	append(&pool.finished_threads, t)
	was_cancelled := sync.atomic_load(&entry.cancelled)
	if !pool.shutdown && !was_cancelled && entry.request_id != 0 {
		if pool.completed.allocator.procedure == nil {
			pool.completed = make([dynamic]Async_Job_Done, heap)
		}
		append(&pool.completed, Async_Job_Done{
			request_id  = entry.request_id,
			tab_id      = entry.caller_key.tab_id,
			caller_kind = entry.caller_kind,
			started_at  = entry.started_at,
			ok          = err == "",
			data        = data,
			err         = err,
		})
	} else {
		delete(data, heap)
		delete(err, heap)
	}
	free(entry, heap)
	sync.cond_broadcast(&pool.cond)
	sync.unlock(&pool.mu)

	if platform.wake != nil do platform.wake()
}

@(private = "file")
async_job_pool_join_finished :: proc(pool: ^Async_Job_Pool) {
	to_join: [dynamic]^thread.Thread
	sync.lock(&pool.mu)
	if len(pool.finished_threads) > 0 {
		to_join = pool.finished_threads
		pool.finished_threads = {}
	}
	sync.unlock(&pool.mu)
	if len(to_join) == 0 do return
	defer delete(to_join)
	for th in to_join {
		thread.join(th)
		thread.destroy(th)
	}
}

@(private = "package")
async_job_pool_submit :: proc(
	pool: ^Async_Job_Pool,
	request_id: u64,
	caller: Caller,
	started_at: time.Tick,
	ctx: rawptr,
	run: Async_Job_Runner,
	free_ctx: Async_Job_Freer,
) -> Result {
	// Direct unit-test / synchronous call (request_id == 0): run using the exact same job runner.
	if request_id == 0 {
		defer if free_ctx != nil do free_ctx(ctx)
		cancelled := false
		data, err := run(ctx, &cancelled, context.temp_allocator)
		if pool.on_metric != nil do pool.on_metric(caller.kind, err == "", false, started_at)
		if err != "" do return fail(err)
		return {ok = true, data = data}
	}

	heap := runtime.heap_allocator()
	entry := new(Async_Job_Entry, heap)
	entry.pool = pool
	entry.request_id = request_id
	entry.caller_key = memory_read_caller_key(caller)
	entry.caller_kind = caller.kind
	entry.started_at = started_at
	entry.ctx = ctx
	entry.run = run
	entry.free_ctx = free_ctx

	// Enforce per-caller cap of 1 (including cancelled jobs still draining) + global worker cap.
	sync.lock(&pool.mu)
	if pool.shutdown {
		sync.unlock(&pool.mu)
		if free_ctx != nil do free_ctx(ctx)
		free(entry, heap)
		return fail("memory index is shutting down")
	}
	for active_job in pool.active {
		if active_job.caller_key == entry.caller_key {
			sync.unlock(&pool.mu)
			if free_ctx != nil do free_ctx(ctx)
			free(entry, heap)
			article := "a"
			if len(pool.label) > 0 {
				switch pool.label[0] {
				case 'a', 'e', 'i', 'o', 'u', 'A', 'E', 'I', 'O', 'U': article = "an"
				}
			}
			return fail(fmt.tprintf("%s %s request is already in flight for this caller", article, pool.label))
		}
	}
	if len(pool.active) >= pool.max_workers {
		sync.unlock(&pool.mu)
		if free_ctx != nil do free_ctx(ctx)
		free(entry, heap)
		return fail(fmt.tprintf("too many concurrent %s requests", pool.label))
	}
	prev_alloc := context.allocator
	context.allocator = heap
	t := thread.create(async_job_worker)
	context.allocator = prev_alloc
	if t == nil {
		sync.unlock(&pool.mu)
		if free_ctx != nil do free_ctx(ctx)
		free(entry, heap)
		return fail(fmt.tprintf("failed to start %s worker", pool.label))
	}
	t.data = rawptr(entry) // t.init_context stays nil so Odin frees the worker's temp arena on exit
	if pool.active.allocator.procedure == nil {
		pool.active = make([dynamic]^Async_Job_Entry, 0, pool.max_workers, heap)
	}
	append(&pool.active, entry)
	sync.unlock(&pool.mu)

	thread.start(t)
	return {ok = true, pending = true}
}

@(private = "package")
async_job_pool_tick :: proc(pool: ^Async_Job_Pool) {
	async_job_pool_join_finished(pool)

	heap := runtime.heap_allocator()
	done_list: [dynamic]Async_Job_Done
	sync.lock(&pool.mu)
	if len(pool.completed) > 0 {
		done_list = pool.completed
		pool.completed = {}
	}
	sync.unlock(&pool.mu)

	if len(done_list) == 0 do return
	defer delete(done_list)

	for d in done_list {
		defer {
			delete(d.data, heap)
			delete(d.err, heap)
		}
		if pool.on_metric != nil do pool.on_metric(d.caller_kind, d.ok, true, d.started_at)
		if d.ok {
			emit_event(Finished_Event{
				request_id = d.request_id,
				result     = {ok = true, data = strings.clone(d.data, context.temp_allocator)},
				private    = true,
			})
		} else {
			emit_event(Finished_Event{
				request_id = d.request_id,
				result     = fail(strings.clone(d.err != "" ? d.err : "query failed", context.temp_allocator)),
				private    = true,
			})
		}
	}
}

@(private = "package")
async_job_pool_cancel :: proc(pool: ^Async_Job_Pool, request_id: u64, why: string) -> bool {
	if request_id == 0 do return false
	heap := runtime.heap_allocator()
	found := false
	matched_active := false

	sync.lock(&pool.mu)
	for j in pool.active {
		if j.request_id == request_id {
			matched_active = true
			if !sync.atomic_exchange(&j.cancelled, true) do found = true
			break
		}
	}
	if !matched_active {
		for d, i in pool.completed {
			if d.request_id == request_id {
				delete(d.data, heap)
				delete(d.err, heap)
				ordered_remove(&pool.completed, i)
				found = true
				break
			}
		}
	}
	sync.unlock(&pool.mu)

	if !found do return false
	emit_event(Finished_Event{
		request_id = request_id,
		result     = {error = why, data = `{"code":"cancelled"}`},
		private    = true,
	})
	return true
}

@(private = "package")
async_job_pool_cancel_tab :: proc(pool: ^Async_Job_Pool, tab_id: u64, why: string) {
	if tab_id == 0 do return
	heap := runtime.heap_allocator()
	cancelled_rids := make([dynamic]u64, 0, 4, context.temp_allocator)

	sync.lock(&pool.mu)
	for j in pool.active {
		if j.caller_key.tab_id == tab_id && !sync.atomic_exchange(&j.cancelled, true) && j.request_id != 0 {
			append(&cancelled_rids, j.request_id)
		}
	}
	for i := 0; i < len(pool.completed); {
		d := pool.completed[i]
		if d.tab_id == tab_id {
			if d.request_id != 0 do append(&cancelled_rids, d.request_id)
			delete(d.data, heap)
			delete(d.err, heap)
			ordered_remove(&pool.completed, i)
		} else {
			i += 1
		}
	}
	sync.unlock(&pool.mu)

	for rid in cancelled_rids {
		emit_event(Finished_Event{
			request_id = rid,
			result     = {error = why, data = `{"code":"cancelled"}`},
			private    = true,
		})
	}
}

@(private = "package")
async_job_pool_shutdown :: proc(pool: ^Async_Job_Pool) {
	heap := runtime.heap_allocator()
	active_rids := make([dynamic]u64, 0, 4, context.temp_allocator)
	sync.lock(&pool.mu)
	pool.shutdown = true
	for j in pool.active {
		if !sync.atomic_exchange(&j.cancelled, true) && j.request_id != 0 {
			append(&active_rids, j.request_id)
		}
	}
	for len(pool.active) > 0 {
		sync.cond_wait(&pool.cond, &pool.mu)
	}
	completed := pool.completed
	pool.completed = {}
	delete(pool.active)
	pool.active = {}
	to_join := pool.finished_threads
	pool.finished_threads = {}
	pool.shutdown = false
	sync.unlock(&pool.mu)

	for th in to_join {
		thread.join(th)
		thread.destroy(th)
	}
	delete(to_join)

	for rid in active_rids {
		emit_event(Finished_Event{
			request_id = rid,
			result     = fail("memory index is shutting down"),
			private    = true,
		})
	}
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
}

@(private = "package", require_results)
async_job_pool_wait :: proc(pool: ^Async_Job_Pool, timeout := 60 * time.Second) -> bool {
	deadline := time.tick_add(time.tick_now(), timeout)
	done := true
	sync.lock(&pool.mu)
	for len(pool.active) > 0 {
		left := time.tick_diff(time.tick_now(), deadline)
		if left <= 0 {
			done = false
			break
		}
		sync.cond_wait_with_timeout(&pool.cond, &pool.mu, left)
	}
	sync.unlock(&pool.mu)
	async_job_pool_join_finished(pool)
	return done
}

// ---- async worker state for memory_query ----

@(private = "file")
Memory_Query_Job :: struct {
	session_id:             string, // heap
	sql:                    string, // heap
	limit:                  int,
	db_path:                string, // heap
	scope:                  Memory_Scope, // heap strings
	scope_key:              string, // heap
	may_include_tools_ever: bool,
	tools_all_projects:     bool,
	own_canon_proj:         string, // heap
	completed_gen:          u64,
	projects_sig:           u64,
	project_labels:         [dynamic]Memory_Query_Project_Label, // heap
}

@(private = "file")
mq_record_metric :: proc(caller_kind: Caller_Kind, ok: bool, async: bool, started_at: time.Tick) {
	lat_ms := i64(time.duration_milliseconds(time.tick_since(started_at)))
	memory_metrics_append(fmt.tprintf(
		`{{"ts":%q,"op":"query","caller":%q,"ok":%v,"async":%v,"latency_ms":%d}}`,
		log_stamp(time.now()), caller_kind_label(caller_kind), ok, async, lat_ms,
	))
}

@(private = "file")
memory_query_pool := Async_Job_Pool{
	label        = "memory_query",
	max_workers  = MEMORY_QUERY_MAX_GLOBAL_WORKERS,
	on_metric    = mq_record_metric,
	test_hold_mu = &memory_query_test_hold_mu,
}

@(private = "file")
mq_job_free :: proc(job: ^Memory_Query_Job) {
	if job == nil do return
	heap := runtime.heap_allocator()
	delete(job.sql, heap)
	delete(job.session_id, heap)
	delete(job.db_path, heap)
	delete(job.scope.project_path, heap)
	delete(job.scope.claude_account, heap)
	delete(job.scope.codex_account, heap)
	delete(job.scope.copilot_account, heap)
	delete(job.scope_key, heap)
	delete(job.own_canon_proj, heap)
	mq_free_project_labels(&job.project_labels, heap)
	free(job, heap)
}

@(private = "file")
mq_job_free_raw :: proc(ctx: rawptr) {
	mq_job_free((^Memory_Query_Job)(ctx))
}

@(private = "file")
mq_run_job_raw :: proc(ctx: rawptr, cancelled: ^bool, allocator: runtime.Allocator) -> (data: string, err: string) {
	return mq_run_job((^Memory_Query_Job)(ctx), cancelled, allocator)
}

@(private = "file")
mq_run_job :: proc(job: ^Memory_Query_Job, cancelled: ^bool, allocator := context.temp_allocator) -> (data: string, err: string) {
	scratch: virtual.Arena
	_ = virtual.arena_init_growing(&scratch)
	defer virtual.arena_destroy(&scratch)
	scratch_alloc := virtual.arena_allocator(&scratch)

	prev_temp := context.temp_allocator
	context.temp_allocator = scratch_alloc
	defer context.temp_allocator = prev_temp

	cache_key := Memory_Query_Cache_Key{
		db_path            = job.db_path,
		scope_key          = job.scope_key,
		session_id         = job.session_id,
		may_include_tools  = job.may_include_tools_ever,
		tools_all_projects = job.tools_all_projects,
		own_canon_proj     = job.own_canon_proj,
		completed_gen      = job.completed_gen,
		projects_sig       = job.projects_sig,
	}

	mem_db, scope_truncated, hit := mq_cache_checkout(cache_key)
	if !hit {
		merr: string
		mem_db, scope_truncated, merr = mq_materialize_snapshot(job, cancelled)
		if merr != "" || mem_db == nil {
			return "", strings.clone(merr != "" ? merr : "failed to materialize query snapshot", allocator)
		}
	}

	out, qerr, healthy := mq_execute_locked(mem_db, job.sql, job.limit, scope_truncated, cancelled, allocator)
	mq_cache_return(cache_key, mem_db, scope_truncated, healthy)
	return out, qerr
}

// Drains completed async memory_query jobs on the core thread (called from memory_sync_tick).
@(private = "package")
memory_query_tick :: proc() {
	mq_cache_sweep_idle()
	async_job_pool_tick(&memory_query_pool)
}

// Cancels an in-flight memory_query request when the requester cancels or disconnects.
@(private = "package")
memory_query_cancel :: proc(request_id: u64, why: string) -> bool {
	return async_job_pool_cancel(&memory_query_pool, request_id, why)
}

// Cancels any in-flight memory_query requests owned by a closed/exited tab.
@(private = "package")
memory_query_cancel_tab :: proc(tab_id: u64, why: string) {
	async_job_pool_cancel_tab(&memory_query_pool, tab_id, why)
}

// Cancels and waits for all active memory_query workers, drains queues, and closes cached :memory: DBs.
@(private = "package")
memory_query_shutdown :: proc() {
	async_job_pool_shutdown(&memory_query_pool)
	memory_query_cache_clear()
}

// Waits until all active memory_query workers finish and joins their threads (used in unit tests).
@(private = "package", require_results)
memory_query_wait :: proc(timeout := 60 * time.Second) -> bool {
	return async_job_pool_wait(&memory_query_pool, timeout)
}

// ---- shared caller tool-chunk policy (used by memory_query and memory_describe) ----

@(private = "file")
mq_caller_tool_policy :: proc(caller: Caller) -> (may_tools_ever: bool, tools_all_projects: bool, own_canon_proj: string) {
	may_tools_ever = memory_caller_may_ever_include_tools(caller)
	if !may_tools_ever do return false, false, ""
	if memory_is_local_user(caller) || memory_caller_is_atlas(caller) {
		return true, true, ""
	}
	if s, is_proj := memory_caller_project_session(caller); is_proj && s != nil {
		if memory_project_cross_allowed(caller) {
			return true, true, ""
		}
		own := scope_canonical_project(s.cwd)
		if own == "" {
			real := fs_real(s.cwd)
			own = real != "" ? real : s.cwd
		}
		return true, false, own
	}
	return false, false, ""
}

// ---- memory_query command handler ----

memory_query_apply :: proc(c: Memory_Query, caller: Caller, request_id: u64 = 0) -> (r: Result, changed: bool) {
	t0 := time.tick_now()

	if len(c.sql) > MEMORY_QUERY_MAX_SQL_BYTES {
		return fail("sql exceeds 4096 byte limit"), false
	}
	sql := strings.trim_space(c.sql)
	if sql == "" do return fail("sql is required"), false
	if strings.index_byte(sql, 0) >= 0 do return fail("a NUL in the statement"), false

	sid := strings.trim_space(c.session_id)
	if sid != "" && !memory_session_id_valid(sid) {
		return fail("not found or out of scope"), false
	}

	sc, serr := memory_resolve_search_scope(caller, Memory_Search{
		project_id   = c.project_id,
		all_projects = c.all_projects,
		account      = c.account,
		all_accounts = c.all_accounts,
	})
	if serr != "" do return fail(serr), false

	limit := c.limit > 0 ? min(c.limit, MEMORY_QUERY_MAX_LIMIT) : MEMORY_QUERY_DEFAULT_LIMIT
	db_path := memory_db_path()
	if db_path == "" do return fail("data directory is not available"), false

	may_tools_ever, tools_all_projects, own_canon_proj := mq_caller_tool_policy(caller)

	scope_key := fmt.tprintf(
		"pt=%v|p=%s|cl=%s|cx=%s|cp=%s|pi=%v|all=%v",
		sc.is_project_tab,
		sc.project_path,
		sc.claude_account,
		sc.codex_account,
		sc.copilot_account,
		sc.allow_pi,
		sc.all_accounts,
	)

	heap := runtime.heap_allocator()
	proj_labels, proj_sig := mq_snapshot_project_labels(heap)

	job := new(Memory_Query_Job, heap)
	job.sql = strings.clone(sql, heap)
	job.session_id = strings.clone(sid, heap)
	job.limit = limit
	job.db_path = strings.clone(db_path, heap)
	job.scope = Memory_Scope{
		is_project_tab  = sc.is_project_tab,
		project_path    = strings.clone(sc.project_path, heap),
		claude_account  = strings.clone(sc.claude_account, heap),
		codex_account   = strings.clone(sc.codex_account, heap),
		copilot_account = strings.clone(sc.copilot_account, heap),
		allow_pi        = sc.allow_pi,
		all_accounts    = sc.all_accounts,
	}
	job.scope_key = strings.clone(scope_key, heap)
	job.may_include_tools_ever = may_tools_ever
	job.tools_all_projects = tools_all_projects
	job.own_canon_proj = strings.clone(own_canon_proj, heap)
	job.completed_gen = memory_sync_completed_gen()
	job.projects_sig = proj_sig
	job.project_labels = proj_labels

	return async_job_pool_submit(&memory_query_pool, request_id, caller, t0, rawptr(job), mq_run_job_raw, mq_job_free_raw), false
}

// ---- memory_describe command handler ----

memory_describe_apply :: proc(c: Memory_Describe, caller: Caller) -> (r: Result, changed: bool) {
	sc, serr := memory_resolve_search_scope(caller, Memory_Search{
		project_id   = c.project_id,
		account      = c.account,
		all_accounts = c.all_accounts,
	})
	if serr != "" do return fail(serr), false

	tools_included, tools_all_projects, own_canon_proj := mq_caller_tool_policy(caller)
	sessions_count := 0
	events_count := 0
	memories_count := 0

	db_path := memory_db_path()
	if db, oerr := memory_query_db_get(db_path, create_if_missing = false); oerr == "" && db != nil {
		if sq.exec(db, "BEGIN DEFERRED") == "" {
			defer sq.rollback(db)

			// sessions_count
			{
				wb := strings.builder_make(context.temp_allocator)
				strings.write_string(&wb, " WHERE s.kind = 'transcript' AND s.is_subagent = 0 AND s.session_id != '' AND (st.source_path IS NOT NULL OR s.title != '')")
				binds := make([dynamic]string, context.temp_allocator)
				mq_write_transcript_scope_where(&wb, &binds, "s", sc)
				csql := fmt.tprintf("SELECT COUNT(*) FROM sources s LEFT JOIN session_stats st ON st.source_path = s.path%s", strings.to_string(wb))
				if st, perr := sq.prepare(db, csql); perr == "" && st != nil {
					for val, i in binds do sq.bind_text(st, i + 1, val)
					if sq.step(st) == sq.ROW do sessions_count = int(sq.column_int64(st, 0))
					sq.finalize(st)
				}
			}
			// events_count (matches mq_materialize_snapshot's per-row eff_canon tool check exactly)
			{
				wb := strings.builder_make(context.temp_allocator)
				strings.write_string(&wb, " WHERE c.kind = 'transcript'")
				binds := make([dynamic]string, context.temp_allocator)
				mq_write_transcript_scope_where(&wb, &binds, "c", sc)
				scope_where := strings.to_string(wb)

				if tools_all_projects || !tools_included {
					role_clause := tools_included ? " AND c.role IN ('user', 'assistant', 'tool')" : " AND c.role IN ('user', 'assistant')"
					csql := fmt.tprintf("SELECT COUNT(*) FROM chunks c%s%s", scope_where, role_clause)
					if st, perr := sq.prepare(db, csql); perr == "" && st != nil {
						for val, i in binds do sq.bind_text(st, i + 1, val)
						if sq.step(st) == sq.ROW do events_count = int(sq.column_int64(st, 0))
						sq.finalize(st)
					}
				} else {
					csql_prose := fmt.tprintf("SELECT COUNT(*) FROM chunks c%s AND c.role IN ('user', 'assistant')", scope_where)
					if st, perr := sq.prepare(db, csql_prose); perr == "" && st != nil {
						for val, i in binds do sq.bind_text(st, i + 1, val)
						if sq.step(st) == sq.ROW do events_count = int(sq.column_int64(st, 0))
						sq.finalize(st)
					}
					if own_canon_proj != "" {
						csql_tools := fmt.tprintf("SELECT c.project_path, c.canonical_project FROM chunks c%s AND c.role = 'tool'", scope_where)
						if st, perr := sq.prepare(db, csql_tools); perr == "" && st != nil {
							for val, i in binds do sq.bind_text(st, i + 1, val)
							for sq.step(st) == sq.ROW {
								raw_proj := sq.column_text(st, 0)
								canon_proj := sq.column_text(st, 1)
								eff_canon := canon_proj != "" ? canon_proj : scope_canonical_project(raw_proj)
								if eff_canon != "" && eff_canon == own_canon_proj {
									events_count += 1
								}
							}
							sq.finalize(st)
						}
					}
				}
			}
			// memories_count
			{
				if st, perr := sq.prepare(db, "SELECT COUNT(*) FROM chunks WHERE kind IN ('memory', 'skill')"); perr == "" && st != nil {
					if sq.step(st) == sq.ROW do memories_count = int(sq.column_int64(st, 0))
					sq.finalize(st)
				}
			}
		}
	}

	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"tables":{`)
	strings.write_string(&b, `"sessions":[` +
		`{"name":"session_id","type":"TEXT"},` +
		`{"name":"harness","type":"TEXT"},` +
		`{"name":"project","type":"TEXT"},` +
		`{"name":"account","type":"TEXT"},` +
		`{"name":"model","type":"TEXT"},` +
		`{"name":"title","type":"TEXT"},` +
		`{"name":"date","type":"TEXT"},` +
		`{"name":"turn_count","type":"INTEGER"},` +
		`{"name":"chunks_complete","type":"INTEGER"},` +
		`{"name":"tool_calls","type":"INTEGER"},` +
		`{"name":"max_err_streak","type":"INTEGER"},` +
		`{"name":"max_identical_call_streak","type":"INTEGER"},` +
		`{"name":"interrupts","type":"INTEGER"},` +
		`{"name":"failed_then_succeeded","type":"INTEGER"},` +
		`{"name":"repeated_prompts","type":"INTEGER"},` +
		`{"name":"episode_summary","type":"TEXT"},` +
		`{"name":"agent_role","type":"TEXT"},` +
		`{"name":"input_tokens","type":"INTEGER"},` +
		`{"name":"output_tokens","type":"INTEGER"},` +
		`{"name":"cache_read_tokens","type":"INTEGER"},` +
		`{"name":"cost_usd","type":"REAL"},` +
		`{"name":"duration_ms","type":"INTEGER"},` +
		`{"name":"outcome","type":"TEXT"}],`)
	strings.write_string(&b, `"events":[` +
		`{"name":"chunk_id","type":"TEXT"},` +
		`{"name":"session_id","type":"TEXT"},` +
		`{"name":"harness","type":"TEXT"},` +
		`{"name":"project","type":"TEXT"},` +
		`{"name":"date","type":"TEXT"},` +
		`{"name":"title","type":"TEXT"},` +
		`{"name":"role","type":"TEXT"},` +
		`{"name":"seq","type":"INTEGER"},` +
		`{"name":"seq_end","type":"INTEGER"},` +
		`{"name":"body","type":"TEXT"}],`)
	strings.write_string(&b, `"memories":[` +
		`{"name":"chunk_id","type":"TEXT"},` +
		`{"name":"kind","type":"TEXT"},` +
		`{"name":"title","type":"TEXT"},` +
		`{"name":"date","type":"TEXT"},` +
		`{"name":"line_start","type":"INTEGER"},` +
		`{"name":"line_end","type":"INTEGER"},` +
		`{"name":"body","type":"TEXT"}]`)
	fmt.sbprintf(
		&b,
		`}},"sessions_count":%d,"events_count":%d,"memories_count":%d,"tools_included":%s,` +
		`"limits":{{` +
			`"max_sessions":%d,` +
			`"max_events":%d,` +
			`"max_snapshot_bytes":%d,` +
			`"max_rows":%d,` +
			`"max_output_bytes":%d,` +
			`"max_ops":%d,` +
			`"timeout_ms":%d` +
		`}},`,
		sessions_count,
		events_count,
		memories_count,
		tools_included ? "true" : "false",
		MEMORY_QUERY_MAX_SESSIONS,
		MEMORY_QUERY_MAX_EVENTS,
		MEMORY_QUERY_MAX_SNAPSHOT_BYTES,
		MEMORY_QUERY_MAX_LIMIT,
		MEMORY_QUERY_MAX_OUTPUT_BYTES,
		MEMORY_QUERY_MAX_OPS,
		MEMORY_QUERY_TIMEOUT_MS,
	)
	strings.write_string(&b, `"examples":[` +
		`{"description":"Session count and tool/error totals by harness","sql":"SELECT harness, count(*) AS sessions, sum(tool_calls) AS tools, max(max_err_streak) AS worst_streak FROM sessions GROUP BY harness ORDER BY sessions DESC"},` +
		`{"description":"Recent high-friction sessions","sql":"SELECT session_id, date, harness, project, model, max_err_streak, interrupts, title FROM sessions WHERE max_err_streak >= 2 ORDER BY date DESC, max_err_streak DESC LIMIT 20"},` +
		`{"description":"Inspect one session's events in order (pass session_id parameter)","sql":"SELECT seq, role, substr(body, 1, 200) AS snippet FROM events ORDER BY seq ASC LIMIT 50","session_id":"sess_0123456789abcdef"},` +
		`{"description":"Case-insensitive substring match in events (LIKE/GLOB are disabled; use instr + lower)","sql":"SELECT session_id, date, role, substr(body, 1, 200) AS snippet FROM events WHERE instr(lower(body), 'timeout') > 0 ORDER BY date DESC LIMIT 20"},` +
		`{"description":"List recent curated memories and skills","sql":"SELECT kind, date, title, substr(body, 1, 200) AS snippet FROM memories ORDER BY date DESC LIMIT 20"}` +
		`]}`)

	return {ok = true, data = strings.to_string(b)}, false
}
