//! The databases: how SQLite is built, what every connection may do, the tables, and what a query of an agent's can't.
#![cfg(feature = "sqlite")]

use deckhand_files::sqlite::{self, OpenError, Schema, memory, plugins, query::*};
use deckhand_files::write::Lasts;
use rusqlite::{Connection, config::DbConfig, types::Value};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

const WAIT: Duration = Duration::from_millis(100);
const SCHEMA: Schema = Schema { id: 7, steps: &["CREATE TABLE a (n INTEGER) STRICT"] };
const NEXT: Schema = Schema { id: 7, steps: &["CREATE TABLE a (n INTEGER) STRICT", "ALTER TABLE a ADD COLUMN m INTEGER; UPDATE a SET m = n + 1"] };

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

fn number(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Cargo finds the flags only from within the repository, and says nothing if it doesn't.
#[test]
fn sqlite_is_built_with_all_its_flags() {
    let connection = sqlite::open(&folder().path().join("a.db"), &SCHEMA, Lasts::Crash, WAIT).unwrap();
    let mut statement = connection.prepare("PRAGMA compile_options").unwrap();
    let options: Vec<String> = statement.query_map([], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    for option in ["OMIT_LOAD_EXTENSION", "DQS=0", "OMIT_DEPRECATED", "OMIT_SHARED_CACHE", "LIKE_DOESNT_MATCH_BLOBS", "ENABLE_FTS5"] {
        assert!(options.iter().any(|found| found == option), "{option} is missing: was cargo run outside the repository? {options:?}");
    }
    let error = connection.query_row("SELECT load_extension('x')", [], |_| Ok(())).unwrap_err();
    assert!(error.to_string().contains("no such function"), "{error}");
}

fn summaries(folder: &Path) -> std::path::PathBuf {
    // characters that a URI would read as something else
    let folder = folder.join("a ?b#c%41é");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("summaries.db");
    fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db"), &path).unwrap();
    path
}

#[test]
fn every_connection_has_the_same_guards() {
    let folder = folder();
    let own = folder.path().join("a.db");
    let writer = sqlite::open(&own, &SCHEMA, Lasts::Crash, WAIT).unwrap();
    let cache = sqlite::open_cache(&folder.path().join("b.db"), &SCHEMA, WAIT).unwrap();
    let reader = sqlite::open_to_read(&own, WAIT).unwrap();
    let foreign = sqlite::open_foreign(&summaries(folder.path())).unwrap();
    for (name, connection) in [("writer", writer), ("cache", cache), ("reader", reader), ("foreign", foreign)] {
        let is_on = |config| connection.db_config(config).unwrap();
        assert!(is_on(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY), "{name}");
        assert!(is_on(DbConfig::SQLITE_DBCONFIG_DEFENSIVE), "{name}");
        assert!(!is_on(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA), "{name}");
        for other in [own.to_str().unwrap(), ":memory:"] {
            assert!(connection.execute("ATTACH ?1 AS other", [other]).is_err(), "{name}");
        }
        if matches!(name, "reader" | "foreign") {
            assert!(connection.execute_batch("CREATE TABLE b (n)").is_err(), "{name}");
        }
    }
}

#[test]
fn a_foreign_database_is_read_and_never_touched() {
    let folder = folder();
    let path = summaries(folder.path());
    let before = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap());
    let connection = sqlite::open_foreign(&path).unwrap();
    let mut statement = connection.prepare("SELECT title FROM conversation_summaries WHERE nesting_depth = ?1 ORDER BY last_modified_time DESC").unwrap();
    let titles: Vec<String> = statement.query_map([0], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(titles, ["Ünïcødé title ✓", "Fix the login bug"]);
    for sql in [
        "INSERT INTO conversation_summaries (conversation_id) VALUES ('x')",
        "UPDATE conversation_summaries SET title = 'x'",
        "DELETE FROM conversation_summaries",
        "CREATE TABLE t (x)",
        "CREATE TEMP TABLE t (x)",
        "DROP TABLE conversation_summaries",
        "PRAGMA journal_mode = wal",
        "BEGIN IMMEDIATE",
        "VACUUM",
        "SELECT 1; DELETE FROM conversation_summaries",
    ] {
        assert!(connection.prepare(sql).and_then(|mut statement| statement.execute([])).is_err(), "{sql}");
    }
    assert_eq!((fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap()), before);
    assert_eq!(names(path.parent().unwrap()), ["summaries.db"]);
    // nor one with a log, which a common reader makes again
    let logged = path.with_file_name("logged.db");
    drop(sqlite::open(&logged, &SCHEMA, Lasts::Crash, WAIT).unwrap());
    let connection = sqlite::open_foreign(&logged).unwrap();
    assert_eq!(number(&connection, "SELECT count(*) FROM a"), 0);
    assert_eq!(names(path.parent().unwrap()), ["logged.db", "summaries.db"]);

    let missing = folder.path().join("none.db");
    assert!(sqlite::open_foreign(&missing).is_err() && !missing.exists());
    assert!(matches!(sqlite::open_foreign(Path::new("relative.db")), Err(OpenError::Io(_))));
    let junk = folder.path().join("junk.db");
    fs::write(&junk, "no database, ".repeat(100)).unwrap();
    let error = sqlite::open_foreign(&junk).unwrap().query_row("SELECT count(*) FROM a", [], |_| Ok(())).unwrap_err();
    assert!(sqlite::is_damage(&error));
}

#[test]
fn an_own_database_is_private_and_waits_for_the_disk_if_it_must() {
    let folder = folder();
    for (lasts, synchronous, full) in [(Lasts::PowerCut, 2, 1), (Lasts::Crash, 1, 0)] {
        let path = folder.path().join(format!("{lasts:?}.db"));
        let connection = sqlite::open(&path, &SCHEMA, lasts, WAIT).unwrap();
        connection.execute("INSERT INTO a VALUES (1)", []).unwrap();
        let settings = ["synchronous", "fullfsync", "checkpoint_fullfsync"].map(|name| number(&connection, &format!("PRAGMA {name}")));
        assert_eq!(settings, [synchronous, full, full], "{lasts:?}");
        for end in ["", "-wal", "-shm"] {
            let mode = fs::metadata(folder.path().join(format!("{lasts:?}.db{end}"))).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{end}");
        }
        // the other connection sees what this one commits
        let reader = sqlite::open_to_read(&path, WAIT).unwrap();
        connection.execute("INSERT INTO a VALUES (2)", []).unwrap();
        assert_eq!(number(&reader, "SELECT count(*) FROM a"), 2);
    }
    // not through a link
    let link = folder.path().join("link.db");
    std::os::unix::fs::symlink(folder.path().join("Crash.db"), &link).unwrap();
    assert!(sqlite::open(&link, &SCHEMA, Lasts::Crash, WAIT).is_err() && sqlite::open_to_read(&link, WAIT).is_err());
}

#[test]
fn a_store_goes_forward_and_nothing_else_is_ever_written_over() {
    let folder = folder();
    let path = folder.path().join("a.db");
    let open = |schema: &Schema| sqlite::open(&path, schema, Lasts::PowerCut, WAIT);
    // cut short before its first tables: an empty file
    fs::write(&path, "").unwrap();
    open(&SCHEMA).unwrap().execute("INSERT INTO a VALUES (1)", []).unwrap();
    let connection = open(&NEXT).unwrap();
    assert_eq!(number(&connection, "SELECT m FROM a"), 2);
    // a step that fails changes nothing
    assert!(open(&Schema { id: 7, steps: &["", "", "CREATE TABLE b (n); SELECT nothing"] }).is_err());
    assert_eq!((number(&connection, "PRAGMA user_version"), number(&connection, "SELECT count(*) FROM sqlite_schema")), (2, 1));
    drop(connection);

    let refused = |schema: &Schema, is_right: fn(&OpenError) -> bool| {
        let before = fs::read(&path).unwrap();
        let error = open(schema).unwrap_err();
        assert!(is_right(&error), "{error:?}");
        assert_eq!(fs::read(&path).unwrap(), before);
    };
    refused(&SCHEMA, |error| matches!(error, OpenError::Newer));
    refused(&Schema { id: 8, ..NEXT }, |error| matches!(error, OpenError::Another));
    fs::write(&path, "no database, ".repeat(100)).unwrap();
    refused(&NEXT, |error| matches!(error, OpenError::Damaged));
    // another program's, without a mark
    fs::copy(summaries(folder.path()), &path).unwrap();
    refused(&NEXT, |error| matches!(error, OpenError::Another));
    for schema in [&SCHEMA, &Schema { id: 0, steps: &[] }] {
        let relative = Path::new("relative.db");
        assert!(sqlite::open(relative, schema, Lasts::Crash, WAIT).is_err() && sqlite::open_cache(relative, schema, WAIT).is_err() && sqlite::open_to_read(relative, WAIT).is_err());
        assert!(!relative.exists());
    }
}

/// What a program leaves that ends without closing its database: the last changes are only in the log.
#[test]
fn a_store_that_is_refused_keeps_every_byte_and_its_log() {
    let folder = folder();
    let live = folder.path().join("live.db");
    let writer = sqlite::open(&live, &NEXT, Lasts::Crash, WAIT).unwrap();
    writer.execute("INSERT INTO a VALUES (1, 2)", []).unwrap();
    let all = |of: &str| ["", "-wal", "-shm", "-journal"].map(|end| fs::read(folder.path().join(format!("{of}.db{end}"))).ok());
    let left = all("live");
    assert!(left[1].as_ref().is_some_and(|log| !log.is_empty()));
    // with the log, without its index, and closed as it should be
    for (n, files) in [vec![0, 1, 2], vec![0, 1], vec![0]].into_iter().enumerate() {
        let path = folder.path().join(format!("{n}.db"));
        let name = n.to_string();
        if files.len() == 1 {
            drop(sqlite::open(&path, &NEXT, Lasts::Crash, WAIT).unwrap());
        } else {
            for file in files {
                fs::write(folder.path().join(format!("{n}.db{}", ["", "-wal", "-shm"][file])), left[file].as_ref().unwrap()).unwrap();
            }
        }
        let before = all(&name);
        for schema in [SCHEMA, Schema { id: 8, ..NEXT }] {
            assert!(matches!(sqlite::open(&path, &schema, Lasts::PowerCut, WAIT), Err(OpenError::Newer | OpenError::Another)));
            assert!(all(&name) == before, "{n}: {:?}", all(&name).map(|file| file.map(|bytes| bytes.len())));
        }
        assert_eq!(number(&sqlite::open(&path, &NEXT, Lasts::Crash, WAIT).unwrap(), "SELECT count(*) FROM a"), i64::from(n < 2));
    }
    // while another one has it open too
    assert!(matches!(sqlite::open(&live, &SCHEMA, Lasts::Crash, WAIT), Err(OpenError::Newer)));
    assert_eq!(number(&sqlite::open(&live, &NEXT, Lasts::Crash, WAIT).unwrap(), "SELECT count(*) FROM a"), 1);
}

#[test]
fn a_cache_starts_again_when_it_is_no_use() {
    let folder = folder();
    let path = folder.path().join("a.db");
    let fill = |schema: &Schema| {
        let connection = sqlite::open_cache(&path, schema, WAIT).unwrap();
        let before = number(&connection, "SELECT count(*) FROM a");
        connection.execute("INSERT INTO a (n) VALUES (1)", []).unwrap();
        before
    };
    assert_eq!((fill(&SCHEMA), fill(&SCHEMA)), (0, 1));
    // newer, older and another one
    assert_eq!((fill(&NEXT), fill(&NEXT), fill(&SCHEMA), fill(&Schema { id: 8, ..SCHEMA })), (0, 1, 0, 0));
    fs::write(&path, "no database, ".repeat(100)).unwrap();
    assert_eq!(fill(&SCHEMA), 0);
}

#[test]
fn space_is_given_back() {
    let folder = folder();
    let path = folder.path().join("a.db");
    let connection = sqlite::open(&path, &SCHEMA, Lasts::Crash, WAIT).unwrap();
    connection.execute_batch("WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n LIMIT 50000) INSERT INTO a SELECT n FROM n; DELETE FROM a WHERE n > 1").unwrap();
    let before = number(&connection, "PRAGMA page_count");
    sqlite::compact(&connection).unwrap();
    assert!(number(&connection, "PRAGMA page_count") * 10 < before && number(&connection, "SELECT count(*) FROM a") == 1);
    assert!(connection.execute("ATTACH ':memory:' AS b", []).is_err());
}

/// Runs each statement in a transaction of its own, which must fail.
fn refused(connection: &mut Connection, statements: &[&str]) {
    for sql in statements {
        let error = connection.transaction().unwrap().execute_batch(sql).unwrap_err();
        assert!(error.to_string().contains("constraint failed"), "{sql}: {error}");
    }
}

fn healthy(connection: &Connection) {
    assert_eq!(connection.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0)).unwrap(), "ok");
    assert!(!connection.prepare("PRAGMA foreign_key_check").unwrap().exists([]).unwrap());
}

#[test]
fn the_memory_store_keeps_what_exists_nowhere_else() {
    let folder = folder();
    let mut store = sqlite::open(&folder.path().join("memory.db"), &memory::STORE, Lasts::PowerCut, WAIT).unwrap();
    store
        .execute_batch(
            "INSERT INTO owner (id, kind, path, file) VALUES (10, 'project', '/p', 'p'), (11, 'folder', '/p', 'p-all');
             INSERT INTO chat (id, harness, conversation, account, owner, first_seen) VALUES (1, 'claude', 'c', '', 10, 1), (2, 'claude', 'c', 'work', 2, 1);
             INSERT INTO forgotten (owner, text, at) VALUES (NULL, zeroblob(32), 1), (10, zeroblob(32), 1);
             INSERT INTO forgotten (note, at) VALUES ('mem_1', 1);
             INSERT INTO history (owner, kind, source, revision, at, text) VALUES (10, 'summary', 's:0:2', 1, 1, 'x'), (10, 'waiting', 's:2:2', 3, 1, NULL);",
        )
        .unwrap();
    refused(
        &mut store,
        &[
            // one everyone, one unknown, one of each folder, and no two in one file
            "INSERT INTO owner (kind, file) VALUES ('everyone', 'x')",
            "INSERT INTO owner (kind, file) VALUES ('unknown', 'x')",
            "INSERT INTO owner (kind, path, file) VALUES ('project', '/p', 'x')",
            "INSERT INTO owner (kind, path, file) VALUES ('project', '/q', 'P')",
            "INSERT INTO owner (kind, file) VALUES ('project', 'x')",
            "INSERT INTO owner (kind, path, file) VALUES ('everyone', '/q', 'x')",
            "INSERT INTO owner (kind, path, file) VALUES ('project', 'q', 'x')",
            "INSERT INTO owner (kind, path, file) VALUES ('project', '/q', '../x')",
            "INSERT INTO owner (kind, path, file) VALUES ('user', '/q', 'x')",
            // a chat has one owner, which exists
            "INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES ('claude', 'c', '', 10, 1)",
            "INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES ('claude', 'd', '', 99, 1)",
            "INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES ('other', 'd', '', 10, 1)",
            "DELETE FROM owner WHERE id = 10",
            // what is forgotten is forgotten once
            "INSERT INTO forgotten (owner, text, at) VALUES (NULL, zeroblob(32), 1)",
            "INSERT INTO forgotten (owner, text, at) VALUES (10, zeroblob(32), 1)",
            "INSERT INTO forgotten (note, at) VALUES ('mem_1', 1)",
            "INSERT INTO forgotten (text, at) VALUES (zeroblob(31), 1)",
            "INSERT INTO forgotten (at) VALUES (1)",
            "INSERT INTO history (owner, kind, source, at, text) VALUES (10, 'summary', 's:0:2', 1, 'x')",
            "INSERT INTO history (owner, kind, source, at, text) VALUES (10, 'waiting', 'n', 1, 'x')",
            "INSERT INTO history (owner, kind, source, at) VALUES (10, 'summary', 'n', 1)",
        ],
    );
    // the index has a chat's id: no later chat gets it
    store.execute_batch("DELETE FROM chat; INSERT INTO chat (harness, conversation, account, owner, first_seen) VALUES ('pi', 'd', '', 10, 1)").unwrap();
    assert_eq!(number(&store, "SELECT id FROM chat"), 3);
    // and an owner's
    let add = "INSERT INTO owner (kind, path, file) VALUES ('project', '/new', 'new')";
    store.execute(add, []).unwrap();
    let first = store.last_insert_rowid();
    store.execute("DELETE FROM owner WHERE id = ?1", [first]).unwrap();
    store.execute(add, []).unwrap();
    assert!(store.last_insert_rowid() > first);
    healthy(&store);
}

#[test]
fn the_index_finds_what_is_there_and_nothing_that_is_gone() {
    let folder = folder();
    let mut index = sqlite::open_cache(&folder.path().join("memory-index.db"), &memory::INDEX, WAIT).unwrap();
    index
        .execute_batch(
            "INSERT INTO source (id, path, file, size, modified) VALUES (1, '/a', 1, 1, 1), (2, '/b', 2, 1, 1), (3, '/n', 3, 1, 1);
             INSERT INTO chat (id, source, owner, account, harness, started, ended) VALUES (1, 1, 10, '', 'pi', 1, 1);
             INSERT INTO chat (id, source, parent, owner, account, harness, started, ended) VALUES (2, 2, 1, 10, '', 'pi', 1, 1);
             INSERT INTO piece (id, source, kind, owner, account, chat, turn, at, title, body) VALUES (1, 1, 'speech', 10, '', 1, 1, 1, 'Café', 'ranking pages'), (2, 1, 'tool', 10, '', 1, 2, 1, '', 'ranked'), (3, 2, 'speech', 10, '', 2, 1, 1, '', 'ranks');
             INSERT INTO piece (id, source, kind, owner, account, at, body) VALUES (4, 3, 'note', 1, '', 1, 'rank rank rank');
             INSERT INTO note (piece, id, revision) VALUES (4, 'mem_1', zeroblob(32));",
        )
        .unwrap();
    let found = |index: &Connection, words: &str| -> Vec<i64> {
        let mut statement = index.prepare("SELECT piece.id FROM words JOIN piece ON piece.id = words.rowid WHERE words MATCH ?1 AND owner IN (1, 10) ORDER BY bm25(words), piece.id").unwrap();
        statement.query_map([words], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    // by its stem, the best first, and without its accent
    assert_eq!(found(&index, "rank")[0], 4);
    assert_eq!((found(&index, "rank").len(), found(&index, "cafe")), (4, vec![1]));
    refused(
        &mut index,
        &[
            "INSERT INTO piece (source, kind, owner, account, at, body) VALUES (1, 'speech', 1, '', 1, '')",
            "INSERT INTO piece (source, kind, owner, account, chat, turn, at, body) VALUES (1, 'note', 1, '', 1, 1, 1, '')",
            "INSERT INTO piece (source, kind, owner, account, at, body) VALUES (9, 'note', 1, '', 1, '')",
            "INSERT INTO piece (source, kind, owner, account, at, body) VALUES (1, 'diary', 1, '', 1, '')",
            "INSERT INTO note (piece, id, revision) VALUES (9, 'mem_1', zeroblob(32))",
            "UPDATE chat SET parent = 1",
        ],
    );
    index.execute("UPDATE piece SET body = 'other' WHERE id = 4", []).unwrap();
    assert_eq!((found(&index, "rank").len(), found(&index, "other")), (3, vec![4]));
    // a file that is gone takes all of its own along, and a helper stays without its parent
    index.execute("DELETE FROM source WHERE id IN (1, 3)", []).unwrap();
    assert_eq!((found(&index, "rank"), found(&index, "cafe"), found(&index, "other")), (vec![3], vec![], vec![]));
    assert_eq!((number(&index, "SELECT count(*) FROM note"), number(&index, "SELECT count(*) FROM chat WHERE parent IS NULL")), (0, 1));
    // (it compares the words with the pieces)
    index.execute("INSERT INTO words (words, rank) VALUES ('integrity-check', 1)", []).unwrap();
    healthy(&index);
}

#[test]
fn a_plugins_data_is_its_own_and_goes_with_it() {
    let folder = folder();
    let mut store = sqlite::open(&folder.path().join("plugin-store.db"), &plugins::STORE, Lasts::PowerCut, WAIT).unwrap();
    store
        .execute_batch(
            "INSERT INTO plugin VALUES ('a'), ('b');
             INSERT INTO item VALUES ('a', 'k', '{\"n\":1}'), ('b', 'k', 'null');
             INSERT INTO snapshot VALUES (1, 'a', zeroblob(32), 1);
             INSERT INTO snapshot_item SELECT 1, key, value FROM item WHERE plugin = 'a';",
        )
        .unwrap();
    refused(
        &mut store,
        &[
            "INSERT INTO item VALUES ('c', 'k', '1')",
            "INSERT INTO item VALUES ('a', 'k', '1')",
            "INSERT INTO item VALUES ('a', '', '1')",
            "INSERT INTO item VALUES ('a', 'l', '{')",
            "INSERT INTO snapshot (plugin, package, at) VALUES ('a', zeroblob(32), 1)",
            "INSERT INTO snapshot (plugin, package, at) VALUES ('a', x'00', 1)",
            "INSERT INTO snapshot_item VALUES (2, 'k', '1')",
        ],
    );
    store.execute("DELETE FROM plugin WHERE id = 'a'", []).unwrap();
    let left = ["item", "snapshot", "snapshot_item"].map(|table| number(&store, &format!("SELECT count(*) FROM {table}")));
    assert_eq!(left, [1, 0, 0]);
    healthy(&store);
}

const LIMITS: QueryLimits = QueryLimits { sql_bytes: 4096, value_bytes: 8192, columns: 32, depth: 24, selects: 4, steps: 500_000, rows: 100, bytes: 32 * 1024 };

fn snapshot(limits: QueryLimits) -> Snapshot {
    let tables = "CREATE TABLE events (seq INTEGER, body TEXT); CREATE TABLE hidden (secret TEXT)";
    Snapshot::new(tables, &["events"], limits, |connection| {
        connection.execute("INSERT INTO hidden VALUES ('canary')", [])?;
        let mut add = connection.prepare("INSERT INTO events VALUES (?1, ?2)")?;
        (0..120).try_for_each(|n| add.execute((n, format!("Alpha {n} {}", "x".repeat(450)))).map(drop))
    })
    .unwrap()
}

#[test]
fn an_agents_query_reads_its_tables_and_nothing_else() {
    let mut snapshot = snapshot(LIMITS);
    let mut ask = |sql: &str| snapshot.query(sql, || false);
    let answer = ask("SELECT count(*) AS n, min(seq), NULL, 0.5, x'00ff' FROM events WHERE instr(lower(body), 'alpha 11') > 0").unwrap();
    assert_eq!((&*answer.columns[0], answer.is_cut), ("n", false));
    assert_eq!(answer.rows, [vec![Value::Integer(11), Value::Integer(11), Value::Null, Value::Real(0.5), Value::Blob(vec![0, 255])]]);
    for sql in [
        "SELECT count(*) FROM events;",
        "WITH few AS (SELECT seq FROM events LIMIT 3) SELECT a.seq FROM few a JOIN few b ON a.seq = b.seq -- why",
        "SELECT json_extract('{\"a\":1}', '$.a'), strftime('%Y', seq, 'unixepoch') FROM events GROUP BY seq / 10 ORDER BY 1",
    ] {
        assert!(ask(sql).is_ok(), "{sql}");
    }

    let not_allowed = [
        "SELECT * FROM hidden",
        "SELECT count(*) FROM hidden",
        "WITH events AS (SELECT * FROM main.hidden) SELECT * FROM events",
        "SELECT seq FROM events WHERE EXISTS (SELECT 1 FROM hidden)",
        "SELECT * FROM sqlite_schema",
        "SELECT * FROM sqlite_master",
        "SELECT * FROM sqlite_temp_schema",
        "SELECT * FROM pragma_table_info('events')",
        "SELECT * FROM json_each('[1]')",
        "SELECT * FROM dbstat",
        "PRAGMA table_info(events)",
        "PRAGMA query_only = 0",
        "EXPLAIN SELECT 1",
        "EXPLAIN QUERY PLAN SELECT * FROM events",
        "ATTACH ':memory:' AS x",
        "DETACH main",
        "WITH RECURSIVE n (n) AS (VALUES (1) UNION ALL SELECT n + 1 FROM n) SELECT * FROM n",
        "DELETE FROM events",
        "INSERT INTO events VALUES (1, '')",
        "UPDATE events SET body = ''",
        "DROP TABLE events",
        "CREATE TABLE t (n)",
        "CREATE TEMP TABLE t (n)",
        "CREATE TEMP VIEW events AS SELECT 1",
        "CREATE VIRTUAL TABLE t USING fts5 (a)",
        "BEGIN",
        "SAVEPOINT s",
        "ANALYZE",
        "REINDEX",
        "SELECT 1; SELECT 2",
        "SELECT 1; DROP TABLE events",
        // slow within a single step
        "SELECT body LIKE '%a%' FROM events",
        "SELECT body GLOB '*a*' FROM events",
        "SELECT like('%a%', 'a')",
        // large out of nothing, or about the machine
        "SELECT zeroblob(1000000)",
        "SELECT randomblob(100)",
        "SELECT printf('%s', 'a')",
        "SELECT format('%s', 'a')",
        "SELECT replace('a', 'a', 'b')",
        "SELECT hex('a')",
        "SELECT char(65)",
        "SELECT sqlite_version()",
        "SELECT fts3_tokenizer('simple')",
    ];
    for sql in not_allowed {
        let error = ask(sql).unwrap_err();
        assert!(matches!(error, QueryError::NotAllowed(_)), "{sql}: {error:?}");
    }
    for sql in ["SELECT load_extension('x')", "SELECT writefile('/tmp/x', 'y')", "SELECT * FROM events WHERE seq = ?1", "SELECT nothing FROM events", "", "VACUUM"] {
        assert!(ask(sql).is_err(), "{sql}");
    }
    assert_eq!(ask("SELECT count(*) FROM events").unwrap().rows, [vec![Value::Integer(120)]]);
}

#[test]
fn an_agents_query_has_an_end() {
    let mut snapshot = snapshot(LIMITS);
    let bomb = "SELECT count(*) FROM events a, events b, events c";
    assert_eq!(snapshot.query(bomb, || false), Err(QueryError::TooMuch));
    let looks = Arc::new(AtomicUsize::new(0));
    let looked = looks.clone();
    assert_eq!(snapshot.query(bomb, move || looks.fetch_add(1, Relaxed) == 2), Err(QueryError::Stopped));
    assert_eq!(looked.load(Relaxed), 3);

    let mut ask = |sql: &str| snapshot.query(sql, || false);
    let rows = ask("SELECT seq FROM events").unwrap();
    assert_eq!((rows.rows.len(), rows.is_cut), (100, true));
    let bytes = ask("SELECT body FROM events").unwrap();
    assert!(bytes.is_cut && (60..73).contains(&bytes.rows.len()));
    assert!(!ask("SELECT seq FROM events LIMIT 100").unwrap().is_cut);

    let wide = format!("SELECT {}1", "1,".repeat(32));
    let deep = format!("SELECT {}1", "(1+".repeat(24) + "1" + &")".repeat(24) + "+");
    let many = format!("SELECT 1{}", " UNION SELECT 1".repeat(4));
    let long = format!("SELECT '{}'", "x".repeat(4096));
    for sql in ["SELECT group_concat(body, ',') FROM events", &wide, &deep, &many, &long] {
        assert!(matches!(ask(sql), Err(QueryError::Sql(_))), "{}", &sql[..40]);
    }
    // a row that no query could read isn't taken in, and one that is just as long as it may be is read
    let of = |n: usize| {
        let row = ["é".repeat(n / 2) + &"x".repeat(n % 2), "x".repeat(n)];
        Snapshot::new("CREATE TABLE a (b TEXT, c TEXT, d INTEGER)", &["a"], LIMITS, |a| a.execute("INSERT INTO a VALUES (?1, ?2, 1)", row).map(drop))
    };
    assert!(of(8193).is_err());
    let mut snapshot = of(8192).unwrap();
    let answer = snapshot.query("SELECT b, length(c), instr(c, 'y'), substr(b, 1, 1) FROM a", || false).unwrap();
    assert_eq!(answer.rows, [vec![Value::Text("é".repeat(4096)), Value::Integer(8192), Value::Integer(0), Value::Text("é".into())]]);
}
