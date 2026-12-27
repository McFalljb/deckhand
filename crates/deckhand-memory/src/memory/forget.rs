//! What was forgotten. **Its text isn't here,** only a print of it: how long it is, a sum that can be rolled over another text, and its
//! SHA-256. So it is known again, also in the middle of a longer text, and nobody can read it here.
//! (Its undo needs the note itself: that is in `Replaced` until the ledger lets go of the change, and nobody is shown it.)
//!
//! It goes by whose the note was. Another project may have written down the same by itself: that one stays, and nobody there is told that
//! somebody else has forgotten it. A row goes only with the undo of the very change that made it.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{ChangeId, MachineId, NoteId, TimelineId},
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
/// Suffix for a note whose text changed since an earlier import and therefore stands beside the older copy.
const CHANGED_SEP: &str = ".c";
const CHANGED_HEX: usize = 12;
const CHANGED_BASE_MAX: usize = 128 - CHANGED_SEP.len() - CHANGED_HEX;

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

fn truncated_base(id: &NoteId) -> &str {
    let raw = id.local.as_str();
    &raw[..raw.len().min(CHANGED_BASE_MAX)]
}
fn split_derived(id: &NoteId) -> Option<&str> {
    let (base, suffix) = id.local.as_str().rsplit_once(CHANGED_SEP)?;
    (!base.is_empty() && suffix.len() == CHANGED_HEX && suffix.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then_some(base)
}
/// Deterministic id for a note that came in again with changed text and therefore stands beside the older one.
/// Always the same id for the same `(id, folded(text))`.
pub fn changed_note_id(id: &NoteId, text: &str) -> NoteId {
    let mut hasher = sha2::Sha256::new();
    hasher.update(id.to_string().as_bytes());
    hasher.update([0]);
    hasher.update(folded(text).as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..CHANGED_HEX / 2].iter().map(|byte| format!("{byte:02x}")).collect();
    let named = NoteId::named(&format!("{}{CHANGED_SEP}{hex}", truncated_base(id))).expect("derived note id is valid");
    match id.machine {
        Some(machine) => NoteId::on(machine, named.local),
        None => named,
    }
}
/// Whether `child` is a changed-text copy derived from `parent`, so forgetting `parent` counts for `child` too.
pub(super) fn is_derived_from(child: &NoteId, parent: &NoteId) -> bool {
    child.machine == parent.machine && split_derived(child).is_some_and(|base| base == truncated_base(parent))
}

/// Indexed forgotten fingerprints and note ids for bulk imports without rescanning the whole table per note.
pub struct Prints {
    entries: BTreeMap<TimelineId, BTreeMap<u32, BTreeSet<ChangeId>>>,
    notes: BTreeSet<NoteId>,
    derived_bases: BTreeSet<(Option<MachineId>, String)>,
    global: BTreeMap<usize, BTreeMap<u64, Vec<Print>>>,
    scoped: Vec<(Whose, Print)>,
    for_owner: BTreeMap<Owner, BTreeMap<usize, BTreeMap<u64, Vec<Print>>>>,
}
impl Prints {
    pub(super) fn of(memory: &Memory) -> Self {
        let mut out = Self { entries: BTreeMap::new(), notes: BTreeSet::new(), derived_bases: BTreeSet::new(), global: BTreeMap::new(), scoped: vec![], for_owner: BTreeMap::new() };
        for (change, row) in memory.forgotten.iter() {
            if let Some((id, number)) = &row.entry {
                out.entries.entry(id.clone()).or_default().entry(*number).or_default().insert(*change);
            }
            if let Some(note) = &row.note {
                out.derived_bases.insert((note.machine, truncated_base(note).into()));
                out.notes.insert(note.clone());
            }
            if let Some(print) = row.text {
                match &row.owner {
                    None => out.global.entry(print.bytes as usize).or_default().entry(print.sum).or_default().push(print),
                    Some(whose) => out.scoped.push((whose.clone(), print)),
                }
            }
        }
        out
    }
    pub(super) fn has_note(&self, note: &NoteId) -> bool {
        self.notes.contains(note) || split_derived(note).is_some_and(|base| self.derived_bases.contains(&(note.machine, base.into())))
    }
    pub fn has_entry(&self, id: &TimelineId, number: u32) -> bool {
        self.entries.get(id).is_some_and(|entries| entries.contains_key(&number))
    }
    /// Imported changes have no undo here. Keep the number, not the words or any summary made from them.
    pub fn redact(&self, id: &TimelineId, entries: &mut [timeline::Entry], blocks: &mut BTreeMap<timeline::Span, timeline::Block>) {
        let Some(gone) = self.entries.get(id) else { return };
        let length = entries.len() as u32;
        for (&number, changes) in gone.range(..length) {
            let entry = &mut entries[number as usize];
            entry.text.clear();
            entry.gone_by.extend(changes);
            for span in timeline::Span::entry(number).above(length) {
                if let Some(block) = blocks.get_mut(&span)
                    && block.summary.take().is_some()
                {
                    block.rev = block.rev.saturating_add(1);
                }
            }
        }
    }
    pub fn matches_text(&mut self, owner: &Owner, text: &str) -> bool {
        let bytes = folded(text).into_bytes();
        if says_in_index(&bytes, &self.global) {
            return true;
        }
        if self.scoped.is_empty() {
            return false;
        }
        let whose = Whose::Of(owner.clone());
        let scoped = &self.scoped;
        let by_len = self.for_owner.entry(owner.clone()).or_insert_with(|| {
            let mut index: BTreeMap<usize, BTreeMap<u64, Vec<Print>>> = BTreeMap::new();
            for (its, print) in scoped {
                if counts_for_owner(its, &whose) {
                    index.entry(print.bytes as usize).or_default().entry(print.sum).or_default().push(*print);
                }
            }
            index
        });
        says_in_index(&bytes, by_len)
    }
}
fn counts_for_owner(its: &Whose, whose: &Whose) -> bool {
    match (its, whose) {
        (Whose::Of(its), Whose::Of(owner)) => its.is_for(owner) || owner.is_for(its),
        (Whose::Of(its), Whose::Atlas) => *its == Owner::Everyone,
        (Whose::Atlas, whose) => *whose == Whose::Atlas,
    }
}
fn says_in_index(text: &[u8], by_len: &BTreeMap<usize, BTreeMap<u64, Vec<Print>>>) -> bool {
    for (&length, by_sum) in by_len.range(..=text.len()) {
        if !(length == text.len() || length >= WITHIN_FROM && length < text.len()) {
            continue;
        }
        for (at, sum) in sums(text, length) {
            if let Some(prints) = by_sum.get(&sum) {
                let digest = sha2::Sha256::digest(&text[at..at + length]);
                if prints.iter().any(|print| print.hash.0[..] == digest[..]) {
                    return true;
                }
            }
        }
    }
    false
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
    /// Snapshot after all fingerprints have been brought in, before translating any text.
    pub fn index(model: &Model) -> Result<Prints, Refusal> {
        Ok(Prints::of(model[Memory].is_readable()?))
    }
    /// For whom it was forgotten, and for whoever gets theirs or gives them their own.
    pub(super) fn counts_for(&self, whose: &Whose) -> bool {
        self.owner.as_ref().is_none_or(|its| counts_for_owner(its, whose))
    }
    fn matches_note(&self, id: &NoteId, owner: &Owner, text: &str, error: Option<&str>) -> bool {
        let same_id = self.note.as_ref().is_some_and(|gone| gone == id || is_derived_from(id, gone));
        if same_id {
            return true;
        }
        if !self.counts_for(&Whose::Of(owner.clone())) {
            return false;
        }
        self.text.is_some_and(|print| says_one_of(text, [print].into_iter()) || error.is_some_and(|err| says_one_of(err, [print].into_iter())))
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
        self.forgotten.iter().any(|(_, it)| it.note.as_ref().is_some_and(|gone| gone == note || is_derived_from(note, gone)))
    }
}

// ---- what others use

/// Every forgotten fingerprint currently stored, so another import can carry them forward without needing the original text.
pub fn forgotten(model: &Model) -> Result<impl Iterator<Item = &Forgotten>, Refusal> {
    Ok(model[Memory].is_readable()?.forgotten.iter().map(|(_, it)| it))
}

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
fn purge_history(memory: &mut Memory, row: &Forgotten) {
    let gone: Vec<_> = memory.history.iter().filter(|(id, it)| row.matches_note(id, &it.owner, &it.text, it.error.as_deref())).map(|(id, _)| id.clone()).collect();
    for id in gone {
        memory.history.remove(&id);
    }
}

/// Takes this note away, for good. In this very unit nobody finds it any more, and nobody can save it again. `undoes`: the undo that had
/// brought it back.
pub(super) fn forgets(cx: &mut Cx<'_>, id: &NoteId, note: &Note, undoes: Option<ChangeId>) -> ChangeId {
    let change = writes(cx, "forgotten", id, None, undoes, false);
    let row = Forgotten { owner: Some(Whose::Of(note.owner.clone())), text: Print::of(&folded(&note.text)), note: Some(id.clone()), entry: None };
    cx.model[Memory].forgotten.insert(change, row.clone());
    purge_history(&mut cx.model[Memory], &row);
    let derived: Vec<_> = cx.model[Memory].notes.iter().filter(|(other, _)| is_derived_from(other, id)).map(|(other, it)| (other.clone(), it.clone())).collect();
    for (other, it) in derived {
        forgets(cx, &other, &it, None);
    }
    timeline::forget::forgotten(cx, change);
    cx.tell(News::Forgotten(change));
    change
}
/// Carries an existing forgotten fingerprint row into this store without needing its original plaintext.
/// Takes away any active or archived notes that match it, and notifies timelines.
pub fn brings_forgotten_row(cx: &mut Cx<'_>, row: Forgotten) {
    if row.text.is_none() && row.note.is_none() && row.entry.is_none() || cx.model[Memory].forgotten.iter().any(|(_, it)| *it == row) {
        return;
    }
    let said: Vec<_> = cx.model[Memory].notes.iter().filter(|(id, it)| row.matches_note(id, &it.owner, &it.text, it.error.as_deref())).map(|(id, it)| (id.clone(), it.clone())).collect();
    for (id, it) in &said {
        if cx.model[Memory].notes.get(id).is_some() {
            forgets(cx, id, it, None);
        }
    }
    purge_history(&mut cx.model[Memory], &row);
    // (it has a number of its own, as if somebody had just done it)
    let number = cx.new_id();
    cx.model[Memory].forgotten.insert(number, row);
    timeline::forget::forgotten(cx, number);
    cx.tell(News::Forgotten(number));
    cx.lasts();
}
/// This is forgotten for everybody, by whoever brings notes in: its text, the note that it was, or both. That comes before the first note, and
/// takes away what says it by then.
pub fn brings_forgotten(cx: &mut Cx<'_>, text: &str, note: Option<NoteId>) {
    brings_forgotten_row(cx, Forgotten { owner: None, text: Print::of(&folded(text)), note, entry: None });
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
