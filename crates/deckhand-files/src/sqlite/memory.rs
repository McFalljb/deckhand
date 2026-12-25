//! The tables of the memory. Notes are in files that the user can read (`<owner>.md`), and nothing here replaces
//! them.
//!
//! - [`STORE`] is what exists nowhere else: who owns a file of notes, what was forgotten, which project and account
//!   a chat belongs to, and v1's history. It survives the end of the program, and a power cut if whoever writes asks for that.
//! - [`INDEX`] is a cache of the notes, chats and skills, built from their files. Losing it loses nothing.
//!
//! An `owner` or a `chat` of the index is the `tag` of one in the store: a random one that the table makes, so that none
//! is ever given twice, not even if an older copy of the store is put back. **The store alone says whose a chat is,** and the
//! index is never asked: one that the store doesn't know belongs to nobody, and only the user and Atlas see it. Times are seconds
//! since 1970.

mod ask;
mod chats;
#[cfg(feature = "zstd")]
mod unpacks;

use super::{OpenError, Schema};
use crate::write::Lasts;
use rusqlite::Connection;
use std::{
    collections::BTreeSet,
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

pub use ask::{Filter, Hit, Listing, Own, Sees, SignIn, Those, What};
pub use chats::{Behind, Chat, ChatRef, File, Keeps, Listed, Midst, Progress, Root, SoFar, Stamp, Step, Within};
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

    // ---- what the worker is in the middle of. It isn't stored: whoever doesn't have it any more begins that anew
    /// For whoever reads.
    pub within: Option<Within>,
    /// The folder that somebody looks into, and what of it they have seen so far.
    look: Option<(i64, BTreeSet<i64>)>,
    /// Files that weren't there, and still are in the tables.
    gone: Vec<i64>,
    /// The lists of the words are being written anew, without those of pieces that went.
    purges: bool,
    /// Something went that the log can still have.
    has_let_go: bool,
}
impl Index {
    /// `memory.db` and `memory-index.db` in this folder. They are made if they aren't there, and an index that is damaged or another
    /// version's is made anew.
    ///
    /// What this writes into the store survives the end of the program, and is on the drive with the next commit that waits for it: a
    /// chat's project can be told again from its file, and a sync for each chat would keep the whole machine waiting.
    pub fn open(folder: &Path, wait: Duration) -> Result<Self, OpenError> {
        let store = super::open(&folder.join("memory.db"), &STORE, Lasts::Crash, wait)?;
        // (whoever was killed can have left something in its log)
        let mut all = Self { at: Some((folder.into(), wait)), has_let_go: true, ..Self::of(store, open_index(folder, wait)?) };
        all.read_what_the_store_lacks()?;
        Ok(all)
    }
    /// Both in memory only: for tests, which have the real one so.
    pub fn in_memory() -> Self {
        Self::of(super::open_in_memory(&STORE).expect("tables of ours"), index_in_memory().expect("tables of ours"))
    }
    fn of(store: Connection, index: Connection) -> Self {
        Self { store, index, at: None, is_lost: false, within: None, look: None, gone: vec![], purges: false, has_let_go: false }
    }
    /// The index is empty then, and is built anew. Whose each chat is stays: that is in the store.
    ///
    /// If this fails there is no index: [`Index::is_lost`].
    pub fn begin_again(&mut self) -> Result<(), OpenError> {
        (self.within, self.look, self.gone, self.purges, self.has_let_go) = (None, None, vec![], false, false);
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
    ours(index)
}
fn index_in_memory() -> Result<Connection, OpenError> {
    ours(super::open_in_memory(&INDEX)?)
}
/// What is deleted is overwritten with zeros. (The lists of the words only mark it as gone: see the table `purge`.)
fn ours(index: Connection) -> Result<Connection, OpenError> {
    index.pragma_update_and_check(None, "secure_delete", "on", |_| Ok(()))?;
    Ok(index)
}

/// For tests, which want one that fails as a real one does, or whose worker is gone.
impl Index {
    /// The same databases, by a program that begins now.
    pub fn opened_anew(self) -> Self {
        let mut all = Self { at: self.at, is_lost: self.is_lost, has_let_go: true, ..Self::of(self.store, self.index) };
        all.read_what_the_store_lacks().expect("it is whole");
        all
    }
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
            .execute_batch("PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = 'CREATE' WHERE name = 'chat'; PRAGMA schema_version = 7; PRAGMA writable_schema = OFF")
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
        }
    }
}
impl std::error::Error for Error {}

/// `memory.db`.
pub const STORE: Schema = Schema { id: 0x4468_6d73, steps: &[STORE_1] };

/// By which rules the index was made: its tables, what is taken out of a chat, and what is hidden. **Whoever changes any of these counts
/// it up,** so that an index that was made by the old ones is made anew. (`tests/memory.rs` says when somebody forgot.)
pub const MADE_BY: usize = 2;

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
  id      INTEGER PRIMARY KEY,
  harness TEXT NOT NULL,
  account TEXT NOT NULL, -- empty: the harness's own
  folder  TEXT NOT NULL,
  real    TEXT NOT NULL, -- where it really was when somebody looked into it last
  UNIQUE (harness, account, folder)
) STRICT;

-- A file that is read, and how far. Files of one sign-in with one conversation are one chat: the one with more of it is read.
CREATE TABLE source (
  id           INTEGER PRIMARY KEY,
  root         INTEGER REFERENCES root (id) ON DELETE CASCADE, -- of a chat's. NULL: somebody's notes or skills
  path         TEXT NOT NULL,
  -- as it was on the last list
  disk         INTEGER NOT NULL,
  file         INTEGER NOT NULL, -- its inode
  size         INTEGER NOT NULL,
  modified     INTEGER NOT NULL, -- in nanoseconds
  -- of a chat's
  conversation TEXT, -- as its file is called, until that says another name itself
  parent       TEXT, -- of a helper's: the file with the chat that started it
  v1_name      TEXT, -- what v1 called it, after `sess_`
  -- behind: it is to be read as far as it goes. follows: another file has more of the same chat. unread: nobody could, and it is to be
  -- tried again when it is on the next list
  state        TEXT NOT NULL DEFAULT 'behind' CHECK (state IN ('behind', 'done', 'follows', 'unread')),
  is_chat      INTEGER CHECK (is_chat IN (0, 1)), -- whether a person has a chat in it. NULL: nobody has looked
  has_text     INTEGER NOT NULL DEFAULT 0 CHECK (has_text IN (0, 1)), -- what is said in it is kept, as far as it was read
  -- how much of the file was read, how it was then, hashes of what stood before that place, and what the reader knew
  read_to       INTEGER NOT NULL DEFAULT 0 CHECK (read_to >= 0),
  read_disk     INTEGER,
  read_file     INTEGER,
  read_size     INTEGER,
  read_modified INTEGER,
  before        BLOB,
  reader        TEXT,
  CHECK ((root IS NULL) = (conversation IS NULL)),
  CHECK (read_to = 0 OR reader IS NOT NULL),
  CHECK (reader IS NULL OR (read_disk IS NOT NULL AND read_file IS NOT NULL AND read_size IS NOT NULL AND read_modified IS NOT NULL AND before IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX source_path ON source (path, ifnull(root, 0));
CREATE INDEX source_root ON source (root);
CREATE INDEX source_behind ON source (modified) WHERE state = 'behind';
CREATE INDEX source_follows ON source (id) WHERE state = 'follows';
CREATE INDEX source_conversation ON source (conversation);
CREATE INDEX source_v1 ON source (v1_name);

CREATE TABLE chat (
  tag          BLOB PRIMARY KEY, -- in the store, which alone knows whose it is
  source       INTEGER NOT NULL UNIQUE REFERENCES source (id) ON DELETE CASCADE, -- the file that is read
  model        TEXT NOT NULL DEFAULT '',
  role         TEXT NOT NULL DEFAULT '', -- a helper's
  title        TEXT CHECK (title <> ''), -- NULL: it has none
  started      INTEGER NOT NULL,
  ended        INTEGER NOT NULL,
  turns        INTEGER NOT NULL DEFAULT 0,
  -- what was done in it, and what that took. NULL: its harness doesn't write it down
  calls        INTEGER,
  failed_calls INTEGER,
  failed_in_a_row   INTEGER,
  interrupted       INTEGER,
  tokens_in         INTEGER,
  tokens_out        INTEGER,
  tokens_from_cache INTEGER,
  cost              INTEGER, -- in millionths of a US dollar
  pieces       INTEGER NOT NULL DEFAULT 0 -- so many it has, or would have if they were kept
) STRICT;
CREATE INDEX chat_newest ON chat (ended);
-- its file was read for it alone
CREATE TRIGGER chat_removed AFTER DELETE ON chat BEGIN
  UPDATE source SET read_to = 0, reader = NULL, before = NULL WHERE id = old.source;
END;

-- All that a search finds of one chat, or of a file of somebody's notes or skills. **What is neither's any more is seen by nobody from
-- that moment on,** and its pieces go by and by.
CREATE TABLE text (
  id     INTEGER PRIMARY KEY,
  chat   BLOB UNIQUE REFERENCES chat (tag) ON DELETE SET NULL,
  source INTEGER REFERENCES source (id) ON DELETE SET NULL,
  owner  BLOB, -- whose the notes or skills are: its tag in the store
  CHECK (chat IS NULL OR (source IS NULL AND owner IS NULL)),
  CHECK (source IS NULL OR owner IS NOT NULL)
) STRICT;
CREATE INDEX text_source ON text (source);
CREATE INDEX text_gone ON text (id) WHERE chat IS NULL AND source IS NULL;

-- Whether pieces went whose words are still in the lists, only marked as gone, until somebody writes these anew. (FTS5's `secure-delete`
-- takes them out at once, and goes through the whole list of each word for that: milliseconds for one piece, more with each other one.)
CREATE TABLE purge (is_owed INTEGER NOT NULL CHECK (is_owed IN (0, 1))) STRICT;
INSERT INTO purge VALUES (0);

CREATE TABLE piece (
  id      INTEGER PRIMARY KEY,
  text    INTEGER NOT NULL REFERENCES text (id) ON DELETE CASCADE,
  kind    TEXT NOT NULL CHECK (kind IN ('note', 'skill', 'speech', 'tool')),
  turn    INTEGER, -- of a chat's. 0: before the first one, or its title
  author  TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL,
  title   TEXT NOT NULL DEFAULT '',
  body    TEXT NOT NULL,
  is_open INTEGER NOT NULL DEFAULT 0 CHECK (is_open IN (0, 1)), -- of a last line without its end: it goes when somebody reads on
  CHECK ((kind IN ('speech', 'tool')) = (turn IS NOT NULL))
) STRICT;
CREATE INDEX piece_text ON piece (text, turn);
CREATE INDEX piece_open ON piece (text) WHERE is_open;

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
