package core

// The vendored SQLite, read only (src/sqlite; vendor/sqlite): it opens agy's conversation list the
// one way the package allows (read only, immutable) and reads rows; it never writes, creates or
// attaches a file, and refuses any statement that is not read only. Fixture: tests/agy-sqlite/
// summaries.db (its make-fixtures.sh, python3's sqlite3; the tests need none). Temp dirs only.

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import sq "../sqlite"

@(private = "file")
SQ_SUMMARIES :: #load("../../tests/agy-sqlite/summaries.db")

@(private = "file")
sq_dir :: proc(name: string) -> string {
	d := fmt.tprintf("%s/deckhand-sqlite-%s-%d", os.get_env("TMPDIR", context.temp_allocator), name, os.get_pid())
	os.remove_all(d)
	os.make_directory_all(d)
	return strings.trim_right(d, "/")
}

@(private = "file")
sq_files :: proc(dir: string) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	if f, err := os.open(dir); err == nil {
		defer os.close(f)
		if fis, e := os.read_dir(f, -1, context.temp_allocator); e == nil do for fi in fis do append(&out, fi.name)
	}
	return out[:]
}

@(test)
sqlite_version_vendored :: proc(t: ^testing.T) {
	testing.expect_value(t, sq.version(), "3.54.1") // vendor/sqlite/VERSION, never the system's
}

@(test)
sqlite_reads_summaries :: proc(t: ^testing.T) {
	dir := sq_dir("read")
	defer os.remove_all(dir)
	// a folder name a URI would misread unescaped: '?', '#', '%', a space
	odd := fmt.tprintf("%s/a ?b#c%%41", dir)
	os.make_directory_all(odd)
	path := fmt.tprintf("%s/conversation_summaries.db", odd)
	testing.expect(t, os.write_entire_file(path, SQ_SUMMARIES) == nil)
	before, _ := os.stat(path, context.temp_allocator)
	db, err := sq.open_readonly(path)
	testing.expect_value(t, err, "")
	if db == nil do return
	stmt, perr := sq.prepare(db, "SELECT conversation_id, title, last_modified_time, workspace_uris, nesting_depth FROM conversation_summaries WHERE nesting_depth = ?1 ORDER BY last_modified_time DESC")
	testing.expect_value(t, perr, "")
	testing.expect_value(t, sq.bind_int64(stmt, 1, 0), i32(sq.OK))
	got := make([dynamic]string, context.temp_allocator)
	for sq.step(stmt) == sq.ROW do append(&got, fmt.tprintf("%s|%s|%s|%s", sq.column_text(stmt, 0), sq.column_text(stmt, 1), sq.column_text(stmt, 2), sq.column_text(stmt, 3)))
	sq.finalize(stmt)
	testing.expect_value(t, len(got), 2)
	if len(got) == 2 {
		testing.expect_value(t, got[0], `0e9d8c7b-6a5f-4e3d-8c2b-1a0f9e8d7c6b|Ünïcødé title ✓|2026-11-21 09:30:00.000001|["file:///Users/x/proj%20two"]`)
		testing.expect_value(t, got[1], `6f1c2a5e-8d0b-4c1e-9a7f-1b2c3d4e5f60|Fix the login bug|2026-11-20 10:00:00.123456|["file:///Users/x/proj"]`)
	}
	// a NULL title reads as ""; a text bind
	stmt, perr = sq.prepare(db, "SELECT title FROM conversation_summaries WHERE conversation_id = ?1")
	testing.expect_value(t, perr, "")
	sq.bind_text(stmt, 1, "11111111-2222-4333-8444-555555555555")
	testing.expect_value(t, sq.step(stmt), i32(sq.ROW))
	testing.expect_value(t, sq.column_type(stmt, 0), i32(sq.NULL))
	testing.expect_value(t, sq.column_text(stmt, 0), "")
	sq.finalize(stmt)
	sq.close(db)
	// nothing written beside it, the file unchanged
	testing.expect_value(t, len(sq_files(odd)), 1)
	after, _ := os.stat(path, context.temp_allocator)
	testing.expect_value(t, after.modification_time, before.modification_time)
	testing.expect_value(t, after.size, before.size)
}

@(test)
sqlite_never_writes :: proc(t: ^testing.T) {
	dir := sq_dir("ro")
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/conversation_summaries.db", dir)
	testing.expect(t, os.write_entire_file(path, SQ_SUMMARIES) == nil)
	db, err := sq.open_readonly(path)
	testing.expect_value(t, err, "")
	if db == nil do return
	defer sq.close(db)
	for sql in ([]string{
		"INSERT INTO conversation_summaries(conversation_id) VALUES ('x')",
		"UPDATE conversation_summaries SET title = 'x'",
		"DELETE FROM conversation_summaries",
		"CREATE TABLE t(x)",
		"DROP TABLE conversation_summaries",
		"PRAGMA journal_mode=WAL",
		"VACUUM",
		"SELECT 1; DELETE FROM conversation_summaries",
	}) {
		stmt, perr := sq.prepare(db, sql)
		testing.expectf(t, stmt == nil && perr != "", "%q: refused (%q)", sql, perr)
		if stmt != nil do sq.finalize(stmt)
	}
	// ATTACH (read only to SQLite) attaches nothing: no file made
	other := fmt.tprintf("%s/other.db", dir)
	if stmt, perr := sq.prepare(db, fmt.tprintf("ATTACH '%s' AS o", other)); stmt != nil {
		testing.expect(t, sq.step(stmt) != sq.DONE)
		sq.finalize(stmt)
	} else do testing.expect(t, perr != "")
	testing.expect(t, !os.exists(other))
	testing.expect_value(t, len(sq_files(dir)), 1)
}

@(test)
sqlite_open_refusals :: proc(t: ^testing.T) {
	dir := sq_dir("missing")
	defer os.remove_all(dir)
	// not there: an error, and nothing created
	missing := fmt.tprintf("%s/none.db", dir)
	db, err := sq.open_readonly(missing)
	testing.expect(t, db == nil && err != "")
	testing.expect(t, !os.exists(missing))
	db, err = sq.open_readonly("relative.db")
	testing.expect(t, db == nil && err == "not an absolute path")
	// not a database: open may pass, the first read fails (an error, never a crash)
	junk := fmt.tprintf("%s/junk.db", dir)
	testing.expect(t, os.write_entire_file(junk, transmute([]u8)string("this is not a database file at all, padded to look like one................................................................")) == nil)
	if db, err = sq.open_readonly(junk); db != nil {
		stmt, perr := sq.prepare(db, "SELECT count(*) FROM conversation_summaries")
		testing.expect(t, stmt == nil && perr != "")
		sq.close(db)
	}
	testing.expect_value(t, sq.uri_of("/a b/c?d#e%f"), "file:/a%20b/c%3Fd%23e%25f?immutable=1")
}

@(test)
sqlite_readwrite_fts5_bm25 :: proc(t: ^testing.T) {
	dir := fs_real(sq_dir("rw-fts5"))
	defer os.remove_all(dir)
	path := fmt.tprintf("%s/cache.db", dir)
	db, err := sq.open_readwrite(path)
	testing.expect_value(t, err, "")
	if db == nil do return
	defer sq.close(db)

	// Verify WAL mode and FTS5 + BM25 ranking
	testing.expect_value(t, sq.exec(db, `
		CREATE VIRTUAL TABLE docs_fts USING fts5(title, body, tokenize='porter unicode61');
	`), "")
	testing.expect_value(t, sq.begin_immediate(db), "")
	ins, ierr := sq.prepare_any(db, "INSERT INTO docs_fts(title, body) VALUES (?1, ?2)")
	testing.expect_value(t, ierr, "")
	if ins == nil do return
	defer sq.finalize(ins)

	rows := [?][2]string{
		{"SQLite FTS5", "Deterministic full-text search with BM25 ranking over transcripts"},
		{"Unrelated", "Banana smoothie recipe with oats and honey"},
		{"BM25 tuning", "BM25 BM25 ranking scores relevance for transcript retrieval"},
	}
	for r in rows {
		sq.reset(ins)
		sq.clear_bindings(ins)
		sq.bind_text(ins, 1, r[0])
		sq.bind_text(ins, 2, r[1])
		testing.expect_value(t, sq.step(ins), i32(sq.DONE))
	}
	testing.expect_value(t, sq.commit(db), "")

	// Query using read-only prepare() on the rw DB
	q, qerr := sq.prepare(db, "SELECT title, bm25(docs_fts) FROM docs_fts WHERE docs_fts MATCH ?1 ORDER BY bm25(docs_fts) ASC")
	testing.expect_value(t, qerr, "")
	if q == nil do return
	defer sq.finalize(q)
	sq.bind_text(q, 1, "BM25 ranking")
	titles := make([dynamic]string, context.temp_allocator)
	scores := make([dynamic]f64, context.temp_allocator)
	for sq.step(q) == sq.ROW {
		append(&titles, sq.column_text(q, 0))
		append(&scores, sq.column_double(q, 1))
	}
	testing.expect_value(t, len(titles), 2)
	if len(titles) == 2 {
		// Better BM25 match has more negative score in SQLite FTS5
		testing.expect(t, scores[0] <= scores[1])
		testing.expect_value(t, titles[0], "BM25 tuning")
	}

	// prepare_any still rejects multi-statement SQL
	bad, berr := sq.prepare_any(db, "SELECT 1; DROP TABLE docs_fts")
	testing.expect(t, bad == nil && berr == "one statement only")
	if bad != nil do sq.finalize(bad)

	// open_readwrite rejects relative path and symlinks (SQLITE_OPEN_NOFOLLOW)
	rdb, rerr := sq.open_readwrite("relative.db")
	testing.expect(t, rdb == nil && rerr == "not an absolute path")

	target := fmt.tprintf("%s/target.db", dir)
	link := fmt.tprintf("%s/link.db", dir)
	testing.expect(t, os.write_entire_file(target, nil) == nil)
	testing.expect(t, os.symlink(target, link) == nil)
	sdb, serr := sq.open_readwrite(link)
	testing.expect(t, sdb == nil && serr != "", "open_readwrite must refuse symlinks")
	if sdb != nil do sq.close(sdb)
}
