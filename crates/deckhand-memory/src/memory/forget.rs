//! What was forgotten. **Its text isn't here,** only a print of it: how long it is, a sum that can be rolled over another text, and its
//! SHA-256. So it is known again, also in the middle of a longer text, and nobody can read it here.
//! (Its undo needs the note itself: that is in `Replaced` until the ledger lets go of the change, and nobody is shown it.)
//!
//! It goes by whose the note was. Another project may have written down the same by itself: that one stays, and nobody there is told that
//! somebody else has forgotten it. A row goes only with the undo of the very change that made it.

use std::collections::BTreeMap;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{ChangeId, NoteId, TimelineId},
    text::Sha256,
};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{
    Memory, News, Owner, Whose,
    note::{Note, writes},
    scan::on_one_line,
    timeline,
};
use crate::{engine::Cx, model::Model};

/// In bytes. One that is shorter says nothing, and from the second one on it is also found within a longer text.
const COUNTS_FROM: usize = 3;
const WITHIN_FROM: usize = 8;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Forgotten {
    /// `None`: whoever's it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<Whose>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) text: Option<Print>,
    /// The note that it was: an import passes it over, whatever it says by then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) note: Option<NoteId>,
    /// Still identifies an entry too short for a print, even after its undo has left the ledger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) entry: Option<(TimelineId, u32)>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Print {
    bytes: u32,
    sum: u64,
    hash: Sha256,
}
impl Print {
    /// `None`: it is too short to count.
    pub(super) fn of(folded: &str) -> Option<Self> {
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

/// Whether one of these is said here: as all of it, or within it.
pub(super) fn says_one_of(text: &str, prints: impl Iterator<Item = Print>) -> bool {
    let text = folded(text).into_bytes();
    let mut by_length: BTreeMap<usize, Vec<Print>> = BTreeMap::new();
    prints.for_each(|print| by_length.entry(print.bytes as usize).or_default().push(print));
    by_length.iter().any(|(length, prints)| {
        let is_one = |(at, sum): (usize, u64)| prints.iter().any(|print| print.sum == sum && print.hash.0[..] == sha2::Sha256::digest(&text[at..at + length])[..]);
        (*length == text.len() || *length >= WITHIN_FROM && *length < text.len()) && sums(&text, *length).any(is_one)
    })
}
impl Forgotten {
    /// For whom it was forgotten, and for whoever gets theirs or gives them their own.
    pub(super) fn counts_for(&self, whose: &Whose) -> bool {
        self.owner.as_ref().is_none_or(|its| match (its, whose) {
            (Whose::Of(its), Whose::Of(owner)) => its.is_for(owner) || owner.is_for(its),
            // (of the others' Atlas can read, but its timeline is its own)
            (Whose::Of(its), Whose::Atlas) => *its == Owner::Everyone,
            (Whose::Atlas, whose) => *whose == Whose::Atlas,
        })
    }
}
impl Memory {
    /// Refused as long as there is something forgotten that nobody can read here: then nobody knows what may be told.
    pub(super) fn is_readable(&self) -> Result<&Self, Refusal> {
        let why = "A newer Deckhand has written down here what was forgotten. This one can't read that, so it neither shows nor saves any notes.";
        if self.forgotten.has_unread() { Err(Refusal::new(ErrorCode::CoreOutdated, why)) } else { Ok(self) }
    }
    /// Whether this very text of theirs was forgotten.
    pub(super) fn is_forgotten(&self, owner: &Owner, text: &str) -> bool {
        let print = Print::of(&folded(text));
        print.is_some() && self.forgotten.iter().any(|(_, it)| it.text == print && it.owner.as_ref().is_none_or(|its| matches!(its, Whose::Of(its) if its == owner)))
    }
    pub(super) fn is_forgotten_note(&self, note: &NoteId) -> bool {
        self.forgotten.iter().any(|(_, it)| it.note.as_ref() == Some(note))
    }
}

// ---- what others use

/// **The one place that says whether a text may be written down as theirs:** for a note, a move, an undo, an import and a timeline. Refused is
/// what somebody would find again for whom it was forgotten, also within a longer text.
pub fn may_be_saved(model: &Model, whose: &Whose, text: &str) -> Result<(), Refusal> {
    let all = model[Memory].is_readable()?.forgotten.iter();
    if says_one_of(text, all.filter(|(_, it)| it.counts_for(whose)).filter_map(|(_, it)| it.text)) {
        return Err(Refusal::new(ErrorCode::Forgotten, "The user has had this forgotten, or something that this text says again. Only undoing that brings it back."));
    }
    Ok(())
}
/// Whether what was forgotten by this change ([`News::Forgotten`]) is said again in a text of theirs.
pub fn is_forgotten_by(model: &Model, change: ChangeId, whose: &Whose, text: &str) -> bool {
    model[Memory].forgotten.get(&change).filter(|it| it.counts_for(whose)).is_some_and(|it| says_one_of(text, it.text.into_iter()))
}
/// Takes this note away, for good. In this very unit nobody finds it any more, and nobody can save it again. `undoes`: the undo that had
/// brought it back.
pub(super) fn forgets(cx: &mut Cx<'_>, id: &NoteId, note: &Note, undoes: Option<ChangeId>) -> ChangeId {
    let change = writes(cx, "forgotten", id, None, undoes, false);
    let row = Forgotten { owner: Some(Whose::Of(note.owner.clone())), text: Print::of(&folded(&note.text)), note: Some(id.clone()), entry: None };
    cx.model[Memory].forgotten.insert(change, row);
    timeline::forget::forgotten(cx, change);
    cx.tell(News::Forgotten(change));
    change
}
/// This is forgotten for everybody, by whoever brings notes in: its text, the note that it was, or both. That comes before the first note, and
/// takes away what says it by then.
pub fn brings_forgotten(cx: &mut Cx<'_>, text: &str, note: Option<NoteId>) {
    let row = Forgotten { owner: None, text: Print::of(&folded(text)), note, entry: None };
    if row.text.is_none() && row.note.is_none() || cx.model[Memory].forgotten.iter().any(|(_, it)| *it == row) {
        return;
    }
    let is_it = |(id, it): &(&NoteId, &Note)| row.note.as_ref() == Some(id) || row.text.is_some() && Print::of(&folded(&it.text)) == row.text;
    let said: Vec<_> = cx.model[Memory].notes.iter().filter(is_it).map(|(id, it)| (id.clone(), it.clone())).collect();
    for (id, it) in &said {
        forgets(cx, id, it, None);
    }
    // (it has a number of its own, as if somebody had just done it)
    let number = cx.new_id();
    cx.model[Memory].forgotten.insert(number, row);
    timeline::forget::forgotten(cx, number);
    cx.tell(News::Forgotten(number));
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
