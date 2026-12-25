//! The tables of the memory. Notes are in files that the user can read (`<owner>.md`), and nothing here replaces
//! them.
//!
//! - [`STORE`] is what exists nowhere else: who owns a file of notes, what was forgotten, which project and account
//!   a chat belongs to, and v1's history. It survives a power cut.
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
use std::{fmt, path::Path, time::Duration};

pub use ask::{Accounts, Filter, Hit, Owners, Row, Sees};
pub use chats::{Behind, Chat, ChatRef, Listed, Other, Piece, Progress, Root, Said, SoFar, Stamp, Step};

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

/// Both databases of the memory, for the one worker that has them. **Every change is one transaction:** it is all there, or none of
/// it.
pub struct Index {
    store: Connection,
    index: Connection,
}
impl Index {
    /// `memory.db` and `memory-index.db` in this folder. They are made if they aren't there, and an index that is damaged or another
    /// version's is made anew.
    pub fn open(folder: &Path, wait: Duration) -> Result<Self, OpenError> {
        let store = super::open(&folder.join("memory.db"), &STORE, Lasts::Crash, wait)?;
        let index = super::open_cache(&folder.join("memory-index.db"), &INDEX, wait)?;
        Ok(Self { store, index })
    }
    /// Both in memory only: for tests, which have the real one so.
    pub fn in_memory() -> Self {
        let open = |schema| super::open_in_memory(schema).expect("tables of ours");
        Self { store: open(&STORE), index: open(&INDEX) }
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
  -- the name of its file of notes, without the end
  file TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (file <> '' AND instr(file, '/') = 0),
  CHECK ((kind IN ('folder', 'project')) = (path IS NOT NULL)),
  UNIQUE (kind, path)
) STRICT;
CREATE UNIQUE INDEX owner_without_path ON owner (kind) WHERE path IS NULL;
INSERT INTO owner (kind, file) VALUES ('everyone', 'everyone'), ('unknown', 'unknown');

-- A chat by its harness's own name for it. Written when it is first seen, and kept when the index is built again
-- or its worktree is gone. Two accounts with different texts under one name are two chats.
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
-- A file that was read, up to which byte, and what it was then. The rest of a chat is read from `Place`.
CREATE TABLE source (
  id       INTEGER PRIMARY KEY,
  path     TEXT NOT NULL UNIQUE,
  file     INTEGER NOT NULL, -- its inode
  size     INTEGER NOT NULL,
  modified INTEGER NOT NULL, -- in nanoseconds
  read_to  INTEGER NOT NULL DEFAULT 0 CHECK (read_to >= 0),
  before   BLOB CHECK (length(before) = 32), -- the hash of what stood before it
  CHECK ((read_to = 0) = (before IS NULL))
) STRICT;

CREATE TABLE chat (
  tag          BLOB PRIMARY KEY,
  source       INTEGER NOT NULL REFERENCES source (id) ON DELETE CASCADE,
  parent       BLOB REFERENCES chat (tag) ON DELETE SET NULL, -- the chat that started this helper
  owner        BLOB NOT NULL,
  account      TEXT NOT NULL,
  harness      TEXT NOT NULL,
  model        TEXT NOT NULL DEFAULT '',
  role         TEXT NOT NULL DEFAULT '', -- a helper's
  title        TEXT NOT NULL DEFAULT '',
  started      INTEGER NOT NULL,
  ended        INTEGER NOT NULL,
  turns        INTEGER NOT NULL DEFAULT 0,
  failed_calls INTEGER NOT NULL DEFAULT 0,
  CHECK (parent <> tag),
  UNIQUE (tag, owner, account) -- (for its pieces)
) STRICT;
CREATE INDEX chat_source ON chat (source);
CREATE INDEX chat_parent ON chat (parent);
CREATE INDEX chat_newest ON chat (owner, ended);

-- What a search finds. Each has all that decides who may see it, so the query asks and nothing is filtered after it.
CREATE TABLE piece (
  id      INTEGER PRIMARY KEY,
  source  INTEGER NOT NULL REFERENCES source (id) ON DELETE CASCADE,
  kind    TEXT NOT NULL CHECK (kind IN ('note', 'skill', 'speech', 'tool')),
  owner   BLOB NOT NULL,
  account TEXT NOT NULL,
  chat    BLOB,
  turn    INTEGER,
  author  TEXT NOT NULL DEFAULT '',
  at      INTEGER NOT NULL,
  title   TEXT NOT NULL DEFAULT '',
  body    TEXT NOT NULL,
  CHECK ((kind IN ('speech', 'tool')) = (chat IS NOT NULL) AND (chat IS NULL) = (turn IS NULL)),
  -- what was said in a chat is its owner's and its account's, also when the chat gets another one
  FOREIGN KEY (chat, owner, account) REFERENCES chat (tag, owner, account) ON UPDATE CASCADE ON DELETE CASCADE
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
