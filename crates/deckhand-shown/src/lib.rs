//! From a whole revision of the core's views to what the window has to do for it: `(revision, what the window holds) → what has
//! to be done`, by whole typed ids. It draws nothing, waits for nothing and knows no link, so it is tested wherever Rust is. The
//! screens do what a [`Step`] says.
//!
//! 1. **Many revisions are one step.** [`Shown::came`] only notes that something came. [`Shown::step`] works out what is
//!    different from the step before, however often it moved in between.
//! 2. **Of another core nothing counts.** One that was started anew, or of another machine or store, can use an id again for
//!    something else. So then everything there was is gone, and everything there is came, also under the same id ([`Step::anew`]).
//!    Until its own views are here, which is after its welcome, those that there are aren't its.
//! 3. **That something is gone is no leave to throw away what the user typed.** [`Step::gone`] says what isn't there any more, and
//!    never what to do with a text.
//! 4. An answer is handed out after the step for the revision that it needs: whoever takes the news makes the step first.

mod askers;
mod live;
pub mod questions;
pub mod tabs;

use std::mem;

use deckhand_protocol::{
    hello::Welcome,
    id::{MachineId, StoreEpoch},
    number::{Count, Serial},
    view::{Replica, ViewDelta, ViewFull, ViewRev, Views, ViewsDelta},
};

pub use askers::{Askers, Trusted};
pub use live::Live;

/// Which core it is, and which run of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreIs {
    pub machine: MachineId,
    pub store: StoreEpoch,
    pub epoch: Serial,
}
impl CoreIs {
    /// For a picture of a window that has no core.
    pub fn nobodys() -> Self {
        let one = |text: &str| text.parse();
        Self { machine: one("0000000000000000").expect("it is an id"), store: "0000000000000000".parse().expect("it is one"), epoch: Serial::new(1).expect("it is one") }
    }
}
impl From<&Welcome> for CoreIs {
    fn from(welcome: &Welcome) -> Self {
        Self { machine: welcome.core.machine, store: welcome.store_epoch, epoch: welcome.core.epoch }
    }
}

/// What is different from the step before.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// It is another core than before, or the first. Nothing that was known of the one before holds.
    pub anew: bool,
    pub moved: Moved,
    pub came: Live,
    pub gone: Live,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Moved {
    /// Everything can be another: [`Shown::views`] are all there are.
    Whole,
    Part(Box<ViewsDelta>),
}

#[derive(Debug, Default)]
enum Owes {
    #[default]
    Nothing,
    /// This moved, and nothing else.
    One(Box<ViewsDelta>),
    /// More than that: it has to be compared.
    Compare,
}

/// What the window shows of the core, as of the last step.
#[derive(Debug, Default)]
pub struct Shown {
    core: Option<CoreIs>,
    copy: Replica,
    live: Live,
    steps: u64,
    owes: Owes,
    /// Whose views came whole since the last step.
    whole: Option<CoreIs>,
    recovery: Recovery,
}

impl Shown {
    /// All there is, as of the last step. Before the first it has no view at all: nobody knows what there is.
    pub fn views(&self) -> &Views {
        self.copy.views()
    }
    /// Whether anything was shown yet.
    pub fn has_views(&self) -> bool {
        self.core.is_some()
    }
    /// Whose it is.
    pub fn core(&self) -> Option<CoreIs> {
        self.core
    }
    pub fn live(&self) -> &Live {
        &self.live
    }

    /// The views of `core` moved: by this, or `None`, they came whole. Nothing is worked out yet.
    pub fn came(&mut self, core: CoreIs, moved: Option<Box<ViewsDelta>>) {
        if moved.is_none() {
            self.whole = Some(core);
        }
        self.owes = match (mem::take(&mut self.owes), moved) {
            (Owes::Nothing, Some(moved)) => Owes::One(moved),
            _ => Owes::Compare,
        };
    }

    /// What has to be done now that `core` shows `now`. `None`: nothing is different, or nobody knows yet what this core shows.
    pub fn step(&mut self, core: CoreIs, now: &Views) -> Option<Step> {
        let anew = self.core != Some(core);
        if anew && self.whole != Some(core) {
            return None;
        }
        self.whole = None;
        let owes = mem::take(&mut self.owes);
        // (which views there are is settled for each link: with others, an entry is no longer the same thing)
        let moved = if anew || self.views().there() != now.there() {
            Moved::Whole
        } else {
            Moved::Part(match owes {
                Owes::Nothing => return None,
                Owes::One(moved) => moved,
                Owes::Compare => Box::new(self.views().diff(now)?),
            })
        };
        self.core = Some(core);
        self.takes(&moved, now);

        let live = match &moved {
            Moved::Part(moved) if !Live::is_in(moved) => return Some(Step { anew, moved: Moved::Part(moved.clone()), came: Live::default(), gone: Live::default() }),
            _ => Live::of(now),
        };
        let before = mem::replace(&mut self.live, live);
        let (came, gone) = if anew { (self.live.clone(), before) } else { (self.live.without(&before), before.without(&self.live)) };
        self.recovery.sees(anew, self.views().recoverable.as_ref().map_or(0, |all| all.0.len()));
        Some(Step { anew, moved, came, gone })
    }

    /// The copy moves along by what moved: all of it is only copied when all of it is new.
    fn takes(&mut self, moved: &Moved, now: &Views) {
        let at = |rev| ViewRev { epoch: Serial::new(1).expect("it is one"), rev: Count::new(rev).unwrap_or(Count::MAX) };
        let (before, next) = (at(self.steps), at(self.steps + 1));
        self.steps += 1;
        let taken = match moved {
            Moved::Whole => false,
            Moved::Part(moved) => self.copy.delta(ViewDelta { after: before.rev, at: next, moved: (**moved).clone() }).is_ok(),
        };
        if !taken {
            self.copy.full(ViewFull { at: next, views: now.clone() });
        }
    }

    /// Whether this is what `now` shows. It compares everything, so it is for tests.
    pub fn check(&self, now: &Views) -> Result<(), &'static str> {
        let rules = [
            (matches!(self.owes, Owes::Nothing), "a step is owed"),
            (self.views() == now, "the copy isn't what the core shows"),
            (self.live == Live::of(now), "what is live isn't what the core shows"),
        ];
        rules.iter().find(|(holds, _)| !holds).map_or(Ok(()), |(_, why)| Err(why))
    }

    /// The texts that weren't saved, if the user is to be told of them now.
    pub fn offers_recovery(&self) -> Option<usize> {
        self.recovery.offers()
    }
    /// The user said *Later*. It holds until there are more.
    pub fn recovery_later(&mut self) {
        self.recovery.later = true;
    }
}

/// *Later* lasts until the number grows, also from one that had become smaller meanwhile.
#[derive(Debug, Default)]
struct Recovery {
    there: usize,
    later: bool,
}
impl Recovery {
    fn sees(&mut self, anew: bool, there: usize) {
        self.later &= !anew && there <= self.there;
        self.there = there;
    }
    fn offers(&self) -> Option<usize> {
        (self.there > 0 && !self.later).then_some(self.there)
    }
}

#[cfg(test)]
mod tests;
