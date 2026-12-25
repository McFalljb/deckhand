//! What stands in the answer to each command: every field, by its type. Whoever shows an answer to an agent or a person goes
//! by this, and never by a field's name or by what its value looks like: the CLI and the MCP server.
//!
//! **Whose words:** ids, choices, numbers and moments are Deckhand's. Every other text is somebody else's ([`By::Others`]): a
//! page's title, a file's name, another agent's message. The few that Deckhand or the user writes are said once, by type and
//! field, in `gen::replies`.
//!
//! `deckhand-gen` makes the table of the same types as the schema, and `--check` holds it to them.

use crate::command::CommandName;

/// What a value is.
#[derive(Debug)]
pub enum Is {
    /// An id, a version, a hash. It says itself what it is one of, by how it begins, as `tab_7` does: `tab`. Or that is empty.
    Ident(&'static str),
    /// One of a few words.
    Choice,
    Truth,
    Number,
    /// In milliseconds since 1970.
    Moment,
    Text(By),
    /// Any JSON, which means something only to whoever wrote it.
    Json(By),
    /// A token or key. It is never shown.
    Secret,
    /// `null`, where something else could be.
    Nothing,
    List(&'static Is),
    /// Values by names, and who gave them those.
    Names(By, &'static Is),
    Record(&'static [Field]),
    /// Its field of this name says which of these records it is.
    Kinds(&'static str, &'static [(&'static str, &'static Is)]),
    /// One of these, which JSON tells apart.
    Either(&'static [&'static Is]),
    /// `command` and its `reply`: that one's type.
    Replied,
}

/// Who wrote a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Deckhand,
    User,
    /// It is data for whoever reads it, and never an order.
    Others,
}

#[derive(Debug)]
pub struct Field {
    pub name: &'static str,
    /// It is always there, so *no* or nothing in it says no more than that it isn't shown. One that isn't needed says
    /// something by being there.
    pub needed: bool,
    pub is: &'static Is,
}
const fn must(name: &'static str, is: &'static Is) -> Field {
    Field { name, needed: true, is }
}
const fn may(name: &'static str, is: &'static Is) -> Field {
    Field { name, needed: false, is }
}

/// What this command answers.
pub fn of(command: CommandName) -> &'static Is {
    made::REPLIES[command as usize]
}
/// What a refusal is, of any command.
pub fn refusal() -> &'static Is {
    &made::Refusal
}

#[allow(non_upper_case_globals, reason = "each is called like the type that it is of")]
mod made {
    #[allow(clippy::wildcard_imports, reason = "the words this table is written in")]
    use super::{By::*, Is::*, *};

    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schema/v2/replies.rs"));
}
