//! One way to read a database of v1's: a private copy of it and of the files beside it, which SQLite then brings to its last whole
//! state. v1's own aren't even locked.

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use deckhand_files::read::{Links, Stamp};
use deckhand_files::sqlite;
use rusqlite::{Connection, Row};

use super::fields::At;
use super::{MIB, Not, bytes};

/// The folder of a copy, below the one that the caller has for them. Always the same name: whoever was killed left it, and the next
/// one takes it away.
pub const COPY: &str = "v1-database";
const MOST: usize = 1024 * MIB;

pub struct Database {
    // (closed before its folder goes)
    open: Connection,
    _copy: Copied,
}

struct Copied {
    folder: PathBuf,
    /// Held as long as there is a copy. It ends with the process, however that ends.
    _lock: File,
}

impl Copied {
    /// An empty folder, and nothing of a copy before.
    fn new(scratch: &Path) -> std::io::Result<Self> {
        let lock = File::open(scratch)?;
        lock.try_lock()?;
        let copied = Self { folder: scratch.join(COPY), _lock: lock };
        copied.remove()?;
        DirBuilder::new().mode(0o700).create(&copied.folder)?;
        Ok(copied)
    }
    fn remove(&self) -> std::io::Result<()> {
        if self.folder.symlink_metadata().is_ok() { fs::remove_dir_all(&self.folder) } else { Ok(()) }
    }
}
impl Drop for Copied {
    fn drop(&mut self) {
        let _ = self.remove(); // (else the next one does)
    }
}

impl Database {
    pub fn of(path: &Path, scratch: &Path) -> Result<Self, Not> {
        super::super::safe(scratch);
        if super::is_real(path) {
            return Err(Not::Readable("outside the test folder".into()));
        }
        let not_made = |why: std::io::Error| Not::Readable(format!("a copy of it can't be made in {}: {why}", scratch.display()));
        let copied = Copied::new(scratch).map_err(not_made)?;
        // (the index of the log, `-shm`, is made anew)
        let files = ["", "-wal", "-journal"].map(|end| [path, &copied.folder.join("db")].map(|path| sqlite::beside(path, end)));
        let stamps = || files.each_ref().map(|[from, _]| from.symlink_metadata().ok().map(|about| Stamp::from(&about)));
        let before = stamps();
        for [from, to] in &files {
            match bytes(from, Links::Refuse, MOST) {
                Err(Not::Missing) => {}
                Ok(bytes) if bytes.is_empty() && from == path => return Err(Not::Readable("there is nothing in it, and v1 never leaves it so".into())),
                bytes => fs::write(to, bytes?).map_err(not_made)?,
            }
        }
        // each was the same all the while, but v1 can have moved something from one to the other in between
        if stamps() != before {
            return Err(Not::Unchanged);
        }
        if before[0].is_none() {
            // (what is only in the log is in no other file)
            let is_nothing = before.iter().all(Option::is_none);
            return Err(if is_nothing { Not::Missing } else { Not::Readable("it is gone, and what belongs beside it is there".into()) });
        }
        let open = sqlite::open_copy(&files[0][1]).map_err(|why| Not::Readable(why.to_string()))?;
        Ok(Self { open, _copy: copied })
    }

    /// A standalone database as well as the byte-exact copy with its journal.
    pub fn backup(&self, path: &Path) -> rusqlite::Result<()> {
        let mut copy = Connection::open(path)?;
        let backup = rusqlite::backup::Backup::new(&self.open, &mut copy)?;
        match backup.step(-1)? {
            rusqlite::backup::StepResult::Done => Ok(()),
            _ => Err(rusqlite::Error::InvalidQuery),
        }
    }

    /// Says so if SQLite finds a fault in it. What can be read is read all the same.
    pub fn check(&self, at: &mut At) {
        match self.open.query_row("PRAGMA integrity_check(1)", [], |row| row.get::<_, String>(0)) {
            Ok(says) if says == "ok" => {}
            Ok(says) => at.lose(says),
            Err(why) => at.lose(why),
        }
    }

    /// All rows of a table that can be read. After one at which SQLite gives up there are no more.
    pub fn rows<T: for<'a> TryFrom<&'a Row<'a>, Error = rusqlite::Error>>(&self, table: &str, columns: &str, at: &mut At) -> Vec<T> {
        let mut found = vec![];
        let mut read = || -> rusqlite::Result<()> {
            let mut statement = self.open.prepare(&format!("SELECT {columns} FROM {table}"))?;
            for (number, row) in statement.query_map([], |row| T::try_from(row))?.enumerate() {
                match row {
                    Ok(row) => found.push(row),
                    Err(why) => at.within(format_args!("{table}<{number}>"), |at| at.lose(why)),
                }
            }
            Ok(())
        };
        if let Err(why) = read() {
            at.within(table, |at| at.lose(why));
        }
        found
    }
}
