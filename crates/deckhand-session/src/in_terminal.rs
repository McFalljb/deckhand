//! What a terminal hears of itself. Nothing here needs a link or a system: the terminals' own crate is built for every one.

use deckhand_protocol::{
    error::Refusal,
    frame::{Grid, SnapshotFormat},
};

/// What a terminal's screen hears, in its order.
#[derive(Debug, Clone, PartialEq)]
pub enum InTerminal {
    /// It is on this link now. `is_new`: it is another program, or was forgotten: drop all that is shown. Else it goes on where it
    /// was, maybe with a picture first. `takes`: whether anything typed is taken.
    On {
        is_new: bool,
        takes: bool,
        grid: Grid,
    },
    /// The whole picture, in place of all before it.
    Picture {
        grid: Grid,
        format: SnapshotFormat,
        bytes: Vec<u8>,
    },
    Bytes(Vec<u8>),
    Size(Grid),
    /// Deckhand has typed something there: whoever scrolled back goes down.
    GoDown,
    /// So many bytes that were typed last never got to the program, and won't. `is_refused`: it didn't take them. Else it is
    /// another one now, or gone, and nobody knows.
    NotTyped {
        bytes: usize,
        is_refused: bool,
    },
    /// It can't be shown, or not any more. Whoever still wants it attaches anew.
    Gone(Refusal),
}
