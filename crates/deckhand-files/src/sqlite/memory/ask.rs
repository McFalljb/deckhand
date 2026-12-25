//! What is asked of the index. **What somebody may see is a condition of every query**, and nothing is taken out afterwards: so no
//! count, no rank and no page says anything of what they may not.

use super::{Error, Index, Owner, Said};
use crate::{
    sqlite::query::{QueryLimits, Snapshot},
    transcript::Harness,
};

/// What somebody may see, worked out once. `memory::access` makes it from who asks.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Sees {
    /// In whose chats they see what was said.
    pub speech: Owners,
    /// In whose they also see what programs were called with, and what came of it.
    pub calls: Owners,
    pub notes: Owners,
    pub skills: bool,
    /// Under which accounts. It has to be in one of these, whosever chat it is.
    pub accounts: Accounts,
    /// The chat that they are in themselves.
    pub own: Option<(Harness, String)>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Owners {
    All,
    Of(Vec<Owner>),
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Accounts {
    All,
    Of(Vec<(Harness, String)>),
}
impl Sees {
    pub fn everything() -> Self {
        Self { speech: Owners::All, calls: Owners::All, notes: Owners::All, skills: true, accounts: Accounts::All, own: None }
    }
    pub fn nothing() -> Self {
        let none = || Owners::Of(vec![]);
        Self { speech: none(), calls: none(), notes: none(), skills: false, accounts: Accounts::Of(vec![]), own: None }
    }
}

/// What is looked for. Each of these only takes something away.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Filter {
    /// Of nobody else.
    pub owner: Option<Owner>,
    pub harness: Option<Harness>,
    /// A part of its name, in any case.
    pub model: Option<String>,
    /// Seconds since 1970.
    pub since: Option<i64>,
    /// Only chats with calls that failed.
    pub errors: bool,
}

/// A piece that has one of the words. The first is the best.
#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    pub chat: Row,
    pub what: Said,
    pub turn: u32,
    pub at: i64,
    pub text: String,
}
/// A chat, as a list has it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Row {
    pub harness: Harness,
    pub conversation: String,
    /// The store doesn't know whose it is: nobody's.
    pub owner: Option<Owner>,
    pub title: String,
    pub model: String,
    pub parent: Option<String>,
    pub ended: i64,
    pub turns: u32,
    pub failed_calls: u32,
}

impl Index {
    /// The best pieces with any of these words: plain BM25. One of each chat.
    pub fn search(&self, sees: &Sees, words: &[&str], filter: &Filter, skip: usize, most: usize) -> Result<Vec<Hit>, Error> {
        todo!()
    }
    /// Which of these words are in nothing that they may see.
    pub fn nowhere(&self, sees: &Sees, words: &[&str]) -> Result<Vec<String>, Error> {
        todo!()
    }
    /// The chats, the newest first, also those whose text isn't kept.
    pub fn chats(&self, sees: &Sees, filter: &Filter, skip: usize, most: usize) -> Result<Vec<Row>, Error> {
        todo!()
    }
    /// A copy of the chats and pieces that they may see, for SQL that somebody wrote. The newest chats, and whether there are more.
    pub fn snapshot(&self, sees: &Sees, only: Option<(Harness, &str)>, most: usize, limits: QueryLimits) -> Result<(Snapshot, bool), Error> {
        todo!()
    }
}
