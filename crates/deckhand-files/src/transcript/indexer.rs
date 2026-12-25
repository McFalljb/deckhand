//! What of a chat is found by its words: all that was said, and of what was called what `calls` keeps. Every text is looked at whole
//! for secrets, and cut into pieces only then.

use super::{Clean, Harness, Helper, Part, Reader, What, calls, hash, parse};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Bytes of a piece, at most.
pub const PIECE: usize = 2000;
/// A text that is found by its words.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Piece {
    pub what: Said,
    pub turn: u32,
    /// Seconds since 1970.
    pub at: i64,
    pub text: Clean,
    /// It is of the open end of the file ([`Indexer::with_open_end`]): what is read next comes in place of all of these.
    pub is_open: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Said {
    ByUser,
    ByAgent,
    /// What a program was called with, and what came of it.
    Call,
}

/// Takes the pieces out of a chat as it is read. It can be stored after any line ([`Indexer::state`]) and go on with the next one.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Indexer {
    reader: Reader,
    /// By a hash of their id. `None`: one of which nothing is kept.
    waiting: BTreeMap<u64, Option<calls::Kept>>,
}
impl Indexer {
    /// As for [`Reader::new`].
    pub fn new(harness: Harness, written: i64, helper: Option<&Helper>) -> Self {
        Self { reader: Reader::new(harness, written, helper), waiting: BTreeMap::new() }
    }
    pub fn state(&self) -> String {
        serde_json::to_string(self).expect("it is plain data")
    }
    /// `None`: another version of Deckhand wrote it, so the chat is to be read anew.
    pub fn of_state(state: &str) -> Option<Self> {
        serde_json::from_str(state).ok()
    }
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Takes in the next line, without its end.
    pub fn line(&mut self, line: &[u8], pieces: &mut Vec<Piece>) {
        let Self { reader, waiting } = self;
        reader.line(line, &mut |Part { turn, at, what }| match what {
            What::Said { by_user, text } => {
                let what = if by_user { Said::ByUser } else { Said::ByAgent };
                pieces.extend(cut(&Clean::of(&text)).map(|text| Piece { what, turn, at, text: text.into(), is_open: false }));
            }
            What::Call(call) if !call.id.is_empty() => {
                if waiting.len() >= calls::WAITING {
                    waiting.clear();
                }
                waiting.insert(hash(call.id), calls::kept(&call));
            }
            What::Call(_) => {}
            What::Outcome { tool, outcome, failed } => {
                let call = waiting.remove(&hash(outcome.id)).unwrap_or_else(|| calls::unknown(tool));
                let found = call.and_then(|call| calls::came(call, &outcome, failed));
                pieces.extend(found.map(|text| Piece { what: Said::Call, turn, at, text, is_open: false }));
            }
        });
    }

    /// The end of a file that isn't the end of a line. If it is whole all the same, this is what is known with it, and its pieces.
    ///
    /// Its program may go on there. So it is this one that is stored and goes on, from the end of the last line that has one, and not what
    /// comes from here.
    pub fn with_open_end(&self, rest: &[u8]) -> Option<(Self, Vec<Piece>)> {
        parse(rest)?;
        let (mut with, mut pieces) = (self.clone(), vec![]);
        with.line(rest, &mut pieces);
        pieces.iter_mut().for_each(|piece| piece.is_open = true);
        Some((with, pieces))
    }
}

/// Parts of at most [`PIECE`] bytes, between words where there are any.
fn cut(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let most = rest.floor_char_boundary(PIECE);
        let space = (most < rest.len()).then(|| rest[..most].rfind(char::is_whitespace)).flatten().filter(|at| *at > PIECE / 2);
        let part;
        (part, rest) = rest.split_at(space.unwrap_or(most));
        (!part.is_empty()).then_some(part)
    })
}
