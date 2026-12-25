//! What is in effect, the long way: from all changes, one after the other, each time anew. The ledger writes down what lies over what instead
//! (`Row::over`), and `change::check` asks after everything that is done here whether both say the same.

use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::ffi::OsStrExt,
};

use deckhand_protocol::id::ChangeId;

use crate::{
    ledger::{Piece, Row, Stands, undo::Part},
    model::{Model, place::Place},
};

/// Those that nothing later covers, by what they are about.
#[derive(Default)]
struct Top<'a> {
    places: BTreeMap<&'a Place, BTreeSet<Part>>,
    choices: BTreeMap<&'a str, BTreeSet<Part>>,
}
impl<'a> Top<'a> {
    fn add(&mut self, id: Part, part: &'a Piece) {
        part.places().for_each(|at| _ = self.places.entry(at).or_default().insert(id));
        if let Piece::Choice { what, .. } = part {
            self.choices.entry(what.as_str()).or_default().insert(id);
        }
    }
    fn take(&mut self, id: Part, part: &'a Piece) {
        part.places().for_each(|at| _ = self.places.get_mut(at).map(|its| its.remove(&id)));
        if let Piece::Choice { what, .. } = part {
            self.choices.get_mut(what.as_str()).map(|its| its.remove(&id));
        }
    }
    /// All that can be about the same.
    fn near(&self, part: &Piece) -> BTreeSet<Part> {
        let mut near = BTreeSet::new();
        for at in part.places() {
            let begins = |other: &Place| other.path().as_os_str().as_bytes().starts_with(at.path().as_os_str().as_bytes());
            let above = std::iter::successors(at.folder(), Place::folder).filter_map(|at| self.places.get(&at));
            let within = self.places.range::<Place, _>(at..).take_while(|(other, _)| begins(other)).map(|(_, its)| its);
            near.extend(above.chain(within).flatten());
        }
        if let Piece::Choice { what, .. } = part {
            near.extend(self.choices.get(what.as_str()).into_iter().flatten());
        }
        near
    }
}
/// The parts that nothing later covers. An undo takes away what it undid, and whatever that had covered shows again.
pub fn in_effect(model: &Model) -> BTreeSet<Part> {
    let changes = &model.ledger.changes;
    let its = |(id, n): Part| &changes.get(&id).expect("it is one of them").parts[n as usize];
    let (mut top, mut covered) = (Top::default(), BTreeMap::<ChangeId, BTreeSet<Part>>::new());
    // (a choice can be undone by a command that writes no change: `by`)
    for (id, row) in changes.iter().filter(|(_, row)| !row.is_under_way() && row.stands != (Stands::Undone { by: None })) {
        let mut under = BTreeSet::new();
        for part in &row.parts {
            under.extend(top.near(part).into_iter().filter(|other| part.covers(its(*other))));
        }
        under.iter().for_each(|other| top.take(*other, its(*other)));
        for other in row.undoes.and_then(|of| covered.remove(&of)).unwrap_or_default() {
            top.add(other, its(other));
        }
        covered.insert(*id, under);
        (0..).zip(&row.parts).for_each(|(n, part)| top.add((*id, n), part));
    }
    let all = top.places.into_values().chain(top.choices.into_values()).flatten();
    all.filter(|(id, _)| matches!(changes.get(id), Some(Row { stands: Stands::Done, .. }))).collect()
}
