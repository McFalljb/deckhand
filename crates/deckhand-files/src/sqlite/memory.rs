//! The tables of the memory. Notes are in files that the user can read (`<owner>.md`), and nothing here replaces
//! them.
//!
//! - [`STORE`] is what exists nowhere else: who owns a file of notes, what was forgotten, which project and account
//!   a chat belongs to, and v1's history. It survives the end of the program, and a power cut if whoever writes asks for that.
//! - [`INDEX`] is a cache of the notes, chats and skills, built from their files. Losing it loses nothing.
//!
//! An `owner` or a `chat` of the index is the `tag` of one in the store: a random one that the table makes, so that none
//! is ever given twice, not even if an older copy of the store is put back. **One that the store doesn't know belongs to
//! nobody,** and only the user and Atlas see it. Times are seconds since 1970.

mod ask;
mod chats;

use super::{OpenError, Schema};
use crate::write::Lasts;
use rusqlite::Connection;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

pub use ask::{Filter, Hit, Listing, Own, Sees, SignIn, Those, What};
pub use chats::{Behind, Chat, ChatRef, Listed, Other, Progress, Root, SoFar, Stamp, Step};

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
}
impl Index {
    /// `memory.db` and `memory-index.db` in this folder. They are made if they aren't there, and an index that is damaged or another
    /// version's is made anew.
    ///
    /// What this writes into the store survives the end of the program, and is on the drive with the next commit that waits for it: a
    /// chat's project can be told again from its file, and a sync for each chat would keep the whole machine waiting.
    pub fn open(folder: &Path, wait: Duration) -> Result<Self, OpenError> {
        let store = super::open(&folder.join("memory.db"), &STORE, Lasts::Crash, wait)?;
        let mut all = Self { store, index: open_index(folder, wait)?, at: Some((folder.into(), wait)) };
        all.read_what_the_store_lacks()?;
        Ok(all)
    }
    /// The index is empty then, and is built anew. Whose each chat is stays: that is in the store.
    pub fn begin_again(&mut self) -> Result<(), OpenError> {
        // (its file can only go when it is closed)
        self.index = super::open_in_memory(&INDEX)?;
        if let Some((folder, wait)) = &self.at {
            super::remove(&index_file(folder))?;
            self.index = open_index(folder, *wait)?;
        }
        Ok(())
    }
    /// Both in memory only: for tests, which have the real one so.
    pub fn in_memory() -> Self {
        let open = |schema| super::open_in_memory(schema).expect("tables of ours");
        Self { store: open(&STORE), index: open(&INDEX), at: None }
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

/// `memory-index.db`.
pub const INDEX: Schema = Schema { id: 0x4468_6d69, steps: &[INDEX_1] };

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

const INDEX_1: &str = "
-- A file that is read, and how far. A chat can be in several: then one of them is read, and all have its tag. So a chat is under
-- every account in whose folder it is.
CREATE TABLE source (
  id           INTEGER PRIMARY KEY,
  path         TEXT NOT NULL,
  disk         INTEGER NOT NULL,
  file         INTEGER NOT NULL, -- its inode
  size         INTEGER NOT NULL,
  modified     INTEGER NOT NULL, -- in nanoseconds
  -- of a chat: the folder where it was found, and whose that is
  root         TEXT,
  harness      TEXT,
  account      TEXT NOT NULL DEFAULT '',
  conversation TEXT,
  parent       TEXT, -- of a helper's: the chat that started it
  v1_name      TEXT, -- what v1 called it, after `sess_`
  chat         BLOB REFERENCES chat (tag) ON UPDATE CASCADE ON DELETE SET NULL,
  is_behind    INTEGER NOT NULL DEFAULT 1 CHECK (is_behind IN (0, 1)), -- somebody has to look at it
  is_nobodys   INTEGER NOT NULL DEFAULT 0 CHECK (is_nobodys IN (0, 1)), -- as it was when somebody looked, there is no chat in it
  has_text     INTEGER NOT NULL DEFAULT 0 CHECK (has_text IN (0, 1)), -- what is said in it is in `piece`
  -- up to which byte it was read, how it was then, hashes of what stood before that byte, and what the reader knew
  read_to      INTEGER NOT NULL DEFAULT 0 CHECK (read_to >= 0),
  read_size    INTEGER,
  read_modified INTEGER,
  before       BLOB,
  reader       TEXT,
  CHECK ((root IS NULL) = (harness IS NULL) AND (root IS NULL) = (conversation IS NULL)),
  CHECK (read_to = 0 OR (read_size IS NOT NULL AND read_modified IS NOT NULL AND before IS NOT NULL AND reader IS NOT NULL)),
  UNIQUE (path, account)
) STRICT;
CREATE INDEX source_behind ON source (modified) WHERE is_behind;
CREATE INDEX source_conversation ON source (conversation, harness);
CREATE INDEX source_chat ON source (chat, harness, account);
CREATE INDEX source_v1 ON source (v1_name);

CREATE TABLE chat (
  tag          BLOB PRIMARY KEY,
  source       INTEGER NOT NULL UNIQUE REFERENCES source (id) ON DELETE CASCADE, -- the one that is read
  harness      TEXT NOT NULL,
  conversation TEXT NOT NULL,
  owner        BLOB NOT NULL,
  parent       TEXT CHECK (parent <> ''), -- the harness's name for the chat that started this helper. Nothing in one is searched
  model        TEXT NOT NULL DEFAULT '',
  role         TEXT NOT NULL DEFAULT '', -- a helper's
  title        TEXT CHECK (title <> ''), -- NULL: it has none
  started      INTEGER NOT NULL,
  ended        INTEGER NOT NULL,
  turns        INTEGER NOT NULL DEFAULT 0,
  failed_calls INTEGER NOT NULL DEFAULT 0,
  UNIQUE (tag, owner) -- (for its pieces)
) STRICT;
CREATE INDEX chat_newest ON chat (ended);
CREATE INDEX chat_conversation ON chat (conversation, harness);
CREATE INDEX chat_parent ON chat (parent, harness) WHERE parent IS NOT NULL;
-- its file is read for it alone
CREATE TRIGGER chat_removed AFTER DELETE ON chat BEGIN
  UPDATE source SET has_text = 0, read_to = 0 WHERE id = old.source;
END;

-- What a search finds. Each has all that decides who may see it, so the query asks and nothing is filtered after it.
CREATE TABLE piece (
  id      INTEGER PRIMARY KEY,
  source  INTEGER NOT NULL REFERENCES source (id) ON DELETE CASCADE,
  kind    TEXT NOT NULL CHECK (kind IN ('note', 'skill', 'speech', 'tool')),
  owner   BLOB NOT NULL,
  chat    BLOB,
  turn    INTEGER, -- 0: its title
  author  TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL,
  title   TEXT NOT NULL DEFAULT '',
  body    TEXT NOT NULL,
  CHECK ((kind IN ('speech', 'tool')) = (chat IS NOT NULL) AND (chat IS NULL) = (turn IS NULL)),
  -- what was said in a chat is its owner's, also when the chat gets another one
  FOREIGN KEY (chat, owner) REFERENCES chat (tag, owner) ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;
CREATE INDEX piece_source ON piece (source);
CREATE INDEX piece_chat ON piece (chat, turn);
CREATE INDEX piece_owner ON piece (owner, kind, at);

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
