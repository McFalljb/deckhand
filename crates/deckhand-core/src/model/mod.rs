//! What Deckhand knows: one value, and what the engine asks of each part of it.

pub mod place;
pub mod rows;

use deckhand_holder_wire::Moment;
use deckhand_protocol::id::ClientId;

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
    /// When it wants to be woken, worked out from what it and those below it know. `due` is called then, in a unit of its own.
    fn next(model: &Model, now: Now) -> Option<Moment> {
        None
    }
    fn due(cx: &mut Cx<'_>) {}
    /// Whether it needs a core, also with nobody there: a job that is to run tonight, web access that is on. Without anybody who
    /// does, the core ends after `limits::REST`. It is asked after every turn. Not of a program that runs: `launch` says that.
    fn keeps_awake(model: &Model, now: Now) -> bool {
        false
    }
    /// Whether it keeps something for this run of a client, who then finds it when they come back within the hour. Else, or once that
    /// is over, it hears that they have left (`links::News::Left`), and lets go of it.
    fn keeps_for(&self, client: ClientId) -> bool {
        false
    }
    /// Its invariants. After every turn of every test.
    fn check(model: &Model) {}
}

impl Model {
    pub(crate) fn is_touched(&self) -> bool {
        self.tables().iter().any(|table| table.touched())
    }
    /// Whether a domain has changed something that is stored. What the engine writes down for itself, like a question or the
    /// last id, is nothing that anybody wanted.
    pub(crate) fn has_lasting_change(&self) -> bool {
        let own = self.engine.tables();
        let is_own = |name| own.iter().any(|table| table.kept() == Some(name));
        self.tables().iter().any(|table| table.touched() && table.kept().is_some_and(|name| !is_own(name)))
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
