//! SQLite: Deckhand's own databases, and those of other programs, which it only reads.
//!
//! Every connection is made here, so every one has the same guards: foreign keys are on, nothing can be attached,
//! and a database's own views and triggers can't call a function that does something ([`guard`]). What SQLite
//! itself can do is set where it is built, in `.cargo/config.toml`; a test reads that back.
//!
//! The tables are in [`memory`] and [`plugins`]. SQL that an agent wrote runs only in a [`query::Snapshot`].

pub mod memory;
pub mod plugins;
pub mod query;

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
    io,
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
    Io(io::Error),
    Sql(rusqlite::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Damaged => f.write_str("the database is damaged"),
            Self::Another => f.write_str("this is another database"),
            Self::Newer => f.write_str("a newer version of Deckhand has written this database"),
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

/// Whether an error says that the file itself is broken. For a cache: [`remove`] it and build it again.
pub fn is_damage(error: &rusqlite::Error) -> bool {
    matches!(error.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

/// Opens a database of Deckhand's own, and makes it if there is none. `wait` is for another connection that writes.
///
/// An error never changes the file or its log: what is in a store that can't be read may be all there is. A
/// store that has to survive a power cut isn't opened on a disk that can't promise that.
pub fn open(path: &Path, schema: &Schema, lasts: Lasts, wait: Duration) -> Result<Connection, OpenError> {
    let path = without_links(path)?;
    match File::options().write(true).create_new(true).mode(0o600).open(&path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error.into()),
        _ => {}
    }
    check_untouched(&path, schema)?;
    let mut connection = Connection::open_with_flags(&path, flags(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    connection.busy_timeout(wait)?;
    connection.pragma_update_and_check(None, "journal_mode", "wal", |row| {
        let mode: String = row.get(0)?;
        if mode == "wal" { Ok(()) } else { Err(rusqlite::Error::InvalidQuery) }
    })?;
    let is_full = lasts == Lasts::PowerCut;
    connection.pragma_update(None, "synchronous", if is_full { "full" } else { "normal" })?;
    bring_up_to_date(&mut connection, schema)?;
    if is_full {
        // once for all of the above: a step that a power cut takes is taken again. After it each commit waits
        sync_folder(folder_of(&path), Sync::Kept)?;
    }
    connection.pragma_update(None, "fullfsync", is_full)?;
    connection.pragma_update(None, "checkpoint_fullfsync", is_full)?;
    Ok(connection)
}

/// Refuses a database that isn't this one, or a newer one, and leaves it as it is. A usual connection would write an
/// index for a log that another program left, and move that log into the file when it closes.
fn check_untouched(path: &Path, schema: &Schema) -> Result<(), OpenError> {
    let connection = Connection::open_with_flags(path, flags(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    let mut log = path.as_os_str().to_owned();
    log.push("-wal");
    // (one that this connection makes goes with it)
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, Path::new(&log).exists())?;
    connection.busy_timeout(Duration::ZERO)?;
    // whoever is alone with a log has its index in memory
    connection.pragma_update_and_check(None, "locking_mode", "exclusive", |_| Ok(()))?;
    match check(&connection, schema) {
        // another connection has it open, and is the one that tidies up
        Err(OpenError::Sql(error)) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => Ok(()),
        version => version.map(drop),
    }
}

/// Like [`open`], for what can be made again: a file that is damaged or of another version is replaced by an empty
/// one. No other connection may have it open.
pub fn open_cache(path: &Path, schema: &Schema, wait: Duration) -> Result<Connection, OpenError> {
    match open_to_read(path, wait).and_then(|connection| check(&connection, schema)) {
        Ok(version) if version != 0 && version != schema.steps.len() => remove(path)?,
        Err(OpenError::Damaged | OpenError::Another | OpenError::Newer) => remove(path)?,
        // (none yet, or an error that says nothing about the file)
        _ => {}
    }
    open(path, schema, Lasts::Crash, wait)
}

/// Removes a database with its log.
pub fn remove(path: &Path) -> io::Result<()> {
    for end in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        match std::fs::remove_file(name) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// A second connection to a database of Deckhand's own that only reads. It sees what the first one commits.
pub fn open_to_read(path: &Path, wait: Duration) -> Result<Connection, OpenError> {
    let connection = Connection::open_with_flags(without_links(path)?, flags(OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW))?;
    guard(&connection)?;
    connection.busy_timeout(wait)?;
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
