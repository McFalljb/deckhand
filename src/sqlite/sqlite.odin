package sqlite

// SQLite, read only (the vendored amalgamation, vendor/sqlite/sqlite3.c, SQLite 3.54.1:
// vendor/sqlite/VERSION), compiled into build/sqlite/libsqlite3.a by scripts/build-sqlite.sh; never
// the system's libsqlite3. The core reads Antigravity's conversation list with it (agy's
// conversation_summaries.db, its conversation_summaries table only; never a conversation's own
// database or brain/).
//
// Read only by construction: the one way to open a database is open_readonly (SQLITE_OPEN_READONLY,
// a file: URI with immutable=1: no lock, no journal, no -wal or -shm file made or read, nothing
// written next to it), and prepare refuses any statement SQLite does not call read only
// (sqlite3_stmt_readonly: no INSERT, UPDATE, DELETE, CREATE, PRAGMA that sets, VACUUM …), and ATTACH
// is limited to no databases (SQLite calls ATTACH read only). The file's schema is not trusted.
// immutable=1 means SQLite trusts the file not to change while it is open: rows agy still holds in
// its -wal file are not seen until agy checkpoints them, and a database changed under an open
// connection may read as corrupt (an error, never a crash): open, read, close at once.
// A pure package: no state; SQLite allocates its own (freed by close and finalize).

import "core:c"
import "core:strings"

foreign import lib "../../build/sqlite/libsqlite3.a"

DB :: struct {}
Stmt :: struct {}

OK :: 0
ROW :: 100
DONE :: 101

OPEN_READONLY :: 0x00000001
OPEN_URI :: 0x00000040
OPEN_NOMUTEX :: 0x00008000 // one connection per thread: the caller's own
OPEN_EXRESCODE :: 0x02000000

// column types (sqlite3_column_type)
INTEGER :: 1
FLOAT :: 2
TEXT :: 3
BLOB :: 4
NULL :: 5

@(default_calling_convention = "c")
foreign lib {
	@(link_name = "sqlite3_open_v2")
	open_v2 :: proc(filename: cstring, db: ^^DB, flags: c.int, vfs: cstring) -> c.int ---
	@(link_name = "sqlite3_close_v2")
	close_v2 :: proc(db: ^DB) -> c.int ---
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
	@(link_name = "sqlite3_bind_text")
	bind_text_c :: proc(stmt: ^Stmt, i: c.int, text: cstring, n: c.int, destructor: rawptr) -> c.int ---
	@(link_name = "sqlite3_bind_int64")
	bind_int64 :: proc(stmt: ^Stmt, i: c.int, v: i64) -> c.int ---
	@(link_name = "sqlite3_step")
	step :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_finalize")
	finalize :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_column_count")
	column_count :: proc(stmt: ^Stmt) -> c.int ---
	@(link_name = "sqlite3_column_type")
	column_type :: proc(stmt: ^Stmt, i: c.int) -> c.int ---
	@(link_name = "sqlite3_column_int64")
	column_int64 :: proc(stmt: ^Stmt, i: c.int) -> i64 ---
	@(link_name = "sqlite3_column_text")
	column_text_c :: proc(stmt: ^Stmt, i: c.int) -> [^]u8 ---
	@(link_name = "sqlite3_column_bytes")
	column_bytes :: proc(stmt: ^Stmt, i: c.int) -> c.int ---
	@(link_name = "sqlite3_limit")
	limit :: proc(db: ^DB, id: c.int, new_val: c.int) -> c.int ---
	@(link_name = "sqlite3_exec")
	exec_c :: proc(db: ^DB, sql: cstring, callback: rawptr, arg: rawptr, errmsg: ^cstring) -> c.int ---
	@(link_name = "sqlite3_libversion")
	libversion :: proc() -> cstring ---
}

LIMIT_ATTACHED :: 7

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
	// no ATTACH (another file through this connection), and the file's schema is not trusted: its
	// views and triggers call no function with side effects (agy writes the file, not Deckhand)
	limit(db, LIMIT_ATTACHED, 0)
	if rc = exec_c(db, "PRAGMA trusted_schema=OFF", nil, nil, nil); rc != OK {
		err = strings.clone(string(errmsg(db)), context.temp_allocator)
		close_v2(db)
		return nil, err
	}
	return db, ""
}

close :: proc(db: ^DB) {
	if db != nil do close_v2(db)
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

bind_text :: proc(stmt: ^Stmt, i: int, s: string) -> c.int {
	return bind_text_c(stmt, c.int(i), cstring(raw_data(s)), c.int(len(s)), TRANSIENT)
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
