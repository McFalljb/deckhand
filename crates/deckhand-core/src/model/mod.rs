//! What Deckhand knows: one value, and what the engine asks of each part of it.

pub mod place;
pub mod rows;

use deckhand_holder_wire::Moment;

use crate::engine::{Cx, Now};
pub use crate::tables::{Model, News};
use rows::{Change, State};

/// What the engine asks of a domain. All of it may be left out.
#[allow(unused_variables, reason = "the names say what each is given")]
pub trait Domain: State {
    /// The core has read its store, and nobody is connected yet.
    fn start(cx: &mut Cx<'_>) {}
    /// Something happened in a domain that this one uses. In the same turn, after the handler.
    fn hear(cx: &mut Cx<'_>, news: &News) {}
    /// When it wants to be woken, worked out from what it knows. `due` is called then, in a unit of its own.
    fn next(&self, now: Now) -> Option<Moment> {
        None
    }
    fn due(cx: &mut Cx<'_>) {}
    /// Its invariants. After every turn of every test.
    fn check(model: &Model) {}
}

impl Model {
    pub(crate) fn is_touched(&self) -> bool {
        self.tables().iter().any(|table| table.touched())
    }
    /// Whether all that was changed can be taken back.
    pub(crate) fn can_undo(&self) -> bool {
        self.tables().iter().all(|table| table.can_undo() || !table.touched())
    }
    pub(crate) fn undo(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.undo());
    }
    /// What the store lacks.
    pub(crate) fn owed(&self) -> Vec<Change> {
        let mut owed = vec![];
        self.tables().iter().for_each(|table| table.owed(&mut owed));
        owed
    }
    pub(crate) fn owes(&self) -> bool {
        !self.owed().is_empty()
    }
    /// What was changed stays, and the next commit stores it.
    pub(crate) fn owe(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.owe());
    }
    pub(crate) fn paid(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.paid());
    }
    pub(crate) fn settle(&mut self) {
        self.tables_mut().iter_mut().for_each(|table| table.settle());
    }
}
