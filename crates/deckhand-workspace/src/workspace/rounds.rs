//! When something is looked at that a worker reads again and again: a repository, and what is changed in a checkout. **Once at a time,**
//! whoever asks, and with time between two looks: what is wanted sooner is put off, and never lost.

use std::time::Duration;

use deckhand_holder_wire::Moment;

use crate::engine::UnitNo;

/// When a look began, by both clocks.
pub type Sent = (UnitNo, Moment);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rounds {
    /// The last look that is over, whatever it saw. How old an answer is, it alone says.
    pub over: Option<Sent>,
    /// The one that is under way.
    pub looks: Option<Sent>,
    /// The next one begins no sooner, whether the last found room or not.
    pub next: Moment,
    /// When somebody last said that something in it changed.
    pub changed: Option<UnitNo>,
    /// Somebody waits for a look that hasn't begun.
    pub wanted: bool,
}
impl Rounds {
    /// This look, if nobody said that something changed after it began.
    pub fn still(&self, look: Option<Sent>) -> Option<Sent> {
        look.filter(|(began, _)| self.changed.is_none_or(|changed| changed < *began))
    }
    /// The last look says how it is now, and is no older than that.
    pub fn is_new(&self, now: Moment, than: Duration) -> bool {
        self.still(self.over).is_some_and(|(_, sent)| now.since(sent) < than)
    }
    /// A look that is under way says it, if nothing changed since it began.
    pub fn want(&mut self) {
        self.wanted |= self.still(self.looks).is_none();
    }
    /// When the look may begin that somebody wants.
    pub fn next(&self) -> Option<Moment> {
        (self.wanted && self.looks.is_none()).then_some(self.next)
    }
    /// `sent`: without room it is wanted still.
    pub fn begin(&mut self, sent: Option<Sent>, next: Moment) {
        (self.looks, self.wanted, self.next) = (sent, sent.is_none(), next);
    }
    pub fn end(&mut self) {
        self.over = self.looks.take();
    }
}
