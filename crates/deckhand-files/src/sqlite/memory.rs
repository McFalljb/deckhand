//! The tables of the memory. Notes are in files that the user can read (`<owner>.md`), and nothing here replaces
//! them.
//!
//! - [`STORE`] is what exists nowhere else: who owns a file of notes, what was forgotten, which project and account
//!   a chat belongs to, and v1's history. It survives the end of the program, and a power cut if whoever writes asks for that.
//! - [`INDEX`] is a cache of the notes, chats and skills, built from their files. Losing it loses nothing.
//!
//! **The index holds readings:** what was read of one state of one file, and what that very text proved (whose, called what, how old).
//! 1. A file that has only grown goes on in its reading. Any other change begins a new one, and the old one goes in the same transaction.
//! 2. *Only grown*: the same file, longer, and its first 64 KiB and the last 64 KiB before the place are as they were. That is compared by
//!    the same handle after the new text was read. (A change between them that moves nothing isn't seen if the file has grown, too.)
//! 3. What isn't proved, nobody finds: a program's chat so far, or a packed file whose end nobody has seen, has pieces and no tag.
//! 4. Who finds what is one condition in every query: the view `chat` (its root is there; of two copies the one with more) and `texts`
//!    (owner, account, age, all of its text is here). It holds from the next question on. Deleting only makes room, and may be late.
//! 5. What is to be done is found out and never noted: a round looks into every folder, reads the newest first, and sweeps. Whoever loses a
//!    round begins another. News only says: begin again.
//! 6. If more than 50,000 pieces would go, and more than stay, the file goes, and all is read again. Asked once, as a round begins.
//!
//! An `owner` or a `chat` of the index is the `tag` of one in the store: a random one that the table makes, so that none
//! is ever given twice, not even if an older copy of the store is put back. **The store alone says whose a chat is,** and the
//! index is never asked: one that the store doesn't know belongs to nobody, and only the user and Atlas see it. Times are seconds
//! since 1970.

mod ask;
mod chats;
mod number;
#[cfg(feature = "zstd")]
mod unpacks;

use super::{OpenError, Schema};
use crate::write::Lasts;
use rusqlite::Connection;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

pub use ask::{Filter, Hit, Listing, Own, Sees, SignIn, Those, What};
pub use chats::{Chat, ChatRef, File, Keeps, Listed, Root, SoFar, Stamp, Step};
#[cfg(feature = "zstd")]
pub use unpacks::{Unpacked, Unpacks};

/// Whose a note or a chat is.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Owner {
    Everyone,
    /// A folder with all below it.
    Folder(String),
    /// The main folder of a project, and for one in a part of a repository that part of it.
    Project(String),
    Unknown,
}

impl Owner {
    /// As the store has it: what it is, and its folder.
    fn parts(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Everyone => ("everyone", None),
            Self::Folder(path) => ("folder", Some(path)),
            Self::Project(path) => ("project", Some(path)),
            Self::Unknown => ("unknown", None),
        }
    }
    fn of(kind: &str, path: Option<String>) -> Option<Self> {
        match (kind, path) {
            ("everyone", None) => Some(Self::Everyone),
            ("folder", Some(path)) => Some(Self::Folder(path)),
            ("project", Some(path)) => Some(Self::Project(path)),
            ("unknown", None) => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// What a chat or an owner is called in the index.
type Tag = [u8; 8];

/// Both databases of the memory, for the one worker that has them. **Every change is one transaction:** it is all there, or none of
/// it.
pub struct Index {
    store: Connection,
    index: Connection,
    /// Where they are, and how long to wait for them. `None`: in memory.
    at: Option<(PathBuf, Duration)>,
    /// It couldn't be made anew, so there is none: [`Index::is_lost`].
    is_lost: bool,
}
impl Index {
    /// `memory.db` and `memory-index.db` in this folder. They are made if they aren't there, and an index that is damaged or another
    /// version's is made anew.
    ///
    /// What this writes into the store survives the end of the program, and is on the drive with the next commit that waits for it: a
    /// chat's project can be told again from its file, and a sync for each chat would keep the whole machine waiting.
    pub fn open(folder: &Path, wait: Duration) -> Result<Self, OpenError> {
        let store = super::open(&folder.join("memory.db"), &STORE, Lasts::Crash, wait)?;
        Ok(Self { at: Some((folder.into(), wait)), ..Self::of(store, open_index(folder, wait)?) })
    }
    /// Both in memory only: for tests, which have the real one so.
    pub fn in_memory() -> Self {
        Self::of(super::open_in_memory(&STORE).expect("tables of ours"), index_in_memory().expect("tables of ours"))
    }
    fn of(store: Connection, index: Connection) -> Self {
        Self { store, index, at: None, is_lost: false }
    }
    /// The index is empty then, and is built anew. Whose each chat is stays: that is in the store. The old file is gone with all that
    /// stood in it, and its log too, before there is a new one: also if the core is killed in between, as what is left of it goes first
    /// when the next one opens it.
    ///
    /// If this fails there is no index: [`Index::is_lost`].
    pub fn begin_again(&mut self) -> Result<(), OpenError> {
        self.index = if let Some((folder, wait)) = &self.at {
            // (its file can only go when it is closed. What is there meanwhile has no tables, so nobody takes it for one)
            (self.index, self.is_lost) = (Connection::open_in_memory()?, true);
            super::remove(&index_file(folder))?;
            open_index(folder, *wait)?
        } else {
            index_in_memory()?
        };
        self.is_lost = false;
        Ok(())
    }
    /// There is no index any more, and all that is asked of this one fails: drop it, and open it anew.
    pub fn is_lost(&self) -> bool {
        self.is_lost
    }
}
fn index_file(folder: &Path) -> PathBuf {
    folder.join("memory-index.db")
}
fn open_index(folder: &Path, wait: Duration) -> Result<Connection, OpenError> {
    let index = super::open_cache(&index_file(folder), &INDEX, wait)?;
    // (its log is moved into the file, with a sync, after so many pages: that is what takes longest in a step)
    index.pragma_update(None, "wal_autocheckpoint", 4000)?;
    Ok(index)
}
fn index_in_memory() -> Result<Connection, OpenError> {
    super::open_in_memory(&INDEX)
}

/// For tests, which want one that fails as a real one does, or whose worker is gone.
impl Index {
    /// No more fits, whatever is written.
    pub fn is_full(&self, is_full: bool) {
        let pages = if is_full { 1 } else { 1 << 30 };
        // (SQLite takes no fewer than there are. One that is spoiled says so to whoever asks it something)
        let _ = self.index.pragma_update_and_check(None, "max_page_count", pages, |_| Ok(()));
    }
    /// Something else has written into its file.
    pub fn is_spoiled(&self) {
        let defensive = rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE;
        self.index.set_db_config(defensive, false).expect("a test may");
        self.index
            .execute_batch("PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = 'CREATE' WHERE name = 'reading'; PRAGMA schema_version = 7; PRAGMA writable_schema = OFF")
            .expect("it has a schema");
        self.index.set_db_config(defensive, true).expect("as before");
    }
}

#[derive(Debug)]
pub enum Error {
    /// There is no room on the disk. Nothing is broken.
    Full,
    /// The index is broken: close it, and open it again.
    Damaged,
    Sql(rusqlite::Error),
    /// It couldn't be made anew.
    Open(OpenError),
}
impl From<OpenError> for Error {
    fn from(error: OpenError) -> Self {
        match error {
            OpenError::Damaged => Self::Damaged,
            OpenError::Sql(error) => error.into(),
            other => Self::Open(other),
        }
    }
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            error if super::is_full(&error) => Self::Full,
            error if super::is_damage(&error) => Self::Damaged,
            error => Self::Sql(error),
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("the disk is full"),
            Self::Damaged => f.write_str("the index is damaged"),
            Self::Sql(error) => error.fmt(f),
            Self::Open(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for Error {}

/// `memory.db`.
pub const STORE: Schema = Schema { id: 0x4468_6d73, steps: &[STORE_1] };

/// By which rules the index was made: its tables, what is taken out of a chat, and what is hidden. **Whoever changes any of these counts
/// it up,** so that an index that was made by the old ones is made anew. (`tests/memory.rs` says when somebody forgot.)
pub const MADE_BY: usize = 6;

/// `memory-index.db`. (Its version is the number of its steps, and nobody goes from one to the next: so there is only the last.)
pub const INDEX: Schema = Schema { id: 0x4468_6d69, steps: &INDEX_STEPS };
const INDEX_STEPS: [&str; MADE_BY] = {
    let mut steps = [""; MADE_BY];
    steps[MADE_BY - 1] = TABLES;
    steps
};

const STORE_1: &str = "
-- Whose a note is: everyone's, a folder's with all below it, or a project's (its main folder's, for a worktree).
-- What nobody can say is unknown, and only the user and Atlas see it.
CREATE TABLE owner (
  id   INTEGER PRIMARY KEY,
  tag  BLOB NOT NULL UNIQUE DEFAULT (randomblob(8)) CHECK (length(tag) = 8), -- its name in the index
  kind TEXT NOT NULL CHECK (kind IN ('everyone', 'folder', 'project', 'unknown')),
  path TEXT CHECK (substr(path, 1, 1) = '/'),
  -- the name of its file of notes, without the end. NULL: it has none yet, only chats
  file TEXT COLLATE NOCASE UNIQUE CHECK (file <> '' AND instr(file, '/') = 0),
  CHECK ((kind IN ('folder', 'project')) = (path IS NOT NULL)),
  UNIQUE (kind, path)
) STRICT;
CREATE UNIQUE INDEX owner_without_path ON owner (kind) WHERE path IS NULL;
INSERT INTO owner (kind, file) VALUES ('everyone', 'everyone'), ('unknown', 'unknown');

-- A chat by its harness's own name for it, for each account that has it. Written when it is first seen, and kept when
-- the index is built again or its worktree is gone. Two accounts can have different texts under one name.
CREATE TABLE chat (
  tag          BLOB PRIMARY KEY DEFAULT (randomblob(8)) CHECK (length(tag) = 8), -- its name in the index
  harness      TEXT NOT NULL CHECK (harness IN ('claude', 'codex', 'copilot', 'pi', 'antigravity')),
  conversation TEXT NOT NULL CHECK (conversation <> ''),
  account      TEXT NOT NULL, -- empty: the harness's own
  owner        INTEGER NOT NULL REFERENCES owner (id),
  first_seen   INTEGER NOT NULL,
  UNIQUE (harness, conversation, account)
) STRICT;
CREATE INDEX chat_owner ON chat (owner);

-- What was forgotten, without its text: nobody can save it again, and no import brings it back.
CREATE TABLE forgotten (
  id    INTEGER PRIMARY KEY,
  owner INTEGER REFERENCES owner (id), -- NULL: whoever's it is, like what v1 forgot
  text  BLOB CHECK (length(text) = 32), -- the SHA-256 of the text as it is compared
  note  TEXT CHECK (note <> ''), -- the note of v1 that it was
  at    INTEGER NOT NULL,
  CHECK (text IS NOT NULL OR note IS NOT NULL)
) STRICT;
CREATE UNIQUE INDEX forgotten_text ON forgotten (text, ifnull(owner, 0)) WHERE text IS NOT NULL;
CREATE UNIQUE INDEX forgotten_note ON forgotten (note) WHERE note IS NOT NULL;
CREATE INDEX forgotten_owner ON forgotten (owner);

-- What v1 kept beside its notes, word for word. The user and Atlas can open it, and no search finds it.
CREATE TABLE history (
  id       INTEGER PRIMARY KEY,
  owner    INTEGER NOT NULL REFERENCES owner (id),
  kind     TEXT NOT NULL CHECK (kind IN ('summary', 'waiting', 'archived')),
  source   TEXT NOT NULL UNIQUE, -- its place in v1, so a second import adds nothing twice
  revision INTEGER NOT NULL DEFAULT 0 CHECK (revision >= 0),
  at       INTEGER NOT NULL,
  text     TEXT,
  CHECK ((kind = 'waiting') = (text IS NULL)) -- a block that still waited for its summary
) STRICT;
CREATE INDEX history_owner ON history (owner);
";

const TABLES: &str = "
-- A folder with chats as somebody has configured it, and by which sign-in they are.
CREATE TABLE root (
  id      INTEGER PRIMARY KEY AUTOINCREMENT, -- what hung below one that is gone hangs nowhere, for good
  harness TEXT NOT NULL,
  account TEXT NOT NULL, -- empty: the harness's own
  folder  TEXT NOT NULL,
  real    TEXT NOT NULL, -- where it really was when somebody looked into it last
  UNIQUE (harness, account, folder)
) STRICT;

-- What was read of one state of one file: of a chat's, or of somebody's notes or skills.
CREATE TABLE reading (
  id           INTEGER PRIMARY KEY AUTOINCREMENT, -- none is given twice: its pieces go later than it does
  root         INTEGER, -- of a chat's. One that isn't there any more: nobody finds it
  owner        BLOB, -- whose notes or skills these are: their tag in the store
  path         TEXT NOT NULL,
  parent       TEXT, -- of a helper's: the file with the chat that started it
  v1_name      TEXT, -- what v1 called it, after `sess_`
  -- the state that was read
  disk         INTEGER NOT NULL,
  file         INTEGER NOT NULL, -- its inode
  size         INTEGER NOT NULL,
  modified     INTEGER NOT NULL, -- in nanoseconds
  -- how much of it was read, hashes of its first block and of the last one before that place, and whether that was all
  at           INTEGER NOT NULL,
  ends         BLOB NOT NULL,
  is_end       INTEGER NOT NULL CHECK (is_end IN (0, 1)),
  has_text     INTEGER NOT NULL CHECK (has_text IN (0, 1)), -- all its pieces up to `at` are here. It goes from 1 to 0 and never back
  -- of a chat's, as soon as one is proved
  tag          BLOB, -- its name in the store, which alone knows whose it is: one for each sign-in that has a chat of that name
  conversation TEXT,
  title        TEXT CHECK (title <> ''),
  model        TEXT,
  role         TEXT, -- a helper's
  started      INTEGER,
  ended        INTEGER,
  turns        INTEGER,
  -- what was done in it, and what that took. NULL: its harness doesn't write it down
  calls        INTEGER,
  failed_calls INTEGER,
  failed_in_a_row   INTEGER,
  interrupted       INTEGER,
  tokens_in         INTEGER,
  tokens_out        INTEGER,
  tokens_from_cache INTEGER,
  cost              INTEGER, -- in millionths of a US dollar
  pieces       INTEGER NOT NULL, -- so many places it takes, or took: the first is its title's, also if it has none
  reader       TEXT NOT NULL, -- what the reader knew at that place
  CHECK ((root IS NULL) = (owner IS NOT NULL)),
  CHECK (tag IS NULL OR (root IS NOT NULL AND conversation IS NOT NULL AND model IS NOT NULL AND role IS NOT NULL AND started IS NOT NULL AND ended IS NOT NULL AND turns IS NOT NULL)),
  CHECK (tag IS NOT NULL OR (conversation IS NULL AND title IS NULL)),
  CHECK (NOT has_text OR parent IS NULL) -- a helper's is only on the lists
) STRICT;
CREATE UNIQUE INDEX reading_file ON reading (path, ifnull(root, 0));
CREATE INDEX reading_tag ON reading (tag);
CREATE INDEX reading_root ON reading (root);
CREATE INDEX reading_age ON reading (ended, pieces, root) WHERE tag IS NOT NULL AND parent IS NULL;
CREATE INDEX reading_text ON reading (ended) WHERE has_text;

-- Whose pieces are still to be deleted, and about how many. Only these two write it.
CREATE TABLE gone (reading INTEGER PRIMARY KEY, pieces INTEGER NOT NULL) STRICT;
CREATE TRIGGER reading_deleted AFTER DELETE ON reading WHEN old.has_text BEGIN
  INSERT INTO gone VALUES (old.id, old.pieces);
END;
CREATE TRIGGER reading_dropped AFTER UPDATE OF has_text ON reading WHEN old.has_text AND NOT new.has_text BEGIN
  INSERT INTO gone VALUES (old.id, old.pieces);
END;

-- The chats, each once: its folder is still one of somebody's, and of its files this is the one with more of it. (Codex packs an old one,
-- and has both for a moment. `tag` has the sign-in in it, so nothing here joins what two accounts have.)
CREATE VIEW chat AS SELECT reading.*, harness, account, real FROM reading JOIN root ON root.id = reading.root WHERE tag IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM reading AS o JOIN root AS its ON its.id = o.root WHERE o.tag = reading.tag AND
    (o.is_end, o.path NOT LIKE '%.zst', o.size, o.modified, o.id) > (reading.is_end, reading.path NOT LIKE '%.zst', reading.size, reading.modified, reading.id));

-- What a search finds. `id` says of which reading a piece is and of which kind: see `number.rs`, which alone makes one.
CREATE TABLE piece (
  id      INTEGER PRIMARY KEY,
  turn    INTEGER, -- of a chat's. 0: before the first one, or its title
  author  TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL,
  title   TEXT NOT NULL DEFAULT '',
  body    TEXT NOT NULL,
  is_open INTEGER NOT NULL DEFAULT 0 CHECK (is_open IN (0, 1)) -- of a last line without its end: it goes when somebody reads on
) STRICT;
CREATE INDEX piece_open ON piece (id) WHERE is_open;

-- What a note has besides. Its id is what the user's file says, so two may have the same.
CREATE TABLE note (
  piece     INTEGER PRIMARY KEY REFERENCES piece (id) ON DELETE CASCADE,
  id        TEXT NOT NULL CHECK (id <> ''),
  revision  BLOB NOT NULL CHECK (length(revision) = 32), -- the SHA-256 of its line
  is_pinned INTEGER NOT NULL DEFAULT 0 CHECK (is_pinned IN (0, 1)),
  is_locked INTEGER NOT NULL DEFAULT 0 CHECK (is_locked IN (0, 1)),
  error     TEXT CHECK (error <> '') -- the exact error that it answers
) STRICT;
CREATE INDEX note_id ON note (id);
CREATE INDEX note_pinned ON note (piece) WHERE is_pinned;
CREATE INDEX note_error ON note (error) WHERE error IS NOT NULL;

-- The words of the pieces, for `MATCH` and `bm25`. It holds no text of its own and follows by itself.
CREATE VIRTUAL TABLE words USING fts5 (
  title, body, content = 'piece', content_rowid = 'id', tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE TRIGGER piece_added AFTER INSERT ON piece BEGIN
  INSERT INTO words (rowid, title, body) VALUES (new.id, new.title, new.body);
END;
CREATE TRIGGER piece_removed AFTER DELETE ON piece BEGIN
  INSERT INTO words (words, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
END;
CREATE TRIGGER piece_changed AFTER UPDATE OF id, title, body ON piece BEGIN
  INSERT INTO words (words, rowid, title, body) VALUES ('delete', old.id, old.title, old.body);
  INSERT INTO words (rowid, title, body) VALUES (new.id, new.title, new.body);
END;
";
