//! The core's store: rows of text, each with a table and a key, and nothing here knows what they say.
//!
//! **What lasts, and for how long.** Every commit goes to the end of SQLite's log, the file with `-wal` at its end. One that has
//! to survive the end of the program is there then, and nothing waits. One that has to survive a power cut waits until the drive
//! has the log: all of it, and so every commit before it, those of an earlier program too. Each commit writes the store's
//! revision, so there is something to wait for also if nothing else was changed.
//!
//! **When the log goes into the file.** That costs three flushes more. So it is done just before a commit that waits anyway, once
//! the log is long. A commit that needn't wait only does it if there was no such commit for a very long time.
//!
//! **What isn't there any more.** A store can be an older one than the program that had it last knew. This sees it:
//! - after a restart of the machine: each commit names the start of the machine in which it was made;
//! - if the file is a copy: each commit also names the file that it is in, by its number and the time when it was made.
//!
//! It doesn't see an older text that was written over the file in place while no log was there, nor the store's own file moved
//! away and back while another one was used, nor a machine that was put back as a whole while it ran, nor a snapshot of the whole
//! disk that was put back. On a disk that doesn't know when a file was made it doesn't see a copy that got the number of the one
//! before it. For those somebody else has to know the last revision: the session holder does.
//!
//! **A file and a log that don't belong together are refused.** That is what is left if somebody puts a copy of the file back
//! beside the log of a program that was killed, or another store's log. SQLite would read it as one, with some rows of each.
//!
//! **A drive that couldn't take something says so once** (Linux), and lost it, and the next time it says that all is well. So
//! after that it is given the whole log once more before anybody waits for it, and before it goes into the file: a power cut on
//! the way would leave a broken file, and a log with a hole. Whoever opens a store with a log beside it doesn't know what the
//! drive told the program before it, and does the same.
//!
//! SQLite has no checksums in the file. Damage that leaves a text a text isn't seen here.

use super::{OpenError, Schema, begin, beside, connect, is_full, open_foreign, remove, without_links};
use crate::write::{Lasts, rename};
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, config::DbConfig, ffi, params};
use rustix::fs::{Mode, OFlags};
use std::{
    fs::File,
    io,
    ops::Deref,
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

/// `core.db`. **There is never a second step:** a core that came before this one opens the same store, and it knows only the
/// steps of its own time. What is in a row can grow.
const SCHEMA: Schema = Schema { id: 0x4468_636f, steps: &[STEP] };
/// What the names of tables begin with whose rows nobody gets at the start, for there can be millions of them. Whoever wants one asks for it:
/// [`Rows::row`].
pub const FAR: &str = "far/";
/// The newest step that this program knows. A core that knows another one can't be gone back to.
pub const STEPS: usize = SCHEMA.steps.len();

const STEP: &str = r#"
CREATE TABLE rows (
  "table" TEXT NOT NULL,
  key     TEXT NOT NULL,
  row     TEXT NOT NULL,
  PRIMARY KEY ("table", key)
) STRICT, WITHOUT ROWID;

-- What the last commit says of the store itself. Each one writes it.
CREATE TABLE store (
  one      INTEGER PRIMARY KEY CHECK (one = 1),
  id       TEXT NOT NULL, -- which store this is: a random text, made with it. Its log has it too
  revision INTEGER NOT NULL CHECK (revision >= since),
  since    INTEGER NOT NULL CHECK (since >= 0), -- the revision that was in the file when its log was begun
  start    TEXT NOT NULL, -- the start of the machine in which this was committed
  file     TEXT NOT NULL -- the file in which this was committed: a copy is another one
) STRICT;
"#;

/// For another program that has it open just now, like one that makes backups.
const WAIT: Duration = Duration::from_secs(2);
/// How long the log is, in bytes, when it goes into the file before a commit that waits for the drive.
const LOG_MOST: u64 = 4 << 20;
/// And when before any other one.
const LOG_MOST_EVER: u64 = 32 << 20;

/// Expected `(dev, ino)` identity of an already-existing store file.
pub type FileId = (u64, u64);

/// A row, or that there is none any more: its table, its key and its text.
pub type Change<'a> = (&'a str, &'a str, Option<&'a str>);

/// Bounded immutable serialized SQLite image returned by [`Rows::seal_into`].
/// Keeps SQLite's owned serialization buffer directly when available so sealing never allocates
/// a third full database copy alongside the in-memory connection.
pub struct SealedImage(ImageBytes);

enum ImageBytes {
    Owned(rusqlite::serialize::OwnedData),
    Copied(Vec<u8>),
}

impl std::fmt::Debug for SealedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedImage").field("len", &self.len()).finish()
    }
}

impl AsRef<[u8]> for SealedImage {
    fn as_ref(&self) -> &[u8] {
        match &self.0 {
            ImageBytes::Owned(data) => data.as_ref(),
            ImageBytes::Copied(bytes) => bytes.as_slice(),
        }
    }
}

impl Deref for SealedImage {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        self.as_ref()
    }
}

#[cfg(test)]
impl SealedImage {
    pub(crate) fn is_sqlite_owned(&self) -> bool {
        matches!(self.0, ImageBytes::Owned(_))
    }
}

#[derive(Debug)]
pub struct Rows {
    connection: Connection,
    /// `None` for a bounded pathless in-memory draft (no WAL or filesystem access).
    log: Option<PathBuf>,
    revision: i64,
    since: i64,
    start: String,
    file: String,
    may_lack: bool,
    /// The drive may lack some of the log, and say that it has it. Until it was given it again, nobody moves it into the file, a
    /// close neither.
    is_doubted: bool,
}

impl Rows {
    /// Opens the store, and makes it if there is none, and gives all its rows but those that are [`FAR`]: each its table, its key and its
    /// text, by table and key. `start`: this start of the machine, by a name that no other one has.
    ///
    /// A store that is there is opened on a full disk, too. One that can't be read as a whole is refused, and keeps every byte,
    /// its log too. It never counts as none. So all that it gives is read before the first byte is written. (That one of the others can't be
    /// read, whoever asks for it hears.)
    ///
    /// **Whoever calls this has the folder to itself.** Two that open an empty one at once would make their stores in the same
    /// place, and one of them could give its name to what the other has only begun. The core has the lock on its folder before
    /// it opens anything there, so nothing here looks out for that.
    pub fn open(path: &Path, start: &str) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        Self::open_within(path, start, WAIT)
    }

    /// Opens an already-existing store without creating one if missing. When `expected` is provided,
    /// verifies the file's `(dev, ino)` before opening and confirms via `SQLITE_FCNTL_HAS_MOVED`
    /// that SQLite's open handle still matches that identity before entering the writable [`begin`] phase.
    pub fn open_existing(path: &Path, start: &str, expected: Option<FileId>) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        Self::open_mode(path, start, WAIT, false, expected)
    }

    fn open_within(path: &Path, start: &str, wait: Duration) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        Self::open_mode(path, start, wait, true, None)
    }

    fn open_mode(path: &Path, start: &str, wait: Duration, create_if_missing: bool, expected: Option<FileId>) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        let path = &without_links(path)?;
        let log = beside(path, "-wal");
        let has_log = length(&log)?.is_some_and(|length| length > 0);
        match length(path)? {
            None if !has_log && create_if_missing => make(path, start)?,
            None if !create_if_missing => return Err(io::Error::new(io::ErrorKind::NotFound, format!("store does not exist: {}", path.display())).into()),
            // (it gets its name once it is whole. And SQLite would take it for a new one, and delete the log)
            None | Some(0) => return Err(OpenError::Damaged),
            // (SQLite would open one that can't be written to only to read it, and then say that the disk is broken)
            Some(_) => {
                let fd = rustix::fs::open(path, OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).map_err(io::Error::from)?;
                let file = File::from(fd);
                let meta = file.metadata()?;
                if !meta.is_file() {
                    return Err(io::Error::other("store is not a regular file").into());
                }
                if let Some(want) = expected
                    && (meta.dev(), meta.ino()) != want
                {
                    return Err(io::Error::other("store file identity changed before open").into());
                }
                let mut kind = [0; 2];
                file.read_at(&mut kind, 18)?;
                // SQLite's format says here whether it has a log. One that says no is a copy that SQLite made (`VACUUM INTO`): it
                // says the same of itself, but its rows are on other pages, and SQLite would read some of each
                if has_log && kind == [1, 1] {
                    return Err(OpenError::NotItsLog);
                }
            }
        }
        // (before it is open, and only then: whoever closes the file gives up all locks that this program has on it)
        let in_file = if has_log { without_log(path) } else { None };
        let connection = connect(path, &SCHEMA, wait, true)?;
        // (one without a table isn't a new one either)
        let said = connection
            .query_row("SELECT id, revision, since, start, file FROM store", [], |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?)));
        let (id, revision, since, last_start, last_file) = said.map_err(unreadable)?;
        if in_file.is_some_and(|(its, in_file)| its != id || !(since..=revision).contains(&in_file)) {
            return Err(OpenError::NotItsLog);
        }
        let all = Self::load(&connection).map_err(unreadable)?;
        let file = name_of(path)?;
        if let Some(want) = expected {
            // Confirm SQLite opened the exact expected file BEFORE entering the writable `begin` phase.
            check_not_moved(&connection)?;
            let now = path.symlink_metadata()?;
            if now.is_symlink() || !now.is_file() || (now.dev(), now.ino()) != want {
                return Err(io::Error::other("store file identity changed before writable phase").into());
            }
            check_not_moved(&connection)?;
        }
        let may_lack = last_start != start || last_file != file;
        connection.pragma_update_and_check(None, "wal_autocheckpoint", 0, |_| Ok(()))?;
        let connection = begin(connection, path, &SCHEMA, Lasts::PowerCut)?;
        let mut rows = Self { connection, log: Some(log), revision, since, start: start.into(), file, may_lack, is_doubted: true };
        rows.doubt(has_log)?;
        Ok((rows, all))
    }

    /// Opens a bounded pathless in-memory store with the exact [`SCHEMA`] and row SQL, without
    /// touching the filesystem or WAL files.
    pub fn in_memory(start: &str, max_bytes: usize) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        let mut connection = Connection::open_in_memory_with_flags(super::flags(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE))?;
        super::guard(&connection)?;
        configure_memory_bounds(&connection, max_bytes)?;
        super::bring_up_to_date(&mut connection, &SCHEMA)?;
        connection.execute("INSERT INTO store VALUES (1, lower(hex(randomblob(16))), 0, 0, ?1, '')", [start])?;
        let rows = Self { connection, log: None, revision: 0, since: 0, start: start.into(), file: String::new(), may_lack: false, is_doubted: false };
        Ok((rows, Vec::new()))
    }

    /// Consumes this pathless in-memory store, binds `store.file` to an open file descriptor's
    /// metadata using [`name_of_meta`] (preserving copied-store detection), verifies page footprint
    /// fits within `max_bytes` before serializing, and returns a bounded immutable [`SealedImage`]
    /// without allocating a third simultaneous copy.
    pub fn seal_into(mut self, about: &std::fs::Metadata, max_bytes: usize) -> Result<(SealedImage, String), OpenError> {
        if self.log.is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "only pathless in-memory stores can be sealed").into());
        }
        let file = name_of_meta(about);
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let written = transaction.prepare_cached("UPDATE store SET since = revision, file = ?1")?.execute([&file])?;
        assert_eq!(written, 1, "a store has one row about itself");
        transaction.commit()?;
        self.since = self.revision;
        self.file = file.clone();

        let page_count: i64 = self.connection.pragma_query_value(None, "page_count", |row| row.get(0))?;
        let page_size: i64 = self.connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
        let est_bytes = usize::try_from(page_count).ok().and_then(|c| usize::try_from(page_size).ok().and_then(|s| c.checked_mul(s))).unwrap_or(usize::MAX);
        if est_bytes == 0 {
            return Err(OpenError::Damaged);
        }
        if est_bytes > max_bytes {
            return Err(io::Error::other(format!("store ({est_bytes} bytes) exceeds serialization budget ({max_bytes} bytes)")).into());
        }

        let image = match self.connection.serialize(c"main")? {
            rusqlite::serialize::Data::Owned(owned) => {
                if owned.is_empty() {
                    return Err(OpenError::Damaged);
                }
                if owned.len() > max_bytes {
                    return Err(io::Error::other(format!("serialized store ({} bytes) exceeds budget ({max_bytes} bytes)", owned.len())).into());
                }
                SealedImage(ImageBytes::Owned(owned))
            }
            rusqlite::serialize::Data::Shared(shared) => {
                let bytes: &[u8] = shared.as_ref();
                if bytes.is_empty() {
                    return Err(OpenError::Damaged);
                }
                if bytes.len() > max_bytes {
                    return Err(io::Error::other(format!("serialized store ({} bytes) exceeds budget ({max_bytes} bytes)", bytes.len())).into());
                }
                SealedImage(ImageBytes::Copied(bytes.to_vec()))
            }
        };
        drop(self);
        Ok((image, file))
    }

    /// Loads a disposable writable in-memory copy from a serialized SQLite image, keeping `image`
    /// immutable while enforcing the exact [`SCHEMA`], `store` metadata, and copied-store check.
    pub fn from_bytes(image: &[u8], start: &str, expected_file: &str, max_bytes: usize) -> Result<(Self, Vec<[String; 3]>), OpenError> {
        if image.is_empty() {
            return Err(OpenError::Damaged);
        }
        if image.len() > max_bytes {
            return Err(io::Error::other(format!("serialized store ({} bytes) exceeds verification budget ({max_bytes} bytes)", image.len())).into());
        }
        let mut connection = Connection::open_in_memory_with_flags(super::flags(rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE))?;
        connection.deserialize_read_exact(c"main", image, image.len(), false)?;
        super::guard(&connection)?;
        configure_memory_bounds(&connection, max_bytes)?;
        if super::check(&connection, &SCHEMA)? != SCHEMA.steps.len() {
            return Err(OpenError::Another);
        }
        let said = connection
            .query_row("SELECT id, revision, since, start, file FROM store", [], |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?)));
        let (_id, revision, since, last_start, last_file) = said.map_err(unreadable)?;
        let all = Self::load(&connection).map_err(unreadable)?;
        let may_lack = last_start != start || last_file != expected_file;
        let rows = Self { connection, log: None, revision, since, start: start.into(), file: expected_file.into(), may_lack, is_doubted: false };
        Ok((rows, all))
    }

    /// Whether commits can be missing at its end that somebody has seen.
    pub fn may_lack(&self) -> bool {
        self.may_lack
    }

    /// Of the last commit. It goes up with every one, and never down.
    pub fn revision(&self) -> u64 {
        self.revision as u64 // (its table holds nothing below 0)
    }

    fn load(connection: &Connection) -> rusqlite::Result<Vec<[String; 3]>> {
        // (`0` is the letter behind `/`. In two parts, so that it goes past those between and looks at none)
        let mut rows = connection.prepare(r#"SELECT "table", key, row FROM rows WHERE "table" < 'far/' UNION ALL SELECT "table", key, row FROM rows WHERE "table" >= 'far0'"#)?;
        rows.query_map([], |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]))?.collect()
    }

    /// The text of one row, as the last commit has it.
    pub fn row(&self, table: &str, key: &str) -> rusqlite::Result<Option<String>> {
        self.connection.prepare_cached(r#"SELECT row FROM rows WHERE "table" = ?1 AND key = ?2"#)?.query_row([table, key], |row| row.get(0)).optional()
    }

    /// Does all of these, or none, and says the new revision. After an error the store is as it was, also for the next program.
    pub fn commit<'a>(&mut self, changes: impl IntoIterator<Item = Change<'a>>, lasts: Lasts) -> rusqlite::Result<u64> {
        if self.log.is_none() {
            return self.write(changes, "off");
        }
        self.make_room(lasts)?;
        let done = self.write(changes, if lasts == Lasts::PowerCut { "full" } else { "normal" });
        if done.is_err() {
            self.doubt(true)?;
            // If only the drive failed, all of it is in the log, and the next program would take it for done. So another commit
            // is written over it, for which nobody waits. (On a disk that takes nothing at all it can't be, and needn't: then the
            // end of the first one is missing.)
            let _ = self.write([], "off");
            // (whoever moves the log into the file has to wait for the drive)
            self.connection.pragma_update(None, "synchronous", "normal")?;
        }
        done
    }

    fn make_room(&mut self, lasts: Lasts) -> rusqlite::Result<()> {
        let length = self.log_length();
        let (waits, has_to) = (lasts == Lasts::PowerCut, length > LOG_MOST_EVER);
        if self.is_doubted && (waits || has_to) {
            self.write_log_again().map_err(as_sqlites)?;
            // (whatever waits for the drive next hears if that failed)
            self.doubt(false)?;
        }
        if has_to || waits && length > LOG_MOST {
            match self.empty_log() {
                // (the log has room for more, and the next one tries again)
                Err(error) if is_full(&error) && !has_to => {}
                Err(error) => {
                    self.doubt(true)?;
                    return Err(error);
                }
                Ok(()) => {}
            }
        }
        if self.log_length() == 0 {
            self.since = self.revision;
        }
        Ok(())
    }

    fn doubt(&mut self, is_doubted: bool) -> rusqlite::Result<()> {
        self.is_doubted = is_doubted;
        self.connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, is_doubted).map(drop)
    }

    /// Each byte over itself: whoever is killed meanwhile has changed nothing, and the drive has to take all of it with the next sync.
    fn write_log_again(&self) -> io::Result<()> {
        let Some(log_path) = &self.log else { return Ok(()) };
        let log = File::options().read(true).write(true).open(log_path)?;
        let (mut bytes, mut at) = (vec![0; 1 << 20], 0);
        loop {
            let length = log.read_at(&mut bytes, at)?;
            if length == 0 {
                return Ok(());
            }
            #[cfg(test)]
            super::drive::gets(log_path, at, &bytes[..length])?;
            log.write_all_at(&bytes[..length], at)?;
            at += length as u64;
        }
    }

    fn log_length(&self) -> u64 {
        self.log.as_deref().and_then(|log| length(log).ok().flatten()).unwrap_or(0)
    }

    /// Has the drive take the log, writes it into the file, has the drive take that, and begins a new one.
    fn empty_log(&self) -> rusqlite::Result<()> {
        self.connection.pragma_update(None, "synchronous", "normal")?;
        let is_busy: bool = self.connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        assert!(!is_busy, "nobody else has it open");
        Ok(())
    }

    fn write<'a>(&mut self, changes: impl IntoIterator<Item = Change<'a>>, synchronous: &str) -> rusqlite::Result<u64> {
        if self.log.is_some() {
            self.connection.pragma_update(None, "synchronous", synchronous)?;
        }
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (table, key, row) in changes {
            match row {
                Some(row) => transaction.prepare_cached(r#"INSERT INTO rows VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET row = excluded.row"#)?.execute([table, key, row])?,
                None => transaction.prepare_cached(r#"DELETE FROM rows WHERE "table" = ?1 AND key = ?2"#)?.execute([table, key])?,
            };
        }
        let next = self.revision + 1;
        let since = if self.log.is_some() { self.since } else { next };
        let written = transaction.prepare_cached("UPDATE store SET revision = ?1, since = ?2, start = ?3, file = ?4")?.execute(params![next, since, self.start, self.file])?;
        assert_eq!(written, 1, "a store has one row about itself");
        transaction.commit()?;
        self.revision = next;
        self.since = since;
        Ok(self.revision())
    }
}

/// Makes a new store beside its place, and gives it its name once it is whole. So what has that name and isn't a store was one.
fn make(path: &Path, start: &str) -> Result<(), OpenError> {
    let new = beside(path, ".new");
    remove(&new)?;
    File::options().write(true).create_new(true).mode(0o600).open(&new)?;
    let connection = begin(connect(&new, &SCHEMA, WAIT, true)?, &new, &SCHEMA, Lasts::PowerCut)?;
    connection.execute("INSERT INTO store VALUES (1, lower(hex(randomblob(16))), 0, 0, ?1, ?2)", [start, &name_of(&new)?])?;
    // (an error of this one isn't told by a close)
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    connection.close().map_err(|(_, error)| error)?;
    // (in one step on every disk, also on one that can only rename over something: nobody else puts anything here)
    if length(path)?.is_some() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    #[cfg(test)]
    super::drive::names()?;
    // (whoever opens it now has the disk keep the name)
    Ok(rename(&new, path)?)
}

/// Which store it is and its revision, as the file itself says, whatever its log does. `None` if it can't be read like that: a power
/// cut can have broken off what was written into it, and then the log has it whole.
fn without_log(path: &Path) -> Option<(String, i64)> {
    let connection = open_foreign(path).ok()?;
    connection.query_row("SELECT id, revision FROM store", [], |row| Ok((row.get(0)?, row.get(1)?))).ok()
}

fn as_sqlites(error: io::Error) -> rusqlite::Error {
    let code = if error.kind() == io::ErrorKind::StorageFull { ffi::SQLITE_FULL } else { ffi::SQLITE_IOERR_WRITE };
    rusqlite::Error::SqliteFailure(ffi::Error::new(code), Some(error.to_string()))
}

/// SQLite finds nothing wrong with a text that is none, or with a table that isn't there. But nobody wrote it like that.
fn unreadable(error: rusqlite::Error) -> OpenError {
    match error.sqlite_error_code() {
        None | Some(ErrorCode::Unknown) => OpenError::Damaged,
        Some(_) => error.into(),
    }
}

fn configure_memory_bounds(connection: &Connection, max_bytes: usize) -> Result<(), OpenError> {
    connection.pragma_update(None, "temp_store", "MEMORY")?;
    let page_size: i64 = connection.pragma_query_value(None, "page_size", |row| row.get(0))?;
    let page_size = usize::try_from(page_size).ok().filter(|&n| n > 0).unwrap_or(4096);
    if max_bytes < page_size {
        return Err(io::Error::other("in-memory store budget is smaller than one SQLite page").into());
    }
    let max_pages = (max_bytes / page_size).min(i32::MAX as usize) as i64;
    connection.pragma_update(None, "max_page_count", max_pages)?;
    Ok(())
}

/// Fails closed if SQLite's open handle for `main` no longer refers to the file at its path,
/// or if `SQLITE_FCNTL_HAS_MOVED` is unavailable on the active VFS.
fn check_not_moved(connection: &Connection) -> Result<(), OpenError> {
    let mut moved: std::os::raw::c_int = 1;
    // SAFETY: `connection.handle()` is a live `sqlite3*`, `c"main"` is NUL-terminated, and
    // `SQLITE_FCNTL_HAS_MOVED` writes a single `c_int` to the provided non-null pointer.
    let rc = unsafe { ffi::sqlite3_file_control(connection.handle(), c"main".as_ptr(), ffi::SQLITE_FCNTL_HAS_MOVED, std::ptr::from_mut(&mut moved).cast()) };
    if rc != ffi::SQLITE_OK {
        return Err(io::Error::other(format!("SQLITE_FCNTL_HAS_MOVED unavailable (rc={rc})")).into());
    }
    if moved != 0 {
        return Err(io::Error::other("store file moved or was replaced during open").into());
    }
    Ok(())
}

/// Which file is at this path: another one has another number, or was made at another time.
fn name_of(path: &Path) -> io::Result<String> {
    Ok(name_of_meta(&path.symlink_metadata()?))
}

/// Which file this metadata describes: another one has another number, or was made at another time.
fn name_of_meta(about: &std::fs::Metadata) -> String {
    // (not every disk knows when)
    let made = about.created().ok().and_then(|made| made.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    format!("{} {}", about.ino(), made.as_nanos())
}

/// `None`: there is nothing. A link is an error: somebody made it, and where it leads may only be missing just now.
fn length(path: &Path) -> io::Result<Option<u64>> {
    match path.symlink_metadata() {
        Ok(about) if about.is_symlink() => Err(io::Error::other("there is a link in its place, which Deckhand never follows")),
        Ok(about) => Ok(Some(about.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
