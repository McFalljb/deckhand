//! Which earlier changes still have something of what is purged: nothing of it stays anywhere in the ledger.
//!
//! It goes back in time from the change that purged. A place is followed through everything that was there, and a thing that was moved to
//! where it was before, also if it was moved into a folder that is followed. Of a file with lines only the one line is followed, through each of its versions, and after a time in which it was
//! gone. The other lines of that file are nobody's business here, so they can still be undone.

use std::collections::BTreeSet;

use deckhand_protocol::{id::ChangeId, text::Sha256};

use super::{Ledger, Piece, is_within};
use crate::model::{Model, place::Place};

struct Trace {
    /// Where all of it is, at the time that this has come to. Nowhere: before that it is somebody else's.
    at: BTreeSet<Place>,
    line: Option<Line>,
}
struct Line {
    /// Its text at that time. `None`: the line wasn't there.
    now: Option<Sha256>,
    /// The text that it had when it came.
    came_as: Option<Sha256>,
    /// All that it ever had.
    texts: BTreeSet<Sha256>,
}

/// The change itself is among them.
pub(super) fn of(model: &Model, id: ChangeId) -> BTreeSet<ChangeId> {
    let changes = &model[Ledger].changes;
    let mut all = BTreeSet::from([id]);
    let row = changes.get(&id).expect("it is done");
    for part in &row.parts {
        let mut texts = BTreeSet::new();
        // (twice: an older text that it had can be in a newer change, as that of another line)
        for _ in 0..2 {
            let Some(mut trace) = Trace::of(part, &texts) else { break };
            for (id, other) in changes.iter().rev().skip_while(|(its, _)| **its >= id).filter(|(_, other)| !other.is_under_way()) {
                // (all parts, also after the first that is about it)
                if other.parts.iter().rev().filter(|part| trace.meets(part)).count() > 0 {
                    all.insert(*id);
                }
            }
            texts = trace.line.map(|line| line.texts).unwrap_or_default();
        }
    }
    all
}
impl Trace {
    fn of(part: &Piece, texts: &BTreeSet<Sha256>) -> Option<Self> {
        let (at, line) = match part {
            Piece::Whole { at, .. } | Piece::Moved { to: at, .. } => (at, None),
            Piece::Line { at, was, is, .. } => (at, Some(Line { now: *was, came_as: *is, texts: texts.iter().chain(was).chain(is).copied().collect() })),
            Piece::Choice { .. } => return None,
        };
        Some(Self { at: BTreeSet::from([at.clone()]), line })
    }
    /// Whether that earlier part has something of it. Then this goes on from before that part.
    fn meets(&mut self, part: &Piece) -> bool {
        match (part, &mut self.line) {
            // (nothing of it is kept, but it says where to go on)
            (Piece::Moved { from, to, .. }, _) => {
                let before = |at: &Place| match to.way_to(at) {
                    Some(way) => vec![from.inside(way)],
                    None if is_within(at, to) => vec![Some(at.clone()), Some(from.clone())],
                    None if is_within(from, at) => vec![],
                    None => vec![Some(at.clone())],
                };
                self.at = self.at.iter().flat_map(before).flatten().collect();
                false
            }
            (Piece::Line { at: there, was, is, .. }, Some(line)) if self.at.contains(there) => {
                let is_its = if line.now.is_some() { *is == line.now } else { is.is_none() && was.is_some() && *was == line.came_as };
                if is_its {
                    line.came_as = if was.is_none() { *is } else { line.came_as };
                    line.now = *was;
                    line.texts.extend(was);
                }
                is_its || was.iter().chain(is).any(|text| line.texts.contains(text))
            }
            (Piece::Line { .. }, Some(_)) => false,
            (Piece::Whole { at: there, .. } | Piece::Line { at: there, .. }, _) => self.at.iter().any(|at| is_within(there, at) || is_within(at, there)),
            (Piece::Choice { .. }, _) => false,
        }
    }
}
