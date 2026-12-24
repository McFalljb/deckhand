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
//! away and back while another one was used, nor a machine that was put back as a whole while it ran. For those somebody else
//! has to know the last revision: the session holder does.
//!
//! **A file and a log that don't belong together are refused.** That is what is left if somebody puts a copy of the file back
//! beside the log of a program that was killed. SQLite would read it as one, with some rows of each.

use super::{OpenError, Schema, beside, open_foreign, open_with, remove};
use crate::write::{Lasts, rename};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    fs::File,
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

/// `core.db`. **There is never a second step:** a core that came before this one opens the same store, and it knows only the
/// steps of its own time. What is in a row can grow.
const SCHEMA: Schema = Schema { id: 0x4468_636f, steps: &[STEP] };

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

/// A row, or that there is none any more: its table, its key and its text.
pub type Change<'a> = (&'a str, &'a str, Option<&'a str>);

#[derive(Debug)]
pub struct Rows {
    connection: Connection,
    log: PathBuf,
    revision: i64,
    since: i64,
    start: String,
    file: String,
    may_lack: bool,
    /// The drive failed to take the log. It may say next time that it has it, and not have all of it.
    is_doubted: bool,
}

impl Rows {
    /// Opens the store, and makes it if there is none. `start`: this start of the machine, by a name that no other one has.
    ///
    /// A store that is there is opened on a full disk, too. One that can't be read is refused, and keeps every byte. It never
    /// counts as none.
    pub fn open(path: &Path, start: &str) -> Result<Self, OpenError> {
        let log = beside(path, "-wal");
        let has_log = length(&log)?.is_some_and(|length| length > 0);
        match length(path)? {
            None if !has_log => make(path, start)?,
            // (it gets its name once it is whole. And SQLite would take it for a new one, and delete the log)
            None | Some(0) => return Err(OpenError::Damaged),
            // (SQLite would open one that can't be written to only to read it, and then say that the disk is broken)
            Some(_) => drop(File::options().read(true).write(true).open(path)?),
        }
        // (before it is open, and only then: whoever closes the file gives up all locks that this program has on it)
        let in_file = if has_log { revision_without_log(path) } else { None };
        let connection = open_with(path, &SCHEMA, Lasts::PowerCut, WAIT, true, || {})?;
        connection.pragma_update_and_check(None, "wal_autocheckpoint", 0, |_| Ok(()))?;
        let said = connection.query_row("SELECT revision, since, start, file FROM store", [], |row| Ok((row.get(0)?, row.get(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))).optional()?;
        let Some((revision, since, last_start, last_file)) = said else { return Err(OpenError::Damaged) };
        if in_file.is_some_and(|in_file| !(since..=revision).contains(&in_file)) {
            // (as it was found: what is in the log stays there)
            connection.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
            return Err(OpenError::NotItsLog);
        }
        let file = name_of(path)?;
        let may_lack = last_start != start || last_file != file;
        Ok(Self { connection, log, revision, since, start: start.into(), file, may_lack, is_doubted: false })
    }

    /// Whether commits can be missing at its end that somebody has seen.
    pub fn may_lack(&self) -> bool {
        self.may_lack
    }

    /// Of the last commit. It goes up with every one, and never down.
    pub fn revision(&self) -> u64 {
        self.revision as u64 // (its table holds nothing below 0)
    }

    /// Every row: its table, its key and its text, by table and key.
    pub fn load(&self) -> rusqlite::Result<Vec<[String; 3]>> {
        let mut rows = self.connection.prepare(r#"SELECT "table", key, row FROM rows"#)?;
        rows.query_map([], |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?]))?.collect()
    }

    /// The text of one row.
    pub fn row(&self, table: &str, key: &str) -> rusqlite::Result<Option<String>> {
        self.connection.query_row(r#"SELECT row FROM rows WHERE "table" = ?1 AND key = ?2"#, [table, key], |row| row.get(0)).optional()
    }

    /// Does all of these, or none, and says the new revision. After an error the store is as it was, also for the next program.
    pub fn commit<'a>(&mut self, changes: impl IntoIterator<Item = Change<'a>>, lasts: Lasts) -> rusqlite::Result<u64> {
        self.make_room(lasts)?;
        let done = self.write(changes, if lasts == Lasts::PowerCut { "full" } else { "normal" });
        if done.is_err() {
            self.is_doubted = true;
            // If only the drive failed, all of it is in the log, and the next program would take it for done. So another commit
            // is written over it, for which nobody waits. (On a disk that takes nothing at all it can't be, and needn't: then the
            // end of the first one is missing.)
            let _ = self.write([], "off");
            // (whoever closes it now moves the log into the file, and has to wait for the drive then)
            self.connection.pragma_update(None, "synchronous", "normal")?;
        }
        done
    }

    fn make_room(&mut self, lasts: Lasts) -> rusqlite::Result<()> {
        let length = self.log_length();
        let waits = lasts == Lasts::PowerCut;
        if (waits && self.is_doubted) || length > LOG_MOST_EVER {
            self.empty_log()?;
            self.is_doubted = false;
        } else if waits && length > LOG_MOST {
            let _ = self.empty_log(); // (it has room for more, and the next one tries again)
        }
        if self.log_length() == 0 {
            self.since = self.revision;
        }
        Ok(())
    }

    fn log_length(&self) -> u64 {
        length(&self.log).ok().flatten().unwrap_or(0)
    }

    /// Has the drive take the log, writes it into the file, has the drive take that, and begins a new one.
    fn empty_log(&self) -> rusqlite::Result<()> {
        self.connection.pragma_update(None, "synchronous", "normal")?;
        let is_busy: bool = self.connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        assert!(!is_busy, "nobody else has it open");
        Ok(())
    }

    fn write<'a>(&mut self, changes: impl IntoIterator<Item = Change<'a>>, synchronous: &str) -> rusqlite::Result<u64> {
        self.connection.pragma_update(None, "synchronous", synchronous)?;
        let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (table, key, row) in changes {
            match row {
                Some(row) => transaction.prepare_cached(r#"INSERT INTO rows VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET row = excluded.row"#)?.execute([table, key, row])?,
                None => transaction.prepare_cached(r#"DELETE FROM rows WHERE "table" = ?1 AND key = ?2"#)?.execute([table, key])?,
            };
        }
        let next = self.revision + 1;
        let written = transaction.prepare_cached("UPDATE store SET revision = ?1, since = ?2, start = ?3, file = ?4")?.execute(params![next, self.since, self.start, self.file])?;
        assert_eq!(written, 1, "a store has one row about itself");
        transaction.commit()?;
        self.revision = next;
        Ok(self.revision())
    }
}

/// Makes a new store beside its place, and gives it its name once it is whole. So what has that name and isn't a store was one.
fn make(path: &Path, start: &str) -> Result<(), OpenError> {
    let new = beside(path, ".new");
    remove(&new)?;
    let connection = open_with(&new, &SCHEMA, Lasts::PowerCut, WAIT, true, || {})?;
    connection.execute("INSERT INTO store VALUES (1, 0, 0, ?1, ?2)", [start, &name_of(&new)?])?;
    // (an error of this one isn't told by a close)
    connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    connection.close().map_err(|(_, error)| error)?;
    // (whoever opens it now has the disk keep the name)
    Ok(rename(&new, path)?)
}

/// The revision that is in the file itself, whatever its log says. `None` if it can't be read like that: a power cut can have
/// broken off what was written into it, and then the log has it whole.
fn revision_without_log(path: &Path) -> Option<i64> {
    let connection = open_foreign(&path.canonicalize().ok()?).ok()?;
    connection.query_row("SELECT revision FROM store", [], |row| row.get(0)).ok()
}

/// Which file is at this path: another one has another number, or was made at another time.
fn name_of(path: &Path) -> io::Result<String> {
    let about = path.metadata()?;
    // (not every disk knows when)
    let made = about.created().ok().and_then(|made| made.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    Ok(format!("{} {}", about.ino(), made.as_nanos()))
}

/// `None`: there is no such file.
fn length(path: &Path) -> io::Result<Option<u64>> {
    match path.metadata() {
        Ok(about) => Ok(Some(about.len())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
