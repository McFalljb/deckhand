//! What of a chat is found by its words: all that was said, and of what was called what `calls` keeps. Every text is looked at whole
//! for secrets, and cut into pieces only then.

use super::{Harness, Part, Reader, What, calls, hidden, parse};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Bytes of a piece, at most.
pub const PIECE: usize = 2000;
/// Calls that wait for what comes of them. An agent has far fewer at a time, so any more than this never ended.
const WAITING: usize = 256;

/// A text that is found by its words. Its secrets are gone already.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Piece {
    pub what: Said,
    pub turn: u32,
    /// Seconds since 1970.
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

/// Takes the pieces out of a chat as it is read. It can be stored after any line ([`Indexer::state`]) and go on with the next one.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Indexer {
    reader: Reader,
    /// By their id. `None`: one of which nothing is kept.
    waiting: BTreeMap<String, Option<calls::Kept>>,
    failed_calls: u32,
}
impl Indexer {
    pub fn new(harness: Harness, written: i64) -> Self {
        Self { reader: Reader::new(harness, written), waiting: BTreeMap::new(), failed_calls: 0 }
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
    pub fn failed_calls(&self) -> u32 {
        self.failed_calls
    }

    pub fn line(&mut self, line: &[u8], pieces: &mut Vec<Piece>) {
        let Some(line) = parse(line) else { return };
        let Self { reader, waiting, failed_calls } = self;
        reader.read(&line, &mut |Part { turn, at, what }| match what {
            What::Said { by_user, text } => {
                let what = if by_user { Said::ByUser } else { Said::ByAgent };
                pieces.extend(cut(&hidden(&text)).map(|text| Piece { what, turn, at, text: text.into() }));
            }
            What::Call(call) if !call.id.is_empty() => {
                if waiting.len() >= WAITING {
                    waiting.clear();
                }
                waiting.insert(call.id.into(), calls::kept(&call));
            }
            What::Call(_) => {}
            What::Outcome { tool, outcome } => {
                let (failed, found) = calls::came(waiting.remove(outcome.id), tool, &outcome);
                *failed_calls += u32::from(failed);
                pieces.extend(found.map(|text| Piece { what: Said::Call, turn, at, text }));
            }
        });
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
