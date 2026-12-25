//! Taking in the chats, a step at a time: what a list found, what is to be read next, and what was read.

use super::{Error, Index, Owner, Sees};
use crate::transcript::Harness;

/// A folder with chats of one harness, under one account.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Root {
    pub harness: Harness,
    /// The real one.
    pub folder: String,
    /// The real folder of the sign-in. Empty: the harness has no accounts.
    pub account: String,
}

/// Which state of which file: if none of it differs, nobody has written to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    pub disk: u64,
    pub file: u64,
    pub size: u64,
    /// In nanoseconds since 1970.
    pub written: i64,
}

/// A file with a chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listed {
    /// Its real path.
    pub path: String,
    pub stamp: Stamp,
    /// By its name. The chat itself can say another one.
    pub conversation: String,
    /// The chat that started this one, a helper's.
    pub parent: Option<String>,
}

/// A file that isn't read as far as it goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Behind {
    pub id: i64,
    pub root: Root,
    pub is: Listed,
    /// Whether what is said in it is kept, or only what the chat is: it is older than what is searched.
    pub whole: bool,
    /// `None`: from its start.
    pub so_far: Option<SoFar>,
    /// Other files with a chat of this name.
    pub others: Vec<Other>,
}
/// How far a file was read, and what the reader knew by then.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SoFar {
    /// As the file was then.
    pub stamp: Stamp,
    /// Bytes of its text.
    pub at: u64,
    /// The state of the hash of all that stands before that.
    pub hash: Vec<u8>,
    /// Whoever reads knows what is in here.
    pub reader: String,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Other {
    pub id: i64,
    pub account: String,
    pub is: Listed,
}

/// What a step read. All of it goes in, with how far it came, or nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    pub id: i64,
    pub so_far: SoFar,
    /// It is read as far as it goes.
    pub is_end: bool,
    /// It is the first of this file: whatever the chat had from there, or from another file, goes.
    pub begins: bool,
    /// The other files that are the same chat. They aren't read.
    pub same: Vec<i64>,
    pub chat: Chat,
    pub pieces: Vec<Piece>,
}
/// What is known of a chat by now. Times are seconds since 1970.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Chat {
    pub conversation: String,
    /// Counts only if the store doesn't know the chat yet.
    pub owner: Owner,
    pub title: String,
    pub model: String,
    pub role: String,
    pub parent: Option<String>,
    pub started: i64,
    pub ended: i64,
    pub turns: u32,
    pub failed_calls: u32,
}
/// A text that is found by its words. Its secrets are gone already.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Piece {
    pub what: Said,
    /// Counted as v1 did: what was said, without calls. A call has that of what was said before it.
    pub turn: u32,
    pub at: i64,
    pub text: String,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Said {
    ByUser,
    ByAgent,
    /// What a program was called with, and what came of it.
    Call,
}

/// How much is read of what is to be read, in bytes of files.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Progress {
    pub read: u64,
    pub all: u64,
}

impl Index {
    /// What there is in a folder with chats. `whole`: what isn't on the list is gone. What changed is to be read.
    pub fn listed(&mut self, root: &Root, files: &[Listed], whole: bool) -> Result<(), Error> {
        todo!()
    }
    /// The newest file that isn't read as far as it goes. `since`: what is said in older chats isn't kept.
    pub fn next(&mut self, since: i64) -> Result<Option<Behind>, Error> {
        todo!()
    }
    pub fn take_in(&mut self, step: &Step) -> Result<(), Error> {
        todo!()
    }
    /// It can't be read, or it is no chat of a person's: not again before it changes.
    pub fn pass_over(&mut self, id: i64, stamp: Stamp) -> Result<(), Error> {
        todo!()
    }
    pub fn progress(&self) -> Result<Progress, Error> {
        todo!()
    }
    /// All is read anew. Whose each chat is stays: that is in the store.
    pub fn forget_chats(&mut self) -> Result<(), Error> {
        todo!()
    }
    /// Which files a chat is in that they may see, by the harness's name for it or by v1's `sess_…`: the one that is read
    /// first. Also of a chat whose text isn't kept.
    pub fn files_of(&self, sees: &Sees, chat: &ChatRef) -> Result<Vec<Other>, Error> {
        todo!()
    }
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ChatRef {
    Named {
        harness: Harness,
        conversation: String,
    },
    /// The 16 digits after `sess_`.
    V1(String),
}
