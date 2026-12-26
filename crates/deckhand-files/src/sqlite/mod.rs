//! SQLite: Deckhand's own databases, and those of other programs, which it only reads.
//!
//! Every connection is made here, so every one has the same guards: foreign keys are on, nothing can be attached,
//! and a database's own views and triggers can't call a function that does something ([`guard`]). What SQLite
//! itself can do is set where it is built, in `.cargo/config.toml`; a test reads that back.
//!
//! The tables are in [`memory`], [`plugins`] and [`rows`], which is the core's store. SQL that an agent wrote runs only in a
//! [`query::Snapshot`].

#[cfg(test)]
pub(crate) mod drive;
pub mod memory;
pub mod plugins;
pub mod query;
pub mod rows;

use crate::write::{Lasts, Sync, folder_of, sync_folder};
use rusqlite::{
    Connection, ErrorCode, OpenFlags,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
};
use std::{
    fmt,
    fs::File,
    io::{self, Read},
    os::unix::ffi::OsStrExt,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

/// The tables of a database, as the steps from an empty one to the newest. A step that was released never changes;
/// a change is one more.
#[derive(Clone, Copy, Debug)]
pub struct Schema {
    /// Marks the file as this database and no other one.
    pub id: i32,
    pub steps: &'static [&'static str],
}

#[derive(Debug)]
pub enum OpenError {
    /// The file isn't a database, or a broken one.
    Damaged,
    /// Another database than this one.
    Another,
    /// A newer Deckhand has written it.
    Newer,
    /// The file is an older or a newer one than the log beside it. Together they would be neither.
    NotItsLog,
    Io(io::Error),
    Sql(rusqlite::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Damaged => f.write_str("the database is damaged"),
            Self::Another => f.write_str("this is another database"),
            Self::Newer => f.write_str("a newer version of Deckhand has written this database"),
            Self::NotItsLog => f.write_str("the database and its log (the file with -wal at its end) don't belong together"),
            Self::Io(error) => error.fmt(f),
            Self::Sql(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for OpenError {
    fn from(error: rusqlite::Error) -> Self {
        if is_damage(&error) { Self::Damaged } else { Self::Sql(error) }
    }
}

/// What this SQLite is, and what it was built with, as it says itself.
pub fn build() -> rusqlite::Result<(&'static str, Vec<String>)> {
    let connection = Connection::open_in_memory()?;
    let mut statement = connection.prepare("PRAGMA compile_options")?;
    let options = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok((rusqlite::version(), options))
}

/// Whether an error says that the file itself is broken. For a cache: [`remove`] it and build it again.
pub fn is_damage(error: &rusqlite::Error) -> bool {
    // (one that ends too early is, too)
    let is_short = error.sqlite_error().is_some_and(|error| error.extended_code.get() == rusqlite::ffi::SQLITE_IOERR_SHORT_READ);
    is_short || matches!(error.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

/// Whether there is no room on the disk. Nothing is broken, and it goes on when there is.
pub fn is_full(error: &rusqlite::Error) -> bool {
    error.sqlite_error_code() == Some(ErrorCode::DiskFull)
}

/// Opens a database of Deckhand's own, and makes it if there is none. `wait` is for another connection that writes.
///
/// **What it refuses stays as it is:** after [`OpenError::Damaged`], [`Another`](OpenError::Another) or
/// [`Newer`](OpenError::Newer) the file, its `-wal` and its `-journal` have every byte that they had. (`-shm` is
/// SQLite's index of the log, and may be another one.) If a step of the schema fails, the rows are the same as before,
/// and the older Deckhand opens it again; its bytes may differ.
///
/// A store that has to survive a power cut isn't opened on a disk that can't promise that.
pub fn open(path: &Path, schema: &Schema, lasts: Lasts, wait: Duration) -> Result<Connection, OpenError> {
    let path = without_links(path)?;
    match File::options().write(true).create_new(true).mode(0o600).open(&path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
        _ => {}
    }
    look(&path, schema)?;
    begin(connect(&path, schema, wait, false)?, &path, schema, lasts)
}

/// Opens what is there, if it is this database. **It changes nothing, and nor does closing this again,** until [`begin`].
///
/// `alone`: from its first read on nobody else can open it, not even to read. Then the log's index is in memory instead of in a
/// file beside it, and a database that is there can be opened on a full disk.
fn connect(path: &Path, schema: &Schema, wait: Duration, alone: bool) -> Result<Connection, OpenError> {
    if has_journal_with_pages(path)? {
        return Err(OpenError::Another);
    }
    // The last one to close moves the log into the file. Whoever is alone has only the log that is there now, and if there is
    // none, the empty one that comes with the first read goes again. Anybody else may have written one meanwhile, and be gone
    let keeps_log = !alone || beside(path, "-wal").exists();
    let connection = Connection::open_with_flags(path, flags(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, keeps_log)?;
    set_wait(&connection, wait)?;
    if alone {
        connection.pragma_update_and_check(None, "locking_mode", "exclusive", |_| Ok(()))?;
    }
    check(&connection, schema)?;
    Ok(connection)
}

/// From here on it is written to.
fn begin(mut connection: Connection, path: &Path, schema: &Schema, lasts: Lasts) -> Result<Connection, OpenError> {
    connection.pragma_update_and_check(None, "journal_mode", "wal", |row| {
        let mode: String = row.get(0)?;
        if mode == "wal" { Ok(()) } else { Err(rusqlite::Error::InvalidQuery) }
    })?;
    let is_full = lasts == Lasts::PowerCut;
    connection.pragma_update(None, "synchronous", if is_full { "full" } else { "normal" })?;
    bring_up_to_date(&mut connection, schema)?;
    if is_full {
        // once for all of the above: a step that a power cut takes is taken again. After it each commit waits
        sync_folder(folder_of(path), Sync::Kept)?;
    }
    connection.pragma_update(None, "fullfsync", is_full)?;
    connection.pragma_update(None, "checkpoint_fullfsync", is_full)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok(connection)
}

/// The version of the tables that are there, or why it isn't this database. `None` if another connection has it open. (Alone,
/// since a usual connection would write an index for a log that another program left.)
fn look(path: &Path, schema: &Schema) -> Result<Option<usize>, OpenError> {
    match connect(path, schema, Duration::ZERO, true) {
        Err(OpenError::Sql(error)) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => Ok(None),
        connection => check(&connection?, schema).map(Some),
    }
}

/// Whether there is a journal that SQLite would write back into the file. Deckhand's own databases have a log
/// instead, and a journal only while the empty file becomes one: that has no pages of anybody's.
fn has_journal_with_pages(path: &Path) -> io::Result<bool> {
    const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    let mut head = Vec::new();
    match File::open(beside(path, "-journal")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        file => file?.take(20).read_to_end(&mut head)?,
    };
    // the first byte says whether it counts, and the last four how many pages the file had. (One that ends before that doesn't
    // say that there were none)
    Ok(head.first().is_some_and(|byte| *byte != 0) && !(head.starts_with(&MAGIC) && head.get(16..) == Some(&[0; 4])))
}

pub fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// SQLite takes up to 24 days, which stand for any longer time.
fn set_wait(connection: &Connection, wait: Duration) -> rusqlite::Result<()> {
    connection.busy_timeout(wait.min(Duration::from_millis(i32::MAX as u64)))
}

/// Like [`open`], for what can be made again: a file that is damaged or of another version is replaced by an empty
/// one. No other connection may have it open.
pub fn open_cache(path: &Path, schema: &Schema, wait: Duration) -> Result<Connection, OpenError> {
    match look(&without_links(path)?, schema) {
        Ok(Some(version)) if version != 0 && version != schema.steps.len() => remove(path)?,
        Err(OpenError::Damaged | OpenError::Another | OpenError::Newer) => remove(path)?,
        // (none yet, or an error that says nothing about the file)
        _ => {}
    }
    open(path, schema, Lasts::Crash, wait)
}

/// Removes a database with its log and its journal.
pub fn remove(path: &Path) -> io::Result<()> {
    for end in ["", "-wal", "-shm", "-journal"] {
        match std::fs::remove_file(beside(path, end)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Another program's, as it is in its file. Nothing is written to it. (One with a log beside it says so in two bytes, and has none here.)
pub(crate) fn of_bytes(mut file: Vec<u8>) -> Result<Connection, rusqlite::Error> {
    if let Some(versions) = file.get_mut(18..20) {
        versions.fill(1);
    }
    let mut connection = Connection::open_in_memory()?;
    connection.deserialize_read_exact(c"main", &*file, file.len(), true)?;
    guard(&connection)?;
    Ok(connection)
}

/// One that is gone when it is closed.
fn open_in_memory(schema: &Schema) -> Result<Connection, OpenError> {
    let mut connection = Connection::open_in_memory_with_flags(flags(OpenFlags::SQLITE_OPEN_READ_WRITE))?;
    guard(&connection)?;
    bring_up_to_date(&mut connection, schema)?;
    Ok(connection)
}

/// A second connection to a database of Deckhand's own that only reads. It sees what the first one commits.
pub fn open_to_read(path: &Path, wait: Duration) -> Result<Connection, OpenError> {
    let connection = Connection::open_with_flags(without_links(path)?, flags(OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    set_wait(&connection, wait)?;
    Ok(connection)
}

/// Opens the database of another program. Not a byte is written, beside it neither: not even a lock. So what that
/// program hasn't moved from its log into the file yet isn't seen, and a read while it writes may fail as
/// [damage](is_damage); try again later then.
pub fn open_foreign(path: &Path) -> Result<Connection, OpenError> {
    absolute(path)?;
    let mut connection = Connection::open_with_flags(immutable(path), flags(OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI))?;
    guard(&connection)?;
    connection.authorizer(Some(|context: AuthContext<'_>| match context.action {
        AuthAction::Select | AuthAction::Read { .. } | AuthAction::Function { .. } | AuthAction::Recursive => Authorization::Allow,
        _ => Authorization::Deny,
    }))?;
    Ok(connection)
}

/// Opens the caller's own copy of another program's database, with copies of its `-wal` and `-journal` beside it. What those say is
/// done in it.
pub fn open_copy(path: &Path) -> Result<Connection, OpenError> {
    let connection = Connection::open_with_flags(without_links(path)?, flags(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    Ok(connection)
}

/// Which folder a program happens to be in never says where a database is.
fn absolute(path: &Path) -> io::Result<&Path> {
    if path.is_absolute() { Ok(path) } else { Err(io::ErrorKind::InvalidInput.into()) }
}

/// The path with its real folder: SQLite refuses a link in any part of it, and `/tmp` is one on a Mac.
fn without_links(path: &Path) -> io::Result<PathBuf> {
    Ok(folder_of(absolute(path)?).canonicalize()?.join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?))
}

/// A path as a URI that tells SQLite that nobody writes to the file.
fn immutable(path: &Path) -> String {
    let mut uri = String::from("file:");
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => uri.push(*byte as char),
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri + "?immutable=1"
}

fn flags(of: OpenFlags) -> OpenFlags {
    of | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_EXRESCODE
}

/// What every connection gets.
fn guard(connection: &Connection) -> rusqlite::Result<()> {
    connection.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    for (config, is_on) in [
        (DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true),
        // no statement can write to the tables that SQLite keeps for itself
        (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
        (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
    ] {
        assert_eq!(connection.set_db_config(config, is_on)?, is_on);
    }
    Ok(())
}

/// The version of the tables, 0 for an empty file.
fn check(connection: &Connection, schema: &Schema) -> Result<usize, OpenError> {
    let id: i32 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let tables: i64 = connection.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match usize::try_from(version) {
        Ok(0) if (id, tables) == (0, 0) => Ok(0),
        Ok(version) if id == schema.id && version > 0 => {
            if version <= schema.steps.len() {
                Ok(version)
            } else {
                Err(OpenError::Newer)
            }
        }
        _ => Err(OpenError::Another),
    }
}

fn bring_up_to_date(connection: &mut Connection, schema: &Schema) -> Result<(), OpenError> {
    if check(connection, schema)? == schema.steps.len() {
        return Ok(());
    }
    let transaction = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // (another connection may have done it in the meantime)
    for step in &schema.steps[check(&transaction, schema)?..] {
        transaction.execute_batch(step)?;
    }
    transaction.pragma_update(None, "application_id", schema.id)?;
    transaction.pragma_update(None, "user_version", schema.steps.len() as i64)?;
    Ok(transaction.commit()?)
}

/// Gives the space of deleted rows back to the disk. It writes the whole database again.
pub fn compact(connection: &Connection) -> rusqlite::Result<()> {
    // (SQLite attaches the new file for a moment)
    connection.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 1)?;
    let result = connection.execute_batch("VACUUM");
    connection.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The other program was there at the first look, and is gone at the second: nobody else tidies up its log.
    #[test]
    fn a_store_is_kept_when_the_one_that_had_it_open_ends_meanwhile() {
        const OLD: Schema = Schema { id: 7, steps: &["CREATE TABLE a (n)"] };
        const NEW: Schema = Schema { id: 7, steps: &["CREATE TABLE a (n)", "INSERT INTO a VALUES (1)"] };
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().canonicalize().unwrap().join("a.db"); // (`look` takes no links, and a Mac has one there)
        let other = open(&path, &NEW, Lasts::Crash, Duration::ZERO).unwrap();
        // (it ends without a last word)
        other.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true).unwrap();
        let files = || ["", "-wal", "-journal"].map(|end| std::fs::read(beside(&path, end)).ok());
        let before = files();
        assert!(before[1].as_ref().is_some_and(|log| !log.is_empty()) && look(&path, &OLD).unwrap().is_none());
        drop(other);
        assert!(matches!(connect(&path, &OLD, Duration::ZERO, false), Err(OpenError::Newer)));
        assert!(files() == before);
    }
}
