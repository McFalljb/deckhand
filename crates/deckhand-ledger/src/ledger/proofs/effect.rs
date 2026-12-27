//! What is in effect, the long way: each change with each, by what was undone. The ledger writes down what lies over what instead
//! (`Row::over`), and `change::check` asks after everything that is done here whether both say the same.

use std::collections::BTreeSet;

use deckhand_protocol::id::ChangeId;

use crate::{
    ledger::{Ledger, Row, Stands, undo::Part},
    model::Model,
};

/// The parts that nothing later covers. What an undo left is what was there before the other one: so whatever is older than that isn't covered
/// by it. An undo of an undo is as the first one was.
pub fn in_effect(model: &Model) -> BTreeSet<Part> {
    let changes = &model[Ledger].changes;
    let before = |id: ChangeId| {
        let undone: Vec<_> = std::iter::successors(Some(id), |id| changes.get(id)?.undoes).collect();
        undone.last().copied().filter(|_| undone.len() % 2 == 0)
    };
    let done: Vec<_> = changes.iter().filter(|(_, row)| row.stands == Stands::Done).map(|(id, row)| (*id, row, before(*id))).collect();
    let mut all = BTreeSet::new();
    for (id, row, _) in &done {
        let later = || done.iter().filter(|(other, _, before)| other > id && before.is_none_or(|before| before < *id));
        let is_covered = |n: usize| later().any(|(_, over, _): &(_, &Row, _)| over.parts.iter().any(|part| part.covers(&row.parts[n])));
        all.extend((0..row.parts.len()).filter(|n| !is_covered(*n)).map(|n| (*id, n as u32)));
    }
    all
}
