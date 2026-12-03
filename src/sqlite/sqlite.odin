package sqlite

// SQLite (the vendored amalgamation, vendor/sqlite/sqlite3.c, SQLite 3.54.1:
// vendor/sqlite/VERSION), compiled into build/sqlite/libsqlite3.a by scripts/build-sqlite.sh; never
// the system's libsqlite3.
//
// Two strictly separated modes:
// - Read only by construction (open_readonly + prepare): used for foreign databases like agy's
//   conversation_summaries.db. Opens with SQLITE_OPEN_READONLY and a file: URI with immutable=1
//   (no lock, no journal, no -wal or -shm file made or read, nothing written next to it), and
//   prepare refuses any statement SQLite does not call read only (sqlite3_stmt_readonly), and
//   ATTACH is limited to 0 databases. The file's schema is not trusted.
// - Read-write (open_readwrite + prepare_any / exec): used ONLY for Deckhand's own rebuildable
//   cache DBs (e.g. <data_dir>/memory-index.db with FTS5). Still sets LIMIT_ATTACHED=0 and
//   PRAGMA trusted_schema=OFF, enables WAL mode and busy_timeout.
// A pure package: no state; SQLite allocates its own (freed by close and finalize).

import "core:c"
import "core:strings"

foreign import lib "../../build/sqlite/libsqlite3.a"

DB :: struct {}
Stmt :: struct {}

OK :: 0
NOMEM :: 7
READONLY :: 8
INTERRUPT :: 9
IOERR :: 10
CORRUPT :: 11
SCHEMA :: 17
TOOBIG :: 18
AUTH :: 23
ROW :: 100
DONE :: 101

OPEN_READONLY :: 0x00000001
OPEN_READWRITE :: 0x00000002
OPEN_CREATE :: 0x00000004
OPEN_URI :: 0x00000040
OPEN_MEMORY :: 0x00000080
OPEN_NOMUTEX :: 0x00008000 // one connection per thread: the caller's own
OPEN_NOFOLLOW :: 0x01000000
OPEN_EXRESCODE :: 0x02000000

DBCONFIG_DEFENSIVE :: 1010

// authorizer return codes (OK :: 0 above)
DENY :: 1
IGNORE :: 2

// authorizer action codes
PRAGMA :: 19
READ :: 20
SELECT :: 21
ATTACH :: 24
FUNCTION :: 31
RECURSIVE :: 33

// column types (sqlite3_column_type)
INTEGER :: 1
FLOAT :: 2
TEXT :: 3
BLOB :: 4
NULL :: 5

Authorizer_Proc :: #type proc "c" (userdata: rawptr, action: c.int, arg1, arg2, arg3, arg4: cstring) -> c.int
Progress_Proc :: #type proc "c" (userdata: rawptr) -> c.int

@(default_calling_convention = "c")
foreign lib {
	@(link_name = "sqlite3_open_v2")
	open_v2 :: proc(filename: cstring, db: ^^DB, flags: c.int, vfs: cstring) -> c.int ---
	@(link_name = "sqlite3_close_v2")
	close_v2 :: proc(db: ^DB) -> c.int ---
	@(link_name = "sqlite3_errcode")
	errcode :: proc(db: ^DB) -> c.int ---
	@(link_name = "sqlite3_errmsg")
	errmsg :: proc(db: ^DB) -> cstring ---
	@(link_name = "sqlite3_errstr")
	errstr :: proc(code: c.int) -> cstring ---
	@(link_name = "sqlite3_busy_timeout")
	busy_timeout :: proc(db: ^DB, ms: c.int) -> c.int ---
	@(link_name = "sqlite3_prepare_v2")
	prepare_v2 :: proc(db: ^DB, sql: cstring, n: c.int, stmt: ^^Stmt, tail: ^cstring) -> c.int ---
	@(link_name = "sqlite3_stmt_readonly")
	stmt_readonly :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_stmt_isexplain")
	stmt_isexplain :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_set_authorizer")
	set_authorizer :: proc(db: ^DB, cb: Authorizer_Proc, userdata: rawptr) -> c.int ---
	@(link_name = "sqlite3_progress_handler")
	progress_handler :: proc(db: ^DB, n_ops: c.int, cb: Progress_Proc, userdata: rawptr) ---
	@(link_name = "sqlite3_bind_text")
	bind_text_c :: proc(stmt: ^Stmt, i: c.int, text: cstring, n: c.int, destructor: rawptr) -> c.int ---
	@(link_name = "sqlite3_bind_int64")
	bind_int64 :: proc(stmt: ^Stmt, i: c.int, v: i64) -> c.int ---
	@(link_name = "sqlite3_bind_double")
	bind_double :: proc(stmt: ^Stmt, i: c.int, v: f64) -> c.int ---
	@(link_name = "sqlite3_bind_null")
	bind_null :: proc(stmt: ^Stmt, i: c.int) -> c.int ---
	@(link_name = "sqlite3_step")
	step :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_reset")
	reset :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_clear_bindings")
	clear_bindings :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_finalize")
	finalize :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_changes")
	changes :: proc(db: ^DB) -> c.int ---
	@(link_name = "sqlite3_last_insert_rowid")
	last_insert_rowid :: proc(db: ^DB) -> i64 ---
	@(link_name = "sqlite3_column_count")
	column_count :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_column_name")
	column_name_c :: proc(stmt: ^Stmt, i: c.int) -> cstring ---
	@(link_name = "sqlite3_column_type")
	column_type :: proc(stmt: ^Stmt, i: c.int) -> c.int ---
	@(link_name = "sqlite3_column_int64")
	column_int64 :: proc(stmt: ^Stmt, i: c.int) -> i64 ---
	@(link_name = "sqlite3_column_double")
	column_double :: proc(stmt: ^Stmt, i: c.int) -> f64 ---
	@(link_name = "sqlite3_column_text")
	column_text_c :: proc(stmt: ^Stmt, i: c.int) -> [^]u8 ---
	@(link_name = "sqlite3_column_bytes")
	column_bytes :: proc(stmt: ^Stmt, i: c.int) -> c.int ---
	@(link_name = "sqlite3_limit")
	limit :: proc(db: ^DB, id: c.int, new_val: c.int) -> c.int ---
	@(link_name = "sqlite3_db_config")
	db_config :: proc(db: ^DB, op: c.int, #c_vararg args: ..any) -> c.int ---
	@(link_name = "sqlite3_exec")
	exec_c :: proc(db: ^DB, sql: cstring, callback: rawptr, arg: rawptr, errmsg: ^cstring) -> c.int ---
	@(link_name = "sqlite3_free")
	free_c :: proc(p: rawptr) ---
	@(link_name = "sqlite3_libversion")
	libversion :: proc() -> cstring ---
}

LIMIT_LENGTH :: 0
LIMIT_SQL_LENGTH :: 1
LIMIT_COLUMN :: 2
LIMIT_EXPR_DEPTH :: 3
LIMIT_COMPOUND_SELECT :: 4
LIMIT_VDBE_OP :: 5
LIMIT_FUNCTION_ARG :: 6
LIMIT_ATTACHED :: 7
LIMIT_LIKE_PATTERN_LENGTH :: 8
LIMIT_VARIABLE_NUMBER :: 9
LIMIT_TRIGGER_DEPTH :: 10
LIMIT_WORKER_THREADS :: 11
LIMIT_PARSER_DEPTH :: 12
LIMIT_SCHEMA :: 13
LIMIT_TRIGGER_STEPS :: 14

// SQLITE_TRANSIENT: SQLite copies a bound string at once
@(private)
TRANSIENT := rawptr(~uintptr(0))

// The file: URI that opens path immutable: every byte but an unreserved one or '/' percent-encoded
// (a path's '?', '#' and '%' are the URI's otherwise). path must be absolute.
uri_of :: proc(path: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(allocator)
	strings.write_string(&b, "file:")
	hex := "0123456789ABCDEF"
	for i in 0 ..< len(path) {
		ch := path[i]
		switch ch {
		case 'A' ..= 'Z', 'a' ..= 'z', '0' ..= '9', '-', '.', '_', '~', '/':
			strings.write_byte(&b, ch)
		case:
			strings.write_byte(&b, '%')
			strings.write_byte(&b, hex[ch >> 4])
			strings.write_byte(&b, hex[ch & 15])
		}
	}
	strings.write_string(&b, "?immutable=1")
	return strings.to_string(b)
}

// Opens the database at path (absolute) read only and immutable; nothing is created when it is not
// there (an error). err: SQLite's message (temp). Close with close.
open_readonly :: proc(path: string) -> (db: ^DB, err: string) {
	if len(path) == 0 || path[0] != '/' do return nil, "not an absolute path"
	if strings.index_byte(path, 0) >= 0 do return nil, "a NUL in the path"
	uri := strings.clone_to_cstring(uri_of(path), context.temp_allocator)
	rc := open_v2(uri, &db, OPEN_READONLY | OPEN_URI | OPEN_NOMUTEX | OPEN_EXRESCODE, nil)
	if rc != OK {
		err = db != nil ? strings.clone(string(errmsg(db)), context.temp_allocator) : strings.clone(string(errstr(rc)), context.temp_allocator)
		if db != nil do close_v2(db)
		return nil, err
	}
	// no ATTACH (another file through this connection), defensive mode on (blocks FTS5 shadow
	// table corruption tricks), and the file's schema is not trusted: its views and triggers call
	// no function with side effects (agy writes the file, not Deckhand)
	limit(db, LIMIT_ATTACHED, 0)
	if rc = db_config(db, DBCONFIG_DEFENSIVE, c.int(1), (^c.int)(nil)); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	if rc = exec_c(db, "PRAGMA trusted_schema=OFF", nil, nil, nil); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	return db, ""
}

// Opens a Deckhand-owned WAL database at path (absolute) read-only for persistent core-thread
// queries (sees concurrent WAL commits from background writers without creating the file or taking
// write locks). Sets DBCONFIG_DEFENSIVE, LIMIT_ATTACHED=0, query_only=ON, busy_timeout, 8 MiB
// page cache, and mmap_size=0. Close with close.
open_readonly_wal :: proc(path: string, busy_ms := 50) -> (db: ^DB, err: string) {
	if len(path) == 0 || path[0] != '/' do return nil, "not an absolute path"
	if strings.index_byte(path, 0) >= 0 do return nil, "a NUL in the path"
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	rc := open_v2(cpath, &db, OPEN_READONLY | OPEN_NOMUTEX | OPEN_EXRESCODE | OPEN_NOFOLLOW, nil)
	if rc != OK {
		err = db != nil ? strings.clone(string(errmsg(db)), context.temp_allocator) : strings.clone(string(errstr(rc)), context.temp_allocator)
		if db != nil do close_v2(db)
		return nil, err
	}
	if busy_ms > 0 do busy_timeout(db, c.int(busy_ms))
	limit(db, LIMIT_ATTACHED, 0)
	if rc = db_config(db, DBCONFIG_DEFENSIVE, c.int(1), (^c.int)(nil)); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	for pragma in ([4]string{
		"PRAGMA trusted_schema=OFF",
		"PRAGMA query_only=ON",
		"PRAGMA cache_size=-8000",
		"PRAGMA mmap_size=0",
	}) {
		if perr := exec(db, pragma); perr != "" {
			close_v2(db)
			return nil, perr
		}
	}
	return db, ""
}

// Opens (or creates) a Deckhand-owned database at path (absolute) read-write, with WAL mode,
// busy_timeout, no ATTACH, and untrusted schema protection. Close with close.
open_readwrite :: proc(path: string, busy_ms := 5000) -> (db: ^DB, err: string) {
	if len(path) == 0 || path[0] != '/' do return nil, "not an absolute path"
	if strings.index_byte(path, 0) >= 0 do return nil, "a NUL in the path"
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	rc := open_v2(cpath, &db, OPEN_READWRITE | OPEN_CREATE | OPEN_NOMUTEX | OPEN_EXRESCODE | OPEN_NOFOLLOW, nil)
	if rc != OK {
		err = db != nil ? strings.clone(string(errmsg(db)), context.temp_allocator) : strings.clone(string(errstr(rc)), context.temp_allocator)
		if db != nil do close_v2(db)
		return nil, err
	}
	if busy_ms > 0 do busy_timeout(db, c.int(busy_ms))
	limit(db, LIMIT_ATTACHED, 0)
	if rc = db_config(db, DBCONFIG_DEFENSIVE, c.int(1), (^c.int)(nil)); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	for pragma in ([4]string{
		"PRAGMA trusted_schema=OFF",
		"PRAGMA journal_mode=WAL",
		"PRAGMA synchronous=NORMAL",
		"PRAGMA foreign_keys=ON",
	}) {
		if perr := exec(db, pragma); perr != "" {
			close_v2(db)
			return nil, perr
		}
	}
	return db, ""
}

// Opens a fresh private in-memory SQLite database (`:memory:`, no URI, no ATTACH, defensive mode
// on, trusted_schema=OFF). Close with close.
open_memory :: proc() -> (db: ^DB, err: string) {
	rc := open_v2(":memory:", &db, OPEN_READWRITE | OPEN_MEMORY | OPEN_NOMUTEX | OPEN_EXRESCODE, nil)
	if rc != OK {
		err = db != nil ? strings.clone(string(errmsg(db)), context.temp_allocator) : strings.clone(string(errstr(rc)), context.temp_allocator)
		if db != nil do close_v2(db)
		return nil, err
	}
	limit(db, LIMIT_ATTACHED, 0)
	if rc = db_config(db, DBCONFIG_DEFENSIVE, c.int(1), (^c.int)(nil)); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	if perr := exec(db, "PRAGMA trusted_schema=OFF"); perr != "" {
		close_v2(db)
		return nil, perr
	}
	return db, ""
}

close :: proc(db: ^DB) {
	if db != nil do close_v2(db)
}

// Prepares one SQL statement and returns the unparsed tail so callers can enforce their own
// multi-statement, readonly, and isexplain checks. Finalize stmt with finalize.
prepare_with_tail :: proc(db: ^DB, sql: string) -> (stmt: ^Stmt, tail: string, err: string) {
	if strings.index_byte(sql, 0) >= 0 do return nil, "", "a NUL in the statement"
	csql := strings.clone_to_cstring(sql, context.temp_allocator)
	ctail: cstring
	rc := prepare_v2(db, csql, c.int(len(sql)), &stmt, &ctail)
	if rc != OK {
		return nil, "", strings.clone(string(errmsg(db)), context.temp_allocator)
	}
	if stmt == nil {
		return nil, "", "empty SQL statement"
	}
	if ctail != nil {
		tail = strings.clone(string(ctail), context.temp_allocator)
	}
	return stmt, tail, ""
}

// A statement SQLite calls read only, else none (err says why). Finalize it with finalize.
prepare :: proc(db: ^DB, sql: string) -> (stmt: ^Stmt, err: string) {
	if strings.index_byte(sql, 0) >= 0 do return nil, "a NUL in the statement"
	csql := strings.clone_to_cstring(sql, context.temp_allocator)
	tail: cstring
	if rc := prepare_v2(db, csql, -1, &stmt, &tail); rc != OK || stmt == nil {
		return nil, strings.clone(string(errmsg(db)), context.temp_allocator)
	}
	if tail != nil && len(strings.trim_space(string(tail))) > 0 {
		finalize(stmt)
		return nil, "one statement only"
	}
	if stmt_readonly(stmt) == 0 {
		finalize(stmt)
		return nil, "not a read-only statement"
	}
	return stmt, ""
}

// Prepares any single SQL statement (for read-write Deckhand cache DBs). Rejects NUL and
// multi-statement strings. Finalize it with finalize.
prepare_any :: proc(db: ^DB, sql: string) -> (stmt: ^Stmt, err: string) {
	if strings.index_byte(sql, 0) >= 0 do return nil, "a NUL in the statement"
	csql := strings.clone_to_cstring(sql, context.temp_allocator)
	tail: cstring
	if rc := prepare_v2(db, csql, -1, &stmt, &tail); rc != OK || stmt == nil {
		return nil, strings.clone(string(errmsg(db)), context.temp_allocator)
	}
	if tail != nil && len(strings.trim_space(string(tail))) > 0 {
		finalize(stmt)
		return nil, "one statement only"
	}
	return stmt, ""
}

// Executes one or more SQL statements (DDL, transactions, pragmas) on a read-write DB.
exec :: proc(db: ^DB, sql: string) -> string {
	if strings.index_byte(sql, 0) >= 0 do return "a NUL in the statement"
	csql := strings.clone_to_cstring(sql, context.temp_allocator)
	msg: cstring
	rc := exec_c(db, csql, nil, nil, &msg)
	if rc != OK {
		err := msg != nil ? strings.clone(string(msg), context.temp_allocator) : strings.clone(string(errmsg(db)), context.temp_allocator)
		if msg != nil do free_c(rawptr(msg))
		return err
	}
	if msg != nil do free_c(rawptr(msg))
	return ""
}

begin_immediate :: proc(db: ^DB) -> string {return exec(db, "BEGIN IMMEDIATE")}
commit :: proc(db: ^DB) -> string {return exec(db, "COMMIT")}
rollback :: proc(db: ^DB) -> string {return exec(db, "ROLLBACK")}

// Runs SQLite VACUUM on a Deckhand-owned read-write DB (outside any transaction).
// Temporarily raises LIMIT_ATTACHED to 1 strictly for SQLite's internal VACUUM temp DB and
// unconditionally restores LIMIT_ATTACHED to 0 before returning.
vacuum :: proc(db: ^DB) -> string {
	if db == nil do return "nil database"
	limit(db, LIMIT_ATTACHED, 1)
	defer limit(db, LIMIT_ATTACHED, 0)
	return exec(db, "VACUUM;")
}

bind_text :: proc(stmt: ^Stmt, i: int, s: string) -> c.int {
	if len(s) == 0 do return bind_text_c(stmt, c.int(i), "", 0, TRANSIENT)
	return bind_text_c(stmt, c.int(i), cstring(raw_data(s)), c.int(len(s)), TRANSIENT)
}

// A column's name (a copy in allocator); "" if NULL.
column_name :: proc(stmt: ^Stmt, i: int, allocator := context.temp_allocator) -> string {
	p := column_name_c(stmt, c.int(i))
	if p == nil do return ""
	return strings.clone(string(p), allocator)
}

// A column's text (a copy in allocator); "" for NULL.
column_text :: proc(stmt: ^Stmt, i: int, allocator := context.temp_allocator) -> string {
	p := column_text_c(stmt, c.int(i))
	if p == nil do return ""
	n := int(column_bytes(stmt, c.int(i)))
	return strings.clone(string(p[:n]), allocator)
}

version :: proc() -> string {
	return string(libversion())
}
