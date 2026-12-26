//! What was forgotten. **Its text isn't here,** only a print of it: how long it is, a sum that can be rolled over another text, and its
//! SHA-256. So it is known again, also in the middle of a longer text, and nobody can read it here.
//!
//! | When | How it stands |
//! |---|---|
//! | The unit in which the change of the file begins | `Begun`: nobody finds or saves it from now on, wherever the change is |
//! | It is done | `Forgotten` |
//! | It broke off and went back, or the core was killed before it began | gone |
//! | The user undoes it | `Lifted`. If they undo that, too, it is forgotten again |
//!
//! It goes by whose the note was. Another project may have written down the same by itself: that one stays, and nobody there is told that
//! somebody else has forgotten it.

use std::collections::BTreeMap;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{ChangeId, NoteId},
    text::Sha256,
};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{Memory, Owner, scan::on_one_line};
use crate::{
    engine::{Cx, UnitNo},
    ledger,
    model::Model,
};

/// In bytes. One that is shorter says nothing, and from the second one on it is also found within a longer text.
const COUNTS_FROM: usize = 3;
const WITHIN_FROM: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forgotten {
    /// `None`: whoever's it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<Owner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<Print>,
    /// The notes that it was: an import passes them over, whatever they say by then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notes: Vec<NoteId>,
    stands: Stands,
    /// The change that says so. `None`: none does any more, or it was brought in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<ChangeId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stands {
    Begun,
    Forgotten,
    Lifted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Print {
    bytes: u32,
    sum: u64,
    hash: Sha256,
}
impl Print {
    /// `None`: it is too short to count.
    fn of(folded: &str) -> Option<Self> {
        let bytes = folded.as_bytes();
        (bytes.len() >= COUNTS_FROM).then(|| Self { bytes: bytes.len() as u32, sum: bytes.iter().fold(0, |sum, byte| rolled(sum, *byte)), hash: Sha256(sha2::Sha256::digest(bytes).into()) })
    }
}

// ---- the sum: the bytes as digits of a number, modulo a prime
const PRIME: u64 = (1 << 61) - 1;
const BASE: u64 = 1_000_003;
fn times(one: u64, other: u64) -> u64 {
    (u128::from(one) * u128::from(other) % u128::from(PRIME)) as u64
}
fn rolled(sum: u64, byte: u8) -> u64 {
    (times(sum, BASE) + u64::from(byte) + 1) % PRIME
}
/// The sum of each run of so many bytes, with where it begins.
fn sums(text: &[u8], length: usize) -> impl Iterator<Item = (usize, u64)> {
    let first = (1..length).fold(1, |power, _| times(power, BASE));
    let mut sum = 0;
    text.iter().enumerate().filter_map(move |(at, byte)| {
        if at >= length {
            sum = (sum + PRIME - times(first, u64::from(text[at - length]) + 1)) % PRIME;
        }
        sum = rolled(sum, *byte);
        (at + 1 >= length).then(|| (at + 1 - length, sum))
    })
}

/// As texts are compared: on one line, without the bullet, and in small letters.
pub fn folded(text: &str) -> String {
    on_one_line(text).chars().filter_map(|letter| letter.to_lowercase().next()).collect()
}

impl Memory {
    /// Whether this very text of theirs was forgotten. So nobody finds it, wherever it stands: also while its line is still there, and if
    /// somebody has put the file back.
    pub(super) fn is_hidden(&self, owner: &Owner, text: &str) -> bool {
        let is_theirs = |it: &Forgotten| it.stands != Stands::Lifted && it.owner.as_ref().is_none_or(|its| its == owner);
        let mut all = self.forgotten.iter().filter(|(_, it)| is_theirs(it)).filter_map(|(_, it)| it.text).peekable();
        all.peek().is_some() && Print::of(&folded(text)).is_some_and(|print| all.any(|its| its == print))
    }
    /// **The one place that says whether a text may be saved as theirs:** for a new note, another text, a move and an import. Refused is what
    /// somebody would find again for whom it was forgotten, also within a longer text.
    pub(super) fn may_be_saved(&self, owner: &Owner, text: &str) -> Result<(), Refusal> {
        if self.forgotten.has_unread() {
            return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written down here what was forgotten. This one can't read that, so it saves no notes."));
        }
        let text = folded(text).into_bytes();
        let counts = |it: &Forgotten| it.stands != Stands::Lifted && it.owner.as_ref().is_none_or(|its| its.is_for(owner) || owner.is_for(its));
        let mut by_length: BTreeMap<usize, Vec<Print>> = BTreeMap::new();
        let prints = self.forgotten.iter().filter(|(_, it)| counts(it)).filter_map(|(_, it)| it.text);
        prints.for_each(|print| by_length.entry(print.bytes as usize).or_default().push(print));
        let is_there = |(length, prints): (&usize, &Vec<Print>)| {
            let is_one = |(at, sum): (usize, u64)| prints.iter().any(|print| print.sum == sum && print.hash.0[..] == sha2::Sha256::digest(&text[at..at + length])[..]);
            (*length == text.len() || *length >= WITHIN_FROM && *length < text.len()) && sums(&text, *length).any(is_one)
        };
        if by_length.iter().any(is_there) {
            return Err(Refusal::new(ErrorCode::Forgotten, "The user has had this forgotten, or something that this text says again."));
        }
        Ok(())
    }

    /// In the unit in which the change begins that takes them out of their files.
    pub(super) fn begins_to_forget(&mut self, change: ChangeId, owner: &Owner, text: &str, notes: Vec<NoteId>) {
        let row = Forgotten { owner: Some(owner.clone()), text: Print::of(&folded(text)), notes, stands: Stands::Begun, by: Some(change) };
        assert!(self.forgotten.insert(change, row).is_none(), "{change} forgets two things");
    }
    pub(super) fn heard_of(&mut self, news: &ledger::News, at: UnitNo) {
        // (whoever has read notes before this reads them again)
        self.changed.insert((), at);
        match news {
            ledger::News::Changed(id) => self.stands_anew(*id, |it| it.stands = if it.stands == Stands::Begun { Stands::Forgotten } else { it.stands }),
            ledger::News::WentBack(id) => drop(self.forgotten.remove_each(|_, it| it.by == Some(*id) && it.stands == Stands::Begun)),
            // (an undo can be undone, and what it says then is the other way round)
            ledger::News::Undone { change, by } => self.stands_anew(*change, |it| {
                it.stands = if it.stands == Stands::Lifted { Stands::Forgotten } else { Stands::Lifted };
                it.by = *by;
            }),
        }
    }
    fn stands_anew(&mut self, by: ChangeId, how: impl Fn(&mut Forgotten)) {
        self.forgotten.change_each(|_, it| {
            if it.by == Some(by) {
                how(it)
            }
        });
    }
}

/// This is forgotten for everybody, by whoever brings notes in: its text, the note that it was, or both. That comes before the first note.
pub fn brings_forgotten(cx: &mut Cx<'_>, text: &str, note: Option<NoteId>) {
    let row = Forgotten { owner: None, text: Print::of(&folded(text)), notes: note.into_iter().collect(), stands: Stands::Forgotten, by: None };
    if (row.text.is_some() || !row.notes.is_empty()) && !cx.model.memory.forgotten.iter().any(|(_, it)| *it == row) {
        // (it has a number of its own, as if somebody had just done it)
        let number = cx.new_id();
        cx.model.memory.forgotten.insert(number, row);
    }
}

/// Whether a note may be brought in as theirs: neither its text nor the note itself, by its id, was forgotten.
pub fn may_be_brought_in(model: &Model, owner: &Owner, note: &NoteId, text: &str) -> Result<(), Refusal> {
    if model.memory.forgotten.iter().any(|(_, it)| it.stands != Stands::Lifted && it.notes.contains(note)) {
        return Err(Refusal::new(ErrorCode::Forgotten, "The user has had this note forgotten."));
    }
    model.memory.may_be_saved(owner, text)
}

/// What the core before this one had begun and never got to: nothing of the change is stored, so nothing was forgotten. And what was lifted by
/// something that nobody can undo any more says nothing.
pub(super) fn start(cx: &mut Cx<'_>) {
    let is_known = |it: &Forgotten| it.by.is_some_and(|by| ledger::is_there(cx.model, by));
    let gone: Vec<_> = cx.model.memory.forgotten.iter().filter(|(_, it)| it.stands != Stands::Forgotten && !is_known(it)).map(|(id, _)| *id).collect();
    gone.iter().for_each(|id| drop(cx.model.memory.forgotten.remove(id)));
}
pub(super) fn check(model: &Model) {
    for (id, it) in model.memory.forgotten.iter() {
        assert!(it.text.is_some() || !it.notes.is_empty(), "{id} says nothing of what was forgotten");
        let is_begun = it.by.is_some_and(|by| ledger::is_there(model, by) || ledger::is_at_work(model, by));
        assert!(it.stands != Stands::Begun || is_begun, "{id} is about to be forgotten, and nobody is at it");
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn texts_are_compared_without_what_nobody_means() {
        for (text, is) in [("  - Use\u{a0}PNPM,\n not  npm ", "use pnpm, not npm"), ("ÄÖ İ", "äö i"), ("-x", "-x"), ("- ", "-")] {
            assert_eq!(folded(text), is);
        }
        assert!(Print::of("ab").is_none() && Print::of("abc").is_some());
    }

    proptest! {
        #[test]
        fn it_is_found_wherever_it_stands_and_nowhere_else(before in "[abé ]{0,12}", it in "[abé ]{3,14}", after in "[abé ]{0,12}", other in "[abé ]{0,40}") {
            let print = Print::of(&it).unwrap();
            for text in [format!("{before}{it}{after}"), other] {
                let found = sums(text.as_bytes(), it.len()).filter(|(_, sum)| *sum == print.sum).map(|(at, _)| at).collect::<Vec<_>>();
                let is = (0..=text.len().saturating_sub(it.len())).filter(|at| text.as_bytes()[*at..].starts_with(it.as_bytes())).collect::<Vec<_>>();
                prop_assert_eq!(found, is);
            }
        }
    }
}
